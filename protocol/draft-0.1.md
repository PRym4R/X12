# X12 Draft 0.1 | Headless raster slice

Experimental framing revision 1. Each byte stream carries one session. EOF between frames ends the session and frees all resources. No
application authentication, physical display output or capability grants yet.

## Header

All integers are unsigned, big endian. No padding. Total length includes the
28-byte header and must be between 28 and 65536 bytes inclusive.

| Offset | Bytes | Meaning |
| --- | --- | --- |
| 0 | 4 | Magic and revision 58 31 32 01 |
| 4 | 4 | Total length in bytes |
| 8 | 1 | Request 0, reply 1, error 2, event 3 |
| 9 | 1 | Major opcode, core 0 |
| 10 | 2 | Minor opcode |
| 12 | 8 | Positive strictly increasing request sequence |
| 20 | 8 | Zero in requests, monotonic ns since server startup in responses |

Examples in hex, Setup followed by Sync

    58313201 0000001c 00000000 0000000000000001 0000000000000000
    58313201 0000001c 00000001 0000000000000002 0000000000000000

Send Setup first. A malformed header, truncated frame, invalid sequence,
nonzero request time, incoming non-request or invalid initial Setup ends
the session. Otherwise each request receives one ordered reply or error
echoing both opcodes and the sequence. Requests may be pipelined.

## Core messages

Each payload field is a u32. A dash means empty.

| Minor | Operation | Request | Success |
| --- | --- | --- | --- |
| 0 | Setup | - | namespace ID, max frame 65536, max image side, max images 1 |
| 1 | Sync | - | - |
| 2 | CreateImage | id, width, height | - |
| 3 | Fill | id, x, y, width, height, RGB | - |
| 4 | ReadPixel | id, x, y | RGB |
| 5 | DestroyImage | id | - |

Sync confirms earlier processing only. IDs are nonzero and local to the
session. Images start black. Pixels use 0x00RRGGBB. Coordinates start at the
top left and increase right and down. Rectangles include the origin and
exclude the far edges. Both dimensions must be positive. A fill replaces
exact pixel values. Any out-of-bounds rectangle fails without partial writes.

Errors carry one u32. Code 1 means unsupported operation (including repeated
Setup), 2 invalid arguments, 3 image count or dimension limit, 4 unknown resource.
The session remains usable after an error.

## Virtual display

The following core requests use the same header, argument encoding and errors.
GetDisplay permits discovery without changing the original Setup reply.

| Minor | Operation | Request | Success |
| --- | --- | --- | --- |
| 6 | GetDisplay | - | logical width, logical height, max windows 16, max read pixels 16377 |
| 7 | CreateWindow | id, x, y, width, height | - |
| 8 | Present | window ID, image ID | - |
| 9 | DestroyWindow | id | - |
| 10 | ReadRegion | x, y, width, height | RGB words in row-major order |

GetDisplay reports session-stable dimensions. Standalone KMS and fbdev
use the active mode in pixels. Headless and bundled demo sessions use
640 by 400. For both drafts, Setup advertises the maximum of 1024 and
the two dimensions as the image side limit. CreateImage also rejects
areas above max(1048576, display width × display height) with Limit (3).
These are separate constraints. A full-screen image fits both.

Each session reads its own layers over black. Window IDs are nonzero and unique
among live windows. An image may have the same number. Creation stacks the
new window above earlier windows. The window remains invisible until Present.
Window and read rectangles must be positive and entirely inside the display.

Present atomically replaces the window contents with an opaque copy of a
same-sized image or one matching an outstanding resize proposal. Success permits immediate image reuse. Later edits and
destruction of the source leave the copy intact. Present never changes stacking.
DestroyWindow releases its copy and reveals lower windows. IDs can be reused.
A failed operation leaves previous state intact.

ReadRegion composites the requested rectangle at processing time. Multiple
reads are independent. Keep the scene unchanged between tiles to capture a
consistent frame. The server stacks all windows in creation order. ReadRegion omits all
other sessions before compositing. No client can request unfiltered output.
Invalid geometry, duplicate window IDs and size mismatch yield error 2.
Window capacity and oversized read replies yield error 3.

## Session lifetime and transports

Standard input and output provide a single session with namespace 1. On
Unix, each accepted socket has a distinct nonzero namespace for the life
of the server. Both transports use identical frames and request semantics.
IDs in requests are relative to the connection. Image and window limits
apply per connection. Sync orders only that connection. Timestamps use
one server clock. On disconnect, even during a partial request, the server
drops that session's windows and image. Reconnection starts empty.

The prototype accepts eight simultaneous local sessions. Connections over
the limit close without Setup. A directory with mode 0700 restricts access
to the account. Processes running as that user are not authenticated separately.
Idle peers can occupy slots indefinitely. Do not expose this listener to
untrusted peers.

