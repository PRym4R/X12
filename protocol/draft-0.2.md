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
| 6 | Maximum event payload in bytes | 256 with bit 4, otherwise 12 |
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
their Draft 0.1 meanings. Zero unsubscribes. Extra words or higher bits
return error 2. There is no title region or controls flag in this request.
The current server emits 12-byte events in both modes.

## Event evolution

Input events require an established session with bit 2 enabled, kind 3,
major 1 and the sequence of the last reply or error. Check the header,
sequence and negotiated payload ceiling before skipping any event.
Without bit 4, only minors 1 through 5 with exactly 12 bytes are valid.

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
