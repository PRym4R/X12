# SDL2 software video on X12

The [video driver](../backends/sdl2/SDL_x12video.c) registers as `x12` in
a private static build of SDL 2.32.4 on Linux x86-64. The driver uses the
X12 C API. Application code uses only SDL. Existing binaries linked to a
system SDL do not gain X12 support by setting an environment variable.

## Build and run the headless test

Use the [usual X12 build dependencies](QUICKSTART.md), GNU tar, gzip,
GNU sed and sha256sum. Download the
[Debian SDL2 source archive](https://deb.debian.org/debian/pool/main/libs/libsdl2/libsdl2_2.32.4+dfsg.orig.tar.gz)
once. The following example uses curl from the X12 root.

```sh
mkdir -p target
curl -fL 'https://deb.debian.org/debian/pool/main/libs/libsdl2/libsdl2_2.32.4+dfsg.orig.tar.gz' \
  -o target/sdl2.tar.gz
make sdl2-test SDL2_ARCHIVE=target/sdl2.tar.gz
```

The [build script](../backends/sdl2/build.sh) checks the SHA-256 digest,
extracts a private source tree under `target/sdl2`, registers the driver
in SDL_video.c and builds two executables. The original sample is
`test/testdrawchessboard.c` from the archive. Its SHA-256 digest is
`1a5e7ee6511a7d6942a4a7c51e15f8629ee1e5b8eeff101409c4dc65f056a63a`.
The archive and generated binaries are excluded from X12 source packages.
SDL retains its own license and notices. No system SDL installation changes.

The [event probe](../tests/sdl2_events.c) runs against a temporary
headless server. The [harness](../tests/sdl2.py) checks the active driver
name, clicks, scancodes, acute composition, Russian input, server-initiated
resize, 1x/2x backing images and Escape. This optional suite is separate
from the offline core tests. Use `make sdl2 SDL2_ARCHIVE=target/sdl2.tar.gz`
to build without running the probe.

## Run the unchanged sample

Use a running X12 display with input and at least 640×480 logical pixels.
The default headless desktop is too short. Point X12_DISPLAY at the
Unix socket for the running session.

```sh
export SDL_VIDEODRIVER=x12
export X12_DISPLAY="$PWD/target/live/display.sock"
target/sdl2/testdrawchessboard
```

Click the board and press Escape. To link another single-window SDL2
software application, use the same headers and static libraries.

```sh
cc -Itarget/sdl2/SDL2-2.32.4/include app.c target/sdl2/libSDL2-x12.a \
   target/release/libx12.a -lm -ldl -lpthread -o target/app
```

## Optional framebuffer check

Only in a disposable VM with idle tty1, a 1280×800 BGRX framebuffer
with pitch 5120, uinput and root access, run
`python3 tests/sdl2.py --disposable-vm` from SSH. This takes over the
guest console, writes to its framebuffer and saves the full display to
`target/sdl2/scanout.png`. The test samples the centers of all 64 squares
and uses synthetic evdev devices to focus the window and press Escape.

## Current limits

- One visible software window per connection. Full-frame XRGB8888 uploads
  use reusable shared memory where available. No GPU or partial updates.
- Use server-driven resize. Programmatic resizing, window movement,
  hiding, fullscreen switching and multi-monitor behavior are unverified.
- The protocol reports key presses, clicks and drag motion. The driver
  synthesizes immediate releases. Held controls, hover, scrolling and
  multiple mouse buttons need further work.
- The library is built for the video tests with sound and joystick
  support disabled. It does not implement a shared system clipboard.
