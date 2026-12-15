use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::syscall::{EISDIR, ENOENT, ENOTDIR};
use crate::vfs::{Errno, Filesystem, InodeId, Kind, Stat};
use crate::{pit, pmm, scheduler};

const ROOT: InodeId = 0;
const MEMINFO: InodeId = 1;
const UPTIME: InodeId = 2;
const CPUINFO: InodeId = 3;
const MOUNTS: InodeId = 4;
const SELF: InodeId = 5;
const PID_DIR_BASE: InodeId = 0x1000_0000_0000_0000;
const PID_FILE_BASE: InodeId = 0x2000_0000_0000_0000;
const PID_MASK: InodeId = 0x0000_0000_FFFF_FFFF;
const FILE_MASK: InodeId = 7;
const PAGE_SIZE: u64 = 4096;
const STACK_TOP: u64 = 0x0000_7FFF_FFFF_F000;
const STACK_INITIAL_SIZE: u64 = 16 * PAGE_SIZE;

pub struct ProcFs;

impl ProcFs {
    fn pid_inode(pid: u64) -> InodeId {
        PID_DIR_BASE | (pid & PID_MASK)
    }

    fn pid_file_inode(pid: u64, file: u64) -> InodeId {
        PID_FILE_BASE | ((pid & PID_MASK) << 3) | file
    }

    fn task(pid: u64) -> Result<scheduler::TaskSnapshot, Errno> {
        scheduler::task_snapshot()
            .into_iter()
            .find(|task| task.id == pid)
            .ok_or(ENOENT)
    }

    fn text(inode: InodeId) -> Result<Vec<u8>, Errno> {
        match inode {
            MEMINFO => {
                let total = pmm::total_frames() as u64 * PAGE_SIZE / 1024;
                let free = pmm::free_frames() as u64 * PAGE_SIZE / 1024;
                Ok(format!("MemTotal:       {total} kB\nMemFree:        {free} kB\nMemAvailable:   {free} kB\n").into_bytes())
            }
            UPTIME => {
                let ticks = pit::ticks();
                Ok(format!("{}.{:02} 0.00\n", ticks / 100, ticks % 100).into_bytes())
            }
            CPUINFO => {
                let cpuid = crate::cpu::cpuid(0);
                let mut vendor = Vec::with_capacity(12);
                vendor.extend_from_slice(&cpuid[1].to_le_bytes());
                vendor.extend_from_slice(&cpuid[3].to_le_bytes());
                vendor.extend_from_slice(&cpuid[2].to_le_bytes());
                let vendor = String::from_utf8_lossy(&vendor);
                let processors = crate::smp::status().0.max(1);
                let mut output = String::new();
                for processor in 0..processors {
                    output.push_str(&format!("processor\t: {processor}\nvendor_id\t: {vendor}\n\n"));
                }
                Ok(output.into_bytes())
            }
            MOUNTS => {
                let mut output = String::new();
                for (path, fs_type) in crate::vfs::mount_list() {
                    let mode = if fs_type == "rootfs" { "ro" } else { "rw" };
                    output.push_str(&format!("{fs_type} {path} {fs_type} {mode} 0 0\n"));
                }
                Ok(output.into_bytes())
            }
            inode if inode >= PID_FILE_BASE => {
                let pid = (inode >> 3) & PID_MASK;
                let file = inode & FILE_MASK;
                let task = Self::task(pid)?;
                let state_name = match task.state {
                    "R" => "running",
                    "S" => "sleeping",
                    "T" => "stopped",
                    "Z" => "zombie",
                    _ => "unknown",
                };
                match file {
                    0 => Ok(format!(
                        "Name:\t{}\nState:\t{} ({state_name})\nTgid:\t{}\nPid:\t{}\nPPid:\t{}\nUid:\t0\t0\t0\t0\nGid:\t0\t0\t0\t0\nFDSize:\t{}\nVmSize:\t{} kB\nVmRSS:\t0 kB\n",
                        task.name,
                        task.state,
                        task.id,
                        task.id,
                        task.parent.unwrap_or(0),
                        task.fd_count,
                        Self::virtual_size(&task) / 1024,
                    )
                    .into_bytes()),
                    1 => {
                        let comm: String = task.name.chars().take(15).collect();
                        let vsize = Self::virtual_size(&task);
                        let rss = 0u64;
                        Ok(format!(
                            "{} ({}) {} {} {} {} 0 0 0 0 0 0 0 0 0 0 0 0 0 1 0 {} {} {}\n",
                            task.id,
                            comm,
                            task.state,
                            task.parent.unwrap_or(0),
                            task.pgid,
                            task.id,
                            task.start_ticks,
                            vsize,
                            rss,
                        )
                        .into_bytes())
                    }
                    2 => {
                        let mut output = Vec::new();
                        for argument in &task.argv {
                            output.extend_from_slice(argument.as_bytes());
                            output.push(0);
                        }
                        Ok(output)
                    }
                    3 => Ok(Self::maps(&task).into_bytes()),
                    _ => Err(ENOENT),
                }
            }
            _ => Err(ENOENT),
        }
    }

    fn virtual_size(task: &scheduler::TaskSnapshot) -> u64 {
        task.image_maps
            .iter()
            .map(|map| map.end.saturating_sub(map.start))
            .sum::<u64>()
            + task.vmas.iter().map(|vma| vma.end - vma.start).sum::<u64>()
            + task.brk.saturating_sub(task.brk_start)
            + STACK_INITIAL_SIZE
    }

