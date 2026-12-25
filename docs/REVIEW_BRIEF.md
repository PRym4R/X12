# X12 Draft 0.1 — independent architecture review request

Please evaluate the direction and sequencing of this project. Treat this
brief as a developer report. You have no source code unless supplied
separately. Distinguish observed behavior, design goals and assumptions.

## Goal and constraints

X12 is an independent project inspired by a historical X.org wishlist.
The intended first public deliverable is a documented, buildable Linux
display server, wire protocol, Rust client with C ABI and repeatable
interoperability tests that another maintainer can take over. The initial
development budget is about one month. A successor to X11 is a long-term
ambition. There is no X11 wire or ABI compatibility requirement.

The server owns the display and input. Applications are clients. Require
one protocol for local and remote clients, a complete CPU raster path,
optional acceleration and replaceable window management. X11, Wayland and
a GPU are not required to run the prototype. Desktop environments, widgets,
toolkit ports and a compatibility bridge are outside the first release.

## Implemented and tested scope

- Rust workspace. Linux x86-64 guest under QEMU. Headless operation over
  stdio or Unix sockets. A separate demo mode uses a Linux framebuffer,
  input devices and child processes inside a diskless VM. The graphical
  demo and the multi-client socket listener are separate entry points.
- One 640 x 400 logical display. Coordinates and dimensions are unsigned
  32-bit integers. Windows must fit entirely on screen. The Unix listener
  admits eight sessions. Each owns up to 16 windows and one mutable image
  up to 1024 x 1024. IDs are local to a connection. Disconnect frees them.
- Big-endian stream, 28-byte header, 65536-byte maximum frame including
  header, 64-bit increasing request sequence and monotonic nanoseconds.
  Setup returns namespace ID and three limits. No extension negotiation.
  Requests can be pipelined. Each gets an ordered reply or error. Sync
  acknowledges processing, with no guarantee about scanout.
- Core opcodes 0 through 12 in order: Setup, Sync, CreateImage, Fill,
  ReadPixel, DestroyImage, GetDisplay, CreateWindow, Present, DestroyWindow,
  ReadRegion, SelectInput and two-color full-image bitmap replacement.
  Present copies an opaque RGB image into a window. The client can reuse
  the source immediately. ReadRegion composites only the caller's layers.
  A 1024 x 1024 one-bit bitmap needs 131072 bytes before headers, so the
  upload operation cannot cover every legal image size. No general RGB
  rectangle upload, damage protocol, compression or shared buffers.
- The Rust library flushes and waits for each reply. It queues up to 256
  intervening input events and expects 12-byte event payloads. Server
  input delivery can drop events when an outgoing queue fills.
- SelectInput includes title height and a controls bit. A resize event
  proposes a size. Present with a matching image commits it. In the
  trusted local input harness, wm none bypasses title and corner handling,
  focuses the clicked window and leaves stacking unchanged. wm 0 selects
  built-in policy. External managers are operator-launched child processes.
- XWM1 through XWM5 are private manager interface experiments. They cover
  different subsets of presses, placement, title actions and layouts.
  A manager reply has a 250 ms read deadline. The display lock is released
  during IPC. Slow decisions can still delay input or placement.
  XWM5 sees ordered generation IDs for visible, presented, resize-enabled,
  non-maximized windows. One outstanding resize can stall the next layout.
  The dwm example reuses tile and nexttiled from dwm 6.5. It omits the
  original Xlib event loop, tags, bar and key bindings.
- A separate trusted QEMU decorator receives minimized window pixels,
  supplies graphics, key bindings and geometry settings. The server still
  implements gestures, movement bounds, maximize/restore transitions and
  legacy controls. The decorator runs under the server account.
- The last reported run passed 18 Rust tests, seven integration suites
  and a QEMU focus, manager switching and resize scenario. Two clients
  survived attaching, replacing and detaching management. No throughput,
  latency, memory-pressure or real-hardware benchmark is claimed.
- A ten-request raster sequence produced matching replies apart from
  timestamps locally and over SSH to separate fresh servers. A remote
  client sharing a running display with a local client remains unverified.
  There is no native network listener, application authentication,
  revocable permission system or session resumption.

## Current order and proposed acceptance tests

1. Finish separating policy. Have two managers choose different placement,
   drag and restore behavior without changing the server. Reject stale and
   out-of-bounds decisions. A stalled manager must not block unrelated drawing.
2. Remove title and controls from the core input subscription. Demonstrate
   a client receiving input across its entire surface with zero decoration
   knowledge. Specify migration or explicit rejection for Draft 0.1.
3. Negotiate versions, limits, event sizes and optional capabilities.
   Test an older client against a newer server and the reverse, including
   unknown optional messages and incompatible required features.
4. Use a protected tunnel to the same live display. Run local and remote
   clients concurrently. Compare pixels, errors and input routing. Cut the
   tunnel and verify the surviving client's resources and input still work.
5. Pipeline library calls, define authorization and revocation, and measure
   latency, CPU, bytes and event loss under load. Keep access private until
   permissions and isolation have been tested.
6. Publish only after selecting code and documentation licenses, recording
   dependencies, rebuilding independently and reproducing the tests.

## Questions for the reviewer

1. With limited time, which three changes would you do next, in order?
   Which planned work would you defer or delete?
2. Is another manager interface justified before testing a real remote
   application? Compare the failure modes of both development orders.
3. Which wire decisions would be hardest to reverse? Address coordinates,
   image transfer, reply frequency, event evolution and session lifetime.
4. Where can one slow client, manager or decorator block another? What
   minimum trust boundary is needed before sharing a display remotely?
5. Propose one reproducible falsification test per major concern. Label
   findings that require code inspection or measurements. Avoid a single
   percentage-complete estimate.
