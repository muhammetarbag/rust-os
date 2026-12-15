use core::arch::global_asm;
use core::mem::size_of;
use core::sync::atomic::{AtomicBool, Ordering};

use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::files::{FdTable, Handle};
use crate::fpu::FpuState;
use crate::kstack::KernelStack;
use crate::sync::SpinLock;
use crate::syscall::{self, EINVAL, EPERM, ESRCH, SyscallFrame};
use crate::vfs::{Errno, Resolved};
use crate::vmm::AddressSpace;
use crate::{cpu, pit, smp};

const TASKS_RESERVED: usize = 32;
const BOOT_TASK_ID: u64 = 0;
#[cfg(feature = "race-probe")]
const RACE_RSP_POISON: u64 = 0xDEAD_5C4E_D000_0001;
#[cfg(feature = "race-widen")]
const RACE_WIDEN_SPINS: u32 = 2000;

// Kaydedilen yazmaçlar System V ABI'ye göre "callee-saved" olanlardır; diğerlerini
// çağıran zaten kaydetmiştir. Yeni bir görevin ilk çalışması da bu çerçeveyi
// "geri yüklüyormuş gibi" yapar ve `ret` ile bir başlangıç koduna düşer.
global_asm!(
    r#"
    .section .text
    .global switch_context
    switch_context:
        push rbp
        push rbx
        push r12
        push r13
        push r14
        push r15
        mov [rdi], rsp
        mov rsp, rsi
        pop r15
        pop r14
        pop r13
        pop r12
        pop rbx
        pop rbp
        ret

    .global task_trampoline
    task_trampoline:
        mov rdi, r12
        call task_start
        ud2
    "#
);

unsafe extern "C" {
    fn switch_context(old_rsp: *mut u64, new_rsp: u64);
    fn task_trampoline();
}

pub fn current_parent_pid() -> u64 {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let tgid = scheduler.tasks[scheduler.current_index(cpu_id)].tgid;
    scheduler
        .tasks
        .iter()
        .find(|task| task.id == tgid)
        .and_then(|task| task.parent)
        .filter(|parent| *parent != BOOT_TASK_ID)
        .unwrap_or(1)
}

pub fn current_thread_count() -> usize {
    let tgid = current_pid();
    SCHEDULER
        .lock()
        .tasks
        .iter()
        .filter(|task| task.tgid == tgid && !matches!(task.state, State::Dead | State::Zombie(_)))
        .count()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Running(usize),
    Ready,
    Sleeping(u64),
    /// `wait` içinde bir çocuğun bitmesini bekliyor.
    Blocked,
    /// Durdurma sinyali (SIGSTOP/SIGTSTP...) aldı; SIGCONT gelene kadar çalışmaz.
    Stopped,
    /// Süreç bitti, çıkış kodu ebeveyn `wait` edene kadar saklanıyor.
    Zombie(i32),
    Dead,
}

pub fn cancel_user_thread(tid: u64) {
    let mut scheduler = SCHEDULER.lock();
    if let Some(task) = scheduler.tasks.iter_mut().find(|task| task.id == tid) {
        task.clear_child_tid = None;
        task.state = State::Dead;
    }
}

struct Task {
    id: u64,
    tgid: u64,
    name: String,
    argv: Vec<String>,
    start_ticks: u64,
    state: State,
    rsp: u64,
    /// Bu görevi seçmiş CPU. `rsp`'si `switch_context` içinde kaydedilene kadar başka
    /// CPU'lar görevi seçemez; `finish_task_switch` temizler (Linux `on_cpu`).
    on_cpu: Option<usize>,
    kernel_stack_top: u64,
    _kernel_stack: Option<KernelStack>,
    aspace: Option<AddressSpace>,
    parent: Option<u64>,
    exiting: bool,
    idle: bool,
    pinned_cpu: Option<usize>,
    bkl_depth: u32,
    fds: Arc<SpinLock<FdTable>>,
    cwd: Arc<SpinLock<String>>,
    memory: Arc<SpinLock<UserMemory>>,
    fs_base: u64,
    clear_child_tid: Option<u64>,
    fpu: Box<FpuState>,
    /// Süreç grubu (0 = henüz atanmadı; `add` görevin kendi kimliğini verir).
    pgid: u64,
    /// Bekleyen sinyaller, maske, işleyiciler, alarm.
    sig: SignalState,
    actions: Arc<SpinLock<[SigAction; MAX_SIGNAL as usize + 1]>>,
}

#[derive(Clone)]
pub struct TaskSnapshot {
    pub id: u64,
    pub parent: Option<u64>,
    pub pgid: u64,
    pub state: &'static str,
    pub name: String,
    pub argv: Vec<String>,
    pub start_ticks: u64,
    pub brk_start: u64,
    pub brk: u64,
    pub vmas: Vec<Vma>,
    pub image_maps: Vec<crate::elf::Segment>,
    pub fd_count: usize,
}

/// Sinyal numaraları Linux ile aynıdır.
pub const SIGHUP: i32 = 1;
pub const SIGINT: i32 = 2;
pub const SIGQUIT: i32 = 3;
pub const SIGKILL: i32 = 9;
pub const SIGSEGV: i32 = 11;
pub const SIGPIPE: i32 = 13;
pub const SIGALRM: i32 = 14;
pub const SIGCHLD: i32 = 17;
pub const SIGCONT: i32 = 18;
pub const SIGSTOP: i32 = 19;
pub const SIGTSTP: i32 = 20;
const SIGURG: i32 = 23;
pub const SIGWINCH: i32 = 28;
pub const MAX_SIGNAL: i32 = 64;
pub const SIG_DFL: u64 = 0;
pub const SIG_IGN: u64 = 1;

const fn signal_bit(signal: i32) -> u64 {
    1u64 << (signal - 1)
}
const STOP_SIGNALS: u64 =
    signal_bit(SIGSTOP) | signal_bit(SIGTSTP) | signal_bit(21) | signal_bit(22);
const UNBLOCKABLE: u64 = signal_bit(SIGKILL) | signal_bit(SIGSTOP);

/// Çekirdeğin `struct sigaction`'ı (x86_64): işleyici, bayraklar, geri dönüş trambolini, işleyici sırasında bloklanacaklar.
#[derive(Clone, Copy, Default)]
pub struct SigAction {
    pub handler: u64,
    pub flags: u64,
    pub restorer: u64,
    pub mask: u64,
}

/// Sürecin sinyal durumu. Bit `n-1`, `n` numaralı sinyaldir.
#[derive(Clone)]
pub struct SignalState {
    pending: u64,
    blocked: u64,
    /// Son hata sinyalinin adresi (`siginfo.si_addr`).
    fault_addr: u64,
    /// `alarm`/`setitimer`: SIGALRM'in geleceği vuruş ve (varsa) yinelenme aralığı (vuruş).
    alarm_at: Option<u64>,
    alarm_interval: u64,
    /// Durdurulduysa hangi sinyalle; `stop_reported`: ebeveyne `wait4(WUNTRACED)` ile bildirildi mi.
    stop_signal: i32,
    stop_reported: bool,
    /// `sigsuspend` sırasında geçici maske kullanılıyorsa özgün maske (sinyal teslim edilince çerçeveye yazılır).
    saved_mask: Option<u64>,
}

impl SignalState {
    fn new() -> Self {
        Self {
            pending: 0,
            blocked: 0,
            fault_addr: 0,
            alarm_at: None,
            alarm_interval: 0,
            stop_signal: 0,
            stop_reported: false,
            saved_mask: None,
        }
    }

    /// `fork`: işleyiciler ve maske miras kalır; bekleyen sinyaller ve alarm kalmaz.
    fn fork_copy(&self) -> Self {
        Self {
            pending: 0,
            alarm_at: None,
            alarm_interval: 0,
            fault_addr: 0,
            stop_signal: 0,
            stop_reported: false,
            ..self.clone()
        }
    }

    /// Maskelenmemiş bekleyen sinyal var mı?
    fn deliverable(&self) -> bool {
        self.pending & !self.blocked != 0
    }
}

/// Varsayılan eylemi "yok say" olan sinyaller.
pub fn default_ignored(signal: i32) -> bool {
    match signal {
        SIGHUP => false,
        SIGCHLD | SIGCONT | SIGURG | SIGWINCH => true,
        _ => false,
    }
}

