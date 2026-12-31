# X12 architecture

X12 is an experimental display protocol and reference implementation.
The server runs on the display side. Applications are clients, whether
local or remote. The reference platform is Linux x86-64. Neither X11 nor
Wayland is required. Start with the [headless demo](QUICKSTART.md).

## Connection and ownership

The [wire draft](../protocol/draft-0.2.md) defines the binary frames,
limits and feature bits. Setup assigns a session namespace. Clients pick
resource IDs within it. Replies and errors echo the request sequence.
Events carry the last reply or error sequence emitted to that connection.
Sync confirms request processing. Display completion has separate feedback.

Unix sockets and SSH byte relays use the same request model. Negotiate
descriptor-based features only on direct Unix connections. SSH protects
the transport. Admission and resource ownership are separate server checks.
Disconnect destroys session resources. Reconnection starts a new session.

## From pixels to display

1. Create a window for interaction and an image for drawing. The current
   profile allows one mutable image per session.
2. Fill or upload pixels. Streamed uploads skip row padding. Local clients
   can negotiate shared memory. See the [pixel layout rules](../protocol/buffer-layout.md).
3. Present a snapshot. Reusing the image leaves the displayed snapshot
   intact. The [SDL2 driver](SDL2.md) uses this property to share a staging
   image between multiple windows.
4. The server composes visible snapshots. Window geometry uses logical
   coordinates, damage uses source buffer pixels and scanout uses physical
   pixels. One output supports fractional scaling and 1x/2x backing images.

| Path | Storage lifetime |
| --- | --- |
| Software upload | The server copies pixels into the mutable image. |
| [EGL presentation](../protocol/draft-0.2.md#egl-window-presentation-core-41) | The shader samples a linear ARGB8888 DMA-BUF and saves a window snapshot. The reply permits reuse. |
| System-heap DMA-BUF | A synchronous CPU snapshot reads one linear plane. |
| Asynchronous snapshot presentation | Buffer release and presentation outcome are separate [notifications](../protocol/presentation.md). |
| VirtIO direct scanout | The display retains the buffer until replacement or retirement. The producer must wait for release. |

## Experimental KMS path

The [VirtIO profile](../protocol/draft-0.2.md#virtio-direct-scanout) requires
explicit opt-in, one fullscreen window at 1:1, no configured input devices
and a presented software fallback. Direct frames bypass software readback.
When another window appears the server can show the last software snapshot.
The application supplies that snapshot and can try direct scanout again.

Core 33 tracks retirement by cookie. Core 34 waits for a producer sync_file
before queuing the flip. Core 35 publishes a release fence through a fresh
binary DRM syncobj. The latter two operations are separate. The
[VM tests](../tests/prime-wire.py) use CPU-drawn frames and kernel waits.
Physical GPU queue ordering and hardware performance remain unverified.

## Input and policy

The server enforces focus and routes input. Physical key transitions and
UTF-8 composition are separate. The focused connection may read or replace
up to 16 KiB of clipboard text. Disconnecting the last writer clears it.
Window management policy can run in a separate [manager](../protocol/wm.md).
The bundled desktop and editor are examples.

See [performance measurements](PERFORMANCE.md) for the software baseline,
the [historical audit](ARCHITECTURE_AUDIT.md) for early design issues and
the [roadmap](ROADMAP.md) for remaining work.
