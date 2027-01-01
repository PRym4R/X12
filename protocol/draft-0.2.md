# X12 Draft 0.2 — experimental session profile

This is a delta to [Draft 0.1](draft-0.1.md). The framing revision stays
1. All header fields, sequence rules, byte order and unmentioned requests
retain their original meanings. The first frame selects one session profile.

## Setup (core 0)

An empty payload selects Draft 0.1 and its original four-word reply.
For Draft 0.2 send exactly four big-endian u32 words in this order.

| Word | Value |
| --- | --- |
| 0 | Protocol major, 0 |
| 1 | Protocol minor, 2 |
| 2 | Required feature mask |
| 3 | Optional feature mask |

Bit value 1 enables the full-image two-color bitmap operation (12).
Bit value 2 enables input subscriptions (11) on sessions with an input
port. Bit value 4 permits optional input events and trailing data on
input-capable servers. It does not enable subscriptions by itself.
Bit value 8 enables UploadRGB (13) independently of bitmap and input support.
Bit value 16 enables UploadSharedRGB (14) on eligible Unix sockets.
Bit value 32 enables BindRGB (15) and ReuseRGB (16) independently of bit 16.
Bit value 64 enables PresentAsync (17) on headless stdio and plain Unix
listeners only. Input and physical output profiles do not advertise it.
Bit value 128 enables PresentAsync with KMS page-flip feedback on the
standalone KMS listener only. Offer both bits as optional to support either.
Bit value 256 enables 32-bit uploads independently of RGB24. Combine it
with 32 to use the same reusable storage slot for both pixel widths.
Bit value 512 enables single-output scaling on standalone servers.
Bit value 1024 enables buffer damage together with bit 512.
Bit value 2048 enables SetQueueDepth together with KMS presentation (128).
Bit value 4096 subscribes to single-output scale events on event-capable
sessions. Negotiate bit 512 as well for GetOutput and scaled presentation.
Bit value 8192 enables UTF-8 text events when input (2) is also enabled.
Bit value 16384 enables input transitions, hover and wheel events with input (2).
Bit value 32768 enables the text clipboard with input (2).
Bit value 65536 enables system-heap DMA-BUF snapshots with Pixels32 (256).
Bit value 131072 enables experimental VirtIO fullscreen presentation.
Bit value 262144 enables tracked VirtIO scanout with bit 131072.
Bit value 524288 enables a Linux sync_file acquire fence with both PRIME bits.
Bit value 1048576 enables DRM syncobj release fences with both PRIME bits.
Bit value 2097152 enables combined fences with all four preceding PRIME bits.
Bit value 4194304 enables asynchronous direct scanout with PRIME and PRIME_RELEASE.
Bit value 8388608 enables retained VirtIO buffers with PRIME and PRIME_RELEASE.
Bit value 16777216 enables synchronous linear ARGB8888 EGL composition.
No feature bit grants access to another session. The server returns
the intersection of supported and requested bits. Required bits take
precedence if a bit appears in both masks. Unrequested features stay off.

A successful reply contains eight u32 words in order.

| Index | Meaning | Current value |
| --- | --- | --- |
| 0 | Namespace | Nonzero session ID |
| 1, 2 | Selected major, minor | 0, 2 |
| 3 | Frame ceiling including header | 65536 |
| 4 | Maximum image side | max(1024, display width, display height) |
| 5 | Maximum live images | 1 |
| 6 | Maximum event payload in bytes | 256 with bit 4 or 8192, otherwise 12 |
| 7 | Enabled features | Negotiated mask |

The limits are advertised server constants. Version matching is exact.
There is no automatic downgrade. A malformed nonempty Setup length
returns error 2, version mismatch returns 5, missing required features
return 6. After a rejected Setup the server ends the session without
executing later requests. Otherwise using a disabled operation returns
recoverable error 1. Invalid framing still terminates the stream.

## CreateWindow (core 7)

The five big-endian words are window ID (u32), x and y (two's complement
i32), width and height (u32). Units are logical display pixels. The origin
is the upper left, with positive x rightward and positive y downward.
Use Rust create_window_at or C x12_create_window_at for signed positions.

Each dimension must be positive and no larger than the corresponding
GetDisplay dimension. At least one pixel must intersect the display.
For display width W and height H, require x < W, y < H, x + width > 0
and y + height > 0. Evaluate edge sums in i64 before narrowing. Invalid
geometry returns error 2 without allocating a window or consuming its ID.

Present retains the complete image. Composition intersects the half-open
window rectangle with the display and requested read rectangle. A display
pixel (u, v) samples (u - x, v - y). Clicks use this same translation.
For example, a 3 by 3 window at (-2, -1) exposes its last column at
display x = 0. Clicking (0, 0) reports (2, 1). Fill, ReadPixel and
ReadRegion retain unsigned coordinates and strict bounds.

The experimental unsigned manager interfaces skip initial placement and
press IPC for clipped windows. Local input routing still works. Corner
resizing and focus overlays require full containment. A later layout may
move the window on screen. Draft 0.1 still requires full containment at
creation. See tests/conformance.py, tests/input.py and tests/client.c.

