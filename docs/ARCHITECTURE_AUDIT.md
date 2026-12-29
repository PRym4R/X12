# Historical architecture audit | Draft 0.1

This audit records the starting point before the Draft 0.2 changes.
Findings, priorities and test results below refer to that snapshot.
For current behavior see the [design overview](DESIGN.md), the
[wire contract](../protocol/draft-0.2.md) and the [roadmap](ROADMAP.md).

## Decision

Keep windows, images, presentation and input routing. Stop adding desktop
features to the server while the protocol still encodes desktop policy.
The first extraction target is the title and control contract. Retain the
current applications as independent consumers and regression fixtures.

This review covers the Rust workspace, the C interface, the Linux guest and
the tests in this tree. The earlier Windows experiment and the two reference
repositories do not count toward coverage. The baseline is the supplied
72-line X12 wishlist, SHA-256
`ea94ffef3754268a0258a7e339a361a706d662d023eb20cfb8fe31370149bb8c`.
Line references below use the original blank lines. The author describes
a discussion, including alternatives. This is an engineering review, not
a claim of compliance with a published standard. The pasted text lacks
several headings. Its linked articles were outside this review.

## Highest priority findings

### 1. Window management crosses three boundaries

[SelectInput](../crates/server/src/display.rs) mixes event subscriptions
with title height and a server-controls switch. A client changing input
interest can change decorations, unhide a window or cancel a resize.
[Controller::press](../crates/server/src/manager.rs) calls control_press
before the manager can decide what to do. The server handles close,
minimize, thumbnails and maximize in [controls.rs](../crates/server/src/display/controls.rs).
[wm.rs](../crates/server/src/display/wm.rs) sets a 12-pixel grip, draws focus
and resize outlines and chooses drag behavior. [demo.rs](../crates/server/src/demo.rs)
binds function keys and arrows and starts designated applications.

XWM2 already delegates initial placement and some press decisions. Its manager
cannot enumerate existing windows, supply replacement frames for controls,
or observe a complete creation, focus and destruction lifecycle. Switching
between two press handlers proves only part of manager replacement.

The wishlist cautions against implicit rendering (33-35). Full external WM
separation comes from this project's [design notes](DESIGN.md). The source
does not forbid every server-side drawing operation.

### 2. Transport independence exists below the application API

[Frame](../crates/wire/src/lib.rs) is stream based, and the server can
consume a batch without waiting for intermediate client actions.
[Client::call](../crates/client/src/lib.rs) writes, flushes and waits for
each reply. Every Fill in [palette.c](../examples/palette.c) pays this
cost. For a synchronous client issuing N fills, network waiting alone can
approach N round trips. Event queuing does not provide concurrent requests.

A Windows batch sent over SSH reached a new headless instance in Debian.
Connecting a remote app to an already active multi-client desktop, receiving
interactive input and presenting to its display remain unverified. A new
stdio server per SSH command cannot by itself join an existing session.

### 3. Display access is not fully specified

The server scopes objects to a connection and filters ReadRegion. The local
listener creates a private directory and limits clients, but does not identify
individual applications or implement revocable grants. A manager runs with
the server account's privileges. Private IPC limits which messages reach it,
not what that process can do on the operating system. No trusted lock-screen
path is defined. Keep listeners private. Define ownership, delegation,
revocation, manager replacement and lock priority before adding shared
capture, global input or public network access.

### 4. The demo still defines the display model

The logical scene is 640 by 400. Changing a QEMU VESA mode scales that
scene. The Rust server has no output resource, hotplug event, transform
or multi-output layout. Its live backend assumes x86-64 Linux, PID 1,
a specific input record format and fbdev pixel layouts. The headless path
is valuable and should remain independently buildable.

## Wishlist coverage

Implemented means the named behavior exists in this revision. Partial
means at least one important part is missing. Open means there is no
corresponding protocol mechanism. Deferred indicates a suggestion requiring
a project decision. Rows group related lines rather than counting votes.

