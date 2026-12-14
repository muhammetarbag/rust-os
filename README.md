# Rust OS

A Unix-like x86_64 kernel and userland written from scratch in Rust: boot to a shell, four filesystems, a
TCP/IP stack and multi-core scheduling all live in this tree, with no existing kernel or libc underneath.

Türkçe: [README.tr.md](README.tr.md)

![shell](docs/img/shell.png)

`ls /bin` on the framebuffer console (1024x768), captured with `python3 -I tools/screenshot.py`.

## Highlights

- **Boot and console.** Limine loads the kernel under QEMU/UEFI; the kernel takes HHDM, the memory map, the
  framebuffer and the initrd module from the boot protocol, then writes to a serial port and a framebuffer
  text console at the same time. Input comes from either the serial terminal or a PS/2 keyboard. Limine
  refuses PIE, so the kernel is linked with `-C relocation-model=static`.

- **Memory.** Bitmap frame allocator with a per-frame share counter, four-level page tables, a 24 MiB
  linked-list kernel heap, and one `AddressSpace` per process. `fork` is copy-on-write, shared frames copied
  on first write, so the page-fault handler has to tell a COW break from a genuine fault.

- **Tasks and syscalls.** Preemptive round-robin from a 100 Hz PIT, kernel threads with a hand-written
  context switch, and ring 3 processes entered through `syscall`/`sysret` from an ELF loader, with
  `fork`/`exec`/`wait4` and a per-process address space.

- **Signals and job control.** `rt_sigaction`, `rt_sigprocmask` and `rt_sigreturn` build a frame on the user
  stack, call the handler and return through it; masks, `alarm`/`setitimer`, a SIGSEGV handler that reports
  and resumes, SIGPIPE and SIGCHLD. Ctrl-C interrupts the foreground command, Ctrl-Z stops it, and
  `jobs`/`bg`/`fg` move it between states.

- **Shell.** `sh` with pipes, redirection and a real language: `;`, `&&`, `||`, variables, `$()`, `$?`,
  quoting, globbing, comments, `if`/`for`/`while`, script files, and `#!` handled in `execve`.

- **Filesystems.** One VFS and a mount table over a tar archive from the initrd as `/`, a RAM `/tmp`, devfs,
  and ext2 on `/data`; pipes, TTYs, sockets and regular files share the same fd table and `Handle` interface.

- **Storage.** virtio-blk completes by interrupt instead of polling: the request path blocks on a mutex that
  sleeps, so the CPU runs other work while a read is in flight (`iowork`). ext2 above it has a block cache
  and write-back with `sync`/`fsync`, a flusher and request merging; the test kills QEMU to simulate a power
  cut, then runs a host `e2fsck`.

- **Static C, unpatched.** Syscall numbers are Linux's, so C programs built against musl on the host and
  linked statically run unmodified; nothing in musl was changed. OS-specific calls start at 400. There is no
  dynamic linking.

- **A C compiler inside the OS.** `tcc` is built once by `tools/build-tcc.sh` and runs as an ordinary user
  program, so C can be written with `ed`, compiled and run without leaving the shell:
  `tcc -static -o /tmp/hi /usr/share/src/hi.c`.

- **busybox.** A static busybox runs, `ash` included, and a shell script produces the same output as on the
  host. Getting there is where the missing syscalls surfaced: `rt_sigsuspend`, `st_ino`, `chown` and `link`
  were added because busybox needed them.

- **Network.** virtio-net with ARP, IPv4, ICMP and UDP sockets; DHCP for address, gateway and DNS at boot; a
  DNS resolver. TCP has a state machine, windows, go-back-N retransmission with backoff and FIN/RST; TCP Reno
  adds slow start, congestion avoidance and fast recovery, loopback `127.0.0.1` works, a zero-window bug was
  fixed, and `netdrop` injects loss so retransmission is measurable. `poll`/`ppoll`/`select`/`pselect6` wait
  on pipes, TTYs and sockets through one wakeup queue.

- **SMP.** Per-CPU GDT/TSS and `swapgs` kernel stacks, a calibrated per-CPU LAPIC timer, user tasks scheduled
  on application processors, a Big Kernel Lock handed over at context switch, IPI TLB shootdown, kernel
  workqueues, and BKL exemption in ring 0 interrupts and TLB IPIs so they cannot deadlock. The scheduler race
  that let two CPUs run one task on one stack was fixed with Linux's `on_cpu`/`finish_task_switch` model:
  7 of 16 clean boots before, 14 of 16 after, and no race panic. The two remaining failures were a timing
  bug in a boot self-test, fixed since.

## Architecture

