# schedule() SMP yarışı: tekrar üretme

Baz commit: `0206469`. Düzeltme yapılmadı; bu not yarışın kanıtını ve açık soruları tutar.

## Yarış

- Görev durumunu `Blocked`/`Sleeping` yapıp kilidi bırakır, `schedule()` sonra gelir (`block_current`, `sleep`, `sleep_unless`). Bu arada başka CPU görevi `Ready` yapıp seçebilir. Seçim, görevin başka CPU'da çalışıp çalışmadığına bakmaz; görev bayat `rsp` ile ikinci kez başlar.
- `schedule()` kilidi bıraktıktan sonra `rsp` `switch_context` içinde kaydedilir. Bu aralıkta görev seçilirse aynı sorun oluşur; ölü görev `reap` edilirse serbest belleğe yazılır.

## Araçlar

- `race-probe`: bu durumları yakalayıp panikler. `race-widen`: pencereyi yapay genişletir, yalnızca erişilebilirlik gösterir. Varsayılan derlemeyi etkilemezler.
- `schedstress`, `tests/smp_race_test.py`. Test yarış düzeltilene kadar aralıklı başarısız olur, `run_all`'a eklenmedi.
- `m29-race-filter.patch`: yalnızca deney için filtre, gerçek düzeltme değil. `race-filter` özelliği ayrıca `Cargo.toml`'a eklenmelidir.

## Sonuçlar

SMP 4, KVM, 6 işçi, 500 tur, açılış başına 2 tur. Kollar aynı anda koştu.

| Kol | 1. geçiş temiz | 2. geçiş temiz | 2. geçiş panikleri |
|---|---|---|---|
| yoklamasız | 6/8 | 4/8 | GPF, sayfa hatası ×2, BKL DEADLOCK |
| filtre | 5/8 | 7/8 | `uyku suresi beklenmedik: 59 tick` |
| yoklamalı | 4/8 | 3/8 | `hala calisan` ×2, BKL DEADLOCK ×3 |
| yoklamasız, SMP 1 | 4/4 | koşulmadı | |

- 1. geçişte panik mesajları kesildi, türleri bilinmiyor. SMP 1 açılış başına 5-6 sn sürdü, SMP 4'te temiz açılış 390-494 sn; maruz kalma eşit değil.
- `hala calisan`, pencere genişletmesi olmadan hem açılışta hem stres testinde yakalandı. `rsp'si henuz kaydedilmemis` yalnızca `race-widen` ile yakalandı (8/8 açılış). `reap` paniği hiç görülmedi.

## Açık sorular

- Nedensellik kanıtlanmadı. 2. geçiş filtreyi destekliyor, ama 1. geçişteki 3 filtre paniğinin türü bilinmiyor.
- BKL DEADLOCK panikleri yarışın sonucu mu, ayrı bir sorun mu, bilinmiyor.
- SMP 4'ün SMP 1'e göre bu kadar yavaş olmasının nedeni incelenmedi.
- `schedtest.rs:64` süre kontrolü yük altında yanlış pozitif verebilir: `start`, görev başlatıldıktan sonra okunuyor.

Sıradaki adım: gerçek düzeltme, ardından aynı kollarla karşılaştırma.
