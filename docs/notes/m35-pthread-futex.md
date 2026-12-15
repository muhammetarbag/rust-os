# POSIX iş parçacıkları ve futex (M35)

Baz commit: `ebcebc9`, dal `roadmap-4-i4`. Değişiklikler commit edilmedi.

## Ne yapıldı

### Thread/process ayrımı ve paylaşılan durum

`Task.fs_base` her iş parçacığının TLS tabanını saklar; `UserMemory` artık TLS içermez. `tgid` süreç, `id` iş parçacığı kimliğidir: `getpid` `tgid`, `gettid` ise `id` döndürür. `exit` yalnızca çağıran iş parçacığını, `exit_group` tüm grubu sonlandırır.

`UserMemory`, `FdTable`, çalışma dizini ve sinyal eylemleri, clone bayraklarına göre `Arc<SpinLock<...>>` üzerinden paylaşılır. `AddressSpace` tek kopya olarak grup lideri `Task` içinde tutulur; iş parçacıkları aynı `tgid` ile bu ortak alana erişir. Böylece adres alanının ömrü ve yok edilmesi liderde kalır; doğrudan `Arc` içine alınmamıştır.

Linux x86_64 musl clone yazmaç ABI'si eklendi. Çocuk başlangıç çerçevesinde `rax=0`, yeni `rsp` ve `CLONE_SETTLS` ile verilen TLS tabanı kullanılır. `CLONE_VM`, `CLONE_THREAD`, `CLONE_SIGHAND`, `CLONE_FS`, `CLONE_FILES`, parent/child TID bayrakları ve `set_tid_address` bağlandı. musl'un gönderdiği `CLONE_SYSVSEM` ile `CLONE_DETACHED` yok sayılır.

### Futex, çıkış ve kabul testi

Yeni `src/futex.rs`, waiter kayıtlarını `(AddressSpace root, virtual address)` anahtarıyla tutar ve `FUTEX_WAIT`, `FUTEX_WAKE`, `FUTEX_REQUEUE` ile göreli timeout sağlar. `FUTEX_WAIT` beklenen değeri karşılaştırır; waiter'ı futex kilidi altında kaydeder ve kilidi bıraktıktan sonra iş parçacığını uyutur. Çıkışta `clear_child_tid` sıfırlanır; kullanıcı belleğine yazım başarısız olsa bile futex uyandırması yapılır.

`user/c/pthreaddemo.c` ve `tests/pthread_test.py`; ortak PID ve farklı TID'leri, TLS'i, mutex/condition variable'ı, join'i, fd/çalışma dizini paylaşımını, requeue ve futex timeout'u, iş parçacığı sinyalini, SMP paralelliğini ve stres döngülerini sınar. `task_snapshot()` içindeki paylaşılan bellek okuması da aynı `UserMemory` spinlock'ını tekrar tekrar almak yerine tek kilit kapsamında yapılacak şekilde düzeltildi.

## Doğrulama

| Kontrol | Sonuç |
|---|---|
| `cargo build --quiet` | Başarılı |
| `python3 -I tests/pthread_test.py` | Başarılı; 12 senaryo ve son shell kontrolü |
| `python3 -I tests/ipc_proc_test.py` | Başarılı; `/proc`, AF_UNIX, epoll ve shell kontrolleri |
| `python3 -I tests/run_all.py` | 27/27 geçti; kayıtlar `/tmp/rustos-i4-tests-final` |
| `RACE_SMP=4 RACE_KVM=1 RACE_FEATURES=race-probe RACE_ROUNDS=150 python3 -I tests/smp_race_test.py 2` | 2/2 tur geçti, race-probe panik olmadı |
| `rustfmt --check --edition 2024 src/futex.rs src/scheduler.rs` | Başarılı |
| `git diff --check` | Başarılı |
| `cargo fmt --check` | Başarısız; workspace'te çok sayıda mevcut biçimlendirme farkı var. Kapsam dışı toplu format yapılmadı |
| `cargo clippy --all-targets --all-features -- -D warnings` | Başarısız; `no_std` test hedefi `test` crate'ini bulamıyor, kernel hedefindeki 48 Clippy bulgusu `-D warnings` nedeniyle build'i durduruyor |

### Negatif deneyler

- Thread context switch sırasında `write_fs_base` geçici olarak devre dışı bırakıldı. TLS senaryosu beklendiği gibi SIGSEGV ile sonlandı (`0x28` adresinde page fault). Kayıt: `/tmp/rustos-i4-negative-tls-thread.log`.
- Futex wake içindeki `wake_sleeping` çağrısı geçici olarak devre dışı bırakıldı. Producer/consumer futex senaryosu beklendiği gibi zaman aşımına uğradı. Kayıt: `/tmp/rustos-i4-negative-futex-wake.log`.
- Her iki deney değişikliği de geri alındı. Daha geniş, ancak boot'u tamamlayamayan TLS deneyi doğrulanmış sonuç sayılmıyor.

## Sınırlar ve sapmalar

- Çok iş parçacıklı süreçte `fork`, mevcut COW PTE kopyalaması diğer iş parçacıklarının yazmalarıyla yarışabileceğinden `EAGAIN` döndürür. Çok iş parçacıklı süreçten `exec` `EINVAL` döndürür.
- Futex anahtarı adres alanı içindeki sanal adrestir. `FUTEX_PRIVATE_FLAG` anahtarı değiştirmez; `MAP_SHARED` üzerinden süreçler arası futex desteklenmez.
- `FUTEX_WAIT_BITSET`, priority-inheritance/robust futex ve `pthread_cancel` kabul testi bu aşamada yoktur. `set_robust_list` uyumluluk amacıyla no-op'tur.
- BKL korunmuştur. I4 paylaşılabilir durum sınırlarını kurar; BKL'nin kaldırılması I5 kapsamındadır.
- `cargo fmt --check` ve tüm Clippy kontrolleri mevcut workspace borcu olarak kaldı; bu çalışma için toplu biçimlendirme veya lint susturma yapılmadı.

## Değişiklik kapsamı

Kernel değişiklikleri: `src/scheduler.rs`, `src/process.rs`, `src/linux.rs`, `src/syscall.rs`, `src/futex.rs`, `src/vmm.rs`, `src/pit.rs`, `src/main.rs` ve I3 `/proc` PID yollarındaki `src/procfs.rs` ile `src/vfs.rs`. Test dosyaları: `user/c/pthreaddemo.c`, `tests/pthread_test.py` ve `tests/run_all.py`.

Dal `roadmap-4-i4` olarak kaldı. Commit, merge veya push yapılmadı.