| Subsystem | Files |
|---|---|
| Boot and hardware | `boot.rs`, `gdt.rs`, `idt.rs`, `pic.rs`, `pit.rs`, `serial.rs`, `keyboard.rs`, `fbcon.rs`, `fpu.rs`, `pci.rs` |
| Memory | `pmm.rs`, `vmm.rs`, `heap.rs`, `elf.rs` |
| Processes and syscalls | `scheduler.rs`, `process.rs`, `syscall.rs`, `linux.rs`, `signal.rs`, `waitqueue.rs`, `sync.rs`, `kstack.rs` |
| Filesystems and I/O | `vfs.rs`, `tarfs.rs`, `initrd.rs`, `ramfs.rs`, `devfs.rs`, `ext2.rs`, `blockdev.rs`, `files.rs`, `sysfile.rs`, `pipe.rs`, `tty.rs` |
| Network | `virtio_net.rs`, `net.rs`, `tcp.rs`, `dhcp.rs`, `sysnet.rs`, `virtqueue.rs` |
| SMP | `smp.rs`, `lapic.rs`, `cpu.rs`, `bkl.rs`, `workqueue.rs` |
| In-kernel self-tests | `memtest.rs`, `usertest.rs`, `schedtest.rs` |
| User space | `user/`: the `userland` library, 53 programs in `user/src/bin`, C programs in `user/c`, C sources for `tcc` in `user/c-src` |
| Test harness | `tests/harness.py` starts QEMU through `run.sh` and drives the shell over the serial port |

All kernel paths are relative to `src/`.

## Build & run

```sh
./tools/build-musl.sh   # once: musl for the C programs (downloads and builds)
./tools/build-tcc.sh    # once: tcc to run inside the OS
./run.sh                # build and open QEMU; shell on the serial terminal (exit to quit)
```

Needs Rust stable with the `x86_64-unknown-none` target (no nightly), QEMU, OVMF (`edk2-ovmf`), Limine, and
`gcc`/`make`/`git`/`curl`. If musl or tcc is missing, `run.sh` skips them and boots with the Rust programs
only.

Things to try at the shell:

```sh
ls /bin
echo merhaba | wc
tcc -static -o /tmp/hi /usr/share/src/hi.c   # then: /tmp/hi dunya
```

`python3 -I tools/screenshot.py "ls /bin"` saves `target/screen.png`.

## Testing

```sh
python3 -I tests/run_all.py                        # every end-to-end test, with a summary
python3 -I tests/run_all.py shell_test tcp_test    # or a selection
```

23 end-to-end tests drive a real QEMU instance over the serial port: each boots the kernel, types at the
shell and checks the output, and several talk to a genuine counterpart on the host (an HTTP server, a DHCP L2
simulator, a DNS server). The last full run was 23/23, on 2026-11-27. A few of them (`disk_test`,
`tools_test`, `cache_test`) wipe `target/disk.img`, so they are meant to run in sequence.

The kernel also checks itself on every boot, covering physical memory, the scheduler, user land, the
filesystem and the C programs, and panics instead of opening the shell if one check fails.

## Known limitations

- The Big Kernel Lock is one global lock. User tasks run on several CPUs at once, but kernel code does not
  scale past it yet.
- ext2 has no journal. `sync`/`fsync` and write-back are tested against a simulated power cut, but there is no
  journal replay: an interrupted metadata write is not recovered.
- `mprotect` is incomplete; marking a COW page read-only lets the protection be bypassed.
- No real hardware. It runs under QEMU/UEFI with Limine only.
- Network transmit polls, only receive is interrupt-driven. The kernel stack is a fixed 64 KiB. The
  framebuffer console has no cursor and no color.
- No `sigaltstack` and no queued real-time signals. DNS answers A records over UDP with no TCP fallback. TCP
  has no SACK.
- The SMP runs in M29 produced BKL deadlock panics; M30's 14 clean boots did not reproduce them, so that cause
  is still a hypothesis. M30's sample is small (8 boots per lane) and the lanes ran one after another, so the
  exposure is not identical to M29. SMP 4 being slower than SMP 1 was not investigated.

## Development

This started in November 2026 as a learning project and is still one: the point is to understand how a kernel
works, not to ship a product. The commits since 2026-11-04 were written by AI coding
agents (Claude, DeepSeek) working from the author's direction, milestone by milestone, and every milestone has
a design note under `docs/notes/` recording what was built, why that way, how it was verified and what still
limits it.

## Documentation

- `docs/roadmap.md`: M0 to M9, the original plan, and what each step taught.
- `docs/roadmap-2.md`: A to F; section 2 is the architecture map this table is taken from, section 4 the gap
  list.
- `docs/roadmap-3.md`: H0 to H6 and the ledger of finished items.
- `docs/roadmap-4.md`: I0 to I7, the next roadmap (cleanup/baseline, VMA/mprotect/file mmap, termios/ANSI/PTY, /proc/AF_UNIX/epoll, pthreads/futex, BKL removal, WAL/TX IRQ/SACK, dynamic linking).
- `docs/notes/`: one note per milestone (M29/M30 cover the SMP scheduler race), in Turkish, with the design reasoning and the test evidence.
