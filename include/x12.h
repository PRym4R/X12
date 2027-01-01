/** @file x12.h
 * @brief X12 client API for Linux.
 *
 * Use one thread per handle. Zero means success for request functions.
 * Positive protocol errors are recoverable. Close a failed transport.
 * Queue up to X12_BATCH_LIMIT commands, flush, then drain every reply.
 */
#ifndef X12_H
#define X12_H
#include <stdint.h>
#include <stddef.h>
#ifdef __cplusplus
extern "C" {
#endif

/* Draft 0.1. Use each connection from one thread at a time.
 * Constructors return NULL on failure. Close the handle once. */
typedef struct X12 X12;
/** Negotiate INPUT and CLIPBOARD. Only the focused connection can read
 * or write. Pass NUL-terminated UTF-8, with an empty string to clear.
 * Get writes a terminated string. Capacity includes the final NUL.
 * Error 3 means insufficient space. Error 4 means no focus. */
enum { X12_CAP_CLIPBOARD=32768, X12_CLIPBOARD_LIMIT=16384 };
int32_t x12_set_clipboard(X12 *, const char *text);
int32_t x12_get_clipboard(X12 *, char *out, size_t capacity);
/** Require INPUT and INPUT_STATE. Add MASK_STATE to CLICK and KEYBOARD.
 * KEY_UP carries code and modifiers. LEFT_UP and HOVER use logical x/y.
 * WHEEL carries signed horizontal and vertical steps in a and b. */
enum { X12_CAP_INPUT_STATE=16384, X12_MASK_STATE=128 };
enum { X12_KEY_UP=14, X12_LEFT_UP=15, X12_HOVER=16, X12_WHEEL=17 };
/** Require INPUT and TEXT and subscribe to MASK_TEXT on a focused window. */
enum { X12_CAP_TEXT=8192, X12_MASK_TEXT=64 };
/** Preedit a/b are UTF-8 byte offsets of anchor/cursor. Commit ends preedit. */
enum { X12_TEXT_PREEDIT=11, X12_TEXT_COMMIT=12, X12_TEXT_CANCEL=13 };
/** Borrow the latest delivered event's UTF-8 bytes until the next successful
 * event delivery or close. No NUL terminator. Length zero for cancel and
 * unrelated events. Returns NULL for invalid arguments. */
const uint8_t *x12_event_text(const X12 *, size_t *length);
enum { X12_CAP_SCALE=512 };
/** Opt into output scale changes. Event window=0, a=numerator, b=denominator. */
enum { X12_CAP_LIVE_SCALE=4096, X12_OUTPUT_SCALE_CHANGED=10 };
enum { X12_CAP_QUEUE_DEPTH=2048 };
/** Requires KMS presentation and QUEUE_DEPTH. Request a positive limit while
 * idle. On success, granted receives the actual session limit. */
int x12_set_queue_depth(X12 *, uint32_t requested, uint32_t *granted);
enum { X12_CAP_DAMAGE=1024, X12_MAX_RECTS=64 };
typedef struct { int32_t x, y; uint32_t width, height; } X12DamageRect;
/** Require SCALE and DAMAGE. Pass 1..64 buffer-space rectangles. NULL cookie
 * submits synchronously. A non-NULL cookie queues a PresentAsync request.
 * The client copies the rectangle list and cookie before returning. */
int x12_present_damage(X12 *, uint32_t window, uint32_t image, uint32_t logical_width,
                       uint32_t logical_height, uint32_t numerator, uint32_t denominator,
                       const X12DamageRect *rects, size_t count, const uint32_t *cookie);
/** Physical width, height, preferred scale numerator and denominator. */
int x12_get_output(X12 *, uint32_t out[4]);
/** Window dimensions are logical. Draw using pixel_width and pixel_height. */
typedef struct { uint32_t image, width, height, scale, pixel_width, pixel_height; } X12Surface;
/** Requires SCALE. Pass the output ratio from GetOutput or a scale event.
 * Reuse the same image ID on resize. Drain batch replies first. Selects 1x
 * at unity and prefers 2x above unity, with a 1x fallback on resource limits.
 * Reallocation discards image contents even if a replacement fails. The
 * previous window snapshot survives. Writes out only on success. */
int x12_prepare_surface(X12 *, uint32_t image, uint32_t width, uint32_t height,
                        uint32_t num, uint32_t den, X12Surface *out);
/** Present after fully redrawing the prepared image. */
int x12_present_surface(X12 *, uint32_t window, const X12Surface *surface);
/** Commit a scaled buffer with logical width and height. Requires X12_CAP_SCALE. */
int x12_present_scaled(X12 *, uint32_t window, uint32_t image, uint32_t width,
                       uint32_t height, uint32_t numerator, uint32_t denominator);
/** Queue a scaled frame with the same feedback contract as x12_queue_present_async. */
int x12_queue_present_scaled(X12 *, uint32_t window, uint32_t image, uint32_t cookie,
                             uint32_t width, uint32_t height, uint32_t numerator, uint32_t denominator);
/** Only the caller's own surfaces contribute to this physical pixel. */
int x12_read_output_pixel(X12 *, uint32_t x, uint32_t y, uint32_t *out);
enum { X12_CAP_PIXELS32=256, X12_XRGB8888=1, X12_ARGB8888=2 };
enum { X12_CAP_DMA_SYSTEM=65536 };
#if defined(__linux__) && defined(__x86_64__)
enum { X12_CAP_PRIME=131072 };
enum { X12_CAP_PRIME_RELEASE=262144, X12_PRIME_RELEASE=18 };
enum { X12_CAP_PRIME_ACQUIRE=524288 };
enum { X12_CAP_PRIME_SYNCOBJ=1048576 };
enum { X12_CAP_PRIME_FENCED=2097152 };
/** Require PRIME, PRIME_RELEASE, PRIME_ACQUIRE, PRIME_SYNCOBJ and PRIME_FENCED.
 * Borrow a DMA-BUF, producer sync_file and fresh empty binary DRM syncobj.
 * Timeout (3) does not imply producer completion. After success wait for
 * retirement as with x12_prime_syncobj and drain the PRIME_RELEASE event. */
int x12_prime_fenced(X12 *, uint32_t window, int fd, uint32_t width,
                     uint32_t height, uint32_t pitch, uint32_t cookie,
                     int acquire_fd, int release_fd);
/** Require PRIME, PRIME_RELEASE and PRIME_SYNCOBJ. Finish rendering first.
 * Pass a fresh empty DRM binary syncobj fd per frame. Wait with WAIT_FOR_SUBMIT.
 * The replacement commit supplies the release fence. Both fds are borrowed. */
int x12_prime_syncobj(X12 *, uint32_t window, int fd, uint32_t width,
                      uint32_t height, uint32_t pitch, uint32_t cookie, int release_fd);
/** Require PRIME, PRIME_RELEASE and PRIME_ACQUIRE. Borrow a DMA-BUF and a
 * Linux sync_file. Wait for PRIME_RELEASE after success. A timeout (3)
 * rejects this frame and does not establish producer completion. */
int x12_prime_acquire(X12 *, uint32_t window, int fd, uint32_t width,
                      uint32_t height, uint32_t pitch, uint32_t cookie, int acquire_fd);
enum { X12_PRIME_REPLACED=1, X12_PRIME_COMPOSED=2, X12_PRIME_PAUSED=3,
       X12_PRIME_DISCARDED=4 };
enum { X12_CAP_EGL_PRESENT=16777216 };
/** Present one completed, linear, straight-alpha ARGB8888 DMA-BUF plane
 * at offset zero to an existing 1:1 window with a prior snapshot. Borrow
 * fd until return. Success permits reuse and does not imply scanout.
 * Abandon the buffer on transport failure. */
int x12_egl_present(X12 *, uint32_t window, int fd, uint32_t width, uint32_t height, uint32_t pitch);
enum { X12_CAP_PRIME_RETAINED=8388608 };
/** Require PRIME, PRIME_RELEASE and PRIME_RETAINED. Register a nonzero
 * session-local ID for a native-size linear VirtIO XRGB8888 DMA-BUF.
 * Borrows fd. Registration alone does not submit the buffer. */
int x12_prime_register(X12 *, uint32_t id, int fd, uint32_t width, uint32_t height, uint32_t pitch);
/** Submit completed pixels with a unique nonzero cookie. Wait for
 * X12_PRIME_RELEASE before rewriting storage, even after forgetting its ID. */
int x12_prime_present(X12 *, uint32_t window, uint32_t id, uint32_t cookie);
/** Remove the registration only. Does not end scanout or release storage. */
int x12_prime_forget(X12 *, uint32_t id);
enum { X12_CAP_PRIME_ASYNC=4194304, X12_PRIME_DONE=19,
       X12_PRIME_PRESENTED=1, X12_PRIME_DROPPED=2 };
/** Require PRIME, PRIME_RELEASE and PRIME_ASYNC. Borrow a completed DMA-BUF.
 * Success confirms admission. PRIME_DONE reports a=cookie and b=outcome.
 * Only PRIME_RELEASE permits reuse, including after PRIME_DROPPED. */
int x12_prime_async(X12 *, uint32_t window, int fd, uint32_t width,
                    uint32_t height, uint32_t pitch, uint32_t cookie);
/** Require PRIME and PRIME_RELEASE. Use a unique nonzero cookie. Wait for
 * X12_PRIME_RELEASE (a=cookie, b=reason) before writing the buffer again.
 * Drain events even if another window has obscured the fullscreen window. */
int x12_prime_tracked(X12 *, uint32_t window, int fd, uint32_t width, uint32_t height,
                      uint32_t pitch, uint32_t cookie);
/** Experimental fullscreen VirtIO or opt-in i915 scanout. Present an initial frame first.
 * Borrow fd for this call. Keep storage immutable until the NEXT successful
 * replacement or end. A failed call does not authorize reuse. */
int x12_prime_flip(X12 *, uint32_t window, int fd, uint32_t width, uint32_t height, uint32_t pitch);
int x12_prime_end(X12 *, uint32_t window);
/** Use a prepared software image matching the DMA-BUF dimensions.
 * On success direct=1 requires a PRIME_RELEASE event before reuse.
 * With direct=0 ordinary Present succeeded and no release will follow
 * for this submission. On error direct is unchanged. */
int x12_present_auto(X12 *, uint32_t window, uint32_t image, int fd,
                     uint32_t pitch, uint32_t cookie, uint32_t *direct);
/** Requires PIXELS32 and DMA_SYSTEM on a local Unix socket. Snapshot a
 * complete linear system-heap DMA-BUF into an existing image. Offset and
 * stride are byte counts, modifier must be zero. Caller owns fd. Complete
 * producer writes first and do not reuse storage until the reply. On error
 * 1, supply a CPU-readable linear copy to x12_upload32 instead. */
int x12_import_dma_system(X12 *, uint32_t image, uint32_t format, int fd,
                          uint64_t offset, uint64_t stride, uint64_t modifier);
#endif
/** Requires X12_CAP_PIXELS32. Bytes B,G,R,X (ignored X) or B,G,R,A
 * (straight alpha). Stride and length are bytes. Keep the allocation
 * live until return. Initialize all four pixel bytes, including X (use 0).
 * Row padding may be uninitialized. Earlier strips survive a later failure. */
int x12_upload32(X12 *, uint32_t image, uint32_t x, uint32_t y,
                 uint32_t width, uint32_t height, uint32_t format, size_t stride,
                 const uint8_t *pixels, size_t length);
/** Write width, height, maximum windows and readback pixel limit on success. */
int x12_get_display(X12 *client, uint32_t out[4]);
typedef struct { uint32_t type, window, a, b; } X12Event;
enum { X12_CAP_HEADLESS_PRESENT=64, X12_BUFFER_RELEASE=6, X12_FRAME_DONE_HEADLESS=7 };
enum { X12_CAP_KMS_PRESENT=128, X12_FRAME_PRESENTED=8, X12_FRAME_DROPPED=9 };
enum { X12_CLICK = 1, X12_KEY = 2, X12_RESIZE = 3, X12_DRAG = 4, X12_CLOSE = 5 };
enum { X12_OK=0, X12_FAILED=-1, X12_UNSUPPORTED=1, X12_INVALID=2,
       X12_LIMIT=3, X12_UNKNOWN=4 };
/** Open a draft 0.1 Unix socket connection. Return NULL on failure. */
X12 *x12_connect(const char *unix_path);
/* Draft 0.2 opt-in. enabled is written only on success. */
enum { X12_CAP_BITMAP=1, X12_CAP_INPUT=2, X12_CAP_EVENT_EXTENSIONS=4, X12_CAP_RGB_RECT=8, X12_CAP_SHM_RGB=16, X12_CAP_REUSE_RGB=32 };
/** Negotiate draft 0.2. Required features must be available. Write enabled bits on success. */
X12 *x12_connect_v02(const char *unix_path, uint32_t required, uint32_t optional, uint32_t *enabled);
/** Create a draft 0.2 window at signed logical coordinates. */
int x12_create_window_at(X12 *, uint32_t id, int32_t x, int32_t y, uint32_t width, uint32_t height);
/** Set a draft 0.2 window event mask without decoration hints. */
int x12_subscribe(X12 *, uint32_t window, uint32_t mask);
/** Use dedicated stdin and stdout pipes for the binary protocol. */
X12 *x12_stdio(void);
/** Release the connection and its resources. Do not use the handle again. */
void x12_close(X12 *client);

/* Negative status means connection failure or invalid arguments.
 * Positive server errors are recoverable. */
/** Wait for preceding requests to be processed. This does not wait for scanout. */
int x12_sync(X12 *);
/* Queue up to 64 commands, flush once, then drain one status per command.
 * X12_BUSY indicates an invalid batch phase. A positive reply consumes
 * one slot. A transport failure invalidates the connection. */
enum { X12_BUSY=-2, X12_AGAIN=-3, X12_BATCH_LIMIT=64 };
/* Borrowed Unix descriptor for polling only. Never close it or change flags.
 * Retry the same try_* call after X12_AGAIN. A stalled synchronous
 * request that encounters WouldBlock invalidates the connection.
 * Reconnect before issuing another request. */
/** Borrow the Unix descriptor for polling. Do not change flags or close it. */
int x12_poll_fd(X12 *);
/** Advance queued writes. Retry after writable readiness on X12_AGAIN. */
int x12_try_flush_batch(X12 *);
/** Collect the next ordered batch status or return X12_AGAIN. */
int x12_try_next_reply(X12 *);
/** Read an event without waiting or return X12_AGAIN. */
int x12_try_next_event(X12 *, X12Event *);
/* On success, add *replies to the number of statuses to collect. */
/** Queue packed RGB triples and report the number of replies to drain. */
int x12_queue_rgb(X12 *, uint32_t image, uint32_t x, uint32_t y,
                  uint32_t width, uint32_t height, const uint8_t *pixels,
                  size_t length, size_t *replies);
/** Queue a rectangle fill using 0xRRGGBB. */
int x12_queue_fill(X12 *, uint32_t image, uint32_t x, uint32_t y,
                   uint32_t width, uint32_t height, uint32_t rgb);
/** Queue a copy of the image into the window. */
int x12_queue_present(X12 *, uint32_t window, uint32_t image);
/** Requires X12_CAP_HEADLESS_PRESENT or X12_CAP_KMS_PRESENT. Drain batch replies, then two events per
 * success via x12_next_event. Both carry window, a=image and b=cookie.
 * Use distinct cookies until completion. KMS defaults to two pending frames.
 * Only X12_FRAME_PRESENTED confirms a completed KMS flip. */
int x12_queue_present_async(X12 *, uint32_t window, uint32_t image, uint32_t cookie);
/** Queue an ordering barrier. */
int x12_queue_sync(X12 *);
/** Send queued requests before collecting their replies. */
int x12_flush_batch(X12 *);
/** Wait for one reply in submission order. */
int x12_next_reply(X12 *);
enum { X12_MASK_CLICK=1, X12_MASK_KEY=2, X12_MASK_RESIZE=4, X12_MASK_KEYBOARD=8, X12_MASK_DRAG=16, X12_MASK_CONTROLS=32 };
/** Set a legacy input mask and title height in rows. */
int x12_select_input(X12 *, uint32_t window, uint32_t mask, uint32_t title_rows);
/** Create a draft 0.1 window at unsigned logical coordinates. */
int x12_create_window(X12 *, uint32_t id, uint32_t x, uint32_t y,
                      uint32_t width, uint32_t height);
/** Allocate an offscreen image in this connection. */
int x12_create_image(X12 *, uint32_t id, uint32_t width, uint32_t height);
/** Fill an image rectangle with a 0xRRGGBB color. */
int x12_fill(X12 *, uint32_t image, uint32_t x, uint32_t y,
             uint32_t width, uint32_t height, uint32_t rgb);
/* pixels must point to length readable bytes, tightly packed RGB triples.
 * The call is synchronous. Earlier strips survive a later transfer error. */
/** Upload tightly packed RGB triples synchronously. Earlier strips survive a later failure.
 * Require RGB_RECT and offer REUSE_RGB on direct Linux Unix sockets to reuse
 * one shared buffer for large uploads. The reply releases the writer. */
int x12_upload_rgb(X12 *, uint32_t image, uint32_t x, uint32_t y,
                   uint32_t width, uint32_t height, const uint8_t *pixels, size_t length);
/** Copy an image into a window. The source can then be reused. */
int x12_present(X12 *, uint32_t window, uint32_t image);
/** Release an offscreen image. */
int x12_destroy_image(X12 *, uint32_t id);
/** Remove the window and its presented contents. */
int x12_destroy_window(X12 *, uint32_t id);
/** Read one image pixel into rgb as 0xRRGGBB. */
int x12_read_pixel(X12 *, uint32_t image, uint32_t x, uint32_t y, uint32_t *rgb);
/* Blocking. Click a/b = local x/y. Key a/b = code/state. Resize a/b = width/height. */
/** Wait for a subscribed event. Click fields are local x/y and resize fields are width/height. */
int x12_next_event(X12 *, X12Event *event);
#ifdef __cplusplus
}
#endif
#endif
