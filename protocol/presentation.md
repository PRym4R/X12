# Presentation lifecycle proposal

The [Rust model](../crates/wire/src/presentation.rs) defines valid
transitions. [Draft 0.2](draft-0.2.md#presentasync-core-17) implements
headless and KMS snapshots, including supersession before scanout.
[Asynchronous direct scanout](draft-0.2.md#asynchronous-direct-scanout-core-37)
uses the DMA-BUF storage identity and a client cookie. It delays release
until scanout retires and sends a separate release even for a drop. Present, Sync and reusable RGB upload
replies retain their previous behavior.
Run `cargo test --offline --locked -p x12-wire presentation::`.

## Admission

Keep one timeline per live connection. Configure maximum registered
buffers, total storage bytes and outstanding submissions separately.
The headless profile fixes these at one image, the existing image storage
limit and one active submission. KMS defaults to two pending submissions
and supports a per-session limit of one to four via SetQueueDepth,
with independent snapshots of the same image. Register a nonzero
session-local buffer ID with its checked, nonzero storage length including
stride padding. The adapter must validate layout, backing storage, byte
arithmetic and surface ownership before submitting. It must bound any
private snapshots and event queues separately.

The submission key is (session u32, surface u32, buffer u32, serial u64).
Surface IDs and serials are nonzero. Accepted serials strictly increase
across the session, with no wrap. A rejected submission consumes neither
the serial nor a slot, transfers no ownership and generates no feedback.
Reject unknown buffers, busy buffers and submissions over the pending
limit. Never block unrelated sessions waiting for capacity.

## Transitions

The client finishes writing before submission and must keep the buffer
stable until rejection or BufferRelease. Writing is client-local. The
server cannot infer readiness from the existence of a file descriptor.

| State | BufferRelease | FrameDone |
| --- | --- | --- |
| Accepted | Client may write, completion pending | Outcome fixed, buffer still busy |
| Released only | Reject duplicate | Retire record |
| Completed only | Retire record | Reject duplicate |
| Retired or unknown key | Reject | Reject |

Both notifications carry the original full key. Each accepted submission
on a live connection requires exactly one of each. The model validates
transitions. The scheduler must guarantee progress and delivery. Charge
one pending slot until both notifications have been recorded. Releasing
the buffer does not guarantee queue capacity.

FrameDone has one outcome. Presented requires physical presentation
feedback, Headless means a virtual display committed the frame, and
Dropped means the frame was discarded before presentation. None grants
write access. Surface destruction drops unfinished frames and must still
release their storage once readers finish. A completed outcome never changes.

Reject destruction while busy. After release, destruction returns the
storage budget and permits ID reuse even if completion is outstanding.
Late feedback for a previous serial cannot affect the new owner.
Disconnect cancels outstanding notifications and discards the timeline.
Adapters must retain storage still used by the device until safe retirement,
and scope callbacks to the original connection even if numeric IDs wrap.

## Transport checks for the next implementation

For the byte stream, complete and validate every upload before admission.
For shared storage, satisfy producer synchronization before reading.
Neither transport may release a buffer while it still needs its contents.
Replay the same traces with fragmented uploads, delayed feedback, dropped
frames and disconnects. Compare outcomes and final pixels, allowing the
two legal notification orders. The model tests alone do not exercise I/O.