#[derive(Clone)]
pub struct VmaBacking {
    pub resolved: Resolved,
    pub file_offset: u64,
}

#[derive(Clone)]
pub struct Vma {
    pub start: u64,
    pub end: u64,
    pub prot: u8,
    pub flags: u32,
    pub backing: Option<VmaBacking>,
}

impl Vma {
    fn slice(&self, start: u64, end: u64) -> Self {
        let mut vma = self.clone();
        if let Some(backing) = &mut vma.backing {
            backing.file_offset += start - self.start;
        }
        vma.start = start;
        vma.end = end;
        vma
    }

    fn can_merge(&self, other: &Self) -> bool {
        if self.end != other.start || self.prot != other.prot || self.flags != other.flags {
            return false;
        }
        match (&self.backing, &other.backing) {
            (None, None) => true,
            (Some(left), Some(right)) => {
                Arc::ptr_eq(&left.resolved.fs, &right.resolved.fs)
                    && left.resolved.inode == right.resolved.inode
                    && left.file_offset + (self.end - self.start) == right.file_offset
            }
            _ => false,
        }
    }
}

/// Sürecin kullanıcı belleği üstverisi: `brk` ve mmap VMA'ları.
#[derive(Clone)]
pub struct UserMemory {
    pub brk_start: u64,
    pub brk: u64,
    pub vmas: Vec<Vma>,
    pub image_maps: Vec<crate::elf::Segment>,
}

impl UserMemory {
    pub const MMAP_BASE: u64 = 0x0000_1000_0000_0000;

    pub const fn new(brk_start: u64) -> Self {
        Self {
            brk_start,
            brk: brk_start,
            vmas: Vec::new(),
            image_maps: Vec::new(),
        }
    }

    pub fn with_image_maps(brk_start: u64, image_maps: Vec<crate::elf::Segment>) -> Self {
        Self {
            brk_start,
            brk: brk_start,
            vmas: Vec::new(),
            image_maps,
        }
    }

    pub fn vma_at(&self, address: u64) -> Option<&Vma> {
        self.vmas
            .iter()
            .find(|vma| vma.start <= address && address < vma.end)
    }

    pub fn add_vma(&mut self, vma: Vma) -> bool {
        if self
            .vmas
            .iter()
            .any(|existing| existing.start < vma.end && vma.start < existing.end)
        {
            return false;
        }
        let index = self
            .vmas
            .partition_point(|existing| existing.start < vma.start);
        self.vmas.insert(index, vma);
        self.merge_vmas();
        true
    }

    pub fn remove_vma_range(&mut self, start: u64, end: u64) {
        let mut updated = Vec::with_capacity(self.vmas.len() + 1);
        for vma in self.vmas.drain(..) {
            if vma.end <= start || vma.start >= end {
                updated.push(vma);
                continue;
            }
            if vma.start < start {
                updated.push(vma.slice(vma.start, start));
            }
            if vma.end > end {
                updated.push(vma.slice(end, vma.end));
            }
        }
        self.vmas = updated;
        self.merge_vmas();
    }

    pub fn protect_vma_range(&mut self, start: u64, end: u64, prot: u8) {
        let mut updated = Vec::with_capacity(self.vmas.len() + 2);
        for vma in self.vmas.drain(..) {
            if vma.end <= start || vma.start >= end {
                updated.push(vma);
                continue;
            }
            let protected_start = vma.start.max(start);
            let protected_end = vma.end.min(end);
            if vma.start < protected_start {
                updated.push(vma.slice(vma.start, protected_start));
            }
            let mut protected = vma.slice(protected_start, protected_end);
            protected.prot = prot;
            updated.push(protected);
            if vma.end > protected_end {
                updated.push(vma.slice(protected_end, vma.end));
            }
        }
        self.vmas = updated;
        self.merge_vmas();
    }

    fn merge_vmas(&mut self) {
        let mut merged: Vec<Vma> = Vec::with_capacity(self.vmas.len());
        for vma in self.vmas.drain(..) {
            if let Some(last) = merged.last_mut() {
                if last.can_merge(&vma) {
                    last.end = vma.end;
                    continue;
                }
            }
            merged.push(vma);
        }
        self.vmas = merged;
    }
}

struct Scheduler {
    tasks: Vec<Box<Task>>,
    current: [u64; smp::MAX_CPUS],
    /// Bu CPU'da süren, henüz tamamlanmamış bağlam değişimi: (bırakılan, geçilen) görev.
    /// `current` yalnızca değişim tamamlanınca güncellenir; `finish_task_switch` bunu
    /// kullanıp `current`'ı ilerletir ve bırakılan görevin `on_cpu`'sunu temizler.
    switching: [Option<(u64, u64)>; smp::MAX_CPUS],
    next_id: u64,
}

static SCHEDULER: SpinLock<Scheduler> = SpinLock::new(Scheduler {
    tasks: Vec::new(),
    current: [BOOT_TASK_ID; smp::MAX_CPUS],
    switching: [None; smp::MAX_CPUS],
    next_id: 1,
});

static ENABLED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, PartialEq, Eq)]
pub enum WaitError {
    NoSuchChild,
    /// Beklerken bu sürece bir sinyal geldi.
    Interrupted,
}

impl Scheduler {
    fn index_of(&self, id: u64) -> usize {
        self.tasks
            .iter()
            .position(|task| task.id == id)
            .expect("gorev bulunamadi")
    }

    #[inline]
    fn current_index(&self, cpu_id: usize) -> usize {
        self.index_of(self.current[cpu_id])
    }

    /// Ölü görevleri (şu an herhangi bir CPU'da koşanlar hariç) listeden çıkarır; yığınları serbest kalır.
    fn reap(&mut self) {
        let currents = self.current;
        let finished_groups: Vec<u64> = self
            .tasks
            .iter()
            .filter(|task| {
                task.id == task.tgid
                    && task.aspace.is_some()
                    && matches!(task.state, State::Dead | State::Zombie(_))
                    && self
                        .tasks
                        .iter()
                        .filter(|member| member.tgid == task.tgid)
                        .all(|member| {
                            matches!(member.state, State::Dead | State::Zombie(_))
                                && member.on_cpu.is_none()
                                && !currents.contains(&member.id)
                        })
            })
            .map(|task| task.tgid)
            .collect();
        for tgid in finished_groups {
            if let Some(leader) = self.tasks.iter_mut().find(|task| task.id == tgid)
                && let Some(aspace) = leader.aspace.take()
            {
                aspace.destroy();
            }
        }
        let retained_leaders: Vec<u64> = self
            .tasks
            .iter()
            .filter(|task| {
                task.id == task.tgid
                    && task.aspace.is_some()
                    && self.tasks.iter().any(|member| {
                        member.tgid == task.tgid
                            && member.id != task.id
                            && (!matches!(member.state, State::Dead | State::Zombie(_))
                                || member.on_cpu.is_some()
                                || currents.contains(&member.id))
                    })
            })
            .map(|task| task.id)
            .collect();
        #[cfg(feature = "race-probe")]
        for task in self.tasks.iter() {
            let rsp = unsafe { (&raw const task.rsp).read_volatile() };
            if task.state == State::Dead && !currents.contains(&task.id) && rsp == RACE_RSP_POISON {
                panic!(
                    "race-probe: reap, yigini hala terk edilmemis olu gorevi serbest birakiyor (id={})",
                    task.id
                );
            }
        }
        // `on_cpu` olan ölü görevin `rsp`'si henüz kaydedilmemiş olabilir: yığını (ve kutuyu)
        // serbest bırakırsak `switch_context` serbest belleğe yazar.
        self.tasks.retain(|task| {
            if task.state != State::Dead || currents.contains(&task.id) || task.on_cpu.is_some() {
                return true;
            }
            task.id == task.tgid && retained_leaders.contains(&task.id)
        });
    }

