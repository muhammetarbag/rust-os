#!/usr/bin/env bash
# musl libc'yi kaynaktan derleyip third_party/musl altına kurar (statik; M8'de C programları için).
# İndirilen kaynak geçici bir dizinde açılır ve işin sonunda silinir.
set -euo pipefail

VERSION=1.2.5
ROOT=$(cd "$(dirname "$0")/.." && pwd)
DEST="$ROOT/third_party/musl"

if [ -x "$DEST/bin/musl-gcc" ]; then
    echo "musl hazir: $DEST"
    exit 0
fi

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
cd "$WORK"

curl -fsSLO "https://musl.libc.org/releases/musl-$VERSION.tar.gz"
echo "sha256 (kaynakla karsilastirilabilmesi icin):"
sha256sum "musl-$VERSION.tar.gz"
tar xf "musl-$VERSION.tar.gz"
cd "musl-$VERSION"
./configure --prefix="$DEST" --disable-shared
make -j"$(nproc)"
make install
echo "musl kuruldu: $DEST"
