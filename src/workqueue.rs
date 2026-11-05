//! Çekirdek çalışma kuyrukları (Workqueues):
//! Kesme işleyicileri ya da kritik kilit altındaki kodlar tarafından doğrudan
//! yürütülemeyen asenkron ve ertelenmiş işlerin arka plan çekirdek iş parçacıkları
//! (`kworker`) tarafından yürütülmesini sağlar.

use alloc::collections::VecDeque;
use alloc::boxed::Box;

use crate::sync::SpinLock;
use crate::waitqueue::WaitQueue;
use crate::scheduler;

#[allow(dead_code)]
enum Work {
    Simple(fn()),
    WithArg(fn(usize), usize),
    Boxed(Box<dyn FnOnce() + Send>),
}

impl Work {
    fn run(self) {
        match self {
            Self::Simple(f) => f(),
            Self::WithArg(f, arg) => f(arg),
            Self::Boxed(f) => f(),
        }
    }
}

struct WorkQueueInner {
    queue: VecDeque<Work>,
}

static WORK_QUEUE: SpinLock<WorkQueueInner> = SpinLock::new(WorkQueueInner {
    queue: VecDeque::new(),
});

static WORK_WAIT: WaitQueue = WaitQueue::new();

/// Yeni bir işi arka plan çalışma kuyruğuna ekler ve işçiyi uyandırır.
pub fn queue_work(func: fn()) {
    WORK_QUEUE.lock().queue.push_back(Work::Simple(func));
    WORK_WAIT.wake_all();
}

/// Argüman alan bir işi çalışma kuyruğuna ekler.
#[allow(dead_code)]
pub fn queue_work_with_arg(func: fn(usize), arg: usize) {
    WORK_QUEUE.lock().queue.push_back(Work::WithArg(func, arg));
    WORK_WAIT.wake_all();
}

/// Kapanış (closure) biçimindeki bir işi çalışma kuyruğuna ekler.
#[allow(dead_code)]
pub fn queue_boxed<F>(func: F)
where
    F: FnOnce() + Send + 'static,
{
    WORK_QUEUE.lock().queue.push_back(Work::Boxed(Box::new(func)));
    WORK_WAIT.wake_all();
}

/// Bekleyen iş sayısını döndürür.
#[allow(dead_code)]
pub fn pending_work_count() -> usize {
    WORK_QUEUE.lock().queue.len()
}

/// Arka planda çalışan çekirdek işçi thread'i (`kworker`).
fn kworker_loop() {
    loop {
        WORK_WAIT.wait_until_uninterruptible(|| !WORK_QUEUE.lock().queue.is_empty());
        while let Some(work) = WORK_QUEUE.lock().queue.pop_front() {
            work.run();
        }
    }
}

/// Çekirdek açılışında çağrılır: `kworker` iş parçacığını başlatır.
pub fn init() {
    scheduler::spawn(kworker_loop);
}

/// Çalışma kuyruğunun kworker ile iş yürüttüğünü sınar.
pub fn test() {
    use core::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    queue_work(|| DONE.store(true, Ordering::Release));
    let start = crate::pit::ticks();
    while !DONE.load(Ordering::Acquire) {
        assert!(crate::pit::ticks() - start < 50, "workqueue zaman asimi");
        scheduler::sleep(1);
    }
    crate::println!("[ok] workqueue: kworker asenkron isi basariyla calistirdi");
}
