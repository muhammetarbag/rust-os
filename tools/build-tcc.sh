#!/usr/bin/env bash
# tcc'yi (Tiny C Compiler) musl ile statik derler. Ürün, OS'un içindeki dizin düzenine göre
# third_party/tcc-root altına kurulur (DESTDIR); run.sh bunu initrd'ye koyar.
# Önce ./tools/build-musl.sh çalıştırılmış olmalı.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
MUSL="$ROOT/third_party/musl"
DEST="$ROOT/third_party/tcc-root"

if [ -x "$DEST/usr/bin/tcc" ]; then
    echo "tcc hazir: $DEST"
    exit 0
fi
[ -x "$MUSL/bin/musl-gcc" ] || { echo "once ./tools/build-musl.sh calistirin" >&2; exit 1; }

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
cd "$WORK"

# Derleme sırasında üretilen yardımcı araçlar da çalışabilsin diye her zaman statik bağlayan sarmalayıcı
# (musl'u --disable-shared kurduk, dinamik yorumlayıcı yok).
printf '#!/bin/sh\nexec "%s" -static "$@"\n' "$MUSL/bin/musl-gcc" > "$WORK/musl-static-gcc"
chmod +x "$WORK/musl-static-gcc"

git clone --depth 1 https://repo.or.cz/tinycc.git tinycc
cd tinycc
git log --oneline -1

# Yollar, tcc'nin OS'un içinde çalışırken bakacağı yerlerdir (derleme makinesindekiler değil).
./configure \
    --cc="$WORK/musl-static-gcc" \
    --prefix=/usr \
    --tccdir=/usr/lib/tcc \
    --sysincludepaths='{B}/include:/usr/include' \
    --libpaths='{B}:/usr/lib' \
    --crtprefix=/usr/lib \
    --config-musl \
    --config-backtrace=no \
    --config-bcheck=no
make # seri: -j ile c2str.exe üretilmeden kullanılıyor
rm -rf "$DEST"
make DESTDIR="$DEST" install
echo "tcc kuruldu: $DEST"
file "$DEST/usr/bin/tcc"