## SelectInput (core 11)

Send window ID and event mask (two u32 words). Bits 0 through 4 keep
their Draft 0.1 meanings. Mask value 64 requests focused text input and
requires feature 8192. Mask value 128 requires feature 16384.
Zero unsubscribes. Extra words, mask value 32 and
unknown mask bits return error 2. There is no title region or controls flag.

## Text clipboard

Negotiate both input (2) and clipboard (32768). Missing features return
error 1. Each display has one initially empty clipboard. The server checks
keyboard focus and accesses the clipboard under the same display lock.
Only the session owning the focused window may read or replace the text.
Other sessions, including all sessions when focus is absent, get error 4.

| Core operation | Request payload | Success payload |
| --- | --- | --- |
| 28 SetClipboard | UTF-8 text, empty to clear | Empty |
| 29 GetClipboard | Empty | Current UTF-8 text, empty if cleared |

Text occupies the entire payload, up to 16384 bytes without NUL, padding
or a length prefix. Invalid requests return error 2 without changing the
clipboard. Clients reject malformed text replies as protocol errors.
Focus changes preserve content. Disconnecting the last writer clears it.
Disconnecting a previous writer has no effect after replacement.

Any focused session, including one reached over a tunnel, can read the
text without a paste gesture. Applications should read on user request.
There is no history, rich content, change notification or host OS bridge.

## Input transitions

Negotiate 2 and 16384 and select mask 128 on each participating window.
Combine it with mask 8 for keyboard transitions, 1 for left-button
transitions and 16 for motion during a drag. Ordinary presses keep their
existing minor numbers. New events use kind 3, major 1 and the standard
three-word input payload (window, a, b).

| Minor | Rust/C kind | a | b |
| --- | --- | --- | --- |
| 6 | 14 KeyUp | Linux key code | Remaining Shift (2) and Ctrl (4) flags |
| 7 | 15 LeftUp | Local logical x | Local logical y |
| 8 | 16 Hover | Local logical x | Local logical y |
| 9 | 17 Wheel | Signed horizontal steps, positive right | Signed vertical steps, positive up |

Key presses include left and right Shift, Ctrl and Alt transitions in this
profile. A repeat carries bit 8 and requires a matching held key in the
focused window. Duplicate downs and unmatched ups are suppressed.
Focus loss, keyboard loss, VT release and removal of the keyboard or state
mask finish held keys with KeyUp and zero modifiers. Pending text is
cancelled on focus loss. A release after cancellation cannot affect the
new target. Connection loss discards state.

LeftUp returns to the press recipient with the last tracked position
clipped to the window. Drag cancellation, including mouse loss, also
ends the press. Hover and wheel target the subscribed topmost window at
the pointer without changing keyboard focus. Wheel deltas use signed
32-bit two's complement in the existing u32 fields. High-resolution
wheel fractions and other buttons are outside this profile.

## Focused text input

Negotiate 2 and 8192 and select mask 64 on each text window. Mask 8
independently requests physical keyboard events. With both masks, a
physical event precedes any text it produces. A key need not produce
text. Insert text only from commits. Never infer it from a key code.

Text events have kind 3, major 4 and the last reply sequence. The payload
starts with three big-endian u32 words (window, anchor, cursor). The rest
is valid UTF-8 with no padding or terminator. The frame length determines
the byte count. The current limit is 244 text bytes per event. Unknown
minors, invalid UTF-8, invalid offsets and excess length are protocol errors.

| Minor | Client kind | Meaning |
| --- | --- | --- |
| 1 | 11 Preedit | Replace the whole provisional string with nonempty text. Anchor and cursor are UTF-8 byte offsets on code point boundaries, including the end. Either direction is valid. |
| 2 | 12 Commit | Insert nonempty text once and clear any preedit. Both offsets are zero. |
| 3 | 13 Cancel | Discard preedit without insertion. Empty text and zero offsets. |

Preedit belongs to the focused session and window. Cancel it on focus
loss, text deselection, window destruction, keyboard loss or VT release.
The provider also cancels on a new pointer press or layout switch.
Disconnect discards composition. A new target never inherits it.
Clients must discard preedit locally on disconnect. No IME service or
surrounding-text protocol is implied by these events.

## Event evolution

Input events require an established session with bit 2 enabled, kind 3,
major 1 and the sequence of the last reply or error. Check the header,
sequence and negotiated payload ceiling before skipping any event.
Without bit 4, major 1 events require exactly 12 bytes, even if text
input raises the event ceiling. Minors 1 through 5 are the base set.
Minors 6 through 9 also require feature 16384.

With bit 4, the negotiated ceiling can range from 12 to 256 bytes.
Minors 1 through 5 retain the first three big-endian words (window, a, b).
Any trailing bytes are optional and ignored by the current client.
Minors 0x8000 through 0xffff are advisory and may carry any payload from
zero bytes to the ceiling. Unrecognized advisory events are consumed
without entering the application queue, both while waiting for replies
and while reading events directly. Other unknown minors, short core
events and invalid headers terminate client-side processing. The Rust
and C event structures still expose only the known fields.