    /// Bir CPU bağlam değiştirdikten sonra çağrılır: bıraktığı görevin `rsp`'si artık kayıtlı,
    /// görev başka CPU'lar tarafından seçilebilir. `current` burada ilerletilir, çünkü
    /// değişimden önce ilerletmek "bu CPU şu an şu görevi koşuyor" bilgisini yanlış yapar:
    /// ölü görevin yığını hâlâ üzerinde ve `reap` onu serbest bırakmamalı.
    fn finish_switch(&mut self, cpu_id: usize) {
        let Some((prev, next)) = self.switching[cpu_id].take() else {
            return;
        };
        self.current[cpu_id] = next;
        unsafe {
            smp::PER_CPU[cpu_id].current_task_id = next;
        }
        if let Some(index) = self.tasks.iter().position(|task| task.id == prev) {
            debug_assert_eq!(self.tasks[index].on_cpu, Some(cpu_id));
            self.tasks[index].on_cpu = None;
        }
    }

    fn add(&mut self, mut task: Task) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        task.id = id;
        if task.tgid == 0 {
            task.tgid = id;
        }
        if task.pgid == 0 {
            task.pgid = id;
        }
        self.tasks.push(Box::new(task));
        id
    }
}

fn alloc_stack() -> (KernelStack, u64) {
    let stack = KernelStack::new();
    let top = stack.top();
    (stack, top)
}

/// Şu an çalışan kod (açılış akışı) 0 numaralı görev olur; yığını Limine'indir.
/// Her zaman çalıştırılabilir bir görev bulunması için bir de boşta (idle) görevi eklenir.
pub fn init() {
    {
        let mut scheduler = SCHEDULER.lock();
        scheduler.tasks.reserve(TASKS_RESERVED);
        scheduler.tasks.push(Box::new(Task {
            id: BOOT_TASK_ID,
            tgid: BOOT_TASK_ID,
            name: String::from("kernel"),
            argv: Vec::new(),
            start_ticks: pit::ticks(),
            state: State::Running(0),
            rsp: 0,
            on_cpu: Some(0),
            kernel_stack_top: 0,
            _kernel_stack: None,
            aspace: None,
            parent: None,
            exiting: false,
            idle: false,
            pinned_cpu: Some(0),
            bkl_depth: 1,
            fds: Arc::new(SpinLock::new(FdTable::with_console())),
            cwd: Arc::new(SpinLock::new(String::from("/"))),
            memory: Arc::new(SpinLock::new(UserMemory::new(0))),
            fs_base: 0,
            clear_child_tid: None,
            fpu: FpuState::new_default(),
            pgid: BOOT_TASK_ID,
            sig: SignalState::new(),
            actions: Arc::new(SpinLock::new(
                [SigAction::default(); MAX_SIGNAL as usize + 1],
            )),
        }));
    }
    spawn_thread(idle_loop, true, Some(0));
    ENABLED.store(true, Ordering::Release);
}

/// AP açılışında çağrılır: bu çekirdeğin kendi idle görevini oluşturur ve mevcut görev yapar.
pub fn init_ap(cpu_id: usize) {
    let (stack, top) = alloc_stack();
    let mut scheduler = SCHEDULER.lock();
    let idle_id = scheduler.add(Task {
        id: 0,
        tgid: 0,
        name: String::from("idle"),
        argv: Vec::new(),
        start_ticks: pit::ticks(),
        state: State::Running(cpu_id),
        rsp: 0,
        on_cpu: Some(cpu_id),
        kernel_stack_top: top,
        _kernel_stack: Some(stack),
        aspace: None,
        parent: None,
        exiting: false,
        idle: true,
        pinned_cpu: Some(cpu_id),
        bkl_depth: 0,
        fds: Arc::new(SpinLock::new(FdTable::new())),
        cwd: Arc::new(SpinLock::new(String::from("/"))),
        memory: Arc::new(SpinLock::new(UserMemory::new(0))),
        fs_base: 0,
        clear_child_tid: None,
        fpu: FpuState::new_default(),
        pgid: 0,
        sig: SignalState::new(),
        actions: Arc::new(SpinLock::new(
            [SigAction::default(); MAX_SIGNAL as usize + 1],
        )),
    });
    scheduler.current[cpu_id] = idle_id;
    drop(scheduler);
    syscall::set_kernel_stack(top);
    unsafe {
        smp::PER_CPU[cpu_id].current_task_id = idle_id;
    }
}

pub fn idle_loop() {
    loop {
        smp::record_heartbeat();
        unsafe {
            core::arch::asm!("sti; hlt", options(nomem, nostack));
        }
        cpu::disable_interrupts();
        schedule();
        cpu::enable_interrupts();
    }
}

pub fn spawn(entry: fn()) -> u64 {
    spawn_thread(entry, false, None)
}

fn spawn_thread(entry: fn(), idle: bool, pinned_cpu: Option<usize>) -> u64 {
    let (stack, top) = alloc_stack();
    let rsp = top - 7 * 8;
    // switch_context'in geri yükleyeceği sıra: r15, r14, r13, r12, rbx, rbp, dönüş adresi.
    // r12 giriş fonksiyonunu taşır; trampoline onu `task_start`'a argüman olarak verir.
    let frame = [
        0,
        0,
        0,
        entry as usize as u64,
        0,
        0,
        task_trampoline as *const () as usize as u64,
    ];
    unsafe { core::ptr::copy_nonoverlapping(frame.as_ptr(), rsp as *mut u64, frame.len()) };

    let id = SCHEDULER.lock().add(Task {
        id: 0,
        tgid: 0,
        name: String::from("kernel"),
        argv: Vec::new(),
        start_ticks: pit::ticks(),
        state: State::Ready,
        rsp,
        on_cpu: None,
        kernel_stack_top: top,
        _kernel_stack: Some(stack),
        aspace: None,
        parent: None,
        exiting: false,
        idle,
        pinned_cpu,
        bkl_depth: 0,
        fds: Arc::new(SpinLock::new(FdTable::new())),
        cwd: Arc::new(SpinLock::new(String::from("/"))),
        memory: Arc::new(SpinLock::new(UserMemory::new(0))),
        fs_base: 0,
        clear_child_tid: None,
        fpu: FpuState::new_default(),
        pgid: 0,
        sig: SignalState::new(),
        actions: Arc::new(SpinLock::new(
            [SigAction::default(); MAX_SIGNAL as usize + 1],
        )),
    });
    crate::lapic::send_resched_ipi();
    id
}

/// Ring 3'te `frame` bağlamıyla başlayacak bir süreç görevi oluşturur. Görev ilk
/// çalıştırıldığında `syscall_exit_path` hazırlanan çerçeveyi geri yükleyip `sysretq` yapar.
/// `pgid` 0 ise süreç kendi grubunun lideri olur.
pub fn spawn_user(
    aspace: AddressSpace,
    parent: Option<u64>,
    frame: SyscallFrame,
    fds: FdTable,
    cwd: String,
    memory: UserMemory,
    fs_base: u64,
    pgid: u64,
    name: String,
    argv: Vec<String>,
) -> u64 {
    let (stack, top) = alloc_stack();
    let frame_address = top - size_of::<SyscallFrame>() as u64;
    let rsp = frame_address - 7 * 8;
    let switch_frame = [
        0,
        0,
        0,
        0,
        0,
        0,
        syscall::user_start as *const () as usize as u64,
    ];
    unsafe {
        core::ptr::write(frame_address as *mut SyscallFrame, frame);
        core::ptr::copy_nonoverlapping(switch_frame.as_ptr(), rsp as *mut u64, switch_frame.len());
    }

    let mut scheduler = SCHEDULER.lock();
    let sig = parent
        .and_then(|parent| scheduler.tasks.iter().find(|task| task.id == parent))
        .map_or_else(SignalState::new, |task| task.sig.fork_copy());
    let actions = parent
        .and_then(|parent| scheduler.tasks.iter().find(|task| task.id == parent))
        .map_or_else(
            || {
                Arc::new(SpinLock::new(
                    [SigAction::default(); MAX_SIGNAL as usize + 1],
                ))
            },
            |task| Arc::new(SpinLock::new(*task.actions.lock())),
        );
    let id = scheduler.add(Task {
        id: 0,
        tgid: 0,
        name,
        argv,
        start_ticks: pit::ticks(),
        state: State::Ready,
        rsp,
        on_cpu: None,
        kernel_stack_top: top,
        _kernel_stack: Some(stack),
        aspace: Some(aspace),
        parent,
        exiting: false,
        idle: false,
        pinned_cpu: None,
        bkl_depth: 1,
        fds: Arc::new(SpinLock::new(fds)),
        cwd: Arc::new(SpinLock::new(cwd)),
        memory: Arc::new(SpinLock::new(memory)),
        fs_base,
        clear_child_tid: None,
        fpu: FpuState::new_default(),
        pgid,
        sig,
        actions,
    });
    drop(scheduler);
    crate::lapic::send_resched_ipi();
    id
}

