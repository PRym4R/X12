# X12

An independent experimental Linux window system inspired by [X.Org’s X12 proposal](https://www.x.org/Development/X12/),
featuring network transparency, software rendering, and replaceable window managers.

**0.1.0 source preview** · Linux x86-64 · Experimental wire drafts 0.1 and 0.2

[Release notes and maintainer handoff](RELEASE.md)

**[Quick start](docs/QUICKSTART.md)** — Run `make demo` on Linux x86-64
to exercise the C client and generate a headless landscape snapshot.

[Contributing](CONTRIBUTING.md) covers code navigation, tests and bug reports.

Original code and documentation are dual-licensed under [MIT](LICENSE-MIT)
or [Apache-2.0](LICENSE-APACHE). The dwm example retains its
[upstream notice](examples/dwm-x12/LICENSE).

[Draft 0.2](protocol/draft-0.2.md) · [Roadmap](docs/ROADMAP.md) · [Architecture audit](docs/ARCHITECTURE_AUDIT.md)

X12 explores a network-transparent window system with a software raster
baseline and replaceable desktop policy. Our first release goal is a small
system that another developer can build, test and extend independently.
Longer term, we want to explore a successor to X11.

## Single-output scaling

Set a fixed output ratio when starting the server. The default is 1/1.
For example, run this after building the debug server:

```sh
X12_OUTPUT_SCALE=5/4 target/debug/x12-server --listen /tmp/x12-scaled --input-stdin
```

Use a new directory. From another terminal run
`target/debug/x12-info /tmp/x12-scaled/display.sock`. The virtual
640x400 output reports a 512x320 logical desktop. The same setting works
with standalone fbdev and KMS. The bundled panel demo stays fixed.
See [scaled presentation](protocol/draft-0.2.md#single-output-scaling-core-2124)
for client calls. Scaled output uses nearest-neighbor sampling and tracks
[damage in buffer pixels](protocol/draft-0.2.md#buffer-damage-core-25-and-26).
Live output scale changes and multi-output routing are pending.

## Optional DRM/KMS output (Linux x86-64)

Use a disposable Linux VM with one connected, active monitor and no other
display server. The test changes the display mode. Keep an SSH session
available for recovery. The server needs an active text VT and permission
to open the primary DRM card and become DRM master. Use a native build
with a C compiler, pkg-config and libdrm development files (tested with
Debian 13 libdrm-dev 2.4.124). The default build does not link libdrm.

```sh
cargo build --locked --offline -p x12-server --features kms
cat /sys/class/tty/tty0/active
cat /sys/class/drm/card0-*/modes
# Example for active tty1 and a card advertising 800x600
target/debug/x12-server --kms target/kms-session /dev/dri/card0 800x600 --vt 1
```

Connect a separately built client from another shell with
`target/hello target/kms-session/display.sock`. Build the client with
`make` first. The optional `--mouse DEVICE --keyboard DEVICE` arguments
follow the VT number and use the same input rules as fbdev below.

The backend selects the first advertised non-interlaced mode matching
the dimensions. By default one logical pixel maps to one output pixel. It copies
software-rendered rows into the inactive one of two XRGB8888 dumb buffers.
The renderer requests a synchronized DRM page flip and waits for its
completion event before reusing the previous buffer. Updates repair
changed spans from both the current and previous frames. One flip can
be in flight. A missing completion times out after two seconds and stops
the session. Protocol Sync still confirms request processing only.
The backend restores
the saved CRTC and closes the DRM descriptor before releasing the VT.
On return it sets the mode again and redraws. SIGTERM requests normal
shutdown. Crash recovery and monitor hotplug are untested.

For the opt-in test use a root SSH session in a disposable bochs-drm
guest with debugfs mounted, card0 at 1280x800, 800x600 available, tty1
active and tty2 unused. Run `python3 tests/kms.py --disposable-vm`.
Append `--ps2` only in an idle QEMU guest with the test's i8042 paths.
Alternatively, load uinput and append `--cursor` to check alternating
framebuffer IDs and cursor-only updates with a temporary virtual mouse.
The test reads the active DRM framebuffer and checks restoration after
a VT round trip and exit. It deliberately tries an unsupported mode
and a second server, both of which should fail.

### Partial updates in standalone mode

Both KMS and fbdev compare each presented image with the window's previous
snapshot. The compositor tracks one changed interval per display row and
rebuilds each affected rectangle from all visible layers. A disconnected
client exposes the layers below it. An unchanged scene with a stationary
cursor needs no output write or page flip.

Initial scanout, VT return, window policy changes and decorated scenes can
still require a full redraw. Present still copies the image and the wire
format is unchanged. The bundled QEMU demo keeps its scaled rendering path.
See [measurement scope](docs/PERFORMANCE.md#standalone-scanout-writes).

## Standalone framebuffer preview (development branch)

Use an idle Linux x86-64 test VM with write access to /dev/fb0. Run these
commands over SSH or a serial console. The server overwrites the visible
framebuffer. By default it does not acquire a VT or restore the previous screen.
Keep other display servers off this device. Input is off by default and
the standalone mode has no window decorations.
The current mode must be packed BGR24 or BGRX32 with zero offsets, between
640x400 and 4096x2160. The logical desktop matches the video mode at 1/1.
Query it with `x12-info`, Rust `Client::display_info()` or C
`x12_get_display()`. The headless server and bundled QEMU demo keep
their 640x400 canvas. Dimensions are fixed for the life of a session.

Build from the project root and start the server in the first shell.

```sh
cargo build --workspace --offline --locked
python3 examples/snapshot.py --art target/art.h
gcc -Iinclude -Itarget examples/palette.c target/debug/libx12.a -lpthread -ldl -lm -o target/palette
target/debug/x12-server --fbdev target/live
```

In a second shell under the same account, launch a client independently.

```sh
target/palette 2 target/live/display.sock
```

Run the same command with 3 in another shell for an overlapping panel.
Ctrl+C in a client shell removes its windows. Stop the server last.
Use a fresh directory name on restart. The server leaves the private
directory and socket behind. Every process with socket access can connect.

For the independent pixel test, stop the server first and run
`python3 tests/fbdev.py --disposable-vm` on a 1280x800 BGRX32 guest.
This opt-in test reads and writes the display and is excluded from tools/check.sh.

### Optional virtual console ownership

From SSH or serial in a disposable VM, check `cat /sys/class/tty/tty0/active`.
If this prints tty1 and it is an idle text console, run
`target/debug/x12-server --fbdev target/vt-session --vt 1` with access
to that tty and framebuffer. The number must identify the active console
in automatic text mode. This experimental path assumes fb0 backs that VT.
The server pauses scanout on release, continues serving clients and redraws
on return. A mode change ends the session. Stop with SIGTERM, SIGINT or
SIGHUP to restore text mode. SIGKILL and crashes bypass normal cleanup.
This does not manage seat permissions or disable console keyboard input.
Keep the VM keyboard idle and control the test from another connection.

On the same test geometry with idle tty1 active and tty2 unused,
`python3 tests/fbdev.py --disposable-vm --vt` switches between both VTs
and checks restoration. Do not run it on a working desktop.

### Relative mouse input

In the same disposable VM, identify the mouse using
`cat /proc/bus/input/devices`. Match the mouse name to its event handler.
For example, if tty1 is active and the mouse is event1, run over SSH:

```sh
target/debug/x12-server --fbdev target/mouse-session --vt 1 --mouse /dev/input/event1
```

The server needs access to the selected evdev node. It exclusively grabs
one relative pointer while active. It closes the device before releasing
the VT and reopens the path on return. Movement and the left button work.
Devices reporting keyboard keys are rejected. Keyboard input still goes
to the text console. Do not type into the VM while this server runs.
Event loss or failed VT reacquisition can end the session.
Seat authorization and wheel scrolling are pending.

To run the automated test with a temporary virtual pointer, load the
uinput module in the disposable guest, ensure /dev/uinput is writable,
then run `python3 tests/fbdev.py --disposable-vm --vt --mouse`. This test
generates real guest input on tty1 and tty2 and requires both to be idle.

### Focused keyboard input

In a disposable guest with the same VT and mouse setup, append
`--keyboard /dev/input/eventN` using the keyboard event node identified
in `/proc/bus/input/devices`. Keep an independent SSH or serial connection
open. Use only trusted clients and test data. This mode exclusively grabs
the selected keyboard while active. Other keyboards can still type into
the underlying console. There is no seat authorization yet.

Click a window subscribed to `X12_MASK_KEYBOARD` to focus it. The client
receives Linux key codes and press, Shift, Ctrl and repeat flags. There
is no layout translation. The hello example does not subscribe to input.
Ctrl+Alt+F1 through F10 request a VT switch. Ctrl+Alt+Esc stops the server.
Switching away closes both devices and clears modifiers. On return the
server rechecks device identity and access before accepting input again.

Run `python3 tests/fbdev.py --disposable-vm --vt --mouse --keyboard` in the
uinput guest to verify focus ordering, exclusive delivery, modifier state,
VT switching, reacquisition and shutdown using virtual devices.

### Replace a disconnected input device

On Linux x86-64, an active evdev read returning ENODEV detaches just that
device. Windows and client connections stay alive. Pointer loss cancels
the current drag, and keyboard loss clears modifier state. A replacement
keyboard can type into the underlying console until grabbed. Keep it idle.

Use a trusted SSH or serial shell. Wait for the server to log
`Disconnected mouse` or `Disconnected keyboard`. Check every missing device
path against `/proc/bus/input/devices`. Prefer stable links under
`/dev/input/by-id` at startup. After checking the replacements, send
`kill -35 "$server_pid"` to the running VT server using its actual PID.
Signal 35 authorizes another attempt at **all missing configured paths**.
It is ignored while the VT is inactive. Connected devices stay pinned.
Check stderr for `Reconnected` before using the device. A failed retry
leaves that device detached and can be repeated.

This mechanism assumes trusted processes under the server UID and trusted
paths. It does not discover new paths. A device changed while the VT was
inactive still fails identity checks on return. In the disposable uinput
guest, run `python3 tests/fbdev.py --disposable-vm --hotplug` to exercise
both replacements, a missing path and continued delivery to one client.

### Device access on VT return

When standard input is the selected Linux VT, the server duplicates that
descriptor. Otherwise it opens the numbered tty. The process needs the
controlling terminal or appropriate VT permissions, framebuffer write
access and read access to each selected input device. X12 does not grant
permissions. Use a trusted session with narrowly scoped device access.

X12 holds an O_PATH reference to each input node across switches. This
reference cannot read input. On return X12 checks the filesystem, inode
and device number, then opens the verified node through /proc/self/fd with
current permissions. Replacement or denial ends the server session and
restores text mode. This checks device nodes, not physical hardware identity.
Changing permissions alone does not revoke an already open descriptor.
There is no logind seat integration yet.

In an isolated disposable guest with uinput loaded, tty1 active, tty8
unused and UID 61012 unused, run as root over SSH:

```sh
python3 tests/fbdev.py --disposable-vm --access
```

The fixture creates temporary input nodes, hands the server a controlling
VT and runs it as UID 61012 with the video group. It tests normal return,
replacement by another keyboard and revoked read permission. It requires
the debug build and writes to the guest display.

## Per-connection approval on Linux x86-64

Run `target/debug/x12-server --listen ./new-session --approve-stdin`
in a trusted terminal. The directory must be new. When a client connects,
the server prints a pending number and kernel-reported PID, UID and GID.
Type `allow 1` or `deny 1` for request 1. Use `kick 1` to disconnect an
approved session. Replace 1 with the actual number. Approval expires
after 15 seconds if no decision is made. See [operator rules](protocol/wm.md#unix-session-administration).

This mode is opt-in. Ordinary --listen and --input-stdin retain trusted
account access. The SSH test below exercises the latter mode.

## Shared display over SSH

Build the debug server with `cargo build --locked --offline -p x12-server`
in a Linux checkout with Python 3. On a second machine with Node.js 24,
OpenSSH and a verified SSH host key, run the following from this checkout.
Use an absolute guest checkout path without spaces and a trusted SSH account
with noninteractive login. SSH options go before the destination.

```sh
node tests/live_display.mjs /home/dev/X12 dev@guest
```

The [guest harness](tests/live_display.py) starts one temporary headless
server and a local Python client. The Node client sends Draft 0.2 frames
through a separate SSH process to a byte relay on the same Unix socket.
The test checks overlapping windows, private readback, input routing and
matching bounds errors. It kills the data tunnel after a resize proposal,
checks local drawing and input, then reconnects as a fresh session.
No public X12 TCP port is opened. The test uses synthetic input and a
trusted SSH account. It does not test the framebuffer demo or application
authorization. Set X12_TRACE=1 to log expected frame sequences.

## X12 Edit

A [Rust note editor](crates/editor/src/main.rs) supports English and Russian
input, mouse selection, local copy and paste, undo, redo and persistent saves. See the
[QEMU guide](tools/qemu/README.md#x12-edit) for build, launch and export.

![X12 Edit after a bilingual input test](docs/editor.png)

## Headless Rust prototype

Use Debian 13 x86-64 with Rust and Cargo 1.85.1, Python 3, GCC, libc
development headers, procps and coreutils. No external Rust crates,
graphical session or GPU are required. Run the offline suite from the root.

```sh
sh tools/check.sh
```

For individual tests use the following commands.

```sh
cargo test --locked --offline
cargo build --locked --offline
python3 tests/conformance.py
python3 tests/multiclient.py
python3 tests/input.py
python3 tests/isolation.py
python3 tests/approval.py
python3 tests/manager.py
python3 tests/dwm.py
python3 tests/unmanaged.py
python3 examples/snapshot.py
```

The Python client starts the server as a subprocess and checks exact pixel
values and error replies. The [binary draft](protocol/draft-0.1.md) describes
the implemented subset. One session owns one offscreen image at a time.
Present copies the image into any of 16 independent windows. The example
reads its layers on the 640 x 400 display in tiles and writes target/display.png.
The interactive QEMU demo uses a separate decorator. The SSH harness
shares a headless server with a local client. No native TCP listener is included.

![Three overlapping windows rendered in software](docs/display.png)

See [performance measurements and batching](docs/PERFORMANCE.md) for
local and SSH benchmarks and the Rust and C submission APIs.

## Local clients on Linux

Run `target/debug/x12-server --listen ./x12-session` in a trusted directory.
The server creates a new private directory and listens on
`./x12-session/display.sock`. Use a fresh path on each launch. Stopping
the process leaves the socket and directory behind. The multiclient test
uses a temporary directory and handles cleanup automatically. Without
arguments, the server still uses stdin and stdout.

## libX12 for Linux

The [C header](include/x12.h) exposes the Rust client as a static library.
After the debug build above, compile and run the [C smoke test](tests/client.c)
from the repository root with GCC.

```sh
gcc -Wall -Wextra -Werror -Iinclude tests/client.c target/debug/libx12.a -lpthread -ldl -lm -o target/client-test
python3 tests/client.py
```

The test starts a temporary Unix server, checks drawing and readback, and
verifies that the connection survives server errors. For an interactive example,
see [palette.c](examples/palette.c) and the [QEMU build](tools/qemu/README.md).
Its art.h is generated at build time. The API and ABI are experimental.

Use x12_connect for Unix sockets or x12_stdio for an application launched
with dedicated input and output pipes. Keep stdout free of diagnostic text
in pipe mode. Use one thread per handle. Requests wait for a reply while
queueing up to 256 intervening events. A full queue or malformed frame
fails the connection. Close it and reconnect. Positive errors leave it usable.
Use x12_select_input to subscribe each window before waiting. Without
an input source x12_next_event can wait indefinitely.

For headless tests, append --input-stdin to the --listen command.
The server operator can type press 30 40, release or space on separate
lines. Coordinates are logical display pixels. Only the server stdin
accepts these commands. Clients receive events over their Unix sockets.
See [input selection](protocol/draft-0.1.md) for masks and focus rules.

## Source layout

| Path | Contents |
| --- | --- |
| crates/client/ | Rust client and C ABI |
| include/ | Public C header |
| crates/wire/ | Binary frame codec |
| crates/server/ | Headless Rust server |
| tests/ | Independent Python protocol checks |
| protocol/ | Implemented wire draft |
| docs/ | Architecture draft and project roadmap |
| crates/editor/ | Experimental text editor for the QEMU guest |
| examples/ | Clients, decorator and window manager experiments |
| tools/ | Offline checks, source packaging and guest build |




See [Interactive QEMU demo](tools/qemu/README.md) for the diskless Linux build and mouse controls.




See [XWM1](protocol/wm.md) for experimental external window policy,
the docking manager and its failure tests.
