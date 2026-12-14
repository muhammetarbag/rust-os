# Ortam sabitleme, 23/23 doğrulama ve SMP 1/2/4 taban ölçümü (M31)

Baz commit: `5e035e6`, dal `roadmap-4-i0`. Ölçüm serisi 2026-12-14 10:17:39 ile 10:28:42
(UTC+3) arasında koştu. Ham kayıt: `docs/olcumler/rustos-m31-olcum.log`.

## Ne yapıldı ve neden

### `third_party/` ana köke taşındı, `musl-gcc` yolu düzeltildi

`musl`, `tcc-root` ve `busybox` ağaçları `third_party/` altından ana depo köküne alındı;
`musl-gcc` ve `musl-gcc.specs` yolları yeni konuma göre güncellendi. Sebep: M30 notunda
kayıtlı üç düşen testin (`shell_test`, `diskirq_test`, `writeback_test`) hepsi `third_party/`
yokluğundan, yani `run.sh`'in "musl yok, C programlari atlandi" dalından geliyordu. Yollar
depo içinde sabitlendi, statik derleme ile doğrulandı.

### Üç eski çalışma ağacı silindi

`.claude/worktrees/` altındaki `m0-boot`, `smp-race` ve `smp-fix` ağaçları kaldırıldı;
`.playwright-mcp` günlükleri `/tmp/rustos-smp-fix-playwright-backup` altına yedeklendi.
Sebep: bu ağaçlar `third_party/` taşımasından sonra bayat yollar taşıyordu ve yanlış
dizinden derleme yapma riski doğuruyordu.

### Toolchain sabitlendi, depo dosyası eklenmedi

```
rustup default 1.100.1-x86_64-unknown-linux-gnu
rustup target add x86_64-unknown-none --toolchain 1.100.1-x86_64-unknown-linux-gnu
```

Sebep: `~/.rustup/settings.toml` kurulu olmayan `1.99.0` sürümünü gösteriyordu ve sistemdeki
tek kurulu toolchain'de `x86_64-unknown-none` hedefi eksikti. M30'da testler
`env RUSTUP_TOOLCHAIN=1.99.1 /usr/bin/python3 -I ...` gibi elle ortam değişkeni verilerek
koşulabiliyordu; M31'de bu hile kalktı. Doğrulama: `RUSTUP_TOOLCHAIN` tanımlı değilken
varsayılan `cargo` ve `rustc` sürümü `1.100.1` gösteriyor ve `x86_64-unknown-none` kurulu
hedefler arasında. `run.sh` ve `rust-toolchain.toml` değiştirilmedi, depoya toolchain için
yeni dosya eklenmedi; düz `cargo build` çalışıyor.

## Doğrulama

```
$ cargo build                        -> Finished `dev` profile ... 1.77s (uyarı yok)
$ (cd user && cargo build --release) -> Finished `release` profile ... 1.27s
$ python3 -I tests/run_all.py        -> 23/23 gecti (cikis kodu 0)
```

Tam test takımı, süreler `run_all.py` çıktısındaki saniyeye yuvarlanmış değerler:

| Test | Süre (sn) | Çıkış kodu |
|---|---:|---:|
| `shell_test` | 9 | 0 |
| `script_test` | 9 | 0 |
| `tcc_test` | 7 | 0 |
| `disk_test` | 15 | 0 |
| `signal_test` | 13 | 0 |
| `jobs_test` | 13 | 0 |
| `net_test` | 9 | 0 |
| `tcp_test` | 158 | 0 |
| `loopback_test` | 25 | 0 |
| `poll_test` | 11 | 0 |
| `dhcp_test` | 16 | 0 |
| `dhcp_renew_test` | 23 | 0 |
| `sigh_test` | 14 | 0 |
| `jobctl_test` | 22 | 0 |
| `tools_test` | 10 | 0 |
| `cache_test` | 8 | 0 |
| `stack_test` | 6 | 0 |
| `kstack_test` | 6 | 0 |
| `irq_test` | 16 | 0 |
| `smp_test` | 105 | 0 |
| `busybox_test` | 9 | 0 |
| `diskirq_test` | 18 | 0 |
| `writeback_test` | 62 | 0 |

Düşen test yok. M30'da `third_party/` yokluğundan düşen üç test bu turda geçti, yani o
üç düşüşün ortam kaynaklı olduğu doğrulandı. Testlerin ayrı kayıtları `/tmp/rustos-tests/`
altında.

## Ölçüm (M31): SMP 1/2/4 taban çizgisi

