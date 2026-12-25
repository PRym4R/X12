# First release and maintainer handoff

## Architecture checklist

See the [architecture audit](ARCHITECTURE_AUDIT.md) for the starting point.
A checked subtask only covers the named behavior.

The first release targets independent handoff. Checkmarks describe tested
behavior in the prototype. The GUI demo and socket listener remain separate.
The [source preview](../RELEASE.md) is prepared for handoff. External
publication and verification on a second Linux installation remain pending.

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

## Longer-term goals

- [ ] Optional GPU acceleration.
- [ ] X11 compatibility outside the core protocol.
- [ ] Toolkit ports and production desktop integration.
- [ ] Mobile support.
