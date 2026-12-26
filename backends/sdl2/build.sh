#!/bin/sh
# Build a private, statically linked SDL2. Never modify a system SDL installation.
set -eu
cd "$(dirname "$0")/../.."
root=$PWD
archive=${1:?Pass the path to libsdl2_2.32.4+dfsg.orig.tar.gz}
digest=d364cded8bf41f3f503014d3fb6473f1a7077ff468da1638dae4a6bec6ef2277
test "$(sha256sum < "$archive" | cut -d' ' -f1)" = "$digest" || {
    echo "Unexpected SDL2 source archive" >&2
    exit 1
}
export CARGO_TARGET_DIR="$root/target"
cargo build --release --locked --offline -p x12-client -p x12-server
out="$root/target/sdl2"
src="$out/SDL2-2.32.4"
mkdir -p "$out"
if test -L "$src" || { test -e "$src" && ! test -f "$src/.x12-source"; }; then
    echo "Refusing to overwrite an unrelated SDL tree in $src" >&2
    exit 1
fi
if ! test -f "$src/.x12-source"; then
    tar xzf "$archive" -C "$out"
    video="$src/src/video/SDL_video.c"
    sed -i '/^static VideoBootStrap \*bootstrap\[\] = {/i /* X12 local modification: register the optional software backend. */\nextern VideoBootStrap X12_bootstrap;
    /^static VideoBootStrap \*bootstrap\[\] = {/a\    \&X12_bootstrap,' "$video"
    grep -q '&X12_bootstrap,' "$video"
    touch "$src/.x12-source"
fi
cd "$src"
printf '%s  %s\n' 1a5e7ee6511a7d6942a4a7c51e15f8629ee1e5b8eeff101409c4dc65f056a63a \
    test/testdrawchessboard.c | sha256sum -c -
if ! test -f Makefile; then
    CFLAGS="${CFLAGS:--O1 -g0}" ./configure --disable-shared --enable-static --disable-video-x11 --disable-video-wayland \
      --disable-video-kmsdrm --disable-video-opengl --disable-video-opengles --disable-video-vulkan \
      --disable-audio --disable-joystick --disable-haptic --disable-sensor --disable-hidapi \
      --disable-dbus --disable-ibus --disable-fcitx --disable-libudev --disable-oss \
      --disable-alsa --disable-pulseaudio --disable-pipewire --disable-power --disable-rpath \
      --disable-assembly
fi
make -j"${JOBS:-2}" build/libSDL2.la
cc -std=c11 -O2 -DUSING_GENERATED_CONFIG_H -Iinclude -Isrc -I"$root/include" \
   -Wall -Wextra -Werror -c "$root/backends/sdl2/SDL_x12video.c" -o "$out/SDL_x12video.o"
cp build/.libs/libSDL2.a "$out/libSDL2-x12.a"
ar rcs "$out/libSDL2-x12.a" "$out/SDL_x12video.o"
link_client() {
    cc -Iinclude "$1" "$out/libSDL2-x12.a" "$root/target/release/libx12.a" \
       -lm -ldl -lpthread -o "$out/$2"
}
link_client test/testdrawchessboard.c testdrawchessboard
link_client "$root/tests/sdl2_events.c" events
