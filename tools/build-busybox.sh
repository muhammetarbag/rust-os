#!/usr/bin/env bash
# busybox'u kaynaktan musl ile statik derleyip third_party/busybox/busybox olarak kurar (roadmap-3 H3).
# Önce tools/build-musl.sh çalıştırılmış olmalı. Kaynak geçici dizine inip iş sonunda silinir.
# Yapılandırma: allnoconfig + aşağıdaki applet listesi (çekirdek başlıkları gerektiren ağ/mount araçları yok).
set -euo pipefail

VERSION=1.36.1
ROOT=$(cd "$(dirname "$0")/.." && pwd)
DEST="$ROOT/third_party/busybox"
MUSL_GCC="$ROOT/third_party/musl/bin/musl-gcc"

if [ -x "$DEST/busybox" ]; then
    echo "busybox hazir: $DEST/busybox"
    exit 0
fi
[ -x "$MUSL_GCC" ] || { echo "once ./tools/build-musl.sh calistirin" >&2; exit 1; }

# BB_WORK verilirse o dizin kullanilir ve silinmez (yapilandirmayi incelemek icin)
if [ -n "${BB_WORK:-}" ]; then
    WORK="$BB_WORK"; mkdir -p "$WORK"
else
    WORK=$(mktemp -d)
    trap 'rm -rf "$WORK"' EXIT
fi
cd "$WORK"

[ -f "busybox-$VERSION.tar.bz2" ] || curl -fsSLO "https://busybox.net/downloads/busybox-$VERSION.tar.bz2"
echo "sha256 (kaynakla karsilastirilabilmesi icin):"
sha256sum "busybox-$VERSION.tar.bz2"
tar xf "busybox-$VERSION.tar.bz2"
cd "busybox-$VERSION"

make allnoconfig >/dev/null
APPLETS="BUSYBOX FEATURE_INSTALLER ASH FEATURE_SH_MATH ASH_JOB_CONTROL ASH_ECHO ASH_TEST ASH_PRINTF ASH_OPTIMIZE_FOR_SIZE ASH_ALIAS ASH_EXPAND_PRMT ASH_BASH_COMPAT ASH_IDLE_TIMEOUT
SH_IS_ASH
LS FEATURE_LS_FILETYPES FEATURE_LS_SORTFILES CAT HEAD TAIL WC SORT FEATURE_SORT_BIG UNIQ CUT TR GREP EGREP FGREP FEATURE_GREP_EGREP_ALIAS SED AWK
FEATURE_AWK_LIBM FIND FEATURE_FIND_TYPE FEATURE_FIND_NAME FEATURE_FIND_MTIME FEATURE_FIND_PRINT0 FEATURE_FIND_EXEC FEATURE_FIND_MAXDEPTH XARGS TAR FEATURE_TAR_CREATE FEATURE_TAR_AUTODETECT
DIFF CMP CP MV RM MKDIR RMDIR TOUCH TEE BASENAME DIRNAME EXPR SEQ PRINTF TEST SLEEP TRUE FALSE ENV YES REV TAC OD MD5SUM SHA256SUM LN READLINK
PWD ECHO WHICH TRUNCATE DD STAT TR HEXDUMP FEATURE_SEAMLESS_GZ GUNZIP GZIP
VI FEATURE_VI_COLON FEATURE_VI_USE_SIGNALS FEATURE_VI_WIN_RESIZE FEATURE_VI_8BIT STTY
PS FEATURE_PS_WIDE FEATURE_PS_LONG"
# allnoconfig "# CONFIG_X is not set" satirlari yazar; ekleme "reassign" uyarisiyla yok sayilir, bu yuzden yerinde degistirilir
for name in STATIC LFS SHOW_USAGE $APPLETS; do
    if grep -q "^# CONFIG_$name is not set" .config; then
        sed -i "s/^# CONFIG_$name is not set/CONFIG_$name=y/" .config
    elif ! grep -q "^CONFIG_$name=" .config; then
        echo "uyari: CONFIG_$name bu surumde yok" >&2
    fi
done
yes "" | make oldconfig >/dev/null 2>&1 || true
make -j"$(nproc)" CC="$MUSL_GCC" HOSTCC=gcc SKIP_STRIP=y 2>&1 | tail -30
mkdir -p "$DEST"
cp busybox "$DEST/busybox"
./busybox --list > "$DEST/applets.txt"
echo "busybox kuruldu: $DEST/busybox ($(wc -l < "$DEST/applets.txt") applet)"
