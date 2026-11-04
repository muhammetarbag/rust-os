//! Çekirdek yığınları ve koruma sayfaları. Her görevin 64 KiB'lik çekirdek yığınının hemen altındaki 4 KiB'lik sayfanın
//! eşlemesi kaldırılır: yığın taşarsa heap'teki komşu belleği sessizce bozmak yerine sayfa hatası oluşur (taşma sırasında
//! CPU hata çerçevesini aynı yığına yazamayınca çift hata olur ve IST yığınında çalışan işleyici bunu tanıyıp bildirir).
//! Koruma sayfalarının adresleri kilitsiz bir tabloda tutulur: tanı kodu bir kilit tutulurken de çalışabilmeli.

use alloc::boxed::Box;
use alloc::vec;
use core::sync::atomic::{AtomicU64, Ordering};

use crate::{pmm, vmm};

const PAGE: u64 = pmm::FRAME_SIZE;
pub const STACK_SIZE: usize = 64 * 1024;
const MAX_GUARDS: usize = 512;

static GUARDS: [AtomicU64; MAX_GUARDS] = [const { AtomicU64::new(0) }; MAX_GUARDS];

pub struct KernelStack {
    _memory: Box<[u8]>,
    top: u64,
    /// Koruma sayfasının sanal adresi ve altındaki fiziksel çerçeve (eşleme kaldırılamadıysa 0).
    guard: u64,
    guard_frame: u64,
}

impl KernelStack {
    pub fn new() -> Self {
        // Sayfa hizalı bir koruma sayfası ve üstünde STACK_SIZE kullanılabilir alan sığsın diye 2 sayfa fazla ayrılır.
        let memory = vec![0u8; STACK_SIZE + 2 * PAGE as usize].into_boxed_slice();
        let start = memory.as_ptr() as u64;
        let guard = (start + PAGE - 1) & !(PAGE - 1);
        let top = (guard + PAGE + STACK_SIZE as u64) & !0xF;
        let mut stack = Self { _memory: memory, top, guard: 0, guard_frame: 0 };
        if let Ok(frame) = vmm::unmap(guard) {
            vmm::flush_page(guard); // başka adres alanı etkinken de eski eşleme TLB'de kalmasın
            let registered = GUARDS.iter().any(|slot| slot.compare_exchange(0, guard, Ordering::AcqRel, Ordering::Relaxed).is_ok());
            if registered {
                stack.guard = guard;
                stack.guard_frame = frame;
            } else {
                // Tablo doldu: korumasız devam et (sayfayı geri eşle)
                let _ = vmm::map(guard, frame, vmm::WRITABLE | vmm::NO_EXECUTE);
            }
        }
        stack
    }

    /// Yığının tepesi (16'ya hizalı); yığın buradan aşağı büyür.
    pub fn top(&self) -> u64 {
        self.top
    }
}

impl Drop for KernelStack {
    fn drop(&mut self) {
        if self.guard != 0 {
            // Bellek heap'e dönmeden önce koruma sayfası geri eşlenmeli: ayırıcı serbest blok başlığını oraya yazabilir.
            vmm::map(self.guard, self.guard_frame, vmm::WRITABLE | vmm::NO_EXECUTE).expect("koruma sayfasi geri eslenemedi");
            for slot in GUARDS.iter() {
                if slot.compare_exchange(self.guard, 0, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
                    break;
                }
            }
        }
    }
}

/// `address` bir çekirdek yığınının koruma sayfasında mı? (Kilitsiz; çift hata/sayfa hatası işleyicilerinden çağrılır.)
pub fn is_guard_address(address: u64) -> bool {
    GUARDS.iter().any(|slot| {
        let guard = slot.load(Ordering::Acquire);
        guard != 0 && address >= guard && address < guard + PAGE
    })
}

/// Test kancası (sistem çağrısı 408): çekirdek yığınında özyineleme yapar. `bytes` > 0 ise o kadar yığın kullanıp döner
/// (yığın kullanılabilir alanı sağlam mı denemek için); 0 ise taşana kadar sürer ve koruma sayfası sistemi durdurur.
pub fn overflow_test(bytes: u64) -> u64 {
    #[inline(never)]
    fn burn(depth: u64, limit_depth: u64) -> u64 {
        let mut buffer = [0u8; 2048];
        buffer[(depth % 2048) as usize] = depth as u8;
        core::hint::black_box(&mut buffer);
        if limit_depth != 0 && depth >= limit_depth {
            return buffer[(depth % 2048) as usize] as u64;
        }
        let below = burn(depth + 1, limit_depth);
        core::hint::black_box(&buffer);
        below.wrapping_add(depth)
    }
    // Her çağrı ~2 KiB + çerçeve kullanır
    let limit_depth = if bytes == 0 { 0 } else { bytes.div_ceil(2100).max(1) };
    burn(0, limit_depth)
}