## UploadRGB (core 13)

Requires feature mask bit 8. The request begins with five big-endian u32
words (image ID, destination x, destination y, width, height). The rest
is exactly 3 × width × height bytes. Each pixel is red, green, blue in
that order. Rows run left to right, top to bottom without padding.
A successful reply has no payload. Upload changes the mutable image only.
Present is still required to replace the displayed snapshot.

The destination is image-local and unsigned. Both dimensions must be
positive and the entire rectangle must fit. A disabled operation returns
1, a missing image returns 4 and a malformed rectangle or body returns 2.
The server checks a whole request before writing any pixel. Frames above
the 65536-byte ceiling still terminate the connection under framing rules.

After the 28-byte frame header and 20-byte prefix, at most 21829 pixels
fit per request. Rust Client::upload_rgb and C x12_upload_rgb validate
the full destination and buffer length against the current image before
sending consecutive full-width strips. A 1024 × 1024 upload uses 48 strips
of 21 rows and one of 16. Each strip has its own sequence and reply.
Earlier successful strips remain in the image if a later strip fails.
Only call Present after the complete upload succeeds.

The C buffer must remain readable for the entire synchronous call. Example
for a negotiated connection with a live image at least 2 × 1 pixels wide.

```c
const uint8_t pixels[] = {255, 0, 0, 0, 128, 255};
int status = x12_upload_rgb(client, image, 0, 0, 2, 1, pixels, sizeof pixels);
```

## VirtIO direct scanout

Negotiate bit 131072 only on a local Unix socket. The Linux x86-64 KMS
server offers this capability with `X12_PRIME=virtio`, no configured input
devices and a standalone display. Use a trusted producer and a dedicated
display. The server verifies the VirtIO exporter using procfs but cannot
prove that the producer has finished rendering or declared the layout
correctly. There is no acquire fence in this profile.

The requester must own the sole window. It must be visible at (0,0),
cover the entire output at scale 1:1 and already have a presented software
snapshot. No overlay or queued asynchronous presentation may be pending.
Eligibility is checked on submission and again by the display thread.

* **PrimeFlip (core 31)** carries seven big-endian u32 words in order:
  window, physical width, physical height, XRGB8888 (1), byte pitch,
  modifier high and modifier low. Both modifier words must be zero.
  Attach one VirtIO DMA-BUF via SCM_RIGHTS on the first byte. Use one
  linear plane at offset zero, pitch divisible by four in [4 × width,
  32768] and storage covering pitch × height. Finish producer writes
  before submission. The display thread imports the descriptor, registers
  a framebuffer and waits for a page flip without holding the display lock.
* **PrimeEnd (core 32)** carries only the window ID without a descriptor.
  It forces a full software redraw and waits for completion.

Both success replies are empty. PrimeFlip confirms the new frame reached
scanout and retires the **previous** buffer. The new storage must remain
immutable until a later successful replacement with different storage
or a successful PrimeEnd. The sender may close its fd after submission.
There are no asynchronous frame events for these operations. A failed
request or lost connection does not authorize reuse. On ambiguous failure
abandon the allocation. Use different storage for retries.

Error 1 indicates an unavailable path, unsupported exporter, format or
modifier. Error 2 indicates a bad payload, fd, size or pitch. Error 3
indicates an inactive VT or busy queue. Error 4 indicates an ineligible
window or owner. A fatal display error can terminate the session.
Direct frames bypass composition and readback. Software snapshot reads
still return the last ordinary presentation. A repaint, VT return or
disconnect restores software composition. Core 31 never requests a release event.

### Experimental i915 profile (cores 31–32)

An isolated server started with `X12_PRIME=i915` and EGL scanout accepts
the same synchronous messages from trusted clients using i915 DMA-BUFs.
The producer and server select this profile out of band. The server
offers only the base PRIME capability, with no tracked or asynchronous
extensions. The same immutability and replacement rules apply. A successful
flip updates the window snapshot from an opaque GPU copy. Private output
reads and composition after exposure therefore see the last accepted
direct frame. PrimeEnd restores composition using this snapshot.
Submit a new eligible page to return to direct scanout.

### Tracked scanout (core 33)

Negotiate both 131072 and 262144. PrimeTracked uses the PrimeFlip payload
followed by a big-endian nonzero u32 cookie and the same descriptor rules.
The cookie identifies one submission and must remain unique until its
release is consumed. Use distinct storage for successive submissions.
Resubmitting the active DMA-BUF or reusing its active cookie returns 2.
A rejection does not create a release obligation. A success reply confirms
presentation. Keep the storage immutable until the corresponding release.

PrimeRelease is an event with major 2, minor 5 and three big-endian u32
words (window, cookie, reason). The client library reports kind 18 with
a=cookie and b=reason. The display thread queues one event per retired
tracked submission on a live connection, after the corresponding operation
completes. A replacement or PrimeEnd can queue the event before its reply.

| Reason | Completion |
| --- | --- |
| 1 | Another direct buffer reached scanout |
| 2 | A composed frame replaced the buffer, including after PrimeEnd or overlap |
| 3 | The output was successfully paused for a VT switch |

