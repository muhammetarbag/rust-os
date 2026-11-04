# Rust OS: niyet beyanı

Onay tarihi: 2026-11-04 (interview-me ile, açık "evet" alındı)

- Sonuç: Rust ile sıfırdan yazılmış, Unix benzeri, x86_64 bir işletim sistemi. Terminali var, dışarıdan alınan programları çalıştırabiliyor, en sonda bir derleyiciyi çalıştırıp program derleyebiliyor.
- Kim için: Muhammet için. Amaç ürün çıkarmak değil, OS'un nasıl çalıştığını yazarak öğrenmek.
- Neden şimdi: Linux'a geçişle birlikte sistem tarafına ilgi arttı; bunu kendi elinle kurma isteğine dönüştü.
- Başarı: Aşamalı kilometre taşları (bkz. `../roadmap.md`). Her biri QEMU içinde gözle görülür bir davranışla doğrulanır.
- Kısıt: Zaman, tahminen haftada birkaç saat (henüz doğrulanmadı). Çalışma biçimi: Claude yönlendirir ve nedenini açıklar, kodu Muhammet yazar.
- Kapsam dışı: Gerçek donanımda boot (şimdilik yalnızca QEMU/VM), ağ ve GUI, sürücü çeşitliliği, çoklu işlemci (SMP), Linux ikili uyumluluğunun tamamı.

Kapsam dışı maddeler sonradan kapsam içine alınabilir, ama bilinçli bir kararla ve roadmap güncellenerek.