pub fn spawn_user_thread(
    frame: SyscallFrame,
    user_stack: u64,
    fs_base: u64,
    clear_child_tid: Option<u64>,
    share_files: bool,
    share_fs: bool,
) -> Option<u64> {
    let (stack, top) = alloc_stack();
    let frame_address = top - size_of::<SyscallFrame>() as u64;
    let rsp = frame_address - 7 * 8;
    let switch_frame = [
        0,
        0,
        0,
        0,
        0,
        0,
        syscall::user_start as *const () as usize as u64,
    ];
    let mut child_frame = frame;
    child_frame.rax = 0;
    child_frame.user_rsp = user_stack;
    unsafe {
        core::ptr::write(frame_address as *mut SyscallFrame, child_frame);
        core::ptr::copy_nonoverlapping(switch_frame.as_ptr(), rsp as *mut u64, switch_frame.len());
    }

    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let parent_index = scheduler.current_index(cpu_id);
    let tgid = scheduler.tasks[parent_index].tgid;
    if scheduler
        .tasks
        .iter()
        .find(|task| task.id == tgid)
        .is_none_or(|leader| leader.exiting)
    {
        return None;
    }
    let parent = &scheduler.tasks[parent_index];
    let fds = if share_files {
        Arc::clone(&parent.fds)
    } else {
        Arc::new(SpinLock::new(parent.fds.lock().clone()))
    };
    let cwd = if share_fs {
        Arc::clone(&parent.cwd)
    } else {
        Arc::new(SpinLock::new(parent.cwd.lock().clone()))
    };
    let task = Task {
        id: 0,
        tgid,
        name: parent.name.clone(),
        argv: parent.argv.clone(),
        start_ticks: pit::ticks(),
        state: State::Blocked,
        rsp,
        on_cpu: None,
        kernel_stack_top: top,
        _kernel_stack: Some(stack),
        aspace: None,
        parent: None,
        exiting: false,
        idle: false,
        pinned_cpu: None,
        bkl_depth: 1,
        fds,
        cwd,
        memory: Arc::clone(&parent.memory),
        fs_base,
        clear_child_tid: clear_child_tid.filter(|address| *address != 0),
        fpu: FpuState::new_default(),
        pgid: parent.pgid,
        sig: SignalState::new(),
        actions: Arc::clone(&parent.actions),
    };
    let id = scheduler.add(task);
    drop(scheduler);
    Some(id)
}

pub fn ready_user_thread(tid: u64) {
    let mut scheduler = SCHEDULER.lock();
    if let Some(task) = scheduler.tasks.iter_mut().find(|task| task.id == tid)
        && task.state == State::Blocked
    {
        task.state = State::Ready;
    }
    drop(scheduler);
    crate::lapic::send_resched_ipi();
}

pub fn prepare_current_block(timeout_ticks: Option<u64>) {
    debug_assert!(!cpu::interrupts_enabled());
    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    scheduler.tasks[index].state = timeout_ticks.map_or(State::Blocked, |ticks| {
        State::Sleeping(pit::ticks().saturating_add(ticks))
    });
}

pub fn reschedule_current() {
    debug_assert!(!cpu::interrupts_enabled());
    schedule();
}

pub fn yield_current() {
    let interrupts_were_enabled = cpu::interrupts_enabled();
    cpu::disable_interrupts();
    schedule();
    if interrupts_were_enabled {
        cpu::enable_interrupts();
    }
}

pub fn current_process_metadata() -> (String, Vec<String>) {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let tgid = scheduler.tasks[scheduler.current_index(cpu_id)].tgid;
    let task = scheduler
        .tasks
        .iter()
        .find(|task| task.id == tgid)
        .expect("surec lideri bulunamadi");
    (task.name.clone(), task.argv.clone())
}

pub fn set_process_metadata(name: String, argv: Vec<String>) {
    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let tgid = scheduler.tasks[scheduler.current_index(cpu_id)].tgid;
    let index = scheduler.index_of(tgid);
    scheduler.tasks[index].name = name;
    scheduler.tasks[index].argv = argv;
}

pub fn task_snapshot() -> Vec<TaskSnapshot> {
    let scheduler = SCHEDULER.lock();
    scheduler
        .tasks
        .iter()
        .filter(|task| task.aspace.is_some() && task.state != State::Dead)
        .map(|task| {
            let memory = task.memory.lock();
            let brk_start = memory.brk_start;
            let brk = memory.brk;
            let vmas = memory.vmas.clone();
            let image_maps = memory.image_maps.clone();
            drop(memory);
            let fd_count = task.fds.lock().len();
            TaskSnapshot {
                id: task.id,
                parent: task.parent,
                pgid: task.pgid,
                state: match task.state {
                    State::Running(_) => "R",
                    State::Ready => "R",
                    State::Sleeping(_) | State::Blocked => "S",
                    State::Stopped => "T",
                    State::Zombie(_) => "Z",
                    State::Dead => "X",
                },
                name: task.name.clone(),
                argv: task.argv.clone(),
                start_ticks: task.start_ticks,
                brk_start,
                brk,
                vmas,
                image_maps,
                fd_count,
            }
        })
        .collect()
}

/// `switch_context` dönüşünde, o bağlam değişimini yapan CPU'da çağrılır: bu CPU'nun
/// bıraktığı görevin `rsp`'si artık kayıtlı olduğuna göre `on_cpu` temizlenebilir.
/// İlk kez çalışan görevler `switch_context`'ten dönmedikleri için aynı çağrıyı kendi
/// giriş yollarında (`task_start`, `syscall::user_start`) yapar.
#[unsafe(no_mangle)]
pub extern "C" fn finish_task_switch() {
    let cpu_id = smp::current_cpu_id();
    SCHEDULER.lock().finish_switch(cpu_id);
}

#[unsafe(no_mangle)]
extern "C" fn task_start(entry: usize) -> ! {
    finish_task_switch();
    cpu::enable_interrupts();
    let entry: fn() = unsafe { core::mem::transmute(entry) };
    entry();
    exit()
}

/// Çekirdek thread'inin sonu. Yığını sonraki zamanlama turunda serbest kalır.
pub fn exit() -> ! {
    cpu::disable_interrupts();
    let cpu_id = smp::current_cpu_id();
    {
        let mut scheduler = SCHEDULER.lock();
        let index = scheduler.current_index(cpu_id);
        scheduler.tasks[index].state = State::Dead;
    }
    schedule();
    unreachable!("olu gorev tekrar calisti");
}

pub fn exit_thread(code: i32) -> ! {
    cpu::disable_interrupts();
    let cpu_id = smp::current_cpu_id();
    let (tid, clear_tid, last_thread) = {
        let mut scheduler = SCHEDULER.lock();
        let index = scheduler.current_index(cpu_id);
        let tid = scheduler.tasks[index].id;
        let tgid = scheduler.tasks[index].tgid;
        let clear_tid = scheduler.tasks[index].clear_child_tid.take();
        scheduler.tasks[index].state = State::Dead;
        let last_thread = !scheduler.tasks.iter().any(|task| {
            task.tgid == tgid
                && task.id != tid
                && !matches!(task.state, State::Dead | State::Zombie(_))
        });
        if last_thread && let Some(leader) = scheduler.tasks.iter_mut().find(|task| task.id == tgid)
        {
            leader.exiting = true;
        }
        (tid, clear_tid, last_thread)
    };
    crate::futex::remove_waiter(tid);
    if let Some(address) = clear_tid {
        clear_child_tid(address);
    }
    if last_thread {
        exit_process(code);
    }
    schedule();
    unreachable!("cikan is parcacigi tekrar calisti");
}

