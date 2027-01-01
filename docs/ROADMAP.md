# X12 development roadmap

## Development sequence

**In progress: hardware measurements and GPU composition (steps 19–20).** Core 36 combines
producer and release fences. Core 37 separates asynchronous scanout
completion from buffer release. Both passed the [VirtIO checks](DISPLAY.md#virtio-validation-results).
Cores 38–40 retain session-local VirtIO buffers for repeated scanout.
Core 41 adds opt-in EGL presentation. [Driver import and reuse](DISPLAY.md#physical-egl-validation)
passed on Intel HD Graphics 405. Live mode changes and single-output reconnect await physical validation. See the [design overview](DESIGN.md) for the
current data paths and [quick start](QUICKSTART.md) for a first build.

Stages describe dependencies, independently of release and wire versions.
Unchecked items are proposed work. The existing Draft 0.2 profile stays
compatible, including its 1:1 pixel mapping and synchronous upload replies.

### Active priorities

17. **Done for GPU composition.** The [SDL2 driver and test](SDL2.md#opengl-es-via-egl)
    ran upstream `testgles2` unchanged on Intel HD Graphics 405. The native-fence
    run passed with 56 retained imports, three distinct frames checked in
    file output, simulated input and clean exit. Physical presentation of
    this application and the earlier timeout with Xorg active remain open.
18. **Done for explicit DMA-BUF presentation.** The [adapted SDL Vulkan client](SDL2.md#vulkan-with-explicit-dma-buf-export)
    passed on Intel HD Graphics 405. X12 retained 23 imports and three
    sampled colors matched exactly. Simulated input and clean exit passed.
    Native X12 WSI for unmodified clients and physical scanout remain open.
19. **In progress.** [Physical KMS timing](PERFORMANCE.md#intel-hd-graphics-405-physical-results)
    passed on Intel at 1366×768. Serialized CPU, GPU and direct paths
    flipped every fourth, second and first refresh respectively. Input
    latency, missed deadlines, memory traffic and power remain open.
20. **In progress.** The [first profiled comparison](PERFORMANCE.md#first-profiled-hardware-run)
    reached 30.25 flips/s with one and two windows. Repeat the comparison,
    isolate upload and client pacing costs and retest the 60 Hz target.

### Deferred display work

Steps 9–16 remain open. Resume them after the application work or when
a real application needs one of these capabilities.

9. Change each monitor's scale at runtime without closing client windows.
10. Report all outputs, their geometry and scales to clients.
11. Support different physical resolutions on adjacent displays.
12. Allow arbitrary monitor positions in the desktop layout.
13. Support 90°, 180° and 270° output rotation.
14. Move stranded windows to a remaining display on disconnection.
15. Schedule presentation independently for different refresh rates.
16. Support hardware cursors across multiple displays.

### Earlier milestones and outstanding hardware checks

1. **Done.** Verify [GBM import, composition and reuse](DISPLAY.md#physical-egl-validation) on Intel HD Graphics 405.
2. **Done.** Explicit DMA-BUF reimport and [native fence handoff](DISPLAY.md#native-gpu-fence-handoff)
   passed. The compositor queued [physical KMS release waits](DISPLAY.md#experimental-egl-scanout)
   before reusing output pages on i915.
3. **Done.** A GLES client renders directly into a shared DMA-BUF.
   Cached sources stay on the GPU until CPU access. The opt-in EGL output
   passed seven physical KMS flips on i915 and [recovered via CPU output](DISPLAY.md#experimental-egl-scanout)
   after a controlled framebuffer rejection.
4. **Done.** The [KMS cursor sweep](DISPLAY.md#hardware-cursor) passed on i915.
   ELAN1200 touchpad motion passed. A separate physical i915 test verified
   [direct transitions](DISPLAY.md#intel-direct-scanout) and recovery across overlap.
5. **Hardware checks pending.** [Live resolution changes](DISPLAY.md#live-kms-resolution-changes)
   support the operator pipe. Inactive i915 buffer tests passed, including
   simulated failures during restoration. The built-in panel advertises only
   1366×768. Use a display with two supported modes to verify a
   physical mode round trip, retained clients and VT restoration.
6. **Hardware checks pending.** [Single-output reconnect](DISPLAY.md#single-output-kms-reconnect)
   passed simulated disconnect and retry with inactive i915 buffers.
   Verify physical unplug, offline updates and restoration on the same port.
7. **Hardware checks pending.** Support multiple simultaneous outputs. [Connector selection](DISPLAY.md#single-output-kms-reconnect)
   now targets one active port and rejects shared CRTCs. Verify selection
   and [buffered mirroring](DISPLAY.md#buffered-kms-mirroring) on two real
   displays. Four independent i915 buffers passed with simulated controllers.
   [GPU mirroring](DISPLAY.md#gpu-mirroring) passed offscreen composition
   and paired registration. Verify physical flips and release waits on both
   outputs. [Extended desktop](DISPLAY.md#extended-desktop) supports two
   equal modes side by side. Intel verified both GPU pages offscreen. Verify
   window movement on physical displays.
8. **Hardware checks pending.** [Independent panel scales](DISPLAY.md#independent-panel-scales)
   support fixed ratios on two equal physical modes. Logical input, damage
   and cross-panel drag tests passed. Intel verified both GPU pages at
   100/150% offscreen. Verify movement on two physical screens. Per-panel protocol reporting and
   live reconfiguration remain open.

Keep CPU rendering as a fallback and pixel reference. Defer further 4K
full-frame tuning until profiling identifies a user-visible bottleneck.
Without a render node, prepare hardware tests and continue independent
output work. Software runs cannot complete hardware validation.

### 1. Baseline

- [x] Software rendering, Rust and C clients, replaceable window policy,
  headless local and SSH sessions. See the architecture checklist below.
- [x] Reusable RGB upload slot with synchronous release. See the
  [measurements](PERFORMANCE.md) and [wire draft](../protocol/draft-0.2.md).

### 2. Buffer ownership and asynchronous presentation

- [x] Write a [transport-independent state machine](../protocol/presentation.md) and executable
  traces. Identify a submission by session, surface, buffer ID and frame
  serial. Keep file descriptors and fences out of these identifiers.
  Specify allocation limits, rejection, destruction and disconnect.
- [x] Deliver BufferRelease and FrameDoneHeadless for pipelined snapshot
  submissions over stdio and plain Unix sockets. See [PresentAsync](../protocol/draft-0.2.md#presentasync-core-17).
- [x] Deliver early release after snapshot and terminal KMS flip or drop
  feedback. [VM checks](../tests/kms.py) cover identical frames, VT loss,
  two pending submissions, rejection, replacement and recovery.
- [x] Test late release after direct scanout on replacement, overlap and VT pause
  in the [VirtIO test](../tests/prime-wire.py).
- [x] Add [asynchronous direct scanout](../protocol/draft-0.2.md#asynchronous-direct-scanout-core-37).
  Test acceptance, active storage and cookie conflicts, exactly one completion
  and release per frame, and uncertain flip errors with a simulated flip.
- [x] Run the VirtIO asynchronous test for replacement, VT pause, dropped
  frames and cookie reuse with real DRM callbacks.
- [x] Negotiate KMS queue depths of one to four (default two).
  Verify that a stalled reader cannot stall a second session. Define
  headless completion separately from physical display feedback.
- [x] Define [XRGB8888 and ARGB8888](../protocol/draft-0.2.md#32-bit-uploads-core-18-19-and-20)
  byte layout, straight alpha, stride and overflow checks. Compare all
  256 alpha values over streamed and reusable uploads in [shm.py](../tests/shm.py).
- [x] Capture packed C uploads independently, run exhaustive SDR blending
  in release CI and document [alpha and import layout](../protocol/buffer-layout.md).
- [x] Validate checked linear plane extents in the [reference model](../crates/wire/src/layout.rs).
- [x] Validate linear two-plane geometry against independent storage bounds.
- [x] Define [coordinate spaces](../protocol/buffer-layout.md#coordinate-transforms)
  and test fractional tile edges and inverse hit testing in the reference model.
- [x] Advertise one output scale and atomically commit buffer scale per frame.
  [Input tests](../tests/scale.py) and [KMS scanout](../tests/kms.py)
  cover a 320x200 logical surface backed by 640x400 pixels.
- [x] Support live scale changes on one output. Test adjacent logical
  hit targets, legacy snapshots, adaptive redraw and damage after a switch.
- [ ] Support output migration without changing logical hit targets.
- [x] Track [buffer damage](../protocol/draft-0.2.md#buffer-damage-core-25-and-26)
  as bounded half-open rectangles in buffer pixels on scaled outputs.
  Round transformed bounds outward, clip to output and compare against
  full repaint. Test negative origins, scale changes and a dropped frame
  followed by partial damage. Require full refresh on an unknown baseline.
- [x] [Replay the same submission traces](../tests/transport.py) on local shared memory and a
  delayed byte stream without descriptor passing. Compare pixels, errors,
  serials and ownership invariants. Split writes, delay replies and
  disconnect during upload. Check cleanup and progress of a local peer.
- [x] Run simultaneous local and SSH clients on a visible display.
  Measure p50/p95/p99 separately for submission, release and completion.
  See the [KMS and SSH test](PERFORMANCE.md#mixed-kms-and-ssh).

### 3. Existing applications and input

- [x] Implement 1x/2x surface scaling in the Rust and C clients before SDL.
  [Exercise](../tests/client.c) resize, logical clicks, density changes
  on a single output and fallback at image limits. Multi-output migration
  remains open in stage 2.
- [x] Separate physical keys from focused UTF-8 text input. Define preedit
  updates, selection offsets, commit and cancellation before exposing
  the API. Test dead keys, multibyte text and focus loss without leaking
  a pending composition into the next application. The reference provider
  supports English, Russian and acute accents. See [text events](../protocol/draft-0.2.md#focused-text-input).
- [x] Run the upstream SDL 2.32.4 testdrawchessboard source unchanged on
  [X12](SDL2.md). Check all 64 squares on fbdev, focus and Escape.
  A second SDL-only probe checks UTF-8 input, pointer coordinates, resize,
  backing density changes and shutdown. Both use a private static SDL build.
- [x] Forward real left-button and keyboard releases, held input, hover
  motion and signed wheel steps to SDL. Check focus loss and drag capture.
- [x] Support multiple SDL software windows on one connection. Verify focus,
  mixed backing densities, independent close and simultaneous fbdev output.
- [x] Transfer UTF-8 clipboard text between focused sessions and SDL processes.
- [x] [Test the source ZIP](../tests/package-install.sh) on Linux. Verify checksums,
  offline build, staged install, installed server and C client, then uninstall.

### 4a. GPU buffer transport

**Validation scope.** The scanout and synchronization checks below ran in
QEMU with VirtIO GPU and VGEM. The CPU drew the test frames. A Linux
sync_file controlled by the test simulated producer completion. Separate EGL checks used a physical Intel GPU with
file-backed output. Physical scanout, latency and end-to-end zero-copy
remain unverified. A checked item covers only its stated test.

- [x] [Snapshot a system-heap DMA-BUF](../protocol/draft-0.2.md#system-heap-dma-buf-snapshot)
  via a Unix socket. Check one linear plane, format, modifier, offset,
  stride and software fallback in [the DMA test](../tests/dma.py).
- [x] [Flip two native VirtIO GPU DMA-BUFs](../tests/prime.c) through the
  KMS backend, then return to both software buffers and restore the CRTC.
  This backend test bypasses the client protocol.
- [x] [Drive fullscreen VirtIO scanout from a separate C client](../tests/prime-wire.py)
  over the Unix socket. Verify replacement, explicit return to composition
  and disconnect. This requires an opt-in server and client.
- [x] [Track direct buffer retirement](../protocol/draft-0.2.md#tracked-scanout-core-33)
  on replacement, composition, overlap and VT release. Select a prepared
  fallback image or direct output per submission in Rust and C.
- [x] Negotiate [retained VirtIO buffers](../protocol/draft-0.2.md#retained-virtio-scanout-core-38-through-40)
  in Rust and C. Test descriptor-free resubmission after closing the original
  descriptor, ID reuse, alias rejection and late release in the guest.
- [x] Handle hardware cursor planes and preserve the latest direct frame
  across overlap without requiring a client-maintained fallback snapshot.
- [x] Verify EGLImage sharing and framebuffer blit with Mesa software rendering
  in the [standalone EGL probe](DISPLAY.md#egl-rendering-probe).
- [x] Queue a producer wait on the consumer GL fence in a second shared
  context. Verify source reuse and the preserved copy with llvmpipe.
- [x] Select an exact DRM format and modifier from producer offers and EGL
  display capabilities in the probe. [Mock queries](../tests/egl-formats.c)
  cover preference order, incompatible offers and fallback.
- [x] Build the optional server EGL import adapter and exercise shared contexts
  with `--egl-check --software`. Verify import attributes with mock EGL calls.
- [x] Compose 1:1 window snapshots through an opt-in [EGL compositor](DISPLAY.md#experimental-egl-window-composition).
  Compare clipped layers with CPU output on llvmpipe and test two Unix
  clients, alpha, private reads and disconnect using file-backed output.
- [x] Add [Core 41](../protocol/draft-0.2.md#egl-window-presentation-core-41)
  for synchronous straight-alpha ARGB8888 presentation in Rust and C.
  Exercise the wire, texture sampling, snapshot and reuse contract on
  llvmpipe with a test texture in place of DMA-BUF import.
- [x] Cache packed EGL window buffers across repaints. Check upload counts
  and output pixels on llvmpipe for moves, restacking, partial updates,
  ID reuse, Core 41 test textures and cache overflow.
- [x] Update cached EGL buffers by changed row spans. Verify byte counts,
  overlapping edits, skipped baselines and edits after a Core 41 test
  texture against the software compositor.
- [x] Compose and read back damaged EGL regions together. Verify a single
  pixel update on a 640×400 display and compare moved translucent windows
  and fragmented edits with full CPU composition.
- [x] Skip EGL composition behind opaque cached windows. Check pixel counts,
  transparency changes and fragmented overlaps against CPU output.
- [x] Restore occlusion when the last transparent pixel becomes opaque.
  Verify that each single-pixel edit uploads four bytes.
- [x] Run the [GBM client](../tests/egl-client.c) on a physical render node
  and verify real EGL import, window composition and reuse.
- [x] Run the probe on a render node with explicit DMA-BUF modifiers and
  verify all pixels after reimport.
- [x] [Render two frames directly into a linear DMA-BUF](DISPLAY.md#physical-egl-validation)
  in a separate GLES client. Compare the composed output with expected
  pixels and check reuse and disconnect on Intel HD Graphics 405.
- [x] Defer CPU snapshots of cached imported windows. Verify reuse,
  private reads, partial edits, scratch storage and software fallback.
- [x] Verify alternating GBM output pages against CPU pixels, KMS registration
  and recovery after a simulated rejection. See [EGL output](DISPLAY.md#experimental-egl-scanout).
- [x] Confirm seven physical PRIME flips against active CRTC framebuffer IDs
  on Intel HD Graphics 405 at 1366×768.
- [x] Verify physical fallback after a rejected GPU submission.
- [ ] Import GPU-exported DMA-BUFs into a rendering device without a CPU
  copy. Negotiate supported formats and modifiers and retain the buffer
  until the device finishes reading it.
- [x] [Wait for a sync_file acquire fence](../protocol/draft-0.2.md#explicit-acquire-fence-core-34)
  before VirtIO scanout. Check delayed completion, timeout, release events
  and independent client progress with VGEM.
- [x] [Publish a KMS release fence](../protocol/draft-0.2.md#drm-release-fence-core-35)
  through a client-supplied binary DRM syncobj. Verify kernel waits, sync_file
  export, replacement, composition, VT pause and disconnect in the VM.
- [x] Combine [acquire and release fences](../protocol/draft-0.2.md#combined-fences-core-36)
  in one submission through the Rust and C clients.
- [x] Run the combined VirtIO test with VGEM.
- [x] Verify EGL native fence handoff through a DRM syncobj and queued
  GPU reuse on Intel HD Graphics 405. Check pending and completed states.
- [x] Validate a physical KMS replacement OUT_FENCE with a GPU queue
  waiting before reusing retired storage on an isolated output.
- [ ] Validate EGL and Vulkan WSI separately with real clients.

### 4b. Outputs and presentation

Track multi-monitor layout, fractional scaling, VRR, color management,
HDR and direct scanout independently under [display quality](#display-quality-and-latency).
Software output work can proceed independently of GPU import.

### 5. Remote transport improvements

- [ ] Add tile deltas, compression and adaptation to measured throughput.
  Compare bytes and latency against the stage 2 stream baseline.
- [ ] Define authenticated session recovery and test stale resource IDs,
  expired sessions and full repaint after loss of the reference frame.
- [ ] Explore migration between displays with different capabilities.

### 6. Desktop integration

- [ ] Integrate an IME using the stage 3 composition contract.
- [ ] Test accessibility, drag-and-drop and revocable session permissions.
- [ ] Evaluate Qt, GTK and separate X11 and Wayland compatibility servers.

## Developer onboarding

- [x] Build the release workspace and [minimal C client](../examples/hello.c) with GNU Make.
- [x] Run a temporary headless session and generate a separate PNG with `make demo`.
- [x] Expose the offline suite as `make test`.
- [x] Stage and remove a custom prefix, compiling hello.c via pkg-config.
- [x] Publish a [quick start](QUICKSTART.md) in the tree and generate API docs with Doxygen.
- [x] Add a read-only [Linux CI workflow](../.github/workflows/linux.yml).
- [x] Verify the [first hosted Ubuntu run](https://github.com/PRym4R/X12/actions/runs/51786611147).
- [x] Time a clean checkout through `make demo`. At `6dc4335`, one run took
  32.1 seconds on Void Linux x86-64 with Rust 1.99.0 and four available CPUs.
  Timing includes the release build, C pixel check and Python snapshot.
  The toolchain was already installed and cloning was excluded.
- [x] Add [x12-info](../crates/client/src/bin/x12-info.rs) and a [contributor guide](../CONTRIBUTING.md).

## 0.2.0 goal: standalone Linux display server

Boot Linux, start the server without X11 or Wayland, then launch a client
from a second console. Its window must appear on the monitor, accept input
and disappear on disconnect. Software rasterization must work without a GPU.
This release number is independent of the existing 0.2 wire draft.

- [x] Build 0.1.0 release sources in an empty directory in the existing Debian
  guest and run tools/check.sh offline.
- [ ] Repeat on a fresh Linux installation with only documented dependencies.
- [x] Share the graphical framebuffer, input and window policy with Unix clients
  in the QEMU panel boot. [Focus tests](../tests/qemu_focus.ps1) check two
  socket clients, scanout colors, input, resizing and WM replacement.
  [Controls tests](../tests/qemu_controls.ps1) check click-through after close.
- [x] Start an ordinary Linux process with --fbdev and connect separately
  launched clients. [Scanout test](../tests/fbdev.py) verifies stacking and
  disconnect on a Debian bochs-drm framebuffer.
- [x] Opt into VT_PROCESS on an active Linux text console, suppress scanout
  while switched away, repaint on return and restore text mode on SIGTERM.
  Verified with tty1 and tty2 in the Debian guest using [fbdev.py](../tests/fbdev.py).
- [x] Support one explicitly selected relative evdev mouse with VT ownership.
  Verify click coordinates, release and no replay across VT switches with uinput.
- [x] Support one explicitly selected evdev keyboard in the VT mouse test
  profile. Merge keyboard and pointer records by monotonic timestamp.
  Exercise exclusive delivery, focus, Shift, VT switching and exit via uinput.
- [x] Run the server under a non-root UID with a controlling VT and device
  permissions. Reject changed evdev nodes and revoked access on VT return.
  See the [access fixture](DISPLAY.md#device-access-on-vt-return).
- [x] Keep clients alive on active evdev device loss. Test explicit
  [replacement](DISPLAY.md#replace-a-disconnected-input-device) of each
  virtual device while the other keeps working.
- [ ] Integrate seat authorization and live revocation. Verify console
  isolation for multiple keyboards and removal while switched away.
- [x] Add [optional DRM/KMS scanout](DISPLAY.md#optional-drmkms-output-linux-x86-64)
  for one active connector. [Test](../tests/kms.py) mode selection, scanout
  pixels, VT release, reacquisition and restoration in a bochs-drm VM.
- [x] Match standalone display geometry to the selected KMS or fbdev mode.
  Query dimensions through GetDisplay, Rust, C and x12-info. Keep the
  bundled demo and default headless geometry stable.
- [ ] Support live mode changes, connector hotplug and multiple outputs.
- [ ] Discover authorized devices automatically and verify physical hotplug.
- [x] Submit synchronized KMS flips and wait for the completion event.
- [x] Track per-row damage on standalone Present, resize, destroy and disconnect.
  Compare clipped and overlapping windows with full composition. Verify
  single-pixel changes across both KMS buffers in [kms.py](../tests/kms.py).
- [x] Recompose exposed regions during window movement, including scaled
  demo frames with title controls and borders.
- [x] Repaint decorated client edits and resize previews incrementally.
  Check cancellation, delayed decoration updates and committed resizes.
- [x] Update minimized window thumbnails incrementally. Check edits underneath,
  slot shifts on disconnect and restoration by mouse and keyboard.
- [x] Measure [CPU frame preparation](PERFORMANCE.md#cpu-frame-preparation)
  from 720p through 4K, including the 60 Hz frame budget in memory.
- [ ] Measure missed refreshes and end-to-end CPU cost on physical outputs
  at their native resolutions.
- [x] Compare shared-memory and streamed rendering [pixel for pixel](../tests/shm.py) on Linux x86-64.
- [ ] Repeat the two-console test on physical hardware.

## Architecture checklist (0.1.0)

See the [architecture audit](ARCHITECTURE_AUDIT.md) for the starting point.
A checked subtask only covers the named behavior.

The first release targets independent handoff. Checkmarks describe tested
behavior in the prototype. The 0.1.0 GUI demo and socket listener were separate.
The [source preview](../RELEASE.md) is published on GitHub.
Verification on a second Linux installation remains pending.

- [x] 0. Establish the tested foundation
  - [x] Write the [wire draft](../protocol/draft-0.1.md), implement the codec and document offline builds.
  - [x] Run headless software rendering with windows, images, rectangle fills, Present and Sync.
  - [x] Verify exact pixels, pipelined requests, limits and errors with an [independent client](../tests/conformance.py).
  - [x] Test concurrent Unix connections, private reads, disconnect cleanup and reconnects.
  - [x] Exercise the Rust client and C ABI with interleaved events and error recovery.
  - [x] Run the graphical QEMU demo and test keyboard focus, pointer input and live resizing.
  - [x] Audit the implementation against the supplied X.org wishlist.
- [x] 1. Revise the [application protocol](../protocol/draft-0.2.md)
  - [x] Accept explicit 0.2 Setup alongside legacy empty 0.1 Setup.
  - [x] Advertise limits, select feature bits and reject incompatible offers.
  - [x] Remove title height and controls from 0.2 input subscriptions.
  - [x] Exercise independent Python packets, Rust-backed C bindings and mixed clients.
  - [x] Specify signed positions, dimensions, clipping and overflow. Test boundary values.
  - [x] Define optional event evolution and test a new client against an old server.
- [x] 2. Transfer images within the frame ceiling
  - [x] Upload rectangular RGB regions. Reject malformed sizes without partial writes.
  - [x] Upload a 1024 by 1024 image in 49 strips and read back both ends of every strip.
- [x] 3. Share a live display
  - [x] Compare a ten-request stream locally and over SSH on separate instances.
  - [x] Run a local client and an SSH-tunneled client on one headless display. Compare pixels, input and errors.
  - [x] Sever the tunnel during resize and verify local input, Present and Sync.
  - [x] [Reconnect with a fresh namespace](../tests/live_display.mjs) and verify private readback.
- [x] 4. Isolate failures and manage sessions (prototype scope)
  - [x] Check session and resource ceilings, sample RSS during a stalled read and test bounded input queues.
  - [x] Test manager failure and stopped decorator IPC with concurrent display access.
  - [x] Bound the automatic layout wait for an outstanding resize. Preserve late Present compatibility.
  - [x] Disconnect Unix input sessions on event overflow and test operator disconnect and cleanup.
  - [x] Test opt-in Linux x86-64 operator approval, denial, expiry and revocation of Unix sessions.
- [x] 5. Measure performance and implement bounded asynchronous drawing
  - [x] Record [server CPU, bytes, wait phases and p99](PERFORMANCE.md) locally and through SSH.
  - [x] Set relative drawing budgets and verify a second run. Test 6400 commands through the C ABI.
  - [x] Separate bounded submission and ordered reply collection for Fill, Present and Sync.
  - [x] Test Unix readiness-based batch writes, replies and events with fragmented I/O.
  - [x] Pipeline 49 RGB strips and Sync through the C ABI. Connection setup remains synchronous.
- [x] 6. Prepare a source preview
  - [x] Package an allowlisted source tree and provide a single offline test command.
  - [x] Verify the archive in a fresh directory with an empty Cargo cache.

## Frozen experiments

No new manager revisions, decorator features or demo applications during
the protocol pass. Keep existing examples as regression fixtures.
Dynamic extension discovery, native network listeners and session
resumption are deferred.

## Implementation history

The [first raster slice](../protocol/draft-0.1.md) passes the offline checks.
Present, independent windows and tiled readback are implemented. Unix socket tests cover concurrent sessions,
private reads, interrupted requests and reconnects. The diskless demo runs two C processes with asynchronous click
and Space events. The QEMU test covers focus transfer and clearing.
Both panels now use the Rust client through the C ABI. Tests cover
interleaved events and error recovery over Unix sockets. SelectInput now works over Unix sockets with an optional stdin input
source. The built-in policy lives in crates/server/src/display/wm.rs.
[XWM1](../protocol/wm.md) delegates press decisions to a replaceable
process. Linux tests cover replacement and failure recovery. QEMU checks
docking and switching back without closing the application.
Clients can redraw in response to a resize proposal. F3 shrinks and F4
grows the focused window. See the resize handshake in the protocol draft.

XWM2 supports initial placement with fallback to client coordinates.
F5 opens a palette picker. QEMU tests cover placement with both policies.
Lower-right resize supports preview and cancellation. Panels now opt
into close requests, thumbnail minimization and maximize/restore controls.
X12 Edit supports EN/RU, selection, local clipboard, history and a persistent
note in its own boot mode. Tests use a separate temporary note disk.

XWM3 delegates title actions to DockWM. The QEMU decorator renders the
controls and previews. The server composites the cached images.
XWM5 supports automatic tiling. The [unmanaged test](../tests/unmanaged.py)
uses `wm none` to disable both built-in and external window management.

## Before public distribution

- [x] Include MIT OR Apache-2.0 terms and retain the separate dwm notice.
- [x] Exclude third-party reference trees, executables, VM images, local launch
  scripts, credentials and machine-specific paths from the release.
- [ ] Verify the published instructions in a separate directory without the
  original VM, chat history or any paid development tools.
- [x] Identify the exact tested revision, supported platforms and unstable APIs.
  Document how to report issues and how to run the tests offline.

## Display quality and latency

- [x] Double-buffer KMS scanout. Verify alternating framebuffer IDs,
  cursor-only repairs and VT restoration in a bochs-drm guest.
- [ ] Measure missed refreshes and
  input-to-presentation latency at 60, 144, 240 and 300 Hz on capable hardware.
- [ ] Expose output refresh ranges and test variable refresh rate (VRR)
  with fixed-refresh fallback and mixed-refresh monitors.
- [x] Support fractional output scale changes on one output with integer backing density.
- [ ] Extend fractional scaling to multiple outputs using the stage 2 coordinate model.
  Test adjacent outputs at 100%, 125% and 150%.
- [ ] Define color primaries, transfer functions and luminance units per
  surface. Specify an SDR default for legacy RGB clients. Add reference
  color conversions and tests for wide-gamut content and output profiles.
- [ ] Negotiate higher precision buffers and validate a 10-bit KMS path
  with gradients, clipping checks and an 8-bit fallback.
- [ ] Add HDR10 output on supported connectors. Test PQ, BT.2020, metadata
  and mixed SDR/HDR composition. Tone-map HDR to SDR for older displays,
  screenshots and remote sessions. Restore prior color state on VT release.
- [ ] Compare direct scanout and shared GPU buffers against the software
  path. Keep pixel transport available for remote clients.

## Deferred hardware investigations

- [ ] Investigate [intermittent Intel HD 405 timeouts and zero pixels](DISPLAY.md#intermittent-intel-output-errors)
  after a new output timeout on tty7 during the mirror test. See the
  [fence observations](DISPLAY.md#extended-desktop). The cause remains unknown. The latest text VT checks
  passed 6/6 render-only runs and 6/6 runs with card0 registration.
  Preserve the failing log before repeating. Record the active VT, driver
  and kernel versions, failing stage, native fence status and any i915
  reset events. Compare equivalent workloads without extra snapshot reads.

## Longer-term goals

- [ ] Optional GPU acceleration.
- [ ] X11 compatibility outside the core protocol.
- [ ] Toolkit ports and production desktop integration.
- [ ] Mobile support.
