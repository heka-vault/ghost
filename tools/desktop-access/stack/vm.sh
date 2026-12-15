#!/bin/bash
# PREFIX contains extracted matching linux-image and libdrm-dev packages.
set -euo pipefail
prefix=$(realpath "$1")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cc -Wall -static -I"$prefix/usr/include" -I"$prefix/usr/include/libdrm" guest.c \
    "$prefix/usr/lib/x86_64-linux-gnu/libdrm.a" -o "$tmp/guest"
cd "$tmp"
mkdir dev proc sys bin
cp /usr/bin/busybox bin/
ln -s busybox bin/sh
zstd -dc "$(modinfo -n vkms)" > vkms.ko
cat > init <<'INIT'
#!/bin/sh
/bin/busybox --install -s /bin
mount -t proc proc /proc
mount -t sysfs sys /sys
mount -t devtmpfs devtmpfs /dev
touch /guest-only
insmod /vkms.ko
sleep 1
/guest
poweroff -f
INIT
chmod +x init
find . ! -name initrd | cpio -o -H newc --quiet > initrd
timeout 18 qemu-system-x86_64 -nodefaults -enable-kvm -cpu host -m 512 \
    -nic none -display none -serial stdio -no-reboot -kernel "$prefix/boot/vmlinuz-$(uname -r)" \
    -initrd initrd -append "console=ttyS0 quiet panic=1" | tee guest.log
test "$(grep -c '^ns ' guest.log)" -eq 30