/// Kullanıcı sürecinin sonu: adres alanını serbest bırakır, çocuklarını sahipsiz bırakır,
/// çıkış kodunu ebeveyn için saklar ve ebeveyni uyandırır.
pub fn exit_process(code: i32) -> ! {
    cpu::disable_interrupts();
    let cpu_id = smp::current_cpu_id();
    let (exit_tids, clear_tids, open_files, aspace) = {
        let mut scheduler = SCHEDULER.lock();
        let me = scheduler.current[cpu_id];
        let tgid = scheduler.tasks[scheduler.current_index(cpu_id)].tgid;
        let leader_index = scheduler.index_of(tgid);
        scheduler.tasks[leader_index].exiting = true;
        let clear_tids: Vec<u64> = scheduler
            .tasks
            .iter_mut()
            .filter(|task| task.tgid == tgid)
            .filter_map(|task| task.clear_child_tid.take())
            .collect();
        let exit_tids: Vec<u64> = scheduler
            .tasks
            .iter()
            .filter(|task| task.tgid == tgid)
            .map(|task| task.id)
            .collect();
        let open_files = core::mem::take(&mut *scheduler.tasks[leader_index].fds.lock());
        for task in scheduler.tasks.iter_mut() {
            if task.parent == Some(tgid) {
                task.parent = None;
                if matches!(task.state, State::Zombie(_)) {
                    task.state = State::Dead;
                }
            }
        }
        let parent = scheduler.tasks[leader_index].parent;
        for task in scheduler.tasks.iter_mut().filter(|task| task.tgid == tgid) {
            task.state = if task.id == tgid && parent.is_some() {
                State::Zombie(code)
            } else {
                State::Dead
            };
        }
        if let Some(parent) = parent
            && let Some(parent_index) = scheduler.tasks.iter().position(|task| task.id == parent)
        {
            if scheduler.tasks[parent_index].state == State::Blocked {
                scheduler.tasks[parent_index].state = State::Ready;
                crate::lapic::send_resched_ipi();
            }
            deliver(&mut scheduler.tasks[parent_index], SIGCHLD);
        }
        let current_ids = scheduler.current;
        let can_destroy = scheduler
            .tasks
            .iter()
            .filter(|task| task.tgid == tgid)
            .all(|task| {
                task.id == me || (task.on_cpu.is_none() && !current_ids.contains(&task.id))
            });
        let aspace = if can_destroy {
            scheduler.tasks[leader_index].aspace.take()
        } else {
            None
        };
        (exit_tids, clear_tids, open_files, aspace)
    };
    for tid in exit_tids {
        crate::futex::remove_waiter(tid);
    }
    for address in clear_tids {
        clear_child_tid(address);
    }
    drop(open_files);
    if let Some(aspace) = aspace {
        AddressSpace::kernel().activate();
        aspace.destroy();
    }
    schedule();
    unreachable!("sonlanan surec tekrar calisti");
}

fn clear_child_tid(address: u64) {
    let _ = crate::process::copy_to_user(address, &0u32.to_le_bytes());
    crate::futex::wake_address(address, 1);
}

/// Bir çocuk sürecin bitmesini bekler. `target` verilmezse herhangi bir çocuk olur.
/// Döndürdüğü (pid, çıkış kodu); çocuk bundan sonra serbest bırakılır.
pub fn wait(target: Option<u64>) -> Result<(u64, i32), WaitError> {
    match wait_inner(target, true, false)?.expect("bloklayan wait sonuc vermeliydi") {
        (pid, ChildEvent::Exited(code)) => Ok((pid, code)),
        (_, ChildEvent::Stopped(_)) => unreachable!("WUNTRACED olmadan durma bildirilmez"),
    }
}

/// Çocuğun başına gelen olay: çıkış kodu ya da durdurma sinyali.
pub enum ChildEvent {
    Exited(i32),
    Stopped(i32),
}

/// `wait4` için: `untraced` ise durdurulmuş (henüz bildirilmemiş) çocuklar da bir olaydır (WUNTRACED).
pub fn wait_event(
    target: Option<u64>,
    block: bool,
    untraced: bool,
) -> Result<Option<(u64, ChildEvent)>, WaitError> {
    wait_inner(target, block, untraced)
}

fn wait_inner(
    target: Option<u64>,
    block: bool,
    untraced: bool,
) -> Result<Option<(u64, ChildEvent)>, WaitError> {
    let me = current_pid();
    let interrupts_were_enabled = cpu::interrupts_enabled();
    cpu::disable_interrupts();
    let result = loop {
        {
            let mut scheduler = SCHEDULER.lock();
            let mut has_child = false;
            let mut finished = None;
            let mut stopped = None;
            for (index, task) in scheduler.tasks.iter().enumerate() {
                if task.id == task.tgid
                    && task.parent == Some(me)
                    && target.is_none_or(|pid| pid == task.tgid)
                {
                    has_child = true;
                    if let State::Zombie(code) = task.state {
                        finished = Some((index, code));
                        break;
                    }
                    if untraced
                        && task.state == State::Stopped
                        && !task.sig.stop_reported
                        && stopped.is_none()
                    {
                        stopped = Some((index, task.sig.stop_signal));
                    }
                }
            }
            if let Some((index, code)) = finished {
                let pid = scheduler.tasks[index].id;
                scheduler.tasks[index].state = State::Dead;
                scheduler.tasks[index].parent = None;
                break Ok(Some((pid, ChildEvent::Exited(code))));
            }
            if let Some((index, signal)) = stopped {
                scheduler.tasks[index].sig.stop_reported = true;
                break Ok(Some((
                    scheduler.tasks[index].id,
                    ChildEvent::Stopped(signal),
                )));
            }
            if !has_child {
                break Err(WaitError::NoSuchChild);
            }
            if !block {
                break Ok(None);
            }
            let cpu_id = smp::current_cpu_id();
            let index = scheduler.current_index(cpu_id);
            if scheduler.tasks[index].sig.deliverable() {
                break Err(WaitError::Interrupted);
            }
            scheduler.tasks[index].state = State::Blocked;
        }
        schedule();
    };
    if interrupts_were_enabled {
        cpu::enable_interrupts();
    }
    result
}

/// Zamanlayıcı kesmesinden çağrılır: süresi dolan göreve başkası geçer.
pub fn on_tick() {
    if ENABLED.load(Ordering::Acquire) {
        let cpu_id = smp::current_cpu_id();
        NEED_RESCHED[cpu_id].store(false, Ordering::Relaxed);
        schedule();
    }
}

/// Her CPU için bir yeniden zamanlama bayrağı (kesme ya da başka görev uyandırdı).
static NEED_RESCHED: [AtomicBool; smp::MAX_CPUS] =
    [const { AtomicBool::new(false) }; smp::MAX_CPUS];

pub fn set_need_resched() {
    let cpu_id = smp::current_cpu_id();
    NEED_RESCHED[cpu_id].store(true, Ordering::Relaxed);
}

/// Zamanlayıcı dışındaki bir kesmeden dönerken çağrılır: kesme bir görevi uyandırdıysa (disk, ağ, klavye, IPI), 10 ms'lik bir sonraki vuruşu
/// beklemeden hemen yeniden zamanlanır. Kesmeler kapalıyken, kesme bağlamında çağrılır (zamanlayıcı kesmesiyle aynı güvenlik).
pub fn preempt_after_irq() {
    let cpu_id = smp::current_cpu_id();
    if ENABLED.load(Ordering::Acquire) && NEED_RESCHED[cpu_id].swap(false, Ordering::Relaxed) {
        schedule();
    }
}

/// Mevcut görevi `ticks` zamanlayıcı vuruşu boyunca uyutur.
pub fn sleep(ticks: u64) {
    let cpu_id = smp::current_cpu_id();
    let interrupts_were_enabled = cpu::interrupts_enabled();
    cpu::disable_interrupts();
    {
        let mut scheduler = SCHEDULER.lock();
        let index = scheduler.current_index(cpu_id);
        if scheduler.tasks[index].sig.deliverable() {
            drop(scheduler);
            if interrupts_were_enabled {
                cpu::enable_interrupts();
            }
            return;
        }
        scheduler.tasks[index].state = State::Sleeping(pit::ticks() + ticks);
    }
    schedule();
    if interrupts_were_enabled {
        cpu::enable_interrupts();
    }
}