No release follows a failed KMS transition. On connection loss abandon
outstanding buffers. These events do not synchronize producer GPU work.

The Rust and C `present_auto` helpers take a prepared software image of
the same dimensions as the DMA-BUF. They attempt tracked scanout on each
call. If unsupported or ineligible (1 or 4), they submit the image with
ordinary Present. A successful composed submission does not borrow the
new DMA-BUF. It still requires draining events for older submissions.
Keep a current software snapshot available for unexpected overlap. The
server cannot reconstruct the latest direct frame from the fallback image.
The next call can resume direct scanout once eligibility returns.

### Explicit acquire fence (core 34)

Negotiate 131072, 262144 and 524288 on a direct Linux x86-64 Unix socket.
PrimeAcquire uses the 32-byte PrimeTracked body and the same release event.
Attach one SCM_RIGHTS message with exactly two descriptors on the first
byte, DMA-BUF first and sync_file second. The caller owns both descriptors.
Only operations 34 through 36 accept a second descriptor. Truncated ancillary data
terminates the connection.

The trusted producer may still be writing on submission. Its fence must
cover every write to this frame. The server cannot verify that association.
The session thread waits before queueing display work. It verifies success
with SYNC_IOC_FILE_INFO. The display thread checks eligibility again.
Missing or invalid descriptors and failed fences return 2. A two-second
timeout returns 3. Neither rejection submits a flip or creates a release
event. Producer writes may still be pending after rejection. Do not retry
with an unfenced upload. On success wait for PrimeRelease before reuse.
Release remains a protocol event, with no exported release fd.

### DRM release fence (core 35)

Negotiate 131072, 262144 and 1048576. The server probes binary syncobj
support, the active primary plane's FB_ID and the CRTC OUT_FENCE_PTR.
PrimeSyncobj uses the PrimeTracked body and two SCM_RIGHTS descriptors on
the first byte, the completed DMA-BUF followed by an opaque fd for a new,
empty binary DRM syncobj. Both descriptors are borrowed. A sync_file is
not a syncobj. Missing, invalid or already populated release objects return
error 2. Use a distinct object per submission. Do not signal, reset or
share it across submissions. Producer completion is required before sending.
Core 35 does not carry an acquire fence.

Success confirms presentation. The release object remains empty while
the buffer is active. The atomic commit **replacing** this buffer produces
the output fence for the old buffer. X12 imports it into the old syncobj
before awaiting the page flip event. Wait using WAIT_FOR_SUBMIT and a
bounded timeout. A successful VT restore signals the syncobj directly
after synchronous modesetting. The usual PrimeRelease event still follows
retirement on a live connection.

Do not infer release from submission success, disconnect or an expired
wait. Abandon storage if completion is uncertain. The [wire test](../tests/prime-wire.py)
uses CPU waits and exports sync_file descriptors on VirtIO. Waiting from
a physical GPU queue remains untested.

### Combined fences (core 36)

PrimeFenced requires PRIME, PRIME_RELEASE, PRIME_ACQUIRE, PRIME_SYNCOBJ
and PRIME_FENCED (2097152) on a direct Linux x86-64 Unix connection.
Support for both individual operations alone does not enable core 36.
Use the 32-byte PrimeTracked body with a nonzero cookie. Send exactly
three borrowed descriptors in one SCM_RIGHTS message on the first byte,
in this order.

1. The DMA-BUF for scanout
2. A producer sync_file covering every write to the frame
3. A fresh, empty binary DRM syncobj for release

Only core 36 accepts a third descriptor. Excess or truncated rights
terminate the connection. Missing rights return 2 for a negotiated request.
The server applies the core 34 acquire wait before queueing work, then
uses the core 35 release path. The two-second acquire timeout returns 3.
A rejected submission creates no release event or release fence. Producer
writes can still be pending. Never fall back to an unfenced submission
while they are pending. Success confirms presentation only. Follow the
core 35 retirement rules and drain PrimeRelease before reusing storage.

### Asynchronous direct scanout (core 37)

PrimeAsync requires PRIME, PRIME_RELEASE and PRIME_ASYNC (4194304).
Use the same 32-byte body and single DMA-BUF descriptor as PrimeTracked
on a trusted local VirtIO connection. Finish all writes first. The cookie
must be nonzero and unique until both notifications have been consumed.
Wire request sequences must still increase. The display worker serializes
admission and flips. It may wait for an earlier flip before accepting a
request. The snapshot queue depth setting does not apply to direct scanout.

The empty success reply confirms acceptance before the flip attempt.
A rejection produces no events and takes no ownership. Ordinary PRIME
validation applies, including error 2 for active storage or an active
cookie, 3 for a full request queue and 4 for initial ineligibility.

After acceptance a live session gets exactly one of each event. Match
by window and cookie, since the header sequence may reflect a later reply.

* PrimeDone (kind 3, major 2, minor 6) carries three big-endian u32 words
  for window, cookie and outcome. Outcome 1 means the page flip completed.
  Outcome 2 means the worker discarded the frame before scanout because
  the VT was inactive, eligibility changed or DRM rejected the import
  or flip before commitment. The previous scanout is unaffected by a drop.
