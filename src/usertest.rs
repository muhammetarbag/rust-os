use crate::{heap, pit, pmm, println, process, scheduler};
use crate::{cpu, syscall};

fn run_program(name: &str) -> i32 {
    let pid = process::spawn(name).expect("program baslatilamadi");
    let (waited, code) = scheduler::wait(Some(pid)).expect("wait basarisiz");
    assert_eq!(waited, pid);
    code
}

fn wait_ticks(ticks: u64) {
    let start = pit::ticks();
    while pit::ticks() - start < ticks {
        cpu::halt();
    }
}

/// Kullanıcı alanı programlarını (initrd) çalıştıran açılış testleri. Başarısızlık panic eder.
pub fn run() {
    let frames_before = pmm::free_frames();
    let heap_before = (heap::free_bytes(), heap::free_blocks());
    let tasks_before = scheduler::live_tasks();

    assert_eq!(run_program("hello"), 0);
    println!("[ok] kullanici alani: hello ring 3'te calisti, write/exit syscall'lari calisti");

    assert_eq!(run_program("crash"), process::FAULT_EXIT_BASE + 14);
    println!("[ok] kullanici alani: null isaretci okuyan program sayfa hatasiyla sonlandirildi, kernel ayakta");

    assert_eq!(run_program("privileged"), process::FAULT_EXIT_BASE + 13);
    println!("[ok] kullanici alani: ayricalikli komut (cli) genel koruma hatasiyla sonlandirildi");

    assert_eq!(run_program("badptr"), 0);
    println!("[ok] kullanici alani: gecersiz isaretciler EFAULT dondu, kernel cokmedi");

    assert_eq!(run_program("forktest"), 0);
    println!("[ok] kullanici alani: fork/wait/exec calisti, adres alanlari ayri");

    assert!(matches!(process::spawn("olmayan"), Err(process::SpawnError::NotFound)));
    assert_eq!(syscall::ENOENT, -2);

    // Zombi görevlerin yığınları bir sonraki zamanlama turunda serbest kalır.
    wait_ticks(5);
    assert_eq!(scheduler::live_tasks(), tasks_before, "gorev sizintisi");
    assert_eq!((heap::free_bytes(), heap::free_blocks()), heap_before, "heap sizintisi");
    assert_eq!(pmm::free_frames(), frames_before, "frame sizintisi (adres alanlari tam yok edilmedi)");
    println!("[ok] kullanici alani: tum surecler bitince frame, heap ve gorev sayilari baslangicla ayni");
}