| Lines | Topic | Status | Evidence and gap |
| --- | --- | --- | --- |
| 11, 14 | Network transparency | Partial | Same frames work over pipes, local sockets and an SSH byte stream. No supported remote attachment path to the live guest desktop. |
| 12, 22-26 | Security, grabs, locking | Partial | Per-owner lookups and filtered readback work. No global client grab exists. Trusted interruption, session lock and access delegation have no contract. Multiple grabs were one proposal. |
| 13 | Device range | Partial | Software-only and headless operation work. No constrained-device profile, mobile input test or negotiated output scaling. |
| 15-16 | Programmable graphics, composition, framebuffer | Partial | CPU composition and fbdev output work. Present copies an opaque image. No GPU import, explicit fences, shared buffers or accelerated backend. |
| 17-20 | Efficiency and parallelism | Partial | Per-session image drawing, bounded frames and pipelining on the wire. Shared display mutex serializes composition and Present copies. One outstanding call per library handle. |
| 27-28 | Windows as endpoints, pixmaps and events | Partial | Window and image IDs are separate. One live image per connection. Window resize replaces pixels on Present. No image resize or subscriptions on images and other resources. |
| 29-32, 46 | Missing referents | Deferred | No requirements inferred from fragments whose original headings are absent. |
| 33-35 | Avoid implicit drawing | Partial | Explicit Fill, Bitmap and Present work. Focus strips, grip, shelf and control visuals remain server policy. |
| 36-38 | Major and minor opcodes | Partial | Core major zero and explicit minor field. Nonzero request majors are rejected. Major 1 events exist without discovery. |
| 39-41 | Client-assigned resource numbers | Implemented | Setup assigns a u32 namespace. Clients choose nonzero u32 IDs within each type. The eight-session limit is separate from encoding capacity. |
| 42, 47 | Sequence tracking | Implemented | Increasing u64 request sequences. Events carry the last reply or error emitted to that connection. The original design proposal referred to the last processed request. |
| 43 | Coordinate range | Partial | Unsigned u32 fields remove the short integer representation. Negative origins, off-screen placement and coordinates outside the small virtual display are unavailable. |
| 44 | Time | Partial | Reply, error and event headers carry monotonic nanoseconds. Requests require zero. Events are stamped when written, not at device acquisition. |
| 45 | Scalable cursor | Partial | The backend draws a scaled arrow. No client cursor resource, hotspot or accessible alternative. |
| 48-50, 63 | Flexible events and destination | Partial | Frames have lengths. Five event kinds start with a window ID. The client rejects any event body other than 12 bytes and unknown kinds. No general resource destination. |
| 51, 53 | Core text and UTF-8 | Partial | Font rendering stays in the client. The editor saves UTF-8. There is no wire string or atom type yet. |
| 52, 54 | Diagnostics and lengths | Implemented | Replies and errors echo both opcodes. Lengths count bytes. |
| 55-58 | Devices, keyboard state, routing | Partial | Focused delivery, local coordinates, modifiers and some repeats work. No seats, device enumeration, release stream, touch, pen, keymap or general transforms. Wide wire fields alone do not extend the backend key range. |
| 59 | Obsolete requests | Implemented | Neither CirculateWindow nor RotateProperties appears in the draft. |
| 60-62 | Screens and physical outputs | Open | GetDisplay returns constants. There is no output topology or change notification. |
| 64-66, 69 | Legacy extensions, properties, conventions | Deferred | No atom system or interoperability profile. Decide which use cases need equivalents before adopting X11 conventions. |
| 67 | Setup discovery | Open | Four words give namespace and three limits. Output limits require another request. No extension versions, input devices or render formats are advertised. |
| 68 | Empty reply | Implemented | Sync returns no payload. It confirms processing, not physical presentation. |

## Corrections needed in the draft

* [Draft 0.1](../protocol/draft-0.1.md) first lists three selection bits
  and later adds three more. Its general "no repeat" statement conflicts
  with keyboard bit 8. Publish one registry of masks, event shapes and
  backend availability. Describe key release separately from press repeat.
* The controls section gives minimum dimensions. A live test of a 3 by 2
  window with mask 32 and zero title rows succeeded. The server checks
  eligibility at drawing time. Specify whether this is accepted but inactive
  or rejected, then add a matching conformance case.
* GetDisplay reports a fixed logical surface. The draft introduction says
  there is no physical output. Scope that sentence to the headless protocol
  and distinguish it from the QEMU framebuffer backend.
* Present is an atomic update of the stored image under a lock. It does
  not imply tear-free scanout. The design's separate presentation event
  has no implementation.
* The maximum image side is 1024, but a 1024 by 1024 two-color upload
  takes 131072 bytes for pixels alone. The frame cap is 65536 bytes.
  Specify a rectangular upload path or advertise upload bounds independently.
* Clients cannot query final geometry after XWM2 placement. Adding
  configure events requires a versioning plan because the current library
  treats unfamiliar events as fatal.

## Verification record

The Rust sources used in the Debian guest matched the workspace except for
one trailing blank line in the wire crate. The following checks were rerun
against that build. No source changes were made in this review.

| Check | Result | Scope |
| --- | --- | --- |
| cargo test --locked --offline | 16 passed | Wire 4, server 6, client 1, editor 5 |
| tests/conformance.py | Passed | Pipelining, exact raster values, errors, stacking, image lifetime |
| tests/multiclient.py and tests/input.py | Passed | Namespace isolation, owner checks, reconnect, focus and subscriptions |
| tests/manager.py | Passed | Placement, switching, timeout and failure recovery |
| tests/client.py | Passed | C ABI, local socket and recovery after errors |
| Independent binary batch | Passed | Guest-local stdio and Windows to guest SSH stdio produced identical replies except timestamps |

The batch used consecutive sequence numbers 1 through 10, zero times,
and these core requests in order. One send and one collected response
stream were used for each run.

```text
Setup
CreateWindow 1 20 30 3 2
CreateImage 1 3 2
Fill 1 1 0 2 2 0x123456
Present 1 1
Sync
ReadRegion 20 30 3 2
SelectInput 1 32 0
GetDisplay
Sync
```

Each row returned black, 0x123456, 0x123456. This checks serialization
and server behavior on a short stream. It does not measure WAN performance,
test hostile clients, or exercise real hardware. The earlier interactive
QEMU tests were not rerun for this document-only review.

## Next change and acceptance criteria

1. Keep object IDs, ownership, image lifetime, atomic updates, validated
   geometry, focus enforcement and privileged action checks in the server.
   Move decoration layout, button actions, thumbnails, snap and key bindings
   to a replaceable policy component. Keep the editor and palette as tests.
2. Define a minimal undecorated profile and a separate optional management
   interface. Give the manager only scoped authority. Define loss and
   replacement of that authority. Keep the existing demo usable through
   an explicit compatibility profile during migration.
3. Prove the boundary. With no manager, two clients must still create,
   draw, present, subscribe and disconnect. No server decorations should
   appear. An ordinary client must not change a peer's geometry or input.
   Attach and remove a manager without losing images, windows or focus
   safety. A stalled manager must not block unrelated drawing.
4. Before freezing the wire, resolve extension discovery and event evolution.
   Then test the same application against one live display locally and
   over a protected remote stream. Add an asynchronous library path and
   measure round trips before optimizing shared buffers or GPU rendering.