## Input selection and experimental window policy

Core minor 11, SelectInput, takes three u32 values (window, mask, title_rows)
and returns an empty success. The request replaces the previous selection.
The mask combines click (1), key (2) and resize (4). Zero disables input and clears any
focus on the window. Unknown bits or title_rows above the window height
give error 2. A missing window in this namespace gives error 4. Selection
defaults to zero and is discarded on destruction. Reusing an ID never
inherits focus. Selection does not imply a physical device exists.

QEMU and the optional Unix input backend deliver asynchronous kind 3 frames
on the same stream as replies. The sequence is the last reply or error sent
to that connection. Only the owning connection receives input. Already queued
events may precede the reply to a change in selection.

| Major | Minor | Event | Three u32 fields |
| --- | --- | --- | --- |
| 1 | 1 | Left press | window ID, local x, local y |
| 1 | 2 | Key press | window ID, Linux code 57 (Space) or 63 (F5), value 1 |
| 1 | 3 | Resize proposal | window ID, width, height |

The built-in policy starts with no focus. A press raises and focuses the
topmost presented window at that point if it has a nonzero mask. Otherwise
focus clears and the press never passes through to a covered window. The
first title_rows rows initiate dragging and consume the click. QEMU reserves
arrows for moving the focused window. Space reaches only the focused key
subscriber. Window destruction and disconnect clear affected focus and drag.
There are no repeat, release or text events yet.

The per-client writer queue holds 64 frames. Replies apply backpressure.
On the Unix input backend, an event that cannot be queued shuts down
that session. Reconnect and rebuild resources after EOF. The separate
QEMU demo uses pipes and can drop events when its queue is full.


### Resize handshake

Only a focused subscriber receives a proposal. The server keeps the old frame
and hit region until Present supplies an image with exactly the proposed
dimensions. That request commits pixels and size together and shifts the
window inward if needed to keep it on the display. Old-size frames are
still accepted while waiting. An unrelated size returns error 2 without
changing the window. Only one proposal can be pending per window. Clear
the resize bit with SelectInput to cancel. Destruction also cancels it.

QEMU uses F3 and F4. The stdin backend accepts shrink and grow. Steps are
32 by 20 logical pixels. Shrinking stops at 120 by 80 or the current side
if already smaller. The height must always contain the title area.

The demo reserves a 12 by 12 logical pixel region at the lower right of
resize subscribers with enough space below their title. Pressing this grip
consumes the click. An outline tracks pointer motion without modifying the
application image. The origin stays fixed and the proposed rectangle fits
the logical output. Release emits at most one resize proposal. Escape and
a successful window manager change cancel the gesture.


## Editor extensions

Core minor 12 replaces an image from a two-color bitmap. Payload starts
with three u32 values (image ID, background RGB, foreground RGB). Each
image row occupies ceil(width / 32) big-endian words. The high bit is
the leftmost pixel. Ignore unused low bits at the end of each row. The
whole request must fit a single frame. Success returns an empty reply.
The editor uses an 8 by 16 cell font rasterized at build time on the client side.

SelectInput bit 8 opts into keyboard presses and repeats in QEMU. The existing
key event carries the Linux code and a state bitfield (1 pressed, 2 Shift,
4 Ctrl, 8 repeat). The editor handles F6 locally. Escape and F2 through F4
remain reserved. Modifier transitions are tracked by the backend. Legacy
bit 2 still selects only Space and F5. Text composition and keyboard layouts
are client responsibilities in this draft.

SelectInput bit 16 combined with bit 1 requests content drags. A delivered
left press on focused content starts tracking. While held, major 1 minor 4
events carry the window ID and local x/y clamped to its edges. Tracking
stops on release, gesture cancellation, loss of focus, removing either bit,
destruction or disconnect. Title movement and resize gestures consume the
press and do not start a content drag. No separate release event is sent.

## Optional window controls

SelectInput bit 32 requests server-drawn controls in the title area.
Windows must be at least 54 pixels wide with at least 18 title rows.
The server handles these hits before consulting the external manager.
The controls and minimized previews are display overlays. Private
ReadRegion does not include overlays or minimized windows.

Close emits an event with major 1, minor 5 and words (window, 0, 0).
The client may ignore it or destroy its window. Minimize keeps the frame
and clears affected focus and gestures. Restoring raises and focuses it.
The shelf displays the 13 most recent thumbnails. F9 restores the newest.

Resize subscribers also get maximize and restore. The ordinary resize
handshake commits geometry together with the frame. While maximized,
interactive resize is disabled. Restoring requests the saved dimensions
and restores the saved origin upon Present.
