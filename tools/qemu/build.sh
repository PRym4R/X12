#!/bin/sh
set -eu
cargo build --offline --locked --release
out="$PWD/target/qemu"
mkdir -p "$out"
root=$(mktemp -d)
mkdir "$root/dev"
gcc -static -Os tools/qemu/init.c -o "$root/init"
gcc -Wall -Wextra -Werror -Os examples/decor.c -o "$root/decor"
gcc -Wall -Wextra -Werror -Os examples/dockwm.c -o "$root/dockwm"
python3 examples/snapshot.py --art "$out/art.h"
gcc -Wall -Wextra -Werror -Os -Iinclude -I"$out" examples/palette.c target/release/libx12.a -lpthread -ldl -lm -o "$root/client"
gcc -Wall -Wextra -Werror tools/qemu/font.c $(pkg-config --cflags --libs freetype2) -o "$out/font"
"$out/font" /usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf > "$root/font"
cp /usr/share/doc/fonts-dejavu-mono/copyright "$root/font-license"
cp target/release/x12-edit "$root/edit"
cp target/release/x12-server "$root/server"
ldd "$root/server" "$root/client" | awk '{for(i=1;i<=NF;i++) if ($i ~ /^\// && $i !~ /:$/) print $i}' |
while read -r lib; do cp -L --parents "$lib" "$root"; done
for m in evdev psmouse virtio_blk; do
    xz -dc "$(modinfo -n "$m")" > "$root/$m.ko"
done

cp "/boot/vmlinuz-$(uname -r)" "$out/kernel"
(cd "$root"; find . | cpio -o -H newc | gzip -1 > "$out/initrd.gz")
echo "Staging directory: $root"
