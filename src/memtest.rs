use alloc::boxed::Box;
use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

use crate::{boot, heap, pmm, println, vmm};

const TEST_VIRT: u64 = 0xffff_c000_0000_0000;

/// Açılışta çalışan bellek yönetimi kendi kendine testleri. Başarısızlık panic eder.
pub fn run() {
    pmm_test();
    vmm_test();
    heap_test();
}

fn pmm_test() {
    let before = pmm::free_frames();
    let mut frames = [0u64; 256];
    for frame in frames.iter_mut() {
        let allocated = pmm::alloc_frame().expect("frame alinamadi");
        assert!(allocated != 0 && allocated % pmm::FRAME_SIZE == 0);
        *frame = allocated;
    }
    for i in 0..frames.len() {
        for j in i + 1..frames.len() {
            assert!(frames[i] != frames[j], "ayni frame iki kez verildi");
        }
    }
    assert_eq!(pmm::free_frames(), before - frames.len());
    for frame in frames {
        pmm::free_frame(frame);
    }
    assert_eq!(pmm::free_frames(), before);
    println!("[ok] pmm: 256 frame al/birak, sayac dogru ({} bos frame)", before);
}

fn vmm_test() {
    let frame = pmm::alloc_frame().expect("frame alinamadi");
    assert_eq!(vmm::translate(TEST_VIRT), None);
    vmm::map(TEST_VIRT, frame, vmm::WRITABLE | vmm::NO_EXECUTE).unwrap();
    assert_eq!(vmm::translate(TEST_VIRT + 0x123), Some(frame + 0x123));

    unsafe { (TEST_VIRT as *mut u64).write_volatile(0xDEAD_BEEF_CAFE_F00D) };
    let alias = boot::phys_to_virt(frame) as *const u64;
    assert_eq!(unsafe { alias.read_volatile() }, 0xDEAD_BEEF_CAFE_F00D);

    assert_eq!(vmm::map(TEST_VIRT, frame, vmm::WRITABLE), Err(vmm::MapError::AlreadyMapped));
    assert_eq!(vmm::unmap(TEST_VIRT), Ok(frame));
    assert_eq!(vmm::translate(TEST_VIRT), None);
    assert_eq!(vmm::unmap(TEST_VIRT), Err(vmm::MapError::NotMapped));
    pmm::free_frame(frame);

    let hhdm = boot::hhdm_offset();
    assert_eq!(vmm::translate(hhdm + 0x20_0000), Some(0x20_0000));
    println!("[ok] vmm: map/translate/unmap, ayni frame iki sanal adresten gorunuyor (nx={})", vmm::nx_enabled());
}

fn heap_test() {
    let free_bytes = heap::free_bytes();
    let free_blocks = heap::free_blocks();
    assert_eq!(free_blocks, 1);
    assert_eq!(free_bytes, heap::HEAP_SIZE as usize);

    {
        let boxed = Box::new(41u64);
        assert_eq!(*boxed + 1, 42);

        let mut numbers = Vec::new();
        for i in 0..10_000u64 {
            numbers.push(i);
        }
        assert_eq!(numbers.iter().sum::<u64>(), 10_000 * 9_999 / 2);

        let text = format!("{}-{}", "heap", 123);
        assert_eq!(text, "heap-123");

        #[repr(align(4096))]
        struct Aligned([u8; 64]);
        let aligned = Box::new(Aligned([7; 64]));
        assert_eq!(&*aligned as *const Aligned as usize % 4096, 0);
        assert_eq!(aligned.0[63], 7);
    }
    assert_eq!(heap::free_bytes(), free_bytes);
    assert_eq!(heap::free_blocks(), free_blocks);

    for round in 0..5_000usize {
        let mut kept: Vec<Vec<u8>> = Vec::new();
        for j in 0..8 {
            kept.push(vec![(round + j) as u8; (round * 7 + j * 13) % 300 + 1]);
        }
        for (j, buffer) in kept.iter().enumerate() {
            assert!(buffer.iter().all(|&byte| byte == (round + j) as u8), "heap icerigi bozuldu");
        }
        kept.swap_remove(0);
        kept.swap_remove(2);
        kept.truncate(3);
    }
    assert_eq!(heap::free_bytes(), free_bytes, "heap sizdiriyor");
    assert_eq!(heap::free_blocks(), free_blocks, "heap parcali kaldi");
    println!("[ok] heap: Box/Vec/String, hizalama, 40000 al/birak, sizinti yok ({} bayt, {} blok)", free_bytes, free_blocks);
}