/// Koşul doğruysa hiç uyumaz; değilse `sleep(ticks)` gibi uyur. Koşul kesmeler kapalıyken değerlendirilir: koşulu
/// kuran bir kesme ile uykuya dalma arasında yarış olmaz (uyandırma kaybolmaz).
pub fn sleep_unless(ticks: u64, skip: impl Fn() -> bool) {
    let cpu_id = smp::current_cpu_id();
    let interrupts_were_enabled = cpu::interrupts_enabled();
    cpu::disable_interrupts();
    {
        let mut scheduler = SCHEDULER.lock();
        let index = scheduler.current_index(cpu_id);
        if skip() || scheduler.tasks[index].sig.deliverable() {
            drop(scheduler);
            if interrupts_were_enabled {
                cpu::enable_interrupts();
            }
            return;
        }
        scheduler.tasks[index].state = State::Sleeping(pit::ticks() + ticks);
    }
    schedule();
    if interrupts_were_enabled {
        cpu::enable_interrupts();
    }
}

/// `sleep` ile uyuyan bir görevi süresi dolmadan uyandırır (kesme işleyicisinden de çağrılabilir).
pub fn wake_sleeping(id: u64) {
    let mut scheduler = SCHEDULER.lock();
    if let Some(task) = scheduler.tasks.iter_mut().find(|task| task.id == id) {
        if matches!(task.state, State::Sleeping(_)) {
            task.state = State::Ready;
            set_need_resched();
            crate::lapic::send_resched_ipi();
        }
    }
}

pub fn current_id() -> u64 {
    let cpu_id = smp::current_cpu_id();
    SCHEDULER.lock().current[cpu_id]
}

pub fn current_fs_base() -> u64 {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    scheduler.tasks[scheduler.current_index(cpu_id)].fs_base
}

pub fn set_current_fs_base(fs_base: u64) {
    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    scheduler.tasks[index].fs_base = fs_base;
}

pub fn current_pid() -> u64 {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    scheduler.tasks[scheduler.current_index(cpu_id)].tgid
}

pub fn set_clear_child_tid(address: u64) {
    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    scheduler.tasks[index].clear_child_tid = (address != 0).then_some(address);
}

pub fn current_pgid() -> u64 {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    scheduler.tasks[index].pgid
}

pub fn pgid(pid: u64) -> Result<u64, Errno> {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let target = if pid == 0 {
        scheduler.tasks[scheduler.current_index(cpu_id)].tgid
    } else {
        pid
    };
    scheduler
        .tasks
        .iter()
        .find(|task| task.id == target && task.state != State::Dead)
        .map(|task| task.pgid)
        .ok_or(ESRCH)
}

/// `pid` (0 = çağıran) sürecinin grubunu `pgid` (0 = pid'in kendisi) yapar. Yalnızca kendisi ya da çocuğu için.
pub fn set_pgid(pid: u64, pgid: u64) -> Result<(), Errno> {
    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let me = scheduler.tasks[scheduler.current_index(cpu_id)].tgid;
    let target = if pid == 0 { me } else { pid };
    let Some(index) = scheduler
        .tasks
        .iter()
        .position(|task| task.id == target && task.state != State::Dead)
    else {
        return Err(ESRCH);
    };
    if target != me && scheduler.tasks[index].parent != Some(me) {
        return Err(EPERM);
    }
    scheduler.tasks[index].pgid = if pgid == 0 { target } else { pgid };
    Ok(())
}

fn deliver(task: &mut Task, signal: i32) {
    if !(1..=MAX_SIGNAL).contains(&signal) {
        return;
    }
    if signal == SIGCONT {
        // Devam: bekleyen durdurma sinyalleri silinir, durdurulmuş süreç hazır olur.
        task.sig.pending &= !STOP_SIGNALS;
        if task.state == State::Stopped {
            task.state = State::Ready;
        }
    }
    if STOP_SIGNALS & signal_bit(signal) != 0 {
        task.sig.pending &= !signal_bit(SIGCONT);
    }
    let handler = task.actions.lock()[signal as usize].handler;
    let ignored = signal != SIGKILL
        && signal != SIGSTOP
        && (handler == SIG_IGN || (handler == SIG_DFL && default_ignored(signal)));
    if ignored {
        return;
    }
    task.sig.pending |= signal_bit(signal);
    // Uyuyan ya da bir şey bekleyen süreç uyandırılır; bekleme döngüleri bekleyen sinyali görüp erken döner.
    // Durdurulmuş süreç yalnızca SIGKILL ile uyandırılır (SIGCONT yukarıda ele alındı).
    if matches!(task.state, State::Blocked | State::Sleeping(_))
        || (task.state == State::Stopped && signal == SIGKILL)
    {
        task.state = State::Ready;
    }
}

/// Bir sürece sinyal gönderir (0: yalnızca var mı diye bakar).
pub fn send_signal(pid: u64, signal: i32) -> Result<(), Errno> {
    if !(0..=MAX_SIGNAL).contains(&signal) {
        return Err(EINVAL);
    }
    let mut scheduler = SCHEDULER.lock();
    let Some(task) = scheduler.tasks.iter_mut().find(|task| {
        task.id == pid
            && task.aspace.is_some()
            && !matches!(task.state, State::Dead | State::Zombie(_))
    }) else {
        return Err(ESRCH);
    };
    if signal != 0 {
        deliver(task, signal);
    }
    Ok(())
}

pub fn send_thread_signal(tgid: Option<u64>, tid: u64, signal: i32) -> Result<(), Errno> {
    if !(0..=MAX_SIGNAL).contains(&signal) {
        return Err(EINVAL);
    }
    let mut scheduler = SCHEDULER.lock();
    let Some(index) = scheduler.tasks.iter().position(|task| {
        task.id == tid
            && tgid.is_none_or(|expected| task.tgid == expected)
            && !matches!(task.state, State::Dead | State::Zombie(_))
    }) else {
        return Err(ESRCH);
    };
    let process_id = scheduler.tasks[index].tgid;
    if !scheduler
        .tasks
        .iter()
        .any(|task| task.id == process_id && task.aspace.is_some())
    {
        return Err(ESRCH);
    }
    if signal != 0 {
        deliver(&mut scheduler.tasks[index], signal);
    }
    Ok(())
}

/// Bir süreç grubundaki tüm süreçlere sinyal gönderir; kaç sürece gittiğini döndürür.
pub fn send_signal_group(pgid: u64, signal: i32) -> usize {
    let mut scheduler = SCHEDULER.lock();
    let mut count = 0;
    for task in scheduler.tasks.iter_mut() {
        if task.pgid == pgid
            && task.aspace.is_some()
            && !matches!(task.state, State::Dead | State::Zombie(_))
        {
            if signal != 0 {
                deliver(task, signal);
            }
            count += 1;
        }
    }
    count
}

/// Maskelenmemiş, teslim edilmeyi bekleyen bir sinyal var mı? Bekleyen çağrılar bunu görünce `EINTR` ile erken döner.
pub fn has_pending_signal() -> bool {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    scheduler.tasks[index].sig.deliverable()
}

/// Bekleyen en küçük numaralı (maskelenmemiş) sinyali alır ve bekleyenlerden siler:
/// (sinyal, eylemi, hata adresi, şimdiki maske).
pub fn take_pending_signal() -> Option<(i32, SigAction, u64, u64)> {
    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    let (signal, fault_addr, saved_mask) = {
        let sig = &mut scheduler.tasks[index].sig;
        let ready = sig.pending & !sig.blocked;
        if ready == 0 {
            return None;
        }
        let signal = ready.trailing_zeros() as i32 + 1;
        sig.pending &= !signal_bit(signal);
        (
            signal,
            sig.fault_addr,
            sig.saved_mask.unwrap_or(sig.blocked),
        )
    };
    let action = scheduler.tasks[index].actions.lock()[signal as usize];
    Some((signal, action, fault_addr, saved_mask))
}

/// `sigsuspend`: maskeyi geçici olarak `temp` yapar; özgün maske teslimata kadar saklanır.
pub fn begin_suspend(temp: u64) {
    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    let sig = &mut scheduler.tasks[index].sig;
    if sig.saved_mask.is_none() {
        sig.saved_mask = Some(sig.blocked);
    }
    sig.blocked = temp & !UNBLOCKABLE;
}

/// Sinyal teslimi bitti. `handled`: işleyici çağrılıyor, çerçeve özgün maskeyi taşıyor (`sigreturn` geri yükler);
/// değilse (sinyal yok sayıldı) özgün maske hemen geri yüklenir.
pub fn end_suspend(handled: bool) {
    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    let sig = &mut scheduler.tasks[index].sig;
    if let Some(saved) = sig.saved_mask.take() {
        if !handled {
            sig.blocked = saved;
        }
    }
}

