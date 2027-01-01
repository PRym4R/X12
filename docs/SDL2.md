# SDL2 software, OpenGL ES and Vulkan video on X12

The [video driver](../backends/sdl2/SDL_x12video.c) registers as `x12` in
a private static build of SDL 2.32.4 on Linux x86-64. The driver uses the
X12 C API. Application code uses only SDL. Existing binaries linked to a
system SDL do not gain X12 support by setting an environment variable.

## Build and run the headless test

Use the [usual X12 build dependencies](QUICKSTART.md), GNU tar, gzip,
GNU sed, patch, sha256sum, libvulkan.so.1, pkg-config and development files for libdrm, EGL,
GLESv2 and GBM. Download the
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
in SDL_video.c and builds four executables. The original sample is
`test/testdrawchessboard.c` from the archive. Its SHA-256 digest is
`1a5e7ee6511a7d6942a4a7c51e15f8629ee1e5b8eeff101409c4dc65f056a63a`.
The archive and generated binaries are excluded from X12 source packages.
SDL retains its own license and notices. No system SDL installation changes.

The [event probe](../tests/sdl2_events.c) runs against a temporary
headless server. The [harness](../tests/sdl2.py) checks the active driver
name, click and drag state, hover, wheel deltas, key repeats and releases,
acute composition, Russian input, server-initiated
resize, 1x/2x backing images and Escape. It also alternates updates between
two windows, closes one while the other stays interactive, and transfers
UTF-8 clipboard text between separate processes. This optional suite is separate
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

Click the board and press Escape. To link another SDL2
software application, use the same headers and static libraries.

```sh
cc -Itarget/sdl2/SDL2-2.32.4/include app.c target/sdl2/libSDL2-x12.a \
   target/release/libx12.a $(pkg-config --libs libdrm egl glesv2 gbm) -lm -ldl -lpthread -o target/app
```

## OpenGL ES via EGL

After building, switch to an idle text console on the Intel test machine
and run the following from the repository root without sudo.

```sh
python3 tests/sdl2-gles.py
```

The [test](../tests/sdl2-gles.py) runs SDL's unchanged
`test/testgles2.c` against a debug X12 server with EGL and KMS compiled in.
It checks rejection of a missing device, three distinct 160×120 cube
frames, retained imports and clean exit after a simulated click and Escape.
The 640×400 output goes to a temporary file via CPU readback. No cube
appears on the monitor. See `target/sdl2/gles.log` for the latest run.
This does not test physical scanout or measure frame rate.

The server uses `X12_EGL_COMPOSE=/dev/dri/renderD128` and
`X12_EGL_IMPORT=linear`. The client sets `SDL_VIDEODRIVER=x12` and
`X12_SDL_RENDER_NODE=/dev/dri/renderD128`. The [driver](../backends/sdl2/SDL_x12gles.h)
starts with a blank X12 snapshot. On swap it waits for GPU completion
using EGL 1.5 and EGL_ANDROID_native_fence_sync, checks the kernel fence
and submits a linear ARGB8888 DMA-BUF without a client CPU pixel upload.
It returns the page to GBM only after successful synchronous submission.
Use a fixed-size GLES 2.0 window at 1:1 on the video thread without
multisampling or context sharing. Desktop OpenGL is disabled.

On Intel HD Graphics 405 (i915, Mesa 26.2.8), the initial glFinish build
passed the frame and input checks. With native fences and Xorg active,
the server recorded 27 retained imports, then timed out waiting for GPU
completion during import (2 s). The cause is unknown.

A subsequent native-fence run (kernel 6.18.66_1, /dev/dri/renderD128)
passed. Both the SDL client and the X12 compositor reported Intel HD
Graphics 405. The server logged 56 retained imports. The test verified
three distinct 160×120 frames, processed simulated input and observed a
clean client exit. The missing-device check passed. No software fallback
was logged. This single run leaves the previous timeout unresolved.

## Vulkan with explicit DMA-BUF export

Build as above. From an idle text console run this command without sudo.

```sh
python3 tests/sdl2-gles.py --vulkan
```

The build checks upstream SDL 2.32.4 `test/testvulkan.c` and applies
[the X12 patch](../backends/sdl2/testvulkan.patch) to a separate copy.
The sample still generates its own time-dependent colors. It requests
Vulkan 1.1, a BGRA8 UNORM swapchain and the external memory, DRM device
and foreign queue family extensions. The private [SDL hooks](../backends/sdl2/SDL_x12vulkan.h)
use VK_EXT_headless_surface. Only adapted clients enable these hooks.

The [bridge](../backends/sdl2/x12_vulkan.c) records one GPU copy per frame
from the acquired image into a dedicated linear buffer. It releases ownership
to the foreign queue family, waits for the submission fence, exports the
DMA-BUF and waits for the X12 EGL import reply before reuse. The sample
also calls vkQueuePresentKHR on its headless swapchain. That call alone
does not submit a frame to X12. Native X12 WSI for unmodified applications
and physical scanout remain open.

The test uses the same debug file output and simulated input as the GLES
test. It requires a matching hardware render node, rejection of a missing
node, three distinct uniform 160×120 frames matching the application's
requested RGB values in order (±1 per channel), retained imports and a
clean exit. The log is `target/sdl2/vulkan.log`. This synchronous test
includes server readback and logging. Disregard the sample's FPS output.

One hardware run passed on Intel HD Graphics 405 (i915, Mesa 26.2.8,
kernel 6.18.66_1, /dev/dri/renderD128). The debug server retained 23
imports for 23 client presentations. The three sampled RGB values
(208, 2, 173), (203, 1, 179) and (198, 0, 184) matched exactly in order.
The missing-device check, simulated input and clean exit passed. No
software fallback was logged. Mesa warned that the kernel reported a
GTT larger than 2 GiB without 48-bit address support. This short run
did not exercise large allocations.

## Optional framebuffer check

Only in a disposable VM with idle tty1, a 1280×800 BGRX framebuffer
with pitch 5120, uinput and root access, run
`python3 tests/sdl2.py --disposable-vm` from SSH. This takes over the
guest console, writes to its framebuffer and saves the full display to
`target/sdl2/scanout.png`. The test samples the centers of all 64 squares
and uses synthetic evdev devices to focus the window and press Escape.
It then verifies two distinct window colors on the same framebuffer.

## Clipboard

With [clipboard support](../protocol/draft-0.2.md#text-clipboard),
`SDL_SetClipboardText`, `SDL_GetClipboardText` and `SDL_HasClipboardText`
use the shared X12 display clipboard. Only the focused connection has
access. Closing the writing connection clears its text. Use `SDL_free`
on returned strings. The headless test copies multilingual text between
two SDL processes and clears it from the receiving process.
Older servers retain SDL's process-local fallback.

## Current limits

The [VirtIO scanout test](../tests/prime-wire.py) uses a separate C client.
Software windows use the following path even when GLES is available.

- Multiple software windows share one connection. Each has its own SDL
  framebuffer. Full XRGB8888 uploads reuse one staging image and shared
  memory where available. The server retains each presented snapshot.
  Alternating pixel sizes can reallocate the staging image on every switch.
  Each software update uploads the full window.
- Use server-driven resize. Programmatic resizing, window movement,
  hiding, fullscreen switching and multi-monitor behavior are unverified.
- With [input transitions](../protocol/draft-0.2.md#input-transitions)
  the driver forwards key and left-button releases, hover and wheel steps.
  Older servers fall back to immediate synthetic releases. Other buttons
  and high-resolution scrolling remain open.
- The library is built for the video tests with sound and joystick
  support disabled. The primary selection remains process-local.
