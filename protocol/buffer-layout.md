# Buffer layout and alpha contract

## What ships today

[Draft 0.2](draft-0.2.md#32-bit-uploads-core-18-19-and-20) uses operation
18 as the explicit packed, uncompressed Upload32 encoding. An unknown
format or extra bytes are errors. Never infer encoding from payload size.
Compression or a different layout requires a negotiated operation.
Operations 19 and 20 also use packed rows. They copy pixels from a
reusable slot into an image. None of these operations imports a GPU buffer.

Metadata words are big-endian. Pixels are byte sequences independent of
host endian. Native u32 storage can be used directly only if its byte
representation matches. Do not apply network byte order to pixel data.

| Field or pixel | Logical value | Bytes in address order |
| --- | --- | --- |
| ARGB format metadata | 2 | 00 00 00 02 |
| ARGB opaque | 0xFF123456 | 56 34 12 FF |
| ARGB half opacity (128/255) | 0x80123456 | 56 34 12 80 |
| ARGB transparent | 0x00123456 | 56 34 12 00 |
| XRGB canonical | 0x00123456 | 56 34 12 00 |
| XRGB also accepted | 0xAB123456 | 56 34 12 AB |

The client stream encoder clears X. A packed shared slot may contain the
original X byte. Initialize it to zero before calling the C API. Decoders
discard X before storage and damage comparisons. Row padding is never
part of the payload. See [encoder capture](../tests/client.py) and
[raw decoder vectors](../tests/conformance.py).

The optional [system-heap snapshot](draft-0.2.md#system-heap-dma-buf-snapshot)
accepts one linear DMA-BUF plane for a synchronous CPU copy. Its format
codes explicitly fix alpha association. The server validates alignment
of both byte offset and stride before reading words.

## Proposed retained ImportBuffer contract

The [reference validator](../crates/wire/src/layout.rs) checks packed
linear extents and includes an NV12 geometry example. Retained imports
and YUV rendering have no assigned opcode.

* A descriptor includes width, height, pixel format, alpha association
  and an ordered list of planes. Each plane identifies session-local
  storage, a byte offset, byte stride and either linear layout or a
  backend namespace with a modifier. Storage IDs are opaque. Native
  handles and synchronization objects belong to the negotiated adapter.
  Format defines channel order, plane count and subsampling. A modifier
  is an opaque layout tag scoped to a backend namespace. It cannot change
  the format or imply an alpha mode. Backends without a matching tag
  representation require a negotiated descriptor extension.
* Validate the format, plane count and backend combination before mapping.
  For packed linear 32-bit pixels the exclusive end is offset +
  (height - 1) × stride + width × 4. Check every operation and compare
  against the trusted storage extent. No trailing padding is required.
  A valid range may still be unaligned. Use byte reads or require a
  separately negotiated alignment constraint before typed access.
* The NV12 example checks Y as width bytes per row for height rows and
  interleaved UV as 2 × ceil(width/2) bytes for ceil(height/2) rows.
  Resolve each plane against its own trusted storage length. Canonicalize
  aliases before comparing IDs. Within one object reject overlapping
  bounding ranges, including inter-row padding. A device can additionally
  require even dimensions or stricter alignment.
* A backend must validate its own tiling, subsampling, alignment, plane
  aliasing and access rights. Never interpret an unknown modifier as
  linear, including modifier zero in an unknown namespace. Bound storage
  charges and pending imports before accepting a handle. Reject unsupported
  combinations before ownership changes. Packed upload remains available.
* Follow [submission ownership](presentation.md) on every backend. Wait
  for producer readiness before reading. Retain storage until all readers
  finish, including device work. A socket relay transports initialized pixel
  content and lifecycle messages, never a process-local handle value.

## Alpha before scaling

XRGB is opaque. Existing ARGB uploads always use straight alpha. These
defaults apply to streamed and shared uploads alike. Imports require
explicit alpha association. Reject an absent mode rather than guessing
from a modifier or host API. Association is separate from color space. An
8-bit premultiplied SDR component must be at most A. At zero alpha all
associated components are zero. Reject invalid combinations before use.
The format name alone cannot select the association for an import.

For SDR filtering, associate each straight sample before interpolation.
In normalized units compute P = C × A. For premultiplied input use P
directly. Interpolate P and A with the same weights. Composite over an
opaque destination D as P + (1 - A) × D. Keep precision through filtering,
round to nearest at output and clamp to the channel range. Do not multiply
associated components by alpha again. Existing 1:1 straight-alpha results
must remain bit-exact. HDR and linear-light conversion need a separate
color contract.

Regression vector for the future scaler: at the midpoint of opaque red
and transparent blue, over black, the result is (128, 0, 0). Replacing
transparent blue with transparent green must not change it.

## Coordinate transforms

The [scale model](../crates/wire/src/scale.rs) uses independent positive
integer ratios for surfaces and outputs. Draft 0.2 defaults to 1:1.

* Layout and hit targets use logical units. Compute both edges of each
  half-open interval in a common output-local logical coordinate system.
* Surface allocation in buffer pixels uses ceil(logical size × surface
  scale). Stride and offset apply only to addressing the resulting pixels.
* Physical output maps each logical edge x to floor(x × output scale + 0.5).
  Subtract the mapped edges to obtain the width. Never round a tile width
  independently. At 125%, edges 0, 1, 2, 3, 4 become 0, 1, 3, 4, 5.
  Negative half ties also round toward positive infinity. Hit testing
  selects the greatest logical edge mapping at or before the physical
  pixel. Clip in output space. Damage bounds may expand outward separately.

For example, a 320 × 200 surface at 2x has 640 × 400 buffer pixels and
occupies 400 × 250 physical pixels on a 125% output. Changing output
scale leaves the logical hit targets intact.

## Verification

Run the ordinary suite with `make test`. CI also runs this release-only
check of all 16,777,216 source, destination and opacity combinations per
channel against floating-point interpolation:

```sh
cargo test --release --locked --offline -p x12-server -- --ignored --exact display::exhaustive_alpha
```

The current Linux x86-64 shared-memory reader checks size and seals before
mapping. The word reader starts at a page-aligned mapping, requires an
exact multiple of four and advances four bytes per volatile load. It
does not borrow mutable shared pixels as a Rust slice. A racing producer
can still tear colors. Volatile access supplies no synchronization.
Offset imports cannot reuse this alignment assumption.