/// İşleyici çağrılırken: işleyicinin maskesi ve (SA_NODEFER yoksa) sinyalin kendisi bloklanır; SA_RESETHAND varsa varsayılana dönülür.
pub fn enter_handler(signal: i32, nodefer: bool, resethand: bool) {
    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    let action = scheduler.tasks[index].actions.lock()[signal as usize];
    {
        let sig = &mut scheduler.tasks[index].sig;
        sig.blocked |= action.mask;
        if !nodefer {
            sig.blocked |= signal_bit(signal);
        }
        sig.blocked &= !UNBLOCKABLE;
    }
    if resethand {
        scheduler.tasks[index].actions.lock()[signal as usize] = SigAction::default();
    }
}

pub fn signal_mask() -> u64 {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    scheduler.tasks[index].sig.blocked
}

/// `how`: 0 SIG_BLOCK, 1 SIG_UNBLOCK, 2 SIG_SETMASK. Önceki maskeyi döndürür.
pub fn change_signal_mask(how: u64, set: u64) -> Result<u64, Errno> {
    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    let sig = &mut scheduler.tasks[index].sig;
    let old = sig.blocked;
    sig.blocked = match how {
        0 => old | set,
        1 => old & !set,
        2 => set,
        _ => return Err(EINVAL),
    } & !UNBLOCKABLE;
    Ok(old)
}

/// `rt_sigaction`: eski eylemi döndürür; yeni eylem verilirse kaydeder.
pub fn change_signal_action(signal: i32, new: Option<SigAction>) -> Result<SigAction, Errno> {
    if !(1..=MAX_SIGNAL).contains(&signal)
        || (new.is_some() && (signal == SIGKILL || signal == SIGSTOP))
    {
        return Err(EINVAL);
    }
    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    let old = scheduler.tasks[index].actions.lock()[signal as usize];
    if let Some(action) = new {
        scheduler.tasks[index].actions.lock()[signal as usize] = action;
        let sig = &mut scheduler.tasks[index].sig;
        // Yok sayılan sinyalin bekleyen örneği silinir (POSIX).
        if action.handler == SIG_IGN || (action.handler == SIG_DFL && default_ignored(signal)) {
            sig.pending &= !signal_bit(signal);
        }
    }
    Ok(old)
}

/// `exec`: yakalanan sinyaller varsayılana döner, yok sayılanlar öyle kalır; bekleyenler ve alarm korunur.
pub fn reset_signals_on_exec() {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    for action in scheduler.tasks[index].actions.lock().iter_mut() {
        if action.handler != SIG_IGN {
            *action = SigAction::default();
        }
    }
}

/// `setitimer(ITIMER_REAL)`: `value` vuruş sonra SIGALRM, sonra her `interval` vuruşta (0 = tek sefer; `value` 0 = iptal).
/// Önceki (kalan vuruş, aralık) değerini döndürür.
pub fn set_timer(value: u64, interval: u64) -> (u64, u64) {
    let cpu_id = smp::current_cpu_id();
    let now = pit::ticks();
    let mut scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    let sig = &mut scheduler.tasks[index].sig;
    let old = (
        sig.alarm_at.map_or(0, |at| at.saturating_sub(now)),
        sig.alarm_interval,
    );
    sig.alarm_at = if value == 0 { None } else { Some(now + value) };
    sig.alarm_interval = if value == 0 { 0 } else { interval };
    old
}

/// Ring 3'te oluşan bir hata için sinyal ister. Kullanıcı bir işleyici kurmuşsa (ve sinyal maskeli değilse)
/// `true` döner: sinyal bekleyen yapılır, hata adresi siginfo'ya konur. Aksi halde `false` (çağıran süreci sonlandırır).
pub fn raise_fault_signal(signal: i32, address: u64) -> bool {
    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    let handler = scheduler.tasks[index].actions.lock()[signal as usize].handler;
    let sig = &mut scheduler.tasks[index].sig;
    if handler <= SIG_IGN || sig.blocked & signal_bit(signal) != 0 {
        return false;
    }
    sig.pending |= signal_bit(signal);
    sig.fault_addr = address;
    true
}

/// Çağıran sürece (örn. kırık boruya yazan sürece) sinyal gönderir.
pub fn raise_signal_self(signal: i32) {
    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    deliver(&mut scheduler.tasks[index], signal);
}

/// Çağıran süreci `signal` ile durdurur; SIGCONT (ya da SIGKILL) gelene kadar bekler. Ebeveyn uyandırılır
/// (`wait4(WUNTRACED)` bekliyor olabilir).
pub fn stop_current(signal: i32) {
    let cpu_id = smp::current_cpu_id();
    let interrupts_were_enabled = cpu::interrupts_enabled();
    cpu::disable_interrupts();
    {
        let mut scheduler = SCHEDULER.lock();
        let index = scheduler.current_index(cpu_id);
        scheduler.tasks[index].state = State::Stopped;
        scheduler.tasks[index].sig.stop_signal = signal;
        scheduler.tasks[index].sig.stop_reported = false;
        if let Some(parent) = scheduler.tasks[index].parent {
            if let Some(parent_index) = scheduler.tasks.iter().position(|task| task.id == parent) {
                if scheduler.tasks[parent_index].state == State::Blocked {
                    scheduler.tasks[parent_index].state = State::Ready;
                    crate::lapic::send_resched_ipi();
                }
            }
        }
    }
    schedule();
    if interrupts_were_enabled {
        cpu::enable_interrupts();
    }
}

pub fn current_fd(fd: usize) -> Option<Arc<dyn Handle>> {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    scheduler.tasks[index].fds.lock().get(fd)
}

pub fn fd_insert(handle: Arc<dyn Handle>) -> Result<usize, Errno> {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    scheduler.tasks[index].fds.lock().insert(handle)
}

/// Kapatılan nesne döndürülür; son referansın kilit dışında bırakılması çağırana ait.
pub fn fd_close(fd: usize) -> Result<Arc<dyn Handle>, Errno> {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    scheduler.tasks[index].fds.lock().close(fd)
}

pub fn fd_dup2(old: usize, new: usize) -> Result<(), Errno> {
    let cpu_id = smp::current_cpu_id();
    let replaced = {
        let scheduler = SCHEDULER.lock();
        let index = scheduler.current_index(cpu_id);
        scheduler.tasks[index].fds.lock().dup2(old, new)?
    };
    drop(replaced);
    Ok(())
}

pub fn current_memory() -> UserMemory {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    scheduler.tasks[index].memory.lock().clone()
}

pub fn set_memory(memory: UserMemory) {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    *scheduler.tasks[index].memory.lock() = memory;
}

pub fn current_cwd() -> String {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    scheduler.tasks[index].cwd.lock().clone()
}

pub fn set_cwd(cwd: String) {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    *scheduler.tasks[index].cwd.lock() = cwd;
}

/// Göreli yolu çalışma dizinine göre mutlak yapar (zaten mutlaksa olduğu gibi bırakır).
pub fn absolute_path(path: &str) -> String {
    if path.starts_with('/') {
        return path.to_string();
    }
    let mut full = current_cwd();
    if !full.ends_with('/') {
        full.push('/');
    }
    full.push_str(path);
    full
}

/// Mevcut görevi, bir `WaitQueue::wake_all` onu uyandırana kadar uyutur. Kesmeler kapalıyken
/// çağrılmalı; uyandığında koşulu yeniden denetlemek çağırana aittir.
pub fn block_current() {
    debug_assert!(!cpu::interrupts_enabled());
    let cpu_id = smp::current_cpu_id();
    {
        let mut scheduler = SCHEDULER.lock();
        let index = scheduler.current_index(cpu_id);
        scheduler.tasks[index].state = State::Blocked;
    }
    schedule();
}

/// `block_current` ile uyuyan görevi hazır yapar (uyumuyorsa hiçbir şey yapmaz).
pub fn wake(id: u64) {
    let mut scheduler = SCHEDULER.lock();
    if let Some(index) = scheduler.tasks.iter().position(|task| task.id == id) {
        if matches!(
            scheduler.tasks[index].state,
            State::Blocked | State::Sleeping(_)
        ) {
            scheduler.tasks[index].state = State::Ready;
            set_need_resched();
            crate::lapic::send_resched_ipi();
        }
    }
}

