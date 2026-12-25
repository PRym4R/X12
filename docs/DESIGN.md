# X12 design notes for experiment 02

Draft based on the supplied X12 wishlist. This records project proposals. The
wishlist is a discussion and several headings appear absent from the paste.
The [binary draft](../protocol/draft-0.1.md) documents the Rust subset.
The earlier Windows experiment is excluded from the source preview.

## First acceptance test

Run the same drawing client locally and over the QEMU SSH tunnel. After setup
it sends create-window, create-image, draw, present and sync in one batch.
It waits once, at sync. Verify the same pixels on each host display backend
as backends become available. In the current setup only the client moves.
Sync confirms request processing. A separate presentation event reports display.

## Proposed protocol

* Setup assigns a 32-bit client namespace and advertises limits, outputs,
  extension IDs and versions. A client chooses its own 32-bit resource numbers.
  Knowing an ID never grants access.
* Use a bounded binary frame with total length in bytes, message kind,
  major and minor opcode, 64-bit sequence and monotonic server time in
  nanoseconds. Requests can specify current time with zero. Use network byte
  order and length-prefixed UTF-8 strings. Core uses major zero.
* Replies and errors echo request sequence and opcodes. Events carry the
  recipient's last processed sequence, destination window (zero if absent)
  and subject resource. Support variable payloads and typed subscriptions.
* Reject oversized frames before allocation. Limit per-client memory, queued
  output and outstanding work. Test partial reads, concatenated frames, stale
  IDs, malformed lengths and a stalled reader alongside a responsive client.
* Keep transport separate. Require an authenticated session before granting
  display access. SSH protects the tunnel but does not identify each app.
  Keep the prototype off public interfaces.

## Window and rendering model

A window is an address for interaction. An image owns pixels. Present associates
a complete image with a window. A client can prepare a replacement while the
old image stays visible. Signal release before letting the client reuse storage.
Resizing an image emits a resource event. Destroying a window drops its reference
without destroying an image still in use.

Keep software images and explicit drawing available over the network. Try
rectangle fill and image upload in a rendering extension. Keep font selection
and shaping out of core. Local shared buffers and GPU imports are optional
fast paths. Preserve ordering for dependent operations and allow independent
images to render concurrently.

## Input and desktop policy

Separate placement and decoration policy into a replaceable manager with
explicit privileges. Keep focus enforcement in the server. No client can
freeze the server. Temporary pointer capture must yield to trusted locking,
disconnect and cancellation. Test a lock request while a menu holds capture.

Model devices, seats and keyboard state in core. Use wide keycodes, variable
button and modifier sets, signed 32-bit coordinates and explicit input
transforms. Model physical outputs as hotpluggable resources in a shared
desktop. Unplugging a monitor must not destroy application images.

## Decisions to defer

Measure startup and drawing latency before adding name caches. Evaluate cursor
scaling, accessibility routing and clipboard conventions with working clients.
Do not infer what the unattributed deletion suggestions in the paste refer to.

