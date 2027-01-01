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
cargo build --release --locked --offline -p x12-client -p x12-server --features x12-server/egl,x12-server/kms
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
    sed -i '/^static VideoBootStrap \*bootstrap\[\] = {/i /* X12 local modification: register the optional X12 backend. */\nextern VideoBootStrap X12_bootstrap;
    /^static VideoBootStrap \*bootstrap\[\] = {/a\    \&X12_bootstrap,' "$video"
    grep -q '&X12_bootstrap,' "$video"
    touch "$src/.x12-source"
fi
cd "$src"
printf '%s  %s\n' 1a5e7ee6511a7d6942a4a7c51e15f8629ee1e5b8eeff101409c4dc65f056a63a \
    test/testdrawchessboard.c | sha256sum -c -
if ! test -f Makefile || ! test -f .x12-vulkan; then
    CFLAGS="${CFLAGS:--O1 -g0}" ./configure --disable-shared --enable-static --disable-video-x11 --disable-video-wayland \
      --disable-video-kmsdrm --disable-video-opengl --enable-video-opengles --enable-video-vulkan \
      --disable-audio --disable-joystick --disable-haptic --disable-sensor --disable-hidapi \
      --disable-dbus --disable-ibus --disable-fcitx --disable-libudev --disable-oss \
      --disable-alsa --disable-pulseaudio --disable-pipewire --disable-power --disable-rpath \
      --disable-assembly
    touch .x12-vulkan
fi
printf '%s  %s\n' ea94e77ed19333eb0adc981d59ee8b5db589c9cd1ec4177ecdb59eca18581558 \
    test/testgles2.c | sha256sum -c -
make -j"${JOBS:-2}" build/libSDL2.la build/libSDL2_test.la
cc -std=c11 -O2 -DUSING_GENERATED_CONFIG_H -Iinclude -Isrc -I"$root/include" \
   $(pkg-config --cflags libdrm egl glesv2 gbm) -Wall -Wextra -Werror -c "$root/backends/sdl2/SDL_x12video.c" -o "$out/SDL_x12video.o"
cp build/.libs/libSDL2.a "$out/libSDL2-x12.a"
ar rcs "$out/libSDL2-x12.a" "$out/SDL_x12video.o"
link_client() {
    cc -Iinclude "$1" build/.libs/libSDL2_test.a "$out/libSDL2-x12.a" "$root/target/release/libx12.a" \
       $(pkg-config --libs libdrm egl glesv2 gbm) -lm -ldl -lpthread -o "$out/$2"
}
link_client test/testdrawchessboard.c testdrawchessboard
link_client "$root/tests/sdl2_events.c" events
link_client test/testgles2.c testgles2
printf '%s  %s\n' c9d3b0f9d17cfa028d1162f0c08a841c2c7714d18bb788cee33be515273a8b3e \
    test/testvulkan.c | sha256sum -c -
bridge="$root/backends/sdl2"
patch --batch --fuzz=0 -o test/testvulkan-x12.c test/testvulkan.c < "$bridge/testvulkan.patch"
cc -std=c11 -Wall -Wextra -Werror -Iinclude -Isrc/video/khronos -I"$bridge" \
    -c "$bridge/x12_vulkan.c" -o "$out/x12_vulkan.o"
cc -Iinclude -I"$bridge" test/testvulkan-x12.c "$out/x12_vulkan.o" \
    build/.libs/libSDL2_test.a "$out/libSDL2-x12.a" "$root/target/release/libx12.a" \
    -l:libvulkan.so.1 $(pkg-config --libs libdrm egl glesv2 gbm) -lm -ldl -lpthread -o "$out/testvulkan"
