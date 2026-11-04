use crate::{cpu, syscall};
use crate::{pit, pmm, println, process, scheduler, vfs};

fn run_program(path: &str) -> i32 {
    let pid = process::spawn(path, &[path]).expect("program baslatilamadi");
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
    let tasks_before = scheduler::live_tasks();

    assert_eq!(run_program("/bin/hello"), 0);
    println!("[ok] kullanici alani: hello ring 3'te calisti, write/exit syscall'lari calisti");

    assert_eq!(run_program("/bin/crash"), process::FAULT_EXIT_BASE + 14);
    println!("[ok] kullanici alani: null isaretci okuyan program sayfa hatasiyla sonlandirildi, kernel ayakta");

    assert_eq!(run_program("/bin/privileged"), process::FAULT_EXIT_BASE + 13);
    println!("[ok] kullanici alani: ayricalikli komut (cli) genel koruma hatasiyla sonlandirildi");

    assert_eq!(run_program("/bin/badptr"), 0);
    println!("[ok] kullanici alani: gecersiz isaretciler EFAULT dondu, kernel cokmedi");

    assert_eq!(run_program("/bin/forktest"), 0);
    println!("[ok] kullanici alani: fork/wait/exec calisti, adres alanlari ayri");

    assert_eq!(run_program("/bin/fstest"), 0);
    println!("[ok] dosya sistemi: open/read/write/lseek/stat/mkdir/readdir/unlink/dup2, /bin salt okunur, /tmp yazilabilir");

    assert_eq!(run_program("/bin/cowtest"), 0);
    println!("[ok] copy-on-write: fork sayfalari paylasir, ilk yazmada kopyalar, kernel yazmalarini da dogru isler");

    assert_eq!(run_program("/bin/sigtest"), 0);
    println!("[ok] sinyaller: kill ile donen, uyuyan ve boruda bekleyen surecler ile surec grubu sonlandirildi");

    if vfs::stat("/bin/c-hello").is_ok() {
        assert_eq!(run_program("/bin/c-hello"), 0);
        println!("[ok] musl: statik C programi (printf, malloc, kayan nokta) calisti");
        assert_eq!(run_program("/bin/c-sys"), 0);
        println!("[ok] musl: C programi stdio dosya G/C, stat, opendir, chdir, 5 MiB malloc/realloc, pipe+fork+dup2+exec, waitpid kullandi");
    }

    assert!(matches!(process::spawn("/bin/olmayan", &["olmayan"]), Err(process::SpawnError::Fs(syscall::ENOENT))));

    // Zombi görevlerin yığınları bir sonraki zamanlama turunda serbest kalır.
    wait_ticks(5);
    assert_eq!(scheduler::live_tasks(), tasks_before, "gorev sizintisi");
    assert_eq!(pmm::free_frames(), frames_before, "frame sizintisi (adres alanlari tam yok edilmedi)");
    println!("[ok] kullanici alani: tum surecler bitince frame ve gorev sayilari baslangicla ayni");
}
