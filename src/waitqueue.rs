use alloc::vec::Vec;

use crate::sync::SpinLock;
use crate::{cpu, scheduler};

/// Bir koşul gerçekleşene kadar görevleri uyutan kuyruk. Uyanma kaybını önlemek için koşul
/// kontrolü ve uyutma, kesmeler kapalıyken yapılır; uyandıran taraf (kesme işleyicisi ya da
/// başka bir görev) koşulu değiştirdikten sonra `wake_all` çağırır.
pub struct WaitQueue {
    waiters: SpinLock<Vec<u64>>,
}

impl WaitQueue {
    pub const fn new() -> Self {
        Self {
            waiters: SpinLock::new(Vec::new()),
        }
    }

    /// `ready` doğru olana kadar bekler. `ready`, kesmeler kapalıyken çağrılır.
    /// Beklerken sürece sinyal gelirse erken döner: koşul sağlandıysa `true`, sinyalle bölündüyse `false`.
    pub fn wait_until(&self, mut ready: impl FnMut() -> bool) -> bool {
        let interrupts_were_enabled = cpu::interrupts_enabled();
        let satisfied = loop {
            cpu::disable_interrupts();
            if ready() {
                break true;
            }
            if scheduler::has_pending_signal() {
                break false;
            }
            self.waiters.lock().push(scheduler::current_id());
            scheduler::block_current();
        };
        if interrupts_were_enabled {
            cpu::enable_interrupts();
        }
        satisfied
    }

    /// `wait_until` gibi, ama bekleyişi sinyal bölmez (iç kilitler, disk G/Ç'si). `ready`, kesmeler kapalıyken çağrılır.
    pub fn wait_until_uninterruptible(&self, mut ready: impl FnMut() -> bool) {
        let interrupts_were_enabled = cpu::interrupts_enabled();
        loop {
            cpu::disable_interrupts();
            if ready() {
                break;
            }
            self.waiters.lock().push(scheduler::current_id());
            scheduler::block_current();
        }
        if interrupts_were_enabled {
            cpu::enable_interrupts();
        }
    }

    pub fn wake_all(&self) {
        let waiters = core::mem::take(&mut *self.waiters.lock());
        for id in waiters {
            scheduler::wake(id);
        }
    }
}
