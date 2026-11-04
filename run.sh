#!/usr/bin/env bash
# Kernel ve kullanıcı programlarını derler, initrd.tar'ı hazırlar, Limine ile UEFI bir FAT
# dizini kurar ve QEMU'da çalıştırır.
# Kullanım: ./run.sh          -> QEMU açar (seri çıktı terminalde)
#           ./run.sh debug    -> GDB için :1234'te bekler
set -euo pipefail
cd "$(dirname "$0")"
ROOT=$(pwd)

cargo build
KERNEL=target/x86_64-unknown-none/debug/kernel

(cd user && cargo build --release)
USER_OUT=user/target/x86_64-unknown-none/release
PROGRAMS=$(cd user/src/bin && ls *.rs | sed 's/\.rs$//' | tr '\n' ' ')

ESP=target/esp
rm -rf "$ESP"
mkdir -p "$ESP/EFI/BOOT" "$ESP/boot"
cp /usr/share/limine/BOOTX64.EFI "$ESP/EFI/BOOT/BOOTX64.EFI"
cp limine.conf "$ESP/limine.conf"
cp "$KERNEL" "$ESP/boot/kernel"
(cd "$USER_OUT" && tar --format=ustar -cf "$ROOT/$ESP/boot/initrd.tar" $PROGRAMS)

VARS=target/OVMF_VARS.fd
[ -f "$VARS" ] || cp /usr/share/edk2/x64/OVMF_VARS.4m.fd "$VARS"

EXTRA=()
[ "${1:-}" = "debug" ] && EXTRA=(-s -S)

exec qemu-system-x86_64 \
    -machine q35 -m 256M -display none -serial stdio -no-reboot \
    -device isa-debug-exit,iobase=0xf4,iosize=0x04 \
    -drive if=pflash,format=raw,readonly=on,file=/usr/share/edk2/x64/OVMF_CODE.4m.fd \
    -drive if=pflash,format=raw,file="$VARS" \
    -drive format=raw,file=fat:rw:"$ESP" \
    ${QEMU_EXTRA:-} \
    "${EXTRA[@]}"
