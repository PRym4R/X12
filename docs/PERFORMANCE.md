# Draft 0.2 performance and bounded request batching

Build the guest with `cargo build --release --locked --offline -p x12-server`.
Use the same SSH setup as the shared-display test in the README.
From the host, run `node tests/bench.mjs /absolute/guest/project user@guest`.
Set X12_CHECK_BUDGET=1 to enable the relative drawing budgets below.
Standard output is JSON. Diagnostics go to stderr.

## Measurement

[Baseline](benchmark.json) and [repeat](benchmark-check.json) used the
same headless release server build on Debian x86-64 under QEMU TCG with
three virtual CPUs and 3072 MiB RAM. The Unix client is guest Python.
The SSH client is Windows Node 24 using a guest Python byte relay.
Both use the same request templates. Client runtime, virtualization and
SSH overhead differ. This setup does not model WAN latency or monitor Hz.

Each case has 8 warmups and 100 timed samples. Each sample starts after
packet construction and ends after the last reply arrives. Percentiles
use nearest rank. Sync measures processing, not physical scanout.
Bytes include both directions at the X12 layer only. Waits count application
send/read phases, not TCP packets. CPU is guest server process user plus
system time for 100 samples, sampled from /proc at 10 ms granularity.
Zero ticks can mean sub-tick usage. Excludes clients and SSH. A larger
sample is needed for conclusions about CPU or tail latency.

Repeat results in milliseconds. Draw uses eight adjacent 16 × 64 fills,
Present and Sync. RGB uses a 128 × 64 RGB24 upload, Present and Sync.
Both clients verify ordered headers and the final RGB pixel.

| Path | Work | Bytes | Waits | Median | p99 |
| --- | --- | ---: | ---: | ---: | ---: |
| Unix | Sync | 56 | 1 | 0.083 | 0.176 |
| SSH | Sync | 56 | 1 | 0.680 | 1.058 |
| Unix | Draw | 760 | 10 | 0.696 | 0.914 |
| Unix | Draw | 760 | 1 | 0.201 | 0.323 |
| SSH | Draw | 760 | 10 | 6.847 | 8.294 |
| SSH | Draw | 760 | 1 | 0.831 | 1.539 |
| Unix | RGB | 24772 | 3 | 0.411 | 0.626 |
| Unix | RGB | 24772 | 1 | 0.252 | 0.463 |
| SSH | RGB | 24772 | 3 | 3.538 | 4.240 |
| SSH | RGB | 24772 | 1 | 1.737 | 2.039 |

The opt-in check requires equal drawing bytes, one batched wait, a median
at most half the sequential median and no increase in p99 on either path.
These are provisional regression targets for the test machine.

## Client API

The measurements above use independent wire drivers. The Rust and C API
can batch Fill, UploadRGB, Present and Sync. The original upload_rgb
helper still waits for each strip.
Use one connection from one thread. Queue up to 64 commands, call
`flush_batch` once, then `next_reply` once per queued request. Rust uses
these method names, C prefixes each with `x12_`. The flush writes without
waiting for replies. Socket writes and reply reads may block. There is
no background reader or async runtime integration.

A full queue rejects the extra command with 3. Wrong-phase operations
return -2. Neither consumes a request. A positive server error returned
by next_reply consumes one slot. Continue draining the remaining statuses.
A failed Fill does not cancel a later Present. Use separate batches if
presentation depends on successful drawing. On transport failure discard
the handle. Interleaved input is buffered during reply processing.

tests/client.c checks 100 full batches, one invalid Fill per batch, ordered
errors, Present, Sync and final pixel readback. Rust tests inject an input
event between replies.

## Unix readiness API

Rust callers use Client::open_unix with an exclusively owned blocking
UnixStream. C callers use x12_connect or x12_connect_v02. Connect and
Setup remain synchronous. Never share the socket with another reader or
writer. The try calls temporarily change its nonblocking flag.

1. Use queue_rgb to copy tightly packed RGB24 strips into the current
   batch. The Rust return value or C replies output counts the strips.
   A 1024 × 1024 upload occupies 49 slots. A request that would exceed
   64 slots leaves the queue unchanged. Each serialized frame is bounded
   by 65536 bytes, so total serialized batch data is at most 4 MiB.
2. Call try_flush_batch. On -3 (X12_AGAIN), wait for POLLOUT on the
   borrowed poll_fd and retry. Do not enqueue more while flushing.
3. Call try_next_reply once per queued command, including one per strip.
   On -3, wait for POLLIN and retry without decrementing the count.
   Successful and positive error statuses consume one reply each.
4. Call try_next_event to drain buffered events. It returns -2 when
   a batch is outstanding and no buffered event is available. Outside
   a batch, -3 means to wait for POLLIN. Always try before waiting,
   since a queued event need not trigger socket readiness.

The C functions have the x12_ prefix. Do not close or modify the borrowed
descriptor. Handle hangup and poll errors. Terminate on -1. Use an
application deadline for stalled peers. Partial frames and writes survive
retries. The standard streams and arbitrary Rust reader/writer constructors
do not provide this Unix readiness interface.

See tests/client.c for a poll-driven example. The Rust Unix tests fragment
events and errors one byte at a time and check every serialized RGB strip
after forcing socket backpressure.
## Standalone scanout writes

In the Debian bochs-drm VM, run the [KMS test](../tests/kms.py) without
input at 800x600 with an XRGB8888 pitch of 3200 bytes. The renderer logs
the number of bytes copied into the target buffer for its first updates.

| Observed update | Bytes written |
| --- | ---: |
| Initial full frame | 1,920,000 |
| Repeated color changes in a 64x64 window after both pages are initialized | 16,384 |
| Second of two adjacent single-pixel changes | 8 |

The second pixel update includes the first pixel because the inactive page
is two frames old. The first flip after a full redraw can still require
another full copy. These counts exclude image snapshot copies, composition,
driver traffic and wire bytes. They do not measure physical refresh rate.