* PrimeRelease (major 2, minor 5) uses reasons 1 through 3 for a presented
  buffer. Reason 4 releases a discarded buffer that never reached scanout.

The Rust and C clients report event types 19 and 18 respectively for
PrimeDone and PrimeRelease, with the cookie in a and outcome or reason
in b. Only release authorizes reuse. A presented buffer can remain active
until another submission, composition or VT pause. Do not wait for its
release before supplying a replacement from different storage. Disconnect
or uncertain flip completion requires abandoning outstanding storage.

### Retained VirtIO scanout (core 38 through 40)

Require PRIME, PRIME_RELEASE and PRIME_RETAINED (8388608) on an opt-in
VirtIO KMS Unix socket. The capability selects one native-size linear
XRGB8888 plane at offset zero. It does not negotiate EGL import. With
older servers, use PrimeTracked if available or present a software image.

All fields are big-endian u32 words. Success replies have empty bodies.

* PrimeRegister (38) takes `id width height format pitch modifierHi modifierLo`
  and one DMA-BUF descriptor. Use format 1 and both modifier words zero.
  The server checks storage as for PrimeTracked. It retains a reference,
  so the caller can close its descriptor after success. Registration does
  not submit pixels. Nonzero IDs belong to this connection. Each connection
  can register four names and 64 MiB total, charging the full exported
  allocation for each name, including aliases.
* PrimePresent (39) takes `window id cookie` without descriptors. Finish
  writing before submission. The reply, scene requirements, active storage
  and cookie conflicts, and PrimeRelease events follow PrimeTracked.
  Only release allows another write. Submit again by ID after release.
* PrimeForget (40) takes `id` without descriptors. It removes the name
  and returns the registration budget immediately. An active scanout holds
  its own reference. Forgetting or rebinding the name never implies release,
  ends scanout or overrides alias checks. Match releases by window and
  cookie independently of ID reuse.

Error 1 covers missing capabilities or unsupported layouts. Error 2 covers
malformed bodies, zero IDs, duplicate registrations, missing descriptors,
invalid dimensions or pitch, zero cookies and active conflicts. Error 3
covers registration or queue limits and descriptor duplication failure.
Error 4 covers unknown IDs or an ineligible target. Failed registration
leaves existing names unchanged. Disconnect drops registrations. Abandon
outstanding storage on disconnect or uncertain completion.

## EGL window presentation (core 41)

