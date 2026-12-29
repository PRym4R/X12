# Your first X12 window

Use a Linux x86-64 checkout with Rust and Cargo 1.85.1 or newer, GNU Make,
GCC, libc development headers and Python 3. On Debian 13 the build packages
are available via `apt install build-essential cargo rustc python3`.
For the full checks and documentation on Debian add `procps coreutils pkg-config doxygen`.

On Void Linux, install the build and test tools with
`sudo xbps-install -S base-devel rust cargo python3 procps-ng coreutils`.

Run the commands below from the repository root.

## Try it without a display

```sh
make demo
```

Look for `Hello X12! Center pixel #42d6ac`. The [C example](../examples/hello.c)
connects to a temporary server, draws a mint rectangle on a navy background,
presents the image, verifies its center pixel and closes automatically.
The separate Python landscape example saves a 640 by 400 image to
`target/display.png`. Neither example opens a host desktop window.

## Choose the next test

| Goal | Test | What to check |
| --- | --- | --- |
| Check the core offline | `make test` | Rust tests, 14 integration suites, a snapshot and a release build |
| Validate the distribution | `sh tests/package-install.sh` | Checksums, a clean build, installed binaries and uninstall |
| Run SDL applications | [SDL2 guide](SDL2.md) | Two windows, focus, scaling and UTF-8 clipboard transfers |
| Exercise direct scanout | [KMS guide](DISPLAY.md#optional-drmkms-output-linux-x86-64) | Use an idle disposable VM with DRM and VT access |

## Keep the window alive

Run `make` to build the release binaries and C example. Start the server in
one terminal and leave it running.

```sh
target/release/x12-server --listen target/my-session
```

In another terminal, from the same directory, run:

```sh
target/release/x12-info target/my-session/display.sock
target/hello target/my-session/display.sock
```

The probe opens its own draft 0.2 session, prints negotiated limits and
features, waits for Sync and disconnects. Its ID belongs to the probe.
Input subscriptions indicate protocol support, not attached hardware.
The probe draws nothing and exits with a nonzero status on failure.

Press Enter to close the C client. Stop the server with Ctrl+C. Use a new
session directory on restart. The listener above is headless. To see a
window on a test VM, read the [framebuffer precautions](DISPLAY.md#standalone-framebuffer-preview)
and replace `--listen` with `--fbdev`. The server owns the display and the
application is the client.

## Build your own client

Start with [hello.c](../examples/hello.c). A window holds a presented copy
of an image. Window and image IDs are independent. Change the fill color
and the expected readback value together. Run `make docs` and open
`target/api/html/index.html` for the [header](../include/x12.h) reference.

```sh
make install PREFIX="$HOME/.local"
export PKG_CONFIG_PATH="$HOME/.local/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
cc examples/hello.c $(pkg-config --cflags --libs x12) -o target/my-client
make uninstall PREFIX="$HOME/.local"
```

The default prefix is `/usr/local`. Use a dedicated prefix if another X12
installation exists. Packaging example: `make install PREFIX=/usr DESTDIR="$PWD/target/stage"`.
Use the same arguments to uninstall. Only the server, x12-info, static library,
header and pkg-config file are installed. Run `make test` for the offline
suite and `sh tests/install.sh` for a staged installation check.

Run `sh tests/package-install.sh` to build a source ZIP and verify it
in a fresh temporary directory. This checks SHA-256 sums, builds offline,
installs into a temporary root, links the example through pkg-config and
runs it against the installed server. The example verifies the center
pixel before the test uninstalls the files. No root access is required.

## Integer-density surfaces

Negotiate `X12_CAP_SCALE` and request `X12_CAP_LIVE_SCALE` for notifications.
After creating a window, query `x12_get_output` and pass its last two
words to this redraw function. Keep the same image ID across redraws.

```c
#include "x12.h"

int redraw(X12 *c, uint32_t window, uint32_t w, uint32_t h,
           uint32_t num, uint32_t den) {
    X12Surface s;
    int rc = x12_prepare_surface(c, 1, w, h, num, den, &s);
    if (rc) return rc;
    rc = x12_fill(c, s.image, 0, 0, s.pixel_width, s.pixel_height, 0x24557a);
    if (rc) return rc;
    return x12_present_surface(c, window, &s);
}
```

On `X12_RESIZE`, update logical width and height from event fields a and b.
On `X12_OUTPUT_SCALE_CHANGED`, update the numerator and denominator instead.
Redraw after either event. Pointer events already use logical coordinates.
At 125%, a 40×40 window covers 50×50 output pixels and normally uses
an 80×80 backing image. The helper chooses 1x at unity and prefers 2x
above unity, falling back to 1x at resource limits. Use `x12_present_scaled`
directly for a custom ratio.

Rust exposes the same operations as `Client::prepare_surface` and
`Client::present_surface`. These calls are synchronous. Drain batch replies
first. The connection supports one image at a time. Reallocation drops
the previous image before allocating its replacement, so a failed allocation
can leave no image. The previous window snapshot remains on screen.