/// `fork` için: çağıran sürecin tanımlayıcı tablosunun kopyası (nesneler paylaşılır).
pub fn current_fds() -> FdTable {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    scheduler.tasks[index].fds.lock().clone()
}

pub fn current_aspace() -> Option<AddressSpace> {
    let cpu_id = smp::current_cpu_id();
    let scheduler = SCHEDULER.lock();
    let index = scheduler.current_index(cpu_id);
    let tgid = scheduler.tasks[index].tgid;
    scheduler
        .tasks
        .iter()
        .find(|task| task.id == tgid)
        .and_then(|task| task.aspace)
}

/// `exec` için: mevcut sürecin adres alanını değiştirir ve eskisini döndürür.
/// Yeni adres alanı hemen aktifleşir; eskisi çağıran tarafından yok edilmelidir.
pub fn replace_aspace(new: AddressSpace) -> Option<AddressSpace> {
    let cpu_id = smp::current_cpu_id();
    let mut scheduler = SCHEDULER.lock();
    let tgid = scheduler.tasks[scheduler.current_index(cpu_id)].tgid;
    let index = scheduler.index_of(tgid);
    new.activate();
    scheduler.tasks[index].aspace.replace(new)
}

/// Ölü olmayan görev sayısı (açılış ve boşta görevi dahil, zombiler dahil).
pub fn live_tasks() -> usize {
    SCHEDULER
        .lock()
        .tasks
        .iter()
        .filter(|task| task.state != State::Dead)
        .count()
}

/// Sıradaki hazır göreve geçer. Kesmeler kapalıyken çağrılmalıdır; kilit,
/// bağlam değişiminden önce bırakılır, çünkü yeni görev aynı kilidi isteyebilir.
fn schedule() {
    debug_assert!(!cpu::interrupts_enabled());
    let cpu_id = smp::current_cpu_id();
    let now = pit::ticks();
    let switch = {
        let mut scheduler = SCHEDULER.lock();
        scheduler.reap();
        for task in scheduler.tasks.iter_mut() {
            if let State::Sleeping(wake_at) = task.state {
                if wake_at <= now {
                    task.state = State::Ready;
                }
            }
            if task.sig.alarm_at.is_some_and(|at| at <= now) {
                task.sig.alarm_at =
                    (task.sig.alarm_interval > 0).then(|| now + task.sig.alarm_interval);
                deliver(task, SIGALRM);
            }
        }

        let count = scheduler.tasks.len();
        let current_index = scheduler.current_index(cpu_id);
        let mut next_index = None;
        // Önce normal (boşta olmayan) görevler; hiçbiri hazır değilse bu CPU'nun boşta görevi.
        'search: for idle_pass in [false, true] {
            for offset in 1..=count {
                let index = (current_index + offset) % count;
                let task = &scheduler.tasks[index];
                let cpu_matches = task.pinned_cpu.is_none_or(|p| p == cpu_id);
                // Başka bir CPU'nun elindeki görevin `rsp`'si bayat olabilir; seçilmez.
                let free = task.on_cpu.is_none_or(|cpu| cpu == cpu_id);
                if task.idle == idle_pass
                    && cpu_matches
                    && free
                    && (task.state == State::Ready || task.state == State::Running(cpu_id))
                {
                    next_index = Some(index);
                    break 'search;
                }
            }
        }
        let next_index = next_index.expect("calistirilabilir gorev yok");

        if next_index == current_index {
            scheduler.tasks[current_index].state = State::Running(cpu_id);
            None
        } else {
            let prev_bkl = unsafe { smp::PER_CPU[cpu_id].bkl_depth };
            scheduler.tasks[current_index].bkl_depth = prev_bkl;

            let next_bkl = scheduler.tasks[next_index].bkl_depth;
            unsafe {
                smp::PER_CPU[cpu_id].bkl_depth = next_bkl;
            }

            if scheduler.tasks[current_index].state == State::Running(cpu_id) {
                scheduler.tasks[current_index].state = State::Ready;
            }
            scheduler.tasks[next_index].state = State::Running(cpu_id);
            // Giden görev, `rsp`'si `switch_context` içinde kaydedilene kadar başka CPU'lara
            // kapalı kalır (ve `current`'ta kalmaya devam eder); gelen göreve bu CPU'nun
            // sahipliği yazılır. `current`/`current_task_id` `finish_task_switch`'te ilerler.
            // Kayıt üzerine yazılırsa giden görev sonsuza kadar `on_cpu` kalırdı.
            debug_assert!(scheduler.switching[cpu_id].is_none());
            scheduler.switching[cpu_id] = Some((
                scheduler.tasks[current_index].id,
                scheduler.tasks[next_index].id,
            ));
            scheduler.tasks[next_index].on_cpu = Some(cpu_id);

            // Yeni görevin adres alanı ve ring 3'ten dönüş yığını. Kernel yarısı tüm
            // adres alanlarında aynı olduğundan şu anki yığında çalışmaya devam edebiliriz.
            let next_tgid = scheduler.tasks[next_index].tgid;
            let target = scheduler
                .tasks
                .iter()
                .find(|task| task.id == next_tgid)
                .and_then(|task| task.aspace)
                .unwrap_or_else(AddressSpace::kernel);
            if !target.is_current() {
                target.activate();
            }
            let stack_top = scheduler.tasks[next_index].kernel_stack_top;
            if stack_top != 0 {
                syscall::set_kernel_stack(stack_top);
            }

            // x87/SSE durumu ve iş parçacığı yerel depolama tabanı görev başınadır.
            let current_fpu = &raw mut *scheduler.tasks[current_index].fpu;
            let next_fpu = &raw const *scheduler.tasks[next_index].fpu;
            unsafe {
                (*current_fpu).save();
                (*next_fpu).restore();
            }
            syscall::write_fs_base(scheduler.tasks[next_index].fs_base);

            // `tasks` `Vec<Box<Task>>` olduğundan bu adres `Vec` yeniden ayrılsa da taşınmaz:
            // `switch_context` kilidi bıraktıktan sonra `rsp`'yi buraya yazar. Kutunun kendisi
            // `reap` tarafından serbest bırakılmaz, çünkü giden görev `on_cpu` ile işaretlidir.
            let old_rsp = &raw mut scheduler.tasks[current_index].rsp;
            let new_rsp = scheduler.tasks[next_index].rsp;
            // switch_context gerçek değeri yazana kadar rsp zehirli kalır: başka CPU bu değeri görürse yarış kanıtlanır.
            #[cfg(feature = "race-probe")]
            {
                let id = scheduler.tasks[next_index].id;
                if id != BOOT_TASK_ID {
                    for (other_cpu, &cur_id) in scheduler.current.iter().enumerate() {
                        if other_cpu != cpu_id && cur_id == id {
                            panic!(
                                "race-probe: cpu={} baska cpu'da hala calisan gorevi secti (id={})",
                                cpu_id, id
                            );
                        }
                    }
                }
                if new_rsp == RACE_RSP_POISON {
                    panic!(
                        "race-probe: cpu={} rsp'si henuz kaydedilmemis gorevi secti (id={})",
                        cpu_id, scheduler.tasks[next_index].id
                    );
                }
                unsafe { old_rsp.write_volatile(RACE_RSP_POISON) };
            }
            Some((old_rsp, new_rsp, prev_bkl, next_bkl))
        }
    };
    if let Some((old_rsp, new_rsp, prev_bkl, _next_bkl)) = switch {
        if prev_bkl > 0 {
            crate::bkl::BKL.raw_unlock_tagged("schedule");
        }
        #[cfg(feature = "race-widen")]
        for _ in 0..RACE_WIDEN_SPINS {
            core::hint::spin_loop();
        }
        unsafe { switch_context(old_rsp, new_rsp) };
        finish_task_switch();
        let cpu_id = smp::current_cpu_id();
        let cur_bkl = unsafe { smp::PER_CPU[cpu_id].bkl_depth };
        if cur_bkl > 0 {
            crate::bkl::BKL.raw_lock_tagged("schedule");
        }
    }
}
