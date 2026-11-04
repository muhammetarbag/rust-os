# Kullanıcı sinyal işleyicileri ve iş kontrolü

## Ne yapıldı

- `src/signal.rs` (yeni): `rt_sigaction` (13), `rt_sigprocmask` (14), `rt_sigreturn` (15), `pause` (34), `alarm` (37), `setitimer` (38, yalnızca ITIMER_REAL, yinelenen aralıkla), `tkill` (200), `tgkill` (234). musl'un `signal`/`sigaction`/`raise`/`alarm`/`sleep`/`siglongjmp` çağrıları olduğu gibi çalışır.
- Sinyal çerçevesi (Linux x86_64 `rt_sigframe` düzeni): kullanıcı yığınına (kırmızı bölge 128 bayt atlanarak) dönüş adresi = `sa_restorer`, `ucontext` (gregs[23], fpregs işaretçisi, eski maske), `siginfo` (signo, code, `si_addr`), fxsave alanı (512 bayt, SSE/FPU durumu) yazılır; işleyiciye `rdi=sinyal, rsi=siginfo, rdx=ucontext` ile girilir. `rt_sigreturn` bağlamın tamamını (rcx ve r11 dahil) `iretq` ile geri yükler; işleyici ucontext'teki `rip`'i değiştirirse kesilen kod oradan devam eder.
- Teslim noktaları: syscall sonu (`syscall_dispatch`), kullanıcı kodunu bölen kesme/istisna sonu (`interrupt_handler`) ve `rt_sigreturn` çıkışı (işleyici sırasında maskeli kalan sinyal hemen teslim edilir). Aynı anda en çok bir işleyici kurulur; diğerleri `rt_sigreturn` sonrası gelir.
- `scheduler.rs`: görev başına `SignalState` (bekleyen bit kümesi, maske, 64 sinyalin `SigAction`'ı, alarm, durdurma bilgisi). `fork` işleyicileri ve maskeyi miras alır (bekleyenleri ve alarmı değil); `exec` yakalanan sinyalleri varsayılana döndürür, `SIG_IGN` kalır. Varsayılan eylemler: SIGCHLD/SIGCONT/SIGURG/SIGWINCH yok say, SIGSTOP/TSTP/TTIN/TTOU durdur, diğerleri sonlandır (çıkış kodu 128 + sinyal). SIGKILL/SIGSTOP yakalanamaz, maskelenemez.
- Hata sinyalleri: ring 3 istisnası (`#PF`, `#GP`, `#UD`, `#DE`...) SIGSEGV/SIGILL/SIGFPE/SIGBUS/SIGTRAP'e çevrilir; süreç işleyici kurmuşsa işleyici çağrılır (`si_addr` = hata adresi), kurmamışsa ya da sinyal maskeliyse eskisi gibi mesaj yazılıp sonlandırılır (çıkış kodları değişmedi).
- Bölünen sistem çağrıları: İşleyici çalışırken bekleyen çağrı `EINTR` döner. `SA_RESTART` işleyicisi ve varsayılan durdurma için `read`, `write`, `readv`, `writev`, `accept`, `sendto`, `recvfrom`, `wait4`, `accept4` kesilen `syscall` komutuna geri sarılarak yeniden başlatılır. Uyku çağrıları işleyicide `EINTR` döner; durdurma sonrası kalan süreyle yeniden başlar (`sleep` kalan vuruşu argümana yazar).
- Durdurma/devam: `State::Stopped`. Durdurma sinyalini alan süreç ring 3'e dönerken kendini durdurur (CPU'ya bağlı süreç kesme yolundan, uyuyan süreç syscall yolundan); SIGCONT (veya SIGKILL) uyandırır. Ebeveyn `wait4(WUNTRACED)` ile `(sinyal << 8) | 0x7f` durumunu alır.
- Yeni sinyaller: SIGCHLD çocuk bitince ebeveyne (işleyici varsa teslim edilir), SIGPIPE kırık boruya yazan sürece (işleyici/yok sayma yoksa sonlandırır, çıkış 141; yazma `EPIPE` da döner), SIGALRM zamanlayıcıdan (`schedule()` içinde kontrol).
- TTY: Ctrl-Z ön plan grubuna SIGTSTP gönderir. `read` sinyalle bölünürse (boru ve TTY) artık `EINTR` döner; eskiden 0 (dosya sonu) dönüyordu çünkü süreç zaten öldürülüyordu.
- Kabuk (`sh`): Ctrl-Z ile durdurulan iş iş tablosuna "Durduruldu" olarak girer (`wait4(WUNTRACED)`); yeni yerleşik `bg [numara]` (SIGCONT, arka planda devam), `fg` durdurulmuş işi önce SIGCONT ile uyandırır, `jobs` Durduruldu/Calisiyor gösterir.
- Test için: `c-sigdemo` (musl, `user/c/sigdemo.c`), `ticker` (Rust, düzenli çıktı yazar), `tests/sigh_test.py`, `tests/jobctl_test.py`.

## Neden böyle

