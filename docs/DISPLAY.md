# Display and input on Linux

[Back to X12](../README.md) · [First window](QUICKSTART.md) · [Clients and sessions](SESSIONS.md)

Start with [scaling](#single-output-scaling) on a virtual display. For physical
output, use an idle disposable VM. Both [DRM/KMS](#optional-drmkms-output-linux-x86-64)
and the [framebuffer](#standalone-framebuffer-preview) take over the guest
display. Read the precautions for your chosen backend before starting it.

Run commands from the repository root. Build the default debug tools with
`cargo build --workspace --locked --offline`. The DRM/KMS section adds a
separate build step for the server.

## Single-output scaling

Set the initial output ratio when starting the server. The default is 1/1.
For example, run this after building the debug server:

```sh
X12_OUTPUT_SCALE=5/4 target/debug/x12-server --listen /tmp/x12-scaled --input-stdin
```

Use a new directory. From another terminal run
`target/debug/x12-info /tmp/x12-scaled/display.sock`. The virtual
640x400 output reports a 512x320 logical desktop. The same setting works
with standalone fbdev and KMS. The bundled panel demo stays fixed.
See [scaled presentation](../protocol/draft-0.2.md#single-output-scaling-core-2124)
for client calls. Scaled output uses nearest-neighbor sampling and tracks
[damage in buffer pixels](../protocol/draft-0.2.md#buffer-damage-core-25-and-26).

Type `scale 3/2` in the server terminal with `--input-stdin` to switch
to 150%, then `scale 1/1` to restore 100%. Standalone KMS and fbdev
accept these commands from a redirected operator pipe when started with
`X12_SCALE_STDIN=1`. Keep the pipe open for subsequent changes.
Ordinary application connections have no command to change output scale.

Negotiate `X12_CAP_SCALE | X12_CAP_LIVE_SCALE`, query `x12_get_output`
after setup and handle `X12_OUTPUT_SCALE_CHANGED`. Existing snapshots
remain visible where they intersect the new desktop. A client may redraw
at the new density with a scaled presentation. Windows outside the smaller
viewport stay at their logical positions. Multi-output routing is pending.
The [client surface helpers](QUICKSTART.md#integer-density-surfaces)
select a 1x or 2x backing image for a logical window.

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

Each KMS connection defaults to two outstanding asynchronous submissions
across its windows. Negotiate `X12_CAP_KMS_PRESENT | X12_CAP_QUEUE_DEPTH`
and call `x12_set_queue_depth(client, requested, &granted)` while idle.
The server grants one to four slots. A presented or dropped event frees
a slot. Buffer release alone only permits reuse of the source image.
This setting leaves the two DRM buffers and single active flip unchanged.

**Optional PRIME backend test.** Run only over SSH in an idle disposable
Linux VM with QEMU `-vga none -device virtio-vga`, a single active connector
on `/dev/dri/card0` and an 800×600 mode. Stop the server first. This test
takes DRM master and changes the guest display for about nine seconds.

```sh
mkdir -p target
cc -Wall -Wextra -Werror tests/prime.c $(pkg-config --cflags --libs libdrm) -o target/prime
target/prime --disposable-vm
```

The [probe](../tests/prime.c) fills two linear buffers on a separate DRM
file description using the CPU. The KMS backend imports each DMA-BUF
and flips it without copying pixels into a compositor buffer. Expect
two four-color patterns, a solid blue screen and the original console.
The test checks active framebuffer IDs and restoration. It bypasses the
X12 wire protocol. It does not measure GPU rendering or copies inside QEMU.

**End-to-end PRIME test.** In the same disposable VM, use idle tty1 and tty2
with debugfs mounted. This launches the actual X12 server and a separate
[C client](../tests/prime-client.c). Run as a user with DRM and VT access.

```sh
cargo build --locked --offline -p x12-client
cargo build --locked --offline -p x12-server --features kms
cc -Wall -Wextra -Werror -Iinclude tests/prime-client.c target/debug/libx12.a \
    $(pkg-config --cflags --libs libdrm) -lpthread -ldl -lm -o target/prime-client
python3 tests/prime-wire.py --disposable-vm
```

Run `python3 tests/prime-wire.py --disposable-vm --async` in that guest
to check [asynchronous direct scanout](../protocol/draft-0.2.md#asynchronous-direct-scanout-core-37).
The client checks presentation before retirement, active cookie rejection
and two dropped frames while tty2 is active. It waits for each release
before reusing the cookie.

Run `python3 tests/prime-wire.py --disposable-vm --retained` separately
to check [registered scanout buffers](../protocol/draft-0.2.md#retained-virtio-scanout-core-38-through-40).
The C client registers a VirtIO DMA-BUF, closes the original descriptor
and presents the same ID again after replacement. The test also forgets
an active ID and checks that registering the same storage again cannot
bypass the release requirement. This saves descriptor transfers on repeat
submissions. KMS still imports the buffer for each flip.

Add `--capture` to hold each frame for three seconds for host screenshots.
The test opens a second application, checks automatic composition and
return to direct scanout, then switches to tty2 and back. It checks
[buffer release events](../protocol/draft-0.2.md#tracked-scanout-core-33)
before the producer can reuse storage. The client supplies its own
software fallback image for overlap.

To exercise [explicit acquire fences](../protocol/draft-0.2.md#explicit-acquire-fence-core-34),
load the vgem module in the disposable VM. The test expects VirtIO on
card0 and VGEM on card1. It uses a real Linux sync_file with a test-controlled
signal to check timeout, continued service to a second client and a delayed flip.
The test frames are CPU-drawn in QEMU. Synchronization under hardware load and end-to-end zero-copy remain
unverified. See the separate [Intel EGL results](#physical-egl-validation).

```sh
modprobe vgem
python3 tests/prime-wire.py --disposable-vm --acquire
```

Run `python3 tests/prime-wire.py --disposable-vm --release` separately
to check [release fences](../protocol/draft-0.2.md#drm-release-fence-core-35)
on a VirtIO device supporting atomic KMS and DRM syncobj. The client waits
on the kernel object before reading the X12 event and verifies the exported
sync_file. The VM test uses CPU waits. GPU waits on a physical KMS release remain untested.

With both VGEM and atomic VirtIO available in the same disposable VM,
run `python3 tests/prime-wire.py --disposable-vm --combined` to exercise
[combined fences](../protocol/draft-0.2.md#combined-fences-core-36). The
client checks that an acquire timeout leaves the release object empty,
then retries and waits for retirement after switching to composition.

The test sets `X12_PRIME=virtio` only for its server. Use only with trusted
local clients. One fullscreen window at 1:1 with a software fallback is
required. Keyboard and pointer devices must be absent from the server
command line. Ordinary sessions keep the existing software path.

For the opt-in test use a root SSH session in a disposable bochs-drm
guest with debugfs mounted, card0 at 1280x800, 800x600 available, tty1
active and tty2 unused. Run `python3 tests/kms.py --disposable-vm`.
For a local client and a second client on another machine, see the
[mixed KMS and SSH test](PERFORMANCE.md#mixed-kms-and-ssh).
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
client exposes the layers below it. With a stationary cursor, the server can skip an unchanged frame unless
a pending request needs confirmation of a physical flip.

Initial scanout, VT return, window policy changes and decorated scenes can
still require a full redraw. Present still copies the image and the wire
format is unchanged. When a demo window moves, the server redraws its old
and new positions, including controls and the focused border. It scales
those regions using the same samples as a full frame. Client edits and
resize previews also use partial updates. The server tracks the last
painted decoration rectangles so cancellation removes outlines beyond
the window. The demo retains the last painted thumbnails and repaints
changed, moved or vacated slots. Updates beneath a thumbnail blend the
window layers first and then copy the overlapping part of the thumbnail.
See [measurement scope](PERFORMANCE.md#standalone-scanout-writes).

## Standalone framebuffer preview

Use an idle Linux x86-64 test VM with write access to /dev/fb0. Run these
commands over SSH or a serial console. The server overwrites the visible
framebuffer. By default it does not acquire a VT or restore the previous screen.
Keep other display servers off this device. Input is off by default and
the standalone mode has no window decorations.
The current mode must be packed BGR24 or BGRX32 with zero offsets, between
640x400 and 4096x2160. The logical desktop matches the video mode at 1/1.
Query it with `x12-info`, Rust `Client::display_info()` or C
`x12_get_display()`. The headless server and bundled QEMU demo keep
their 640x400 canvas. Physical mode dimensions stay fixed for the session.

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
The optional input state profile exposes horizontal and vertical wheel
steps. Seat authorization is pending.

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
receives Linux key codes and press, Shift, Ctrl and repeat flags.
Negotiate `X12_CAP_INPUT_STATE` alongside `X12_CAP_INPUT` and add
`X12_MASK_STATE` to the subscription to receive [key and left-button
releases, hover and scrolling](../protocol/draft-0.2.md#input-transitions).
The hello example does not subscribe to input.
Ctrl+Alt+F1 through F10 request a VT switch. Ctrl+Alt+Esc stops the server.
Switching away closes both devices and clears modifiers. On return the
server rechecks device identity and access before accepting input again.

For [UTF-8 input](../protocol/draft-0.2.md#focused-text-input), negotiate
`X12_CAP_INPUT | X12_CAP_TEXT` and select `X12_MASK_TEXT`. The built-in
provider starts in English. Alt+Space toggles English and Russian for the
display while a text window has focus. Alt+apostrophe starts an acute
accent, then E commits é. Esc or Backspace cancels. This small provider
covers printable keys, Shift and one dead key. Full IME integration,
system keymaps and Caps Lock remain open.

Read `Client::event_text()` in Rust or `x12_event_text(client, &length)`
in C after retrieving an event. The C bytes are borrowed until the next
successful event delivery or close. Use the length, not strlen. Display
preedit separately, insert only committed text and clear preedit on cancel.
The original event structure stays unchanged.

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

## VirtIO validation results

At revision `6dc4335`, both `--combined` and `--async` passed in a disposable
x86-64 guest running Void Linux kernel 6.18.66_1 under QEMU 11.2.0 (TCG).
The guest used `virtio-gpu-pci` on card0 and VGEM on card1 at 800x600.
The combined run verified acquire timeout, continued service to a second
client, retry and release. The asynchronous run verified replacement,
overlap, VT pause, two dropped submissions with the same cookie and
recovery after switching back.

The debug build failed the combined timeout check under wall-clock TCG.
For the passing run, build both Rust packages above with `--release`, link
the C client with `-O2` and `target/release/libx12.a`, and stage the release
server at the harness path `target/debug/x12-server` inside the guest.
Use QEMU's `-icount shift=2,sleep=off` for instruction-based guest time.
The harness timeouts and assertions were unchanged. These checks cover
kernel event ordering with CPU-drawn buffers. Physical GPU queue waits
and real-time performance remain unverified.

## EGL rendering probe

The optional `egl` feature builds the [import adapter](../crates/server/src/egl.c)
into the server. It requires libdrm, EGL, GLES 3 and GBM development files.
The diagnostic runs once before creating any sessions. It uses only its own
textures and exposes no client import capability. Default builds need none
of these libraries.

```sh
cargo build --locked --offline -p x12-server --features egl
timeout 30 target/debug/x12-server --egl-check --software
```

On a machine with a GBM render node, substitute `/dev/dri/renderD128` for
`--software` to exercise the import adapter. Check the reported renderer
when recording results. A software run verifies context sharing and reuse
but skips the DMA-BUF path.

The [standalone probe](../tests/egl-import.c) draws an asymmetric red and
green pattern in OpenGL ES 3, shares the source through an EGLImage, then
blits it into a separate framebuffer. It checks all 4,096 destination
pixels after rendering completes. The software run exercises EGLImage
sharing without exporting a file descriptor.

```sh
mkdir -p target
cc -Wall -Wextra -Werror tests/egl-import.c crates/server/src/egl.c \
    $(pkg-config --cflags --libs libdrm egl glesv2 gbm) -o target/egl-import
timeout 30 target/egl-import --software
```

For the DMA-BUF test, run `target/egl-import /dev/dri/renderD128` with an
accessible GBM render node. This path requires Mesa EGL image export,
explicit modifier import and a single-plane ARGB8888 or ABGR8888 texture.
It checks the exported modifier against the display's list, excludes
external-only textures, then imports the descriptor into a new EGLImage.
Unsupported configurations fail the probe. There is no software retry.

Both paths use two OpenGL ES contexts in one share group. The producer
finishes the initial draw before export. The consumer blits the image,
inserts a GL fence and flushes its commands. The producer queues a
`glWaitSync` on that fence before clearing the source to blue. The probe
reads back a blue source pixel and checks the fence status before releasing
the imported texture, image and descriptor. It then checks that the copy
still contains the original pattern.

This exercises GL command ordering within one process. A driver may
complete the blit before the wait. The probe bypasses X12 and cannot
establish whether a physical GPU waited on a KMS release fence, whether
the driver made internal copies or whether two processes can share storage.

### Format selection

The [EGL selector](../crates/server/src/egl_formats.h) takes producer offers
in preference order. Each offer specifies a DRM fourcc, a 64-bit modifier
and a plane count. The selector queries the display for formats, then checks
modifiers separately for each eligible format. It accepts explicit linear
layout (zero) only when listed. It rejects implicit layout, external-only
textures and multi-plane offers. The first compatible producer offer wins
regardless of driver enumeration order.

The selector returns no match on query errors or lists above 256 entries.
A caller can then choose another transport. The hardware probe offers only
the actual exported texture and fails on mismatch before creating the
imported EGLImage. Import and framebuffer completeness still require separate
checks. This selection is local to EGL and assigns no X12 wire fields.

The deterministic tests replace EGL queries and capture the import attributes,
including both modifier words. They run without a display or GPU.

```sh
mkdir -p target
cc -Wall -Wextra -Werror tests/egl-formats.c crates/server/src/egl.c $(pkg-config --cflags --libs libdrm egl glesv2 gbm) -o target/egl-formats
target/egl-formats
```

## Experimental EGL window composition

On Linux x86-64, build the server with `--features egl,kms` for KMS or
`--features egl` for fbdev. Set `X12_EGL_COMPOSE=/dev/dri/renderD128`
on the standalone server to use a GBM render node. For Mesa software
testing set `X12_EGL_COMPOSE=surfaceless` and `LIBGL_ALWAYS_SOFTWARE=1`.
The server logs the selected GL renderer. Leave the variable unset for
the usual CPU compositor. This option does not affect headless sessions,
the bundled demo or private client readback.

The display thread captures immutable window snapshots and pending
presentation records under the same lock, then releases the lock before
submitting GLES 3.1 compute work. The shader clips each window to the
output and blends back to front with the CPU compositor's integer rounding.
The renderer groups matching spans on consecutive rows into rectangles.
It composites only the affected regions and reads them back together
for the normal output and cursor path. Moving a window exposes both its
old and new positions. More than 64 rectangles or a pending Core 41
import use one bounding rectangle. Imported textures still need a full
GPU snapshot for later exposure and private readback. A forced refresh covers the
whole screen. Client DMA-BUF import is off by default.

The renderer caches packed window pixels in shader storage buffers, up
to 64 windows and 64 MiB per display. This budget excludes the output
and shared scratch buffers. Replacing a GPU-only frame may temporarily
require one additional window buffer to preserve the accepted frame
if the draw fails. A window outside the budget uses scratch storage. Moving or restacking a window reuses its cached pixels. Closed
windows lose their entries on the next draw. Switching to CPU composition
clears the cache.

For each damaged region, EGL skips parts of a layer covered by known
opaque cached windows. It checks up to 16 layers above and keeps up to
16 visible rectangles per intersection. More complex overlaps may draw
extra pixels. For opaque windows the renderer checks only updated spans
for transparency. Otherwise it remembers one transparent pixel and scans
the CPU snapshot again if that pixel becomes opaque. This restores
occlusion without a full upload. Hidden windows still receive cache updates. A pending
import always runs in full and cannot hide other layers during that draw.

For a cached window, Present and PresentDamage trim unchanged edges from
each affected source row. Overlapping or adjacent spans merge across
submissions before the next draw. The renderer uses `glBufferSubData` for
those spans only if the cached pixels match the recorded baseline. A
missing or skipped baseline, a resize or more than 256 pending spans
can trigger a full window upload. A new Core 41 import replaces the
whole source. Later edits can update the resulting cache entry.

In the llvmpipe regression test, a one-pixel edit to a 33 × 21 window
uploaded 4 bytes of window data instead of 2,772. This counter excludes
the output buffer, scene composition and readback. It does not measure
physical GPU bus traffic or frame time.

Output scaling, mismatched backing sizes, window controls, hidden windows
and overlays use CPU composition. Initialization failure leaves the CPU
renderer active. A draw failure replays the same snapshots on the CPU
and disables EGL composition for the rest of the process.

To test without a display device, run the following command with Mesa
and Python 3 installed. The [socket test](../tests/egl-compose.py) uses
a temporary file as the framebuffer. It checks all 256 alpha values
across two client windows, private readback and restoration on disconnect.

```sh
LIBGL_ALWAYS_SOFTWARE=1 cargo test --locked --offline -p x12-server --features egl -- compositor::
```

### Client DMA-BUF composition

[Core 41](../protocol/draft-0.2.md#egl-window-presentation-core-41) is
experimental. Use trusted local clients with a dedicated test display.
Build the server with `egl` and the desired output backend. Set both
`X12_EGL_COMPOSE=/dev/dri/renderD128` and `X12_EGL_IMPORT=linear` on the
standalone server. Leave `X12_PRIME` unset. Choose the appropriate render
node for the machine. Check the EGL linear ARGB8888 capability in `x12-info`
before trying the client.

The initial draw samples the DMA-BUF through a 2D texture. It skips CPU
mapping and upload of the client buffer. The shader also writes the full
source into a server-owned buffer. When it fits in the cache, subsequent
draws reuse this buffer after the client texture is released. The server
waits for the import shader to finish before replying. A cached window
can be replaced or closed without reading its source pixels into RAM.

The display thread reads the cached source once when the owner requests
private readback, when a partial edit needs its baseline, or before CPU
fallback clears the cache. A private read can fetch all pending windows
of the requesting session. Other sessions keep their GPU snapshots.
A window in shared scratch storage still needs an immediate CPU copy.
Until opacity is known, a GPU-only window cannot hide lower layers from
the compositor. Output patches still cross back to CPU memory. This
synchronous path has no end-to-end zero-copy or speed guarantee.

Build and run the [GBM client](../tests/egl-client.c) against a running
server, replacing the sample socket and render node paths as necessary.

```sh
cargo build --locked --offline -p x12-client
cc -Wall -Wextra -Werror -Iinclude tests/egl-client.c target/debug/libx12.a \
    $(pkg-config --cflags --libs gbm egl glesv2) -lpthread -ldl -lm -o target/egl-client
target/egl-client /path/to/display.sock /dev/dri/renderD128
```

The client fills a linear GBM allocation on the CPU by default. Set
`X12_EGL_GPU_SOURCE=1` to draw into that allocation with GLES 3 instead.
Both paths check private readback after closing the descriptor and
destroying the allocation. For CI, the Rust test binary alone accepts a sealed memfd and builds a GL texture from it. This tests
the protocol and compositor independently of DMA-BUF driver support.

```sh
X12_EGL_TEST_CLIENT="$PWD/target/egl-client" LIBGL_ALWAYS_SOFTWARE=1 \
    cargo test --locked --offline -p x12-server --features egl -- compositor::
```


### Physical EGL validation

After building the C client above, run the two-client test with an
accessible render node. The test creates its own Unix socket and writes
640×400 output to a temporary file without taking over a monitor.

```sh
X12_EGL_TEST_NODE=/dev/dri/renderD128 X12_EGL_TEST_CLIENT="$PWD/target/egl-client" \
    cargo test --release --locked --offline -p x12-server --features egl,kms egl_socket_output -- --nocapture
```

Mesa Intel HD Graphics 405 (BSW), i915, PCI 8086:22b1 passed on renderD128.
The hardware test disables the memfd fixture and runs two producers.
The first maps a linear ARGB8888 DMA-BUF with synchronized CPU writes.
The second binds the linear allocation as an EGLImage framebuffer and
draws a triangle with a per-pixel fragment shader. It calls `glFinish`
before submission as required by Core 41. The client never maps the GPU
source pixels or uploads a CPU copy of either pattern. The server samples
the imported texture. Driver-internal copies were not measured.

Each producer submits two patterns in the same allocation, verifies all
63×17 output pixels each time, exposes the lower window through a transparent
column, then checks private readback after destroying the allocation.
The parent checks the reported producer mode and restoration on disconnect.
Both modes still need the initial ordinary Present required by Core 41.
In the Intel test each producer replaced its first GPU snapshot without
a source readback. The 1071 private pixel requests for its second frame
triggered one source readback of 1071 pixels. These counts exclude the
composed output, synchronization cost and driver-internal transfers.

The llvmpipe socket test uses a smaller 8 KiB cache to exercise the
immediate snapshot of a 16 KiB import. It also checks a one-pixel edit,
replacement by ordinary Present, isolation between owners, and recovery
of the cached image during a switch to 2× software composition.

The separate [EGL probe](#egl-rendering-probe) passed on the same device
with fourcc 0x34324241, modifier 0x100000000000002, stride 256 and offset
zero. All 4096 pixels survived reimport, fenced blit and source reuse.
The probe uses a GL fence. KMS release fences, physical presentation timing
and end-to-end zero-copy require separate tests.

### Native GPU fence handoff

Build the [standalone probe](#egl-rendering-probe) and run the following
command on an accessible render node.

```sh
timeout 30 target/egl-import --native-fence /dev/dri/renderD128
```

The consumer exports an EGL native fence after reading the DMA-BUF.
A second DRM file owns a binary syncobj. The consumer imports the
sync_file into that object through a shared handle. The producer exports
the sync_file again, queues eglWaitSyncKHR, reuses the source and checks
the signaled fence and the original copy. Both contexts run in one process.

On Mesa Intel HD Graphics 405 (i915, PCI 8086:22b1) a single small blit
finished before the initial poll. With eight extra 2048×2048 blits, the
zero-time poll immediately before the wait reported pending in three of
three runs. All 4096 copied pixels matched in every run. A pending poll
cannot establish how long the GPU waited or rule out completion between
the poll and the wait. This is a correctness check, not a latency benchmark.

The single active eDP output belonged to an X11 session. The card
advertised OUT_FENCE_PTR and syncobj support, but the probing file
was not DRM master. No physical page flip was attempted. The existing
X12 direct presentation path also restricts exporters to VirtIO.
Physical acceptance still requires a dedicated KMS session or leased
output, a supported scanout buffer and a replacement commit whose
OUT_FENCE retires the old buffer before GPU reuse.