    fn maps(task: &scheduler::TaskSnapshot) -> String {
        let mut ranges: Vec<(u64, u64, u8)> = task
            .image_maps
            .iter()
            .map(|map| {
                let prot = (if map.flags & 4 != 0 { 1 } else { 0 })
                    | (if map.flags & 2 != 0 { 2 } else { 0 })
                    | (if map.flags & 1 != 0 { 4 } else { 0 });
                (map.start, map.end, prot)
            })
            .collect();
        if task.brk > task.brk_start {
            ranges.push((
                task.brk_start,
                (task.brk + PAGE_SIZE - 1) & !(PAGE_SIZE - 1),
                3,
            ));
        }
        ranges.extend(task.vmas.iter().map(|vma| (vma.start, vma.end, vma.prot)));
        ranges.push((STACK_TOP - STACK_INITIAL_SIZE, STACK_TOP, 3));
        ranges.sort_by_key(|range| range.0);

        let mut output = String::new();
        for (start, end, prot) in ranges {
            let permissions = format!(
                "{}{}{}p",
                if prot & 1 != 0 { "r" } else { "-" },
                if prot & 2 != 0 { "w" } else { "-" },
                if prot & 4 != 0 { "x" } else { "-" },
            );
            output.push_str(&format!(
                "{start:016x}-{end:016x} {permissions} 00000000 00:00 0 {}\n",
                task.name
            ));
        }
        output
    }

    fn parse_pid(name: &str) -> Option<u64> {
        if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        name.parse().ok()
    }
}

impl Filesystem for ProcFs {
    fn fs_type(&self) -> &'static str {
        "proc"
    }

    fn root(&self) -> InodeId {
        ROOT
    }

    fn lookup(&self, dir: InodeId, name: &str) -> Result<InodeId, Errno> {
        if dir == ROOT {
            return match name {
                "meminfo" => Ok(MEMINFO),
                "uptime" => Ok(UPTIME),
                "cpuinfo" => Ok(CPUINFO),
                "mounts" => Ok(MOUNTS),
                "self" => Ok(SELF),
                _ => Self::parse_pid(name)
                    .filter(|pid| {
                        scheduler::task_snapshot()
                            .iter()
                            .any(|task| task.id == *pid)
                    })
                    .map(Self::pid_inode)
                    .ok_or(ENOENT),
            };
        }
        if dir & 0xF000_0000_0000_0000 == PID_DIR_BASE {
            let pid = dir & PID_MASK;
            Self::task(pid)?;
            return match name {
                "status" => Ok(Self::pid_file_inode(pid, 0)),
                "stat" => Ok(Self::pid_file_inode(pid, 1)),
                "cmdline" => Ok(Self::pid_file_inode(pid, 2)),
                "maps" => Ok(Self::pid_file_inode(pid, 3)),
                _ => Err(ENOENT),
            };
        }
        Err(ENOTDIR)
    }

    fn stat(&self, inode: InodeId) -> Result<Stat, Errno> {
        let kind = match inode {
            ROOT => Kind::Dir,
            SELF => Kind::Symlink,
            inode if (PID_DIR_BASE..PID_FILE_BASE).contains(&inode) => {
                Self::task(inode & PID_MASK)?;
                Kind::Dir
            }
            MEMINFO | UPTIME | CPUINFO | MOUNTS => Kind::File,
            inode if inode >= PID_FILE_BASE => {
                let pid = (inode >> 3) & PID_MASK;
                Self::task(pid)?;
                Kind::File
            }
            _ => return Err(ENOENT),
        };
        let size = if kind == Kind::File {
            Self::text(inode)?.len() as u64
        } else if inode == SELF {
            format!("/proc/{}", scheduler::current_pid()).len() as u64
        } else {
            0
        };
        Ok(Stat {
            kind,
            size,
            mtime: 0,
            ino: inode,
            dev: 0,
        })
    }

    fn readlink(&self, inode: InodeId) -> Result<String, Errno> {
        if inode != SELF {
            return Err(ENOENT);
        }
        Ok(format!("/proc/{}", scheduler::current_pid()))
    }

    fn read(&self, inode: InodeId, offset: u64, buffer: &mut [u8]) -> Result<usize, Errno> {
        if self.stat(inode)?.kind == Kind::Dir {
            return Err(EISDIR);
        }
        let data = Self::text(inode)?;
        let offset = (offset as usize).min(data.len());
        let count = buffer.len().min(data.len() - offset);
        buffer[..count].copy_from_slice(&data[offset..offset + count]);
        Ok(count)
    }

    fn readdir(&self, dir: InodeId, index: usize) -> Result<Option<String>, Errno> {
        if dir == ROOT {
            let names = ["meminfo", "uptime", "cpuinfo", "mounts", "self"];
            if let Some(name) = names.get(index) {
                return Ok(Some((*name).into()));
            }
            let pid_index = index - names.len();
            return Ok(scheduler::task_snapshot()
                .get(pid_index)
                .map(|task| task.id.to_string()));
        }
        if dir & 0xF000_0000_0000_0000 == PID_DIR_BASE {
            Self::task(dir & PID_MASK)?;
            return Ok(["status", "stat", "cmdline", "maps"]
                .get(index)
                .map(|name| (*name).into()));
        }
        Err(ENOTDIR)
    }
}