EglPresent requires EGL_PRESENT (16777216) on a trusted Linux x86-64
Unix socket. This optional capability selects one packed linear
DRM_FORMAT_ARGB8888 plane, modifier zero, offset zero, straight alpha,
BGRA byte order. It is independent of PRIME and DMA_SYSTEM. The server
requires explicit [EGL import configuration](../docs/DISPLAY.md#client-dma-buf-composition).
When unavailable, continue using ordinary software uploads and Present.

Send four big-endian u32 words `window width height pitch` and exactly one
DMA-BUF via SCM_RIGHTS on the first byte. Complete all producer writes
before submission. The caller must own a window with a previously presented
snapshot and matching 1:1 dimensions. The whole scene must be eligible for
EGL composition. Width and height must be positive and at most 4096 and
2160 respectively. Pitch in bytes must be divisible by four and between
4 × width and 32768 inclusive. Storage must cover pitch × height and fit
within 64 MiB. The producer is responsible for declaring the true layout.

The display worker samples the imported texture while composing the
window. The server preserves its unblended pixels for future repaints
and owner-filtered reads, including parts outside the visible output.
The session's mutable image is unchanged. A subsequent partial Present
uses the new window snapshot as its baseline. At most one submission
can wait behind the current draw per display.

An empty success reply releases the buffer after sampling. It makes no
promise about physical scanout and generates no release event. Keep
storage immutable until the reply. On disconnect, timeout or uncertain
completion abandon the storage. A recoverable error leaves the previous
snapshot in place and permits reuse.

* Error 1 covers missing support or a rejected driver import.
* Error 2 covers malformed requests, missing storage, wrong dimensions,
  pitch or storage type and short buffers.
* Error 3 covers storage limits, a busy queue, pending asynchronous
  presentation on this window or a paused VT.
* Error 4 covers missing windows, missing initial content or an ineligible scene.

## System-heap DMA-BUF snapshot

Core 30, ImportDmaSystem, is an opt-in Linux x86-64 Unix socket operation.
Set `X12_DMABUF=system` on the server for trusted local tests. The server
requires procfs to identify the system exporter. Require Pixels32 (256)
and offer DMA_SYSTEM (65536) only on direct descriptor-capable connections.
Leave it off for SSH and byte relays. The default server leaves it disabled.

Attach one readable DMA-BUF from `/dev/dma_heap/system` via SCM_RIGHTS on
the first byte. The 44-byte body uses big-endian fields in this order.

| Byte offset | Type | Meaning |
| --- | --- | --- |
| 0 | u32 | Existing session image ID |
| 4, 8 | u32 each | Width and height matching the image in pixels |
| 12 | u32 | 1 for opaque BGRX or 2 for straight BGRA |
| 16 | u32 | Plane count, exactly 1 |
| 20, 28 | u64 each | Byte offset and byte stride, both multiples of four |
| 36 | u64 | Linux DRM modifier, only explicit linear (0) |

Stride must cover a full pixel row. The checked final row end must fit
the descriptor's actual storage and the 64 MiB mapping ceiling. Only
pixels are read. Missing capabilities, unsupported formats, plane counts,
modifiers or exporters, mapping and CPU synchronization failures return
1. Missing fd, ordinary files, invalid lengths, dimensions or bounds return
2. Resource limits return 3 and unknown images return 4. As with shared RGB,
truncated ancillary data or extra descriptors terminate the connection.
On rejection the previous image survives.

Complete all producer work before sending and keep pixels stable through
the reply. The server brackets CPU reads with DMA_BUF_IOCTL_SYNC START/END
READ, drops the mapping and its descriptor, then sends an empty success
reply. This is a synchronous copy into the mutable image. Present remains
separate. No GPU fences, retained device buffers or scanout are implied.
Cache synchronization does not replace producer completion. A racing writer
can tear pixels. Keep this adapter disabled for untrusted producers.

The Rust and C helpers borrow the descriptor. If negotiation fails or the
operation returns 1, callers can use Upload32 with a CPU-readable linear
copy. Never treat tiled storage as linear or retry a failed transport.

Run `cargo build --workspace` and `python3 tests/dma.py --system-heap`
with access to the system heap to require real descriptor transfers.
The default suite exercises rejection and fallback without a heap device.

## UploadSharedRGB (core 14)

On Linux x86-64, attach one SCM_RIGHTS descriptor to the first byte of
the frame. Send only the five UploadRGB words as the payload. The descriptor
must refer to a readable ordinary shmem memfd sealed against writes,
growth and shrinkage. Huge-page memfds are unsupported.
Its entire contents starting at offset zero are the packed RGB bytes.
The server reads a private read-only mapping, converts directly into the
image and drops the mapping before replying. UploadRGB bounds, colors, success
reply and Present semantics apply unchanged. Missing descriptor or disabled
operation returns 1. Invalid length or seals return 2. Multiple descriptors
or truncated ancillary data terminate the negotiated connection.

For direct Unix connections request bit 8 and offer bit 16 as optional.
The synchronous Rust and C helpers try shared memory for uploads larger
than one frame. They stream strips if creating the sealed file fails or
the server returns 1. Transport failures are never retried. Batch uploads
always stream. For SSH and other byte relays request bit 8 alone, since
Setup only describes the server endpoint.

## Reusable RGB slot (core 15 and 16)

One slot belongs to each negotiated connection on Linux x86-64. Both
requests carry only the five UploadRGB words. BindRGB attaches one
ordinary shmem memfd as for operation 14. Populate the file and establish
a writable shared mapping before sealing with SEAL, SHRINK, GROW and
FUTURE_WRITE (mask 0x17). Its length must exactly match the RGB24 upload.
Success replaces the previous slot and uploads the first contents.
Rejected binds leave the old slot intact. Missing descriptor returns 1.

ReuseRGB takes no descriptor and uploads from the bound slot. Missing
slot returns 4 and a different byte length returns 2. Bounds, image
ownership and Present semantics follow UploadRGB. The server reads only
pixel values from the mapping. The client must finish writing before
sending either request and wait for its reply before writing again.
The reply releases the buffer for writing. Racing writes may tear that
client's colors. No separate release event is sent. Rebinding or closing
the session releases the retained mapping.

The synchronous helpers require bit 8 and prefer optional bit 32 for
multi-frame uploads. A length change triggers a new bind. If allocation
or sealing fails or BindRGB returns unsupported, the helpers fall back
to bit 16 when enabled, then to streamed RGB. Batch uploads still stream.

## 32-bit uploads (core 18, 19 and 20)

See the [byte-order vectors and alpha contract](buffer-layout.md).

Upload32 (18) takes six big-endian u32 words: image ID, destination x,
y, width, height and format. The rectangle must be nonempty and contained
in the image. Exactly width × height × 4 bytes follow in top-down rows.
The wire stride is always width × 4. Unlike the metadata, pixel words
are little-endian on all hosts. In increasing byte-address order:

| Format | Bytes | Interpretation |
| --- | --- | --- |
| 1 XRGB8888 | B G R X | Ignore X, always opaque |
| 2 ARGB8888 | B G R A | Straight alpha, 0 transparent, 255 opaque |

Bind32 (19) and Reuse32 (20) require bits 256 and 32. Send the same six
words without inline pixels. Use the BindRGB descriptor rules for 19
and no descriptor for 20. The single per-connection slot must match
the exact byte length. Format is supplied on every request. These
operations snapshot the bytes into the image and release the writer
on reply. UploadRGB bounds and errors apply. Unknown formats return 2.

Rust upload32 and C x12_upload32 accept a byte stride at least width × 4.
They check (height - 1) × stride + width × 4 for overflow and sufficient
input length. Extra bytes and row padding are never transmitted. Packed
multi-frame inputs prefer the reusable slot when negotiated. The stream
path sends complete rows in independently committed strips. Present only
after all strips succeed.

Present retains straight color and alpha. ReadPixel returns the original
RGB without alpha. ReadRegion composites only the requesting client's
windows over black. The display composites the entire stack bottom to
top. For each encoded 8-bit channel use integer division of
(source × A + destination × (255 - A) + 127) by 255. This is the SDR
software reference, without linear-light conversion. Legacy drawing,
RGB24, Fill and the initial black image are opaque. Alpha does not affect
input hit testing. Existing snapshot and release semantics still apply.

## PresentAsync (core 17)

Require bit 64 or 128. Send three big-endian u32 words: window ID, image ID and
an opaque client cookie. The u64 request sequence is the submission
serial. Cookies may be any value. Use distinct cookies for outstanding
submissions because the current client event API only exposes the payload.
Window and image checks and snapshot semantics match Present (8).
Disabled requests return 1, malformed payloads return 2, unknown resources
return 4. Errors produce no events.

The headless server commits the snapshot in request order and sends an
empty success reply followed by two kind 3 events with major 2. Each
echoes the submission sequence and the three request words. Minor 1
(BufferRelease) means the server no longer reads the source image.
Minor 2 (FrameDoneHeadless) confirms a virtual display commit only.
The server emits both before processing the next request. There is no
physical scanout timestamp or independent rendering worker in this profile.
This ordering allows pipelining image edits after a submission on the
same stream. Input subscriptions are unnecessary.

With bit 128 the default limit is two incomplete submissions per
connection, including work already sampled for a flip. At capacity it
returns error 3 without changing the scene or emitting events. Wait for
a terminal event before retrying with a new sequence. Admission checks
capacity before replacing older frames. Sync is not a presentation fence.

SetQueueDepth (core 27) requires both 128 and 2048. Send one positive
u32 requested depth. The reply contains one u32 granted depth between
one and the request, inclusive. This implementation caps the grant at
four. The limit is shared by all windows on this connection and counts
accepted asynchronous submissions awaiting terminal feedback, independent
of physical framebuffer count. Error 1 means missing features, 2 means
zero or malformed input, and 3 means submissions are still pending.
Failure preserves the previous limit and every accepted frame. Drain
terminal feedback before changing depth. Headless completion remains
snapshot completion with no KMS queue or display timing guarantee.

An accepted KMS request gets an empty success reply and minor 1 release
after the software snapshot. Exactly one terminal event follows on a
live connection. Minor 3 (Presented) confirms the DRM page-flip callback
for a scene containing this submission, even when unchanged or occluded.
It does not certify visibility of individual pixels. Minor 4 (Dropped)
means replacement by Present or PresentAsync, or window destruction,
before the compositor took its snapshot. Inactive VTs defer flips until
reacquisition. Release does not free a pending submission slot.

All KMS events use kind 3, major 2 and echo the original three words.
The event header sequence identifies the latest reply written, which
may be later than the submission. Match by cookie. The header timestamp
records server dispatch, not the hardware vblank time. A dropped event
may precede the replacement request's reply.

Use queue_present_async or x12_queue_present_async, flush the batch,
then drain one reply per request. Collect two events per successful
submission before starting another batch. Client event types 6 (release),
7 (headless), 8 (presented) and 9 (dropped)
carry window, a=image, b=cookie. Replies can interleave with feedback
from preceding submissions. The library buffers up to 256 events.
Transport loss cancels pending notifications. See the
[ownership rules](presentation.md) for future delayed completion.

## Single-output scaling (core 21–24)

All fields are big-endian u32. These operations require bit 512. Unavailable
operations return 1. Invalid scale, length or dimensions return 2.

| Operation | Request | Successful reply |
| --- | --- | --- |
| 21 GetOutput | Empty | Physical width, physical height, scale numerator, denominator |
| 22 PresentScaled | Window, image, logical width, logical height, numerator, denominator | Empty |
| 23 ReadOutput | Physical x, y, width, height | Private composited RGB words as in ReadRegion |
| 24 PresentScaledAsync | Window, image, cookie, logical width, logical height, numerator, denominator | Empty plus PresentAsync feedback |

Operation 24 additionally requires bit 64 or 128. Feedback carries only
the first three words. ReadOutput uses the same ownership filter and tile
limit as ReadRegion. It excludes the cursor and other clients.

Output and buffer ratios are independent and each must be between 1 and 4
inclusive with nonzero denominator. X12_OUTPUT_SCALE selects the single
output ratio at startup, default 1/1. GetDisplay reports logical dimensions
including the last partially covered logical pixel. Image limits continue
to use the native mode. Window geometry, resize events and pointer events
are logical. Trusted pointer input is physical. Legacy Present supplies
one buffer pixel per logical pixel. Its dimensions remain unchanged.

Experimental extended KMS sessions with X12_RIGHT_SCALE expose a single
bounding rectangle. GetDisplay reports logical bounds. GetOutput reports
the combined physical dimensions and the left ratio. The right ratio and
per-panel geometry cannot be discovered through this draft. ReadOutput
and trusted input use the appropriate local transform on each side.

With bit 4096, Setup success precedes all OutputScaleChanged events
(kind 3, major 3, minor 1). The three u32 words are reserved zero,
numerator and denominator. The event header uses the latest reply
sequence. Query GetOutput after Setup for the initial value. Equivalent
scale-only requests and rejected operator commands generate no events.
A successful physical resolution change sends the current ratio even if
unchanged. Query GetOutput again for the updated pixel dimensions. Slow consumers
are disconnected on event queue overflow. Clients without this bit
receive no output events.

The server atomically updates logical dimensions and input mapping,
cancels active drags and invalidates the entire output damage cache.
Windows retain their logical positions, sizes and source snapshots.
Clipping applies to the new viewport. A client may replace its buffer
at the new density or keep presenting at its previous density. The
notification reports configuration, not completion of a physical flip.
Use presentation feedback for submitted frames. A subsequent GetOutput
can already reflect a newer configuration.

Scaled presentation atomically validates the current or pending logical
window size and requires each buffer dimension to equal ceil(logical size
× buffer ratio). Failure leaves the previous frame and resize intact.
The retained snapshot covers the entire logical rectangle. Output
edges and pointer hits follow the [scale rules](buffer-layout.md#coordinate-transforms).
Sample the nearest buffer pixel at each destination pixel center across
the original unclipped rectangle. A 1:1 logical source uses inverse edge
mapping to agree with hit testing. ReadRegion samples on the logical grid.
This profile does not interpolate colors or support live output changes.

## Buffer damage (core 25 and 26)

Negotiate both 512 and 1024. PresentDamage (25) takes the six words of
PresentScaled followed by 1 to 64 rectangles. PresentDamageAsync (26)
uses the seven words of PresentScaledAsync followed by the same list.
It also requires a negotiated asynchronous presentation profile. Reply,
cookie, queue limits and feedback follow the corresponding full operation.
Only the window, image and cookie appear in the events.

Each rectangle is four big-endian words: signed i32 x and y, then
positive u32 width and height. The frame length determines the count.
Rectangles are half-open in **source buffer pixels** relative to the
top-left pixel. Stride, storage offsets, logical units and output pixels
do not enter the list. The same units apply to a future imported image.
Compute endpoints in i64 and intersect with the buffer. Ignore empty
intersections. Overlap and duplicates are allowed. Reject zero dimensions,
partial records, empty lists and excessive counts with error 2 before
mutating the snapshot or accepting a resize.

The baseline is the window's last accepted snapshot, independent of the
source image ID. Replace pixels inside the clipped union from the current
image. Preserve all others, even if the client changed them in the image.
First presentation, resize, different buffer dimensions or a change of
scale ratio takes the entire source as the new baseline. Callers must
initialize the entire image for these cases. A rejected submission has
no effect. Dropping an accepted submission before scanout does not roll
back its changes. Pending output damage accumulates until composition.
After loss of the baseline send a complete image again.

Map buffer damage to physical output using the same unclipped destination
edges as sampling. For a logical-size source transform the logical edges
directly. Otherwise floor the lower bound and ceil the upper bound in
the scaled destination, then clip to the output. The compositor may
repaint additional pixels from retained snapshots. Nearest-neighbor
sampling has zero filter radius and may show stair steps on translucent
edges. A future interpolating filter must expand repaint bounds by its
source support before transforming them (one source pixel for bilinear)
and filter premultiplied colors. Expansion must never copy extra source
pixels into the snapshot.

The Rust present_damage method takes an optional cookie. C callers pass
NULL for synchronous submission or a cookie pointer for queued submission.
Upload changed pixels separately before presenting. A damage list does
not reduce the bytes of a preceding full-image upload.

## Transport ordering and disconnects

Each connection carries an ordered byte stream. Request sequence numbers
must strictly increase. A duplicate or decreasing sequence ends the session.
Presentation cookies do not provide deduplication. A receiver must assemble
the complete request before applying it and validate the 64-rectangle limit
before changing presentation state. Fragment boundaries have no semantics.

If the connection breaks after submission but before acknowledgement, the
client cannot infer whether the server accepted the request. Do not replay
individual requests automatically. Start a fresh session, recreate resources
and submit a complete image before sending incremental damage.

## Migration and checks

Legacy constructors retain 0.1. Rust clients opt in via Client::open_v02
and inspect Client::capabilities. Unix C clients use x12_connect_v02
and supply an enabled-mask output pointer. Use subscribe or x12_subscribe
instead of select_input. An old server may close on a nonempty Setup.
Any explicit retry with the old profile requires a new connection.

See tests/conformance.py for independent framing and rejection cases,
tests/input.py for coexisting profiles and tests/client.c for the C ABI.

Run `python3 tests/client.py --legacy-server /path/to/x12-server` with
a separately built 0.1-only server after building target/client-test.
The test requires rejection of the extended Setup and explicitly opens a
fresh connection for the legacy raster checks. The library never retries
automatically. Extended payloads are exercised by synthetic Rust streams.
