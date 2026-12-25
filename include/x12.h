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
typedef struct { uint32_t type, window, a, b; } X12Event;
enum { X12_CLICK = 1, X12_KEY = 2, X12_RESIZE = 3, X12_DRAG = 4, X12_CLOSE = 5 };
enum { X12_OK=0, X12_FAILED=-1, X12_UNSUPPORTED=1, X12_INVALID=2,
       X12_LIMIT=3, X12_UNKNOWN=4 };
X12 *x12_connect(const char *unix_path);
/* Draft 0.2 opt-in. enabled is written only on success. */
enum { X12_CAP_BITMAP=1, X12_CAP_INPUT=2, X12_CAP_EVENT_EXTENSIONS=4, X12_CAP_RGB_RECT=8 };
X12 *x12_connect_v02(const char *unix_path, uint32_t required, uint32_t optional, uint32_t *enabled);
int x12_create_window_at(X12 *, uint32_t id, int32_t x, int32_t y, uint32_t width, uint32_t height);
int x12_subscribe(X12 *, uint32_t window, uint32_t mask);
X12 *x12_stdio(void);
void x12_close(X12 *client);

/* Negative status means connection failure or invalid arguments.
 * Positive server errors are recoverable. */
int x12_sync(X12 *);
/* Queue up to 64 commands, flush once, then drain one status per command.
 * X12_BUSY indicates an invalid batch phase. A positive reply consumes
 * one slot. A transport failure invalidates the connection. */
enum { X12_BUSY=-2, X12_AGAIN=-3, X12_BATCH_LIMIT=64 };
/* Borrowed Unix descriptor for polling only. Never close it or change flags.
 * Retry the same try_* call after X12_AGAIN. */
int x12_poll_fd(X12 *);
int x12_try_flush_batch(X12 *);
int x12_try_next_reply(X12 *);
int x12_try_next_event(X12 *, X12Event *);
/* On success, add *replies to the number of statuses to collect. */
int x12_queue_rgb(X12 *, uint32_t image, uint32_t x, uint32_t y,
                  uint32_t width, uint32_t height, const uint8_t *pixels,
                  size_t length, size_t *replies);
int x12_queue_fill(X12 *, uint32_t image, uint32_t x, uint32_t y,
                   uint32_t width, uint32_t height, uint32_t rgb);
int x12_queue_present(X12 *, uint32_t window, uint32_t image);
int x12_queue_sync(X12 *);
int x12_flush_batch(X12 *);
int x12_next_reply(X12 *);
enum { X12_MASK_CLICK=1, X12_MASK_KEY=2, X12_MASK_RESIZE=4, X12_MASK_KEYBOARD=8, X12_MASK_DRAG=16, X12_MASK_CONTROLS=32 };
int x12_select_input(X12 *, uint32_t window, uint32_t mask, uint32_t title_rows);
int x12_create_window(X12 *, uint32_t id, uint32_t x, uint32_t y,
                      uint32_t width, uint32_t height);
int x12_create_image(X12 *, uint32_t id, uint32_t width, uint32_t height);
int x12_fill(X12 *, uint32_t image, uint32_t x, uint32_t y,
             uint32_t width, uint32_t height, uint32_t rgb);
/* pixels must point to length readable bytes, tightly packed RGB triples.
 * The call is synchronous. Earlier strips survive a later transfer error. */
int x12_upload_rgb(X12 *, uint32_t image, uint32_t x, uint32_t y,
                   uint32_t width, uint32_t height, const uint8_t *pixels, size_t length);
int x12_present(X12 *, uint32_t window, uint32_t image);
int x12_destroy_image(X12 *, uint32_t id);
int x12_destroy_window(X12 *, uint32_t id);
int x12_read_pixel(X12 *, uint32_t image, uint32_t x, uint32_t y, uint32_t *rgb);
/* Blocking. Click a/b = local x/y. Key a/b = code/state. Resize a/b = width/height. */
int x12_next_event(X12 *, X12Event *event);
#ifdef __cplusplus
}
#endif
#endif
