#!/usr/bin/env bash
# Kernel ve kullanıcı programlarını derler, kök dosya sistemini (initrd.tar) hazırlar, Limine ile
# UEFI bir FAT dizini kurar ve QEMU'da çalıştırır.
# Kullanım: ./run.sh          -> QEMU açar (seri çıktı terminalde)
#           ./run.sh debug    -> GDB için :1234'te bekler
# İsteğe bağlı: ./tools/build-musl.sh (C programları), ./tools/build-tcc.sh (OS içinde derleyici).
set -euo pipefail
cd "$(dirname "$0")"

cargo build ${KERNEL_FEATURES:+--features "$KERNEL_FEATURES"}
KERNEL=target/x86_64-unknown-none/debug/kernel

(cd user && cargo build --release)
USER_OUT=user/target/x86_64-unknown-none/release

# Kök dosya sistemi: /bin (programlar), /usr (C başlıkları, kütüphaneler), /tmp (boş; RAM dosya sistemi bağlanır)
ROOTFS=target/rootfs
rm -rf "$ROOTFS"
mkdir -p "$ROOTFS/bin" "$ROOTFS/tmp" "$ROOTFS/data" "$ROOTFS/dev" "$ROOTFS/usr/share/src"

for source in user/src/bin/*.rs; do
    name=$(basename "$source" .rs)
    cp "$USER_OUT/$name" "$ROOTFS/bin/$name"
done

MUSL=third_party/musl
TCC=third_party/tcc-root/usr
if [ -x "$MUSL/bin/musl-gcc" ]; then
    # user/c/*.c host'ta musl ile statik derlenir ve /bin'e "c-<ad>" olarak girer
    for source in user/c/*.c; do
        "$MUSL/bin/musl-gcc" -static -O1 -o "$ROOTFS/bin/c-$(basename "$source" .c)" "$source"
    done
    # OS içinde derleme için musl başlıkları ve kütüphaneleri
    mkdir -p "$ROOTFS/usr/include" "$ROOTFS/usr/lib"
    cp -r "$MUSL/include/." "$ROOTFS/usr/include/"
    cp "$MUSL"/lib/*.a "$MUSL/lib/crt1.o" "$MUSL/lib/crti.o" "$MUSL/lib/crtn.o" "$ROOTFS/usr/lib/"
else
    echo "uyari: musl yok, C programlari atlandi (./tools/build-musl.sh)" >&2
fi
if [ -x "$TCC/bin/tcc" ] && [ -d "$ROOTFS/usr/lib" ]; then
    cp "$TCC/bin/tcc" "$ROOTFS/bin/tcc"
    mkdir -p "$ROOTFS/usr/lib/tcc"
    cp "$TCC/lib/tcc/libtcc1.a" "$ROOTFS/usr/lib/tcc/"
    cp -r "$TCC/lib/tcc/include" "$ROOTFS/usr/lib/tcc/include"
    cp user/c-src/*.c "$ROOTFS/usr/share/src/"
fi

# busybox (./tools/build-busybox.sh): /bin/busybox olarak girer; applet'ler "busybox <applet>" ile ya da "busybox ash" içinden çağrılır
if [ -x third_party/busybox/busybox ]; then
    cp third_party/busybox/busybox "$ROOTFS/bin/busybox"
fi

# Testlerin OS icinde calistirdigi betikler
mkdir -p "$ROOTFS/usr/share/test"
cp tests/data/*.sh "$ROOTFS/usr/share/test/"

ESP=target/esp
rm -rf "$ESP"
mkdir -p "$ESP/EFI/BOOT" "$ESP/boot"
cp /usr/share/limine/BOOTX64.EFI "$ESP/EFI/BOOT/BOOTX64.EFI"
cp limine.conf "$ESP/limine.conf"
cp "$KERNEL" "$ESP/boot/kernel"
tar --format=ustar -cf "$ESP/boot/initrd.tar" -C "$ROOTFS" .

# Kalıcı disk (ext2). Yoksa oluşturulur; var olan imaj korunur (sıfırlamak için target/disk.img'i silin).
# Yalnızca desteklediğimiz özelliklerle: 1 KiB blok, 128 bayt i-node, genel amaçlı olmayan sade ext2.
DISK=target/disk.img
if [ ! -f "$DISK" ]; then
    mkdir -p target/diskroot
    printf 'bu dosya diskte, mke2fs ile yazildi\n' > target/diskroot/README.txt
    mke2fs -q -t ext2 -b 1024 -I 128 -O ^resize_inode,^dir_index,^ext_attr,^large_file,^sparse_super,^filetype \
        -d target/diskroot -F "$DISK" 16M
fi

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
    -drive if=none,id=disk0,format=raw,file="$DISK" \
    -device virtio-blk-pci,drive=disk0,disable-modern=on \
    -netdev "${QEMU_NETDEV:-user,id=net0}${QEMU_NETDEV_EXTRA:-}" \
    -device virtio-net-pci,netdev=net0,disable-modern=on \
    ${QEMU_EXTRA:-} \
    "${EXTRA[@]}"
