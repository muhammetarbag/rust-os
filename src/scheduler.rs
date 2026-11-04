use core::arch::global_asm;
use core::sync::atomic::{AtomicBool, Ordering};

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use crate::sync::SpinLock;
use crate::{cpu, pit};

const STACK_SIZE: usize = 64 * 1024;
const MAX_TASKS_BEFORE_REALLOC: usize = 16;
const BOOT_TASK_ID: u64 = 0;

// Kaydedilen yazmaçlar System V ABI'ye göre "callee-saved" olanlardır; diğerlerini
// çağıran zaten kaydetmiştir. Yeni bir görevin ilk çalışması da bu çerçeveyi
// "geri yüklüyormuş gibi" yapar ve `ret` ile `task_trampoline`'a düşer.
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Running,
    Ready,
    Sleeping(u64),
    Dead,
}

struct Task {
    id: u64,
    state: State,
    rsp: u64,
    _stack: Option<Box<[u8]>>,
}

struct Scheduler {
    tasks: Vec<Box<Task>>,
    current: u64,
    next_id: u64,
}

static SCHEDULER: SpinLock<Scheduler> = SpinLock::new(Scheduler {
    tasks: Vec::new(),
    current: BOOT_TASK_ID,
    next_id: 1,
});

static ENABLED: AtomicBool = AtomicBool::new(false);

impl Scheduler {
    fn index_of(&self, id: u64) -> usize {
        self.tasks.iter().position(|task| task.id == id).expect("gorev bulunamadi")
    }

    /// Ölü görevleri (şu an üzerinde çalışılan hariç) listeden çıkarır; yığınları serbest kalır.
    fn reap(&mut self) {
        let current = self.current;
        self.tasks.retain(|task| task.state != State::Dead || task.id == current);
    }
}

/// Şu an çalışan kod (açılış akışı) 0 numaralı görev olur. Yığını Limine'indir.
pub fn init() {
    let mut scheduler = SCHEDULER.lock();
    scheduler.tasks.reserve(MAX_TASKS_BEFORE_REALLOC);
    scheduler.tasks.push(Box::new(Task {
        id: BOOT_TASK_ID,
        state: State::Running,
        rsp: 0,
        _stack: None,
    }));
    drop(scheduler);
    ENABLED.store(true, Ordering::Release);
}

pub fn spawn(entry: fn()) -> u64 {
    let stack = vec![0u8; STACK_SIZE].into_boxed_slice();
    let top = (stack.as_ptr() as usize + STACK_SIZE) & !0xF;
    let rsp = top - 7 * 8;
    // schedule/switch_context'in geri yükleyeceği sıra: r15, r14, r13, r12, rbx, rbp, dönüş adresi.
    // r12 giriş fonksiyonunu taşır; trampoline onu `task_start`'a argüman olarak verir.
    let frame = [0, 0, 0, entry as usize as u64, 0, 0, task_trampoline as *const () as usize as u64];
    unsafe { core::ptr::copy_nonoverlapping(frame.as_ptr(), rsp as *mut u64, frame.len()) };

    let mut scheduler = SCHEDULER.lock();
    let id = scheduler.next_id;
    scheduler.next_id += 1;
    scheduler.tasks.push(Box::new(Task {
        id,
        state: State::Ready,
        rsp: rsp as u64,
        _stack: Some(stack),
    }));
    id
}

#[unsafe(no_mangle)]
extern "C" fn task_start(entry: usize) -> ! {
    cpu::enable_interrupts();
    let entry: fn() = unsafe { core::mem::transmute(entry) };
    entry();
    exit()
}

pub fn exit() -> ! {
    cpu::disable_interrupts();
    {
        let mut scheduler = SCHEDULER.lock();
        let index = scheduler.index_of(scheduler.current);
        scheduler.tasks[index].state = State::Dead;
    }
    schedule();
    unreachable!("olu gorev tekrar calisti");
}

/// Zamanlayıcı kesmesinden çağrılır: süresi dolan göreve başkası geçer.
pub fn on_tick() {
    if ENABLED.load(Ordering::Acquire) {
        schedule();
    }
}

/// Mevcut görevi `ticks` zamanlayıcı vuruşu boyunca uyutur. Açılış görevi uyuyamaz.
pub fn sleep(ticks: u64) {
    let interrupts_were_enabled = cpu::interrupts_enabled();
    cpu::disable_interrupts();
    {
        let mut scheduler = SCHEDULER.lock();
        assert!(scheduler.current != BOOT_TASK_ID, "acilis gorevi uyuyamaz");
        let index = scheduler.index_of(scheduler.current);
        scheduler.tasks[index].state = State::Sleeping(pit::ticks() + ticks);
    }
    schedule();
    if interrupts_were_enabled {
        cpu::enable_interrupts();
    }
}

/// Ölü olmayan görev sayısı (açılış görevi dahil).
pub fn live_tasks() -> usize {
    SCHEDULER.lock().tasks.iter().filter(|task| task.state != State::Dead).count()
}

/// Sıradaki hazır göreve geçer. Kesmeler kapalıyken çağrılmalıdır; kilit,
/// bağlam değişiminden önce bırakılır, çünkü yeni görev aynı kilidi isteyebilir.
fn schedule() {
    debug_assert!(!cpu::interrupts_enabled());
    let now = pit::ticks();
    let switch = {
        let mut scheduler = SCHEDULER.lock();
        scheduler.reap();
        let count = scheduler.tasks.len();
        let current_index = scheduler.index_of(scheduler.current);

        let mut next_index = None;
        for offset in 1..=count {
            let index = (current_index + offset) % count;
            let task = &mut scheduler.tasks[index];
            if let State::Sleeping(wake_at) = task.state {
                if wake_at <= now {
                    task.state = State::Ready;
                }
            }
            if matches!(task.state, State::Ready | State::Running) {
                next_index = Some(index);
                break;
            }
        }
        let next_index = next_index.expect("calistirilabilir gorev yok");

        if next_index == current_index {
            scheduler.tasks[current_index].state = State::Running;
            None
        } else {
            if scheduler.tasks[current_index].state == State::Running {
                scheduler.tasks[current_index].state = State::Ready;
            }
            scheduler.tasks[next_index].state = State::Running;
            scheduler.current = scheduler.tasks[next_index].id;
            let old_rsp = &raw mut scheduler.tasks[current_index].rsp;
            let new_rsp = scheduler.tasks[next_index].rsp;
            Some((old_rsp, new_rsp))
        }
    };
    if let Some((old_rsp, new_rsp)) = switch {
        unsafe { switch_context(old_rsp, new_rsp) };
    }
}
