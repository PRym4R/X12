# Your first X12 window

Use a Linux x86-64 checkout with Rust and Cargo 1.85.1 or newer, GNU Make,
GCC, libc development headers and Python 3. On Debian 13 the build packages
are available via `apt install build-essential cargo rustc python3`.
For the full checks and documentation add `procps coreutils pkg-config doxygen`.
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
window on a test VM, read the [framebuffer precautions](../README.md#standalone-framebuffer-preview-development-branch)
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
