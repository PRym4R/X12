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
requires feature 8192. Zero unsubscribes. Extra words, mask value 32 and
unknown mask bits return error 2. There is no title region or controls flag.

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
Without bit 4, only minors 1 through 5 with exactly 12 bytes are valid
for major 1, even if text input raises the event ceiling.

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

With bit 4096, Setup success precedes all OutputScaleChanged events
(kind 3, major 3, minor 1). The three u32 words are reserved zero,
numerator and denominator. The event header uses the latest reply
sequence. Query GetOutput after Setup for the initial value. Equivalent
ratios and rejected operator commands generate no events. Slow consumers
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