- Linux çerçeve düzeni: musl'un `__restore_rt`'si, `ucontext_t`/`siginfo_t` alanları ve `sigsetjmp/siglongjmp` hazır çalışsın diye. Kendi düzenimizi icat etseydik libc'ye yama gerekirdi.
- `sysret` yerine `iretq` ile dönüş: `sysret` rcx ve r11'i ezer; kesme yoluyla kesilen bir döngüde bu yazmaçlar canlı olabilir. `preempt` testi tam bunu sınar (kesilen sıkı döngünün sonucu bozulmamalı).
- Durdurmayı dönüş noktasında yapmak: `Stopped` durumuna kendi bağlamında geçmek, başka sürecin yığınını/adres alanını "uzaktan" bozma yarışlarını ortadan kaldırır (m11'deki sonlandırma kararıyla aynı mantık).
- Durdurulan çağrıyı geri sarmak (Linux'un ERESTARTSYS'i): Aksi halde Ctrl-Z, `read`/`sleep` gibi çağrıları `EINTR` ile bitirir ve program (ör. `ticker`) devam edince hata görür ya da çıkardı.
- `setitimer`: musl `alarm()` bunu çağırır (varsayım `alarm` syscall'ıydı, ilk test `ENOSYS` verdi).

## Nasıl doğrulandı

- `tests/sigh_test.py` (musl `c-sigdemo`, 12 adım, hepsi geçti): `sigaction` + `raise`, `SA_SIGINFO` (signo, ucontext var), `sigprocmask` ile bloklanan sinyalin açınca teslimi, işleyici içinde kendi sinyalinin bloklanıp işleyici sonrası teslimi (toplam 2), `SIG_IGN`; `alarm`+`pause` (EINTR, SIGALRM), `alarm` iptali (kalan 5), `sleep` sinyalle bölünür; `*(int*)0x10 = 1` için SIGSEGV işleyicisi `siglongjmp` ile iki kez kurtarır (`si_addr=0x10`); `SA_RESTART` ile bekleyen `read` yeniden başlayıp veriyi alır, `SA_RESTART` olmadan `EINTR`; kırık boruda `SIG_IGN` ile `EPIPE`, işleyicisiz çıkış kodu 141; SIGCHLD; kesme yoluyla gelen 100 SIGUSR1 sırasında 20 milyon yinelemeli döngünün sonucu değişmez; gerçek Ctrl-C (seri porttan 0x03) yakalanır, program ölmez, kabuk sağlam.
- `tests/jobctl_test.py`: Ctrl-Z ile `ticker` durur ("Durduruldu" bildirimi, 1,5 sn'de tik yok), `jobs`, `bg` ile devam (tik geliyor), `fg` + Ctrl-C (kod 130); `spin` (syscall yapmayan döngü) Ctrl-Z/bg/fg; boru hattı (`ticker | cat`) birlikte durur ve devam eder; `kill -19`/`kill -18` ile SIGSTOP/SIGCONT; durdurulmuş işe `kill -9`.
- Hata bulunup düzeltilenler: (1) sigreturn çıkışı bekleyen sinyale bakmıyordu (nested sayısı 1 çıktı); (2) `setitimer` yoktu (musl `alarm`); (3) boru/TTY `read` sinyalle bölününce 0 (dosya sonu) dönüyordu; (4) jobctl testi beklerken stdout'u okumuyordu (harness yalnızca `wait_for`/`run` içinde okur): "devam etti" kontrolleri yanlış negatif, "durdu" kontrolleri boş yere geçiyordu. `pump` ile düzeltildi.
- Negatif kontrol: Durdurma (`stop_current`) geçici etkisiz yapılınca `jobctl_test` Ctrl-Z isteminde zaman aşımıyla düştü; kod geri yüklendi.
- Regresyon: `shell_test`, `tcc_test`, `disk_test`, `signal_test`, `jobs_test`, `net_test`, `tcp_test`, `dhcp_test`, `sigh_test`, `jobctl_test` ve kernel açılış testleri sırayla koşturuldu, hepsi geçti (çıkış kodu 0).

## Bilinen sınırlar

- `sigaltstack`/`SA_ONSTACK` yok (işleyici kesilen yığında çalışır); `sigsuspend`, `sigpending`, `rt_sigtimedwait`, `signalfd`, `getitimer`, `ITIMER_VIRTUAL/PROF` yok.
- Gerçek zamanlı sinyaller sıraya girmez: her sinyal numarası için tek bir bekleyen bit var (aynı sinyalin iki örneği birleşir). `siginfo` alanları sınırlı: `si_pid` gönderen değil alıcı süreç, `si_code` hata sinyallerinde hep 1.
- İş parçacığı yok: sinyaller süreç başınadır (tkill = kill).
- Yeniden başlatma `rip - 2` geri sarmasına dayanır (`syscall` komutu 2 bayt); `nanosleep` işleyicide `EINTR` verir ama `rem` göstergesine kalan süreyi yazmaz, `connect` yeniden başlamaz.
- SIGTTIN/SIGTTOU yok: arka plan işi terminalden okursa girdiyi kabukla paylaşır. Süreç grubu "yetim" kuralları, oturumlar ve kontrol terminali kavramı yok.
- Durdurma sinyali bir sürece birden fazla kez art arda gelirse tek örnek sayılır; durdurulmuş sürece SIGINT gibi sinyaller SIGCONT'a kadar bekler (Linux'la aynı).
- SIGSEGV işleyicisi `return` ederse hatalı komut yeniden çalışır ve sonsuz döngüye girer (Linux'la aynı); işleyicilerin `siglongjmp` ya da `exit` kullanması beklenir.
