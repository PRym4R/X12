# Draft 0.2 performance and bounded request batching

## Scope of the results

The archived measurements below cover software rendering, transport and
batching. The [VirtIO tests](../tests/prime-wire.py) check ordering and
buffer lifetime. They do not measure GPU throughput, physical refresh rate
or input latency. No hardware speedup can be derived from those checks.
See the [remaining measurement work](ROADMAP.md#display-quality-and-latency).

Build the guest with `cargo build --release --locked --offline -p x12-server`.
Use the same SSH setup as the shared-display test in the README.
From the host, run `node tests/bench.mjs /absolute/guest/project user@guest`.
Set X12_CHECK_BUDGET=1 to enable the relative drawing budgets below.
Standard output is JSON. Diagnostics go to stderr.

## Physical KMS timing

The [runner](../tools/bench.py) targets the built-in Intel eDP panel at
1366×768 on card0. Build from the repository root.

```sh
cargo build --release --locked --offline -p x12-client -p x12-server --features x12-server/egl,x12-server/kms
cc -O2 -Wall -Wextra -Werror -Iinclude tests/kms-bench.c target/release/libx12.a $(pkg-config --cflags --libs libdrm) -ldl -lpthread -lm -o target/kms-bench
python3 tests/kms-bench.py
```

The last command checks synthetic logs and runs the compiled client against
the headless release server at 640×400. It verifies a pixel after each of
70 alternating updates without reporting KMS timings.

Save work, disconnect external
displays and log into an active text VT. Run `python3 tools/bench.py`
without sudo. The panel temporarily shows two similar dark blue colors.
Wait for completion before switching back. Inspect the client, server and
results.json files in the printed target/kms-bench.* directory. The runner
creates that directory before checking console access and records failures
in error.log. It allows up to three seconds for card access after switching
consoles and stops if another session still owns the display. An incomplete
run may contain only a subset of the three paths.

The [client](../tests/kms-bench.c) alternates two opaque fullscreen colors
with one outstanding request. CPU composition into dumb buffers is
the baseline. GPU composition uses the same mutable server image with EGL scanout
on /dev/dri/renderD128. Direct i915 scanout uses equivalent client DMA-BUFs
and still retains a GPU snapshot. The CPU run explicitly selects software
composition and excludes the cost of recovering from a GPU failure.
The paths run once each in that order. Each has an initial untimed
presentation, 10 warmups and 60 measured updates. X12 permits only one
mutable image per connection. Before every submission all three paths fill
that image outside the timer. This affects pacing between flips. The direct
path presents a matching prefilled DMA-BUF instead of submitting the image.
Allocation and the final owner-filtered pixel check are outside the samples.

The start is CLOCK_MONOTONIC immediately before queueing PresentAsync or
calling PrimeFlip. The first endpoint is the kernel flip timestamp (µs)
on the verified CRTC. The second is receipt of both completion events or
the synchronous direct reply. Match exactly one server callback timestamp
(CLOCK_MONOTONIC, ns) inside each client call. Keep the original DRM
timestamp even when it leads client feedback. Report the number and
maximum lead in µs separately. Per-flip CRTC checks and logging affect
feedback and pacing. A framebuffer ID check does not validate all displayed
pixels. Reject ambiguous matches, drops, unexpected fallback and failed
restoration. Statistics in ms include median, nearest-rank p95, extrema
and population standard deviation. A sequence increment of N contributes
N−1 intervening refreshes without a new flip, including the interval from
the last warmup. This includes client and server pacing. It does not prove
a queued frame missed a deadline or measure input-to-photon latency.

The Intel test account cannot read package or core RAPL energy_uj.
No memory-controller PMU appeared under /sys/bus/event_source/devices.
Power and DRAM traffic remain unmeasured.

An initial CPU-only run on Intel HD Graphics 405 (i915, kernel 6.18.66_1,
libdrm 2.4.134, GBM 26.2.8) completed all 70 updates and verified the
final snapshot and CRTC restoration. The original parser stopped before
GPU runs because two kernel timestamps led client feedback by 137 and
23 µs. Independent client timings for all 60 post-warmup calls gave
63.33 ms median, 64.52 ms p95 and 0.61 ms population SD. These are
submission-to-feedback times. The comparison below uses a fresh run of
all three paths with callback matching.

### Intel HD Graphics 405 physical results

One run of `python3 tools/bench.py` with the release build above on the
same i915 system, /dev/dri/card0, CRTC 55, 1366×768 eDP at nominal
60.003 Hz. Both EGL runs reported Mesa Intel HD Graphics 405 (BSW) on
/dev/dri/renderD128 with no logged CPU fallback. All 210 submissions
matched verified callbacks. Each path passed the final snapshot pixel
check and restored framebuffer 129. No post-warmup samples were excluded.

| Path | Flip median / p95 / SD (ms) | Feedback median / p95 / SD (ms) | Refreshes without flip | Flips/s |
| --- | ---: | ---: | ---: | ---: |
| CPU baseline | 64.02 / 64.75 / 0.35 | 64.71 / 65.14 / 0.34 | 180 | 15.00 |
| GPU composition | 30.79 / 31.36 / 0.40 | 31.27 / 31.76 / 0.44 | 60 | 30.00 |
| Direct i915 | 14.33 / 14.60 / 0.23 | 14.69 / 15.09 / 0.33 | 0 | 60.00 |

Rates use 60 intervals from the final warmup flip to the final measured
flip (3,999,827 µs, 1,999,915 µs and 999,961 µs respectively). All 60
DRM sequence increments per path were 4, 2 and 1 respectively. DRM
timestamps led feedback on 4, 2 and 1 samples by at most 244, 229 and
109 µs. These short runs measure a serialized solid-color workload.
The GPU path delivered a new frame every other refresh.

### GPU composition comparison

Use two release builds with the same stage instrumentation and the same
compiled client. Save the instrumented pre-optimization server as
`target/kms-profile-before` before building the candidate in
`target/release/x12-server`. These local executables are excluded from
the source archive. The runner records both SHA-256 digests.

From the same isolated text VT as above, run
`python3 tools/bench.py --compare`. Both builds use EGL composition with
client direct scanout disabled. The order is baseline then candidate for
the fullscreen scene, then candidate and baseline for the overlay scene.
The second scene keeps a fixed opaque 683×384 foreground over the changing
1366×768 background. Each run uses the same 10 warmups and 60 samples.
Check both the foreground and an exposed background pixel after the run.
The single-session client retains only one mutable image at a time.

`X12_EGL_PROFILE=1` records CLOCK_MONOTONIC boundaries for request handling
and scene capture, cache preparation and patch uploads, draw submission,
output conversion and completion, KMS submission through the callback, and
feedback. The draw call may enqueue GPU work that finishes during export.
These elapsed stages do not isolate GPU execution time. Submit-to-ready
ends immediately before passing the exported page to KMS. The profile is
printed after the callback and can affect feedback timing. Compare rates
and sequence gaps as well as stage times. A single pair of runs cannot
isolate individual optimizations or establish sustained desktop performance.

The candidate recycles unpinned snapshot storage, checks transparency in
blocks, skips the clear behind a fully covering opaque base and avoids
blending opaque pixels and scaling 1:1 output. Test the retained scene
separately without a physical display using the following commands.

```sh
cc -Wall -Wextra -Werror tests/egl-retained.c crates/server/src/egl.c $(pkg-config --cflags --libs libdrm egl glesv2 gbm) -o target/egl-retained
LIBGL_ALWAYS_SOFTWARE=1 target/egl-retained
```

#### First profiled hardware run

On the Intel system above, all four release runs passed the layer, final
snapshot, framebuffer ID and restoration checks. Both builds used the
hardware EGL path. The server SHA-256 prefixes were `093ced5ed903`
(baseline) and `13f4348eb797` (candidate). Each row includes all 60
measured samples after 10 warmups. Timings are wall milliseconds.

| Scene | Build | Flips/s | Submit to ready median / p95 / SD | Previous flip to ready median | Refreshes without flip |
| --- | --- | ---: | ---: | ---: | ---: |
| Fullscreen | Baseline | 24.33 | 27.48 / 29.53 / 2.71 | 31.85 | 88 |
| Fullscreen | Candidate | 30.25 | 17.24 / 17.74 / 1.21 | 21.40 | 59 |
| Overlay | Candidate | 30.25 | 17.43 / 17.98 / 0.75 | 21.94 | 59 |
| Overlay | Baseline | 22.50 | 27.84 / 29.50 / 3.69 | 32.22 | 100 |

Subtract the preceding DRM flip timestamp from each ready timestamp
before taking the median. This includes client feedback, the untimed fill
and scheduling before the next submission. The 16.67 ms refresh period
elapsed before readiness in 56/60 fullscreen and 59/60 overlay candidate
samples. Both candidate runs had one single-refresh interval and 59
two-refresh intervals. The panel did not sustain 60 composition flips/s.

The largest stage change was in cache preparation and patch upload.
Median time fell from 12.84 to 5.06 ms fullscreen and from 12.76 to
5.06 ms with the overlay. Export and completion fell from 10.19 to 7.97 ms
and 10.58 to 8.11 ms respectively. Request and scene handling remained
near 4 ms. Prior unprofiled GPU composition reached 30.00 flips/s with
one window. The slower profiled baseline makes repeated comparisons
necessary before attributing a sustained rate improvement to these edits.
Next, separate opacity checks from upload time and measure the interval
between feedback and the following submit. Keep the one-request baseline
when evaluating any change to queuing.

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

## CPU frame preparation

Run the [in-memory benchmark](../crates/server/src/render_bench.rs) on Linux x86-64.

```sh
X12_RENDER_BENCH=1 cargo test --release --offline --locked -p x12-server render_cost -- --ignored --nocapture
```

Without the variable the ignored test checks 640×400 only. Two consecutive
release runs used Rust 1.99.0 on a host reporting Intel Pentium N3710.
Each case warms up for 10 frames and measures 100 consecutive frames.
The scene has an opaque background and a translucent 320×200 window.
Pixel toggles one source pixel through PresentDamage. Move alternates
eight pixels right and left. FullMove repeats the same motion with a
full desktop composition and full buffer copies.

Timing covers the display operation, CPU composition, XRGB8888 staging
and repair of alternating pages in RAM. Each page is checked against
full composition at the beginning and end outside the timed region.
The benchmark excludes IPC, cursor, decorations, driver I/O and vsync.
Thread CPU time includes clock sampling overhead, significant for Pixel.

The baseline below predates in-place composition. Pairs show run 1 / run 2 in milliseconds. CPU is mean thread time per
frame. Wall times use nearest-rank percentiles. The last column counts
frames exceeding 1/60 second across both runs.

| Size | Work | CPU | Wall p50 | Wall p95 | Over budget / 200 |
| --- | --- | ---: | ---: | ---: | ---: |
| 1280x720 | Pixel | 0.0049 / 0.0046 | 0.0033 / 0.0032 | 0.0033 / 0.0033 | 0 |
| 1280x720 | Move | 3.23 / 3.22 | 3.25 / 3.25 | 3.61 / 3.58 | 0 |
| 1280x720 | FullMove | 9.30 / 9.25 | 9.45 / 9.48 | 12.01 / 12.24 | 0 |
| 1920x1080 | Pixel | 0.0055 / 0.0053 | 0.0040 / 0.0039 | 0.0041 / 0.0040 | 0 |
| 1920x1080 | Move | 3.21 / 3.22 | 3.27 / 3.25 | 3.54 / 3.64 | 0 |
| 1920x1080 | FullMove | 20.04 / 20.79 | 20.49 / 21.19 | 23.71 / 26.02 | 200 |
| 2560x1440 | Pixel | 0.0063 / 0.0063 | 0.0046 / 0.0047 | 0.0048 / 0.0048 | 0 |
| 2560x1440 | Move | 3.22 / 3.22 | 3.27 / 3.25 | 3.58 / 3.65 | 0 |
| 2560x1440 | FullMove | 34.37 / 34.40 | 34.62 / 34.77 | 39.69 / 40.31 | 200 |
| 3840x2160 | Pixel | 0.0079 / 0.0079 | 0.0063 / 0.0062 | 0.0064 / 0.0063 | 0 |
| 3840x2160 | Move | 3.27 / 3.27 | 3.28 / 3.29 | 3.66 / 3.71 | 0 |
| 3840x2160 | FullMove | 118.30 / 118.76 | 120.60 / 122.16 | 129.69 / 127.87 | 200 |

At 60 moves per second the measured Move cost would use about 19–20%
of one CPU core (mean CPU milliseconds × 60 / 1000). The window size
and movement distance stay fixed across resolutions. Larger edits may
cost more. Actual missed refreshes require timestamped display events.

### In-place CPU refresh

Two repeat runs of FullMove with packed XRGB8888 output used the existing
scene allocation and copied the opaque base layer directly. Median 4K
frame time fell from 120.60 / 122.16 ms to 50.31 / 50.87 ms. All 200
4K frames exceeded 1/60 second. At 1080p the medians were 13.73 / 13.53 ms
and 16 of 200 frames exceeded that budget. These measurements cover RAM
output only. Memory bandwidth and energy consumption remain unmeasured.

## Local RGB upload benchmark

Run `sh tests/bench_rgb.sh` on Linux x86-64. Release build, headless Unix
socket, Debian under QEMU TCG (3 vCPUs). Each size rotates three modes
for three warmups and 30 timed uploads each. Time includes client setup
of each payload and all replies. Connection, image creation, last-pixel
verification and Present are outside the timer. Shared mode requests
both flags and uses the normal synchronous helper including its fallback.

First run, median / nearest-rank p95 in milliseconds:

| RGB24 | Stream | Batch | Shared |
| --- | --- | --- | --- |
| 256 squared | 1.460 / 2.510 | 0.909 / 1.471 | 1.686 / 2.166 |
| 512 squared | 5.382 / 6.411 | 3.202 / 4.050 | 6.594 / 7.748 |
| 1024 squared | 20.811 / 23.806 | 11.934 / 13.477 | 23.785 / 25.899 |

A repeat at 1024 gave medians of 21.036, 12.361 and 23.957 ms respectively.
Batching had the lowest median throughout. Shared uploads still create
and seal a fresh file and copy a private snapshot per call. Repeat on
native hardware before deciding transport defaults or estimating frame rates.

### Read-only mapping experiment

The table above predates the mmap change. The server now converts directly
from sealed shmem, eliminating the temporary RGB snapshot. Same QEMU guest,
same benchmark settings, old/new then new/old. Shared medians in ms:

| Side | Old A | Mapped A | Mapped B | Old B |
| --- | ---: | ---: | ---: | ---: |
| 256 | 1.830 | 2.157 | 1.784 | 1.801 |
| 512 | 6.878 | 5.838 | 6.028 | 6.681 |
| 1024 | 32.042 | 19.258 | 20.434 | 25.310 |

The 1024 stream control varied from 31.445 to 21.863 ms in A.
B used the same client binary for both servers, with stream medians
20.291 and 21.820 ms and batch medians 11.938 and 11.869 ms.
The 1024 shared p95 in B barely changed (28.221 vs 28.442 ms).
No consistent benefit at 256. File creation, sealing, mapping and RGB
conversion still happen per upload. These are emulated timings.

### Reusable RGB slot

The current script rotates four connections and measures getrusage on
the client and /proc/PID/stat on the server outside the timed section.
Server CPU estimates use coarse clock ticks. After warmup the script
checks for a retained server mapping of the expected size after each
size group. Two runs under TCG, median milliseconds (A / B):

| Side | Stream | Batch | Sealed per upload | Reused |
| --- | --- | --- | --- | --- |
| 256 | 2.112 / 1.694 | 1.053 / 1.063 | 1.947 / 2.102 | 0.646 / 0.655 |
| 512 | 6.045 / 6.589 | 3.702 / 3.998 | 5.856 / 6.307 | 2.144 / 2.199 |
| 1024 | 23.696 / 25.003 | 13.561 / 15.173 | 20.696 / 42.141 | 7.987 / 8.539 |

At 1024, reuse p95 was 8.834 / 9.359 ms. Server minor faults per upload
fell from 49 to zero in both runs. Neither shared path recorded client
minor faults or any major faults at this size. Mean client CPU fell
from 16.175 / 37.077 to 1.417 / 1.527 ms, while server CPU rose from
3.667 / 4.667 to 8.333 / 8.000 ms. The reusable path reads mutable
colors with volatile loads. This experiment changes allocation, mapping,
descriptor passing and pixel access together. It cannot attribute the
speedup to page faults alone. Neither path is zero-copy end to end.

### Reusable XRGB8888 versus RGB24

The benchmark now rotates five connections. It prepares identical colors
in both layouts before timing and verifies two persistent mappings.
Each size has three warmups and 30 samples per mode. Debian, QEMU TCG,
release build. Median upload times in milliseconds for two runs:

| Side | RGB24 A / B | XRGB8888 A / B |
| --- | --- | --- |
| 256 | 0.727 / 0.672 | 0.622 / 0.712 |
| 512 | 2.205 / 2.537 | 2.213 / 2.089 |
| 1024 | 8.620 / 8.888 | 8.226 / 8.351 |

At 1024 the XRGB8888 p95 was 9.377 / 9.595 ms versus 10.405 / 10.126 ms
for RGB24. An earlier implementation using a dynamically dispatched
iterator produced XRGB medians of 28.239 / 26.855 ms. The current generic
loop lets Rust specialize the pixel reader for each transport.
No consistent winner at smaller sizes. The test excludes source format
conversion, alpha composition, Present and scanout. Repeat on native hardware.

## Mixed KMS and SSH

Use a disposable VM with the [KMS test prerequisites](../README.md),
the project in /tmp/t and a KMS-enabled target/debug/x12-server.
From a separate host with Node.js 22+ and OpenSSH, run

```sh
node tests/kms_ssh.mjs --disposable-vm /tmp/t root@vm
```

The arguments after the guest directory go to ssh. Configure key login
and verify the host key first. One connection controls the VM test,
the other forwards binary X12 frames to a private Unix socket. The guest
checks local and remote colors in the same active framebuffer, then the
host kills the second SSH process. The guest verifies exposure and a new
local repaint before running the remaining KMS checks.

One run on Windows with Node 24 and a Debian x86-64 QEMU TCG guest,
bochs-drm 800x600, host port forwarding over loopback. Each client
presents 100 solid 32x32 images, one outstanding at a time. Times are
cumulative milliseconds from starting PresentAsync to receiving each
message on the same client clock. Percentiles use nearest rank.

| Client | Message | p50 | p95 | p99 |
| --- | --- | ---: | ---: | ---: |
| Local | Reply | 0.977 | 1.915 | 5.201 |
| Local | Release | 1.096 | 2.039 | 5.476 |
| Local | KMS completion | 3.271 | 6.440 | 7.090 |
| SSH | Reply | 1.863 | 4.536 | 6.495 |
| SSH | Release | 1.871 | 4.919 | 6.504 |
| SSH | KMS completion | 4.014 | 7.167 | 7.482 |

The fill command precedes timing. These figures exclude bulk pixel uploads
and physical monitor latency. Client runtimes differ (Python and Node),
so the difference cannot be attributed solely to SSH. A 100-frame sample
gives a coarse tail estimate. The test sets no latency threshold.