Her koşu: `KVM=1`, `RACE_FEATURES=""`, 1 QEMU açılışı, `RACE_ROUNDS=150`. "Toplam koşu",
Python test komutunun başından QEMU kapanışına kadar ölçülen duvar saati süresidir; yalnızca
firmware açılış süresi değildir. `schedstress` sütunu test çıktısındaki `tur=1` değeridir.

| SMP | Toplam koşu (sn) | `schedstress` (sn) | Sonuç | Çıkış kodu |
|---:|---:|---:|---|---:|
| 1 | 4.628 | 0.0 | `schedstress bitti hata=0`, yarış yakalanmadı | 0 |
| 2 | 60.635 | 53.2 | `schedstress bitti hata=0`, yarış yakalanmadı | 0 |
| 4 | 66.085 | 58.4 | `schedstress bitti hata=0`, yarış yakalanmadı | 0 |

SMP 1 satırındaki `0.0` değeri ham çıktıda böyle yazıldığı için korundu; yeniden ölçülmedi.

**Kilit gözlem:** büyük sıçrama SMP 1'den SMP 2'ye geçişte oluyor (`4.628` sn -> `60.635` sn).
SMP 2'den SMP 4'e artış yalnızca yaklaşık `5.5` sn (`60.635` sn -> `66.085` sn). Yani çekirdek
ikinci CPU'yu devreye alınca süre 13 katına çıkıyor, dördüncü CPU ise görece ucuz kalıyor. Bu
dağılım, maliyetin çekirdek sayısıyla doğrusal değil, ilk paralel adımda oluştuğunu gösteriyor.

## SMP 4 `race-probe`: 8 açılış

Her koşu: `KVM=1`, `RACE_FEATURES=race-probe`, 1 açılış, `RACE_ROUNDS=150`. Bu seri
`schedtest.rs:64` düzeltmesinden sonra koştu; düzeltme uyku süresi kontrolünün `start`
değerini `spawn`'dan önce okumasını sağlıyordu.

| Açılış | Toplam koşu (sn) | `schedstress` (sn) | Sonuç | Panik | Çıkış kodu |
|---:|---:|---:|---|---|---:|
| 1 | 68.162 | 58.4 | `bitti`, `hata=0`, yarış yakalanmadı | Hayır | 0 |
| 2 | 70.425 | 62.8 | `bitti`, `hata=0`, yarış yakalanmadı | Hayır | 0 |
| 3 | 65.644 | 57.2 | `bitti`, `hata=0`, yarış yakalanmadı | Hayır | 0 |
| 4 | 64.578 | 56.6 | `bitti`, `hata=0`, yarış yakalanmadı | Hayır | 0 |
| 5 | 65.034 | 57.3 | `bitti`, `hata=0`, yarış yakalanmadı | Hayır | 0 |
| 6 | 65.081 | 57.0 | `bitti`, `hata=0`, yarış yakalanmadı | Hayır | 0 |
| 7 | 66.501 | 58.7 | `bitti`, `hata=0`, yarış yakalanmadı | Hayır | 0 |
| 8 | 65.963 | 58.6 | `bitti`, `hata=0`, yarış yakalanmadı | Hayır | 0 |

8/8 temiz. Toplam koşu `64.578` ile `70.425` sn arasında, `schedstress` `56.6` ile `62.8` sn
arasında. Sıfır panik, sıfır yakalanan yarış, sıfır `schedtest.rs:64` yanlış pozitifi. M30'da
aynı yüklerde 16 açılışın 2'si bu yanlış pozitifle düşmüştü; düzeltme sonrası ilk 8 açılışta
tekrarı yok.

## Sınırlar

- Kollar tek açılışla ve sırayla koştu; SMP 1/2/4 tablosu tek örnek, dağılım değil.
- Yalnızca KVM açık ölçüm var; KVM'siz TCG karşılaştırması yapılmadı.
- `0.0` sınırına yakın SMP 1 süresi testin kendi kronometresinden geldiği için alt sınır
  olarak okunmalı.

## Açık kalanlar

- **SMP 1 -> SMP 2 yavaşlamasının kök nedeni bilinmiyor.** İki aday var: BKL / `SCHEDULER`
  kilidi çekişmesi veya APIC/IPI maliyeti. Bu, `I5a` profil adımında ölçülecek; şimdilik
  yalnızca süre farkı kayıtlı, nedeni kanıtlanmadı.
- **Sıradaki adım `I1`:** VMA tablosu, COW ile uyumlu `mprotect` düzeltmesi ve dosya destekli
  `mmap`.
