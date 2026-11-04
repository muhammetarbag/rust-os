#!/usr/bin/env bash
# Kernel'i derler, Limine ile UEFI bir FAT dizini hazırlar ve QEMU'da çalıştırır.
# Kullanım: ./run.sh          -> QEMU açar (seri çıktı terminalde)
#           ./run.sh debug    -> GDB için :1234'te bekler
set -euo pipefail
cd "$(dirname "$0")"

cargo build
KERNEL=target/x86_64-unknown-none/debug/kernel

ESP=target/esp
rm -rf "$ESP"
mkdir -p "$ESP/EFI/BOOT" "$ESP/boot"
cp /usr/share/limine/BOOTX64.EFI "$ESP/EFI/BOOT/BOOTX64.EFI"
cp limine.conf "$ESP/limine.conf"
cp "$KERNEL" "$ESP/boot/kernel"

VARS=target/OVMF_VARS.fd
[ -f "$VARS" ] || cp /usr/share/edk2/x64/OVMF_VARS.4m.fd "$VARS"

EXTRA=()
[ "${1:-}" = "debug" ] && EXTRA=(-s -S)

exec qemu-system-x86_64 \
    -machine q35 -m 256M -display none -serial stdio -no-reboot \
    -drive if=pflash,format=raw,readonly=on,file=/usr/share/edk2/x64/OVMF_CODE.4m.fd \
    -drive if=pflash,format=raw,file="$VARS" \
    -drive format=raw,file=fat:rw:"$ESP" \
    ${QEMU_EXTRA:-} \
    "${EXTRA[@]}"
