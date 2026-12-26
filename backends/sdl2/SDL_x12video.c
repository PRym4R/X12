/* X12 software video driver for SDL 2.32.4, Linux x86-64. */
#include "SDL_internal.h"
#include "SDL.h"
#include "video/SDL_sysvideo.h"
#include "events/SDL_events_c.h"
#include "events/scancodes_linux.h"
#include "x12.h"

typedef struct {
    X12 *client;
    SDL_Window *window;
    X12Surface surface;
    Uint8 *pixels;
    Uint32 num, den, features;
    int pitch, height;
    SDL_bool text, lost;
} X12Video;

static int video_init(_THIS)
{
    X12Video *v = _this->driverdata;
    Uint32 size[4], output[4];
    SDL_DisplayMode mode;
    if (x12_get_display(v->client, size) || x12_get_output(v->client, output))
        return SDL_SetError("X12: display query failed");
    v->num = output[2];
    v->den = output[3];
    SDL_zero(mode);
    mode.format = SDL_PIXELFORMAT_RGB888;
    mode.w = size[0];
    mode.h = size[1];
    if (SDL_AddBasicVideoDisplay(&mode) < 0) return -1;
    SDL_AddDisplayMode(&_this->displays[0], &mode);
    return 0;
}

static int prepare(X12Video *v, int w, int h)
{
    SDL_bool dense = (v->window->flags & SDL_WINDOW_ALLOW_HIGHDPI) != 0;
    int rc = x12_prepare_surface(v->client, 1, w, h, dense ? v->num : 1,
                                 dense ? v->den : 1, &v->surface);
    return rc ? SDL_SetError("X12: backing image error %d", rc) : 0;
}

static int subscribe(X12Video *v)
{
    Uint32 mask = X12_MASK_CLICK | X12_MASK_KEYBOARD | X12_MASK_DRAG;
    if (v->window->flags & SDL_WINDOW_RESIZABLE) mask |= X12_MASK_RESIZE;
    if (v->text && (v->features & X12_CAP_TEXT)) mask |= X12_MASK_TEXT;
    return x12_subscribe(v->client, v->window->id, mask);
}

static int create_window(_THIS, SDL_Window *w)
{
    X12Video *v = _this->driverdata;
    if (v->window) return SDL_SetError("X12: one SDL window per connection");
    if (x12_create_window_at(v->client, w->id, w->x, w->y, w->w, w->h))
        return SDL_SetError("X12: window creation failed");
    v->window = w;
    if (subscribe(v)) return SDL_SetError("X12: input subscription failed");
    return prepare(v, w->w, w->h);
}

static void destroy_window(_THIS, SDL_Window *w)
{
    X12Video *v = _this->driverdata;
    if (v->window != w) return;
    x12_destroy_window(v->client, w->id);
    if (v->surface.image) x12_destroy_image(v->client, 1);
    SDL_zero(v->surface);
    v->window = NULL;
}

static void pixel_size(_THIS, SDL_Window *w, int *width, int *height)
{
    X12Video *v = _this->driverdata;
    *width = v->window == w ? (int)v->surface.pixel_width : w->w;
    *height = v->window == w ? (int)v->surface.pixel_height : w->h;
}

static void destroy_fb(_THIS, SDL_Window *w)
{
    X12Video *v = _this->driverdata;
    if (v->window == w) {
        SDL_free(v->pixels);
        v->pixels = NULL;
    }
}

static int create_fb(_THIS, SDL_Window *w, Uint32 *format, void **pixels, int *pitch)
{
    X12Video *v = _this->driverdata;
    if (w != v->window || v->lost) return SDL_SetError("X12: no active window");
    destroy_fb(_this, w);
    v->pitch = 4 * v->surface.pixel_width;
    v->height = v->surface.pixel_height;
    v->pixels = SDL_calloc(v->height, v->pitch);
    if (!v->pixels) return SDL_OutOfMemory();
    *format = SDL_PIXELFORMAT_RGB888;
    *pixels = v->pixels;
    *pitch = v->pitch;
    return 0;
}

static int update_fb(_THIS, SDL_Window *w, const SDL_Rect *rects, int count)
{
    X12Video *v = _this->driverdata;
    X12Surface *s = &v->surface;
    int rc;
    (void)rects;
    (void)count;
    if (w != v->window || !v->pixels || v->lost ||
        v->pitch != (int)s->pixel_width * 4 || v->height != (int)s->pixel_height)
        return SDL_SetError("X12: stale framebuffer");
    rc = x12_upload32(v->client, 1, 0, 0, s->pixel_width, s->pixel_height,
                      X12_XRGB8888, v->pitch, v->pixels, (size_t)v->pitch * v->height);
    if (!rc) rc = x12_present_surface(v->client, w->id, s);
    return rc ? SDL_SetError("X12: presentation error %d", rc) : 0;
}

static void text_event(X12Video *v, X12Event e)
{
    char str[245];
    size_t len, i;
    const Uint8 *data = x12_event_text(v->client, &len);
    int a = 0, b = 0;
    if (!v->text || !data || len >= sizeof(str)) return;
    SDL_memcpy(str, data, len);
    str[len] = 0;
    if (e.type == X12_TEXT_COMMIT) {
        SDL_SendKeyboardText(str);
    } else {
        for (i = 0; i < len; i++) {
            if ((data[i] & 0xc0) != 0x80) {
                a += i < e.a;
                b += i < e.b;
            }
        }
        SDL_SendEditingText(str, SDL_min(a, b), SDL_abs(a - b));
    }
}

static void pump(_THIS)
{
    X12Video *v = _this->driverdata;
    SDL_Window *w = v->window;
    X12Event e;
    int n;
    if (v->lost) return;
    for (n = 0; n < 64; n++) {
        int rc = x12_try_next_event(v->client, &e);
        if (rc == X12_AGAIN) return;
        if (rc) goto lost;
        if (e.type == X12_OUTPUT_SCALE_CHANGED) {
            Uint32 size[4], before = v->surface.scale;
            v->num = e.a;
            v->den = e.b;
            if (x12_get_display(v->client, size)) goto lost;
            _this->displays[0].current_mode.w = size[0];
            _this->displays[0].current_mode.h = size[1];
            if (w && (w->flags & SDL_WINDOW_ALLOW_HIGHDPI)) {
                if (prepare(v, w->w, w->h)) goto lost;
                if (before != v->surface.scale) SDL_OnWindowResized(w);
            }
            continue;
        }
        /* Replies can queue input for a window that has since closed. */
        if (!w || e.window != w->id) continue;
        switch (e.type) {
        case X12_CLICK:
        case X12_DRAG:
            SDL_SetMouseFocus(w);
            SDL_SendMouseMotion(w, 0, 0, e.a, e.b);
            if (e.type == X12_CLICK) {
                SDL_SetKeyboardFocus(w);
                SDL_SendMouseButton(w, 0, SDL_PRESSED, SDL_BUTTON_LEFT);
                SDL_SendMouseButton(w, 0, SDL_RELEASED, SDL_BUTTON_LEFT);
            }
            break;
        case X12_KEY:
            if (e.a < SDL_arraysize(linux_scancode_table)) {
                SDL_Scancode k = linux_scancode_table[e.a];
                SDL_SetKeyboardFocus(w);
                if (k != SDL_SCANCODE_UNKNOWN) {
                    SDL_SetModState((SDL_Keymod)(((e.b & 2) ? KMOD_LSHIFT : 0) |
                                                 ((e.b & 4) ? KMOD_LCTRL : 0)));
                    SDL_SendKeyboardKey(SDL_PRESSED, k);
                    SDL_SendKeyboardKey(SDL_RELEASED, k);
                    SDL_SetModState(KMOD_NONE);
                }
            }
            break;
        case X12_TEXT_PREEDIT:
        case X12_TEXT_COMMIT:
        case X12_TEXT_CANCEL:
            text_event(v, e);
            break;
        case X12_RESIZE:
            if (prepare(v, e.a, e.b)) goto lost;
            SDL_SendWindowEvent(w, SDL_WINDOWEVENT_RESIZED, e.a, e.b);
            break;
        case X12_CLOSE:
            SDL_SendWindowEvent(w, SDL_WINDOWEVENT_CLOSE, 0, 0);
            break;
        }
    }
    return;
lost:
    v->lost = SDL_TRUE;
    SDL_SendQuit();
}

static void set_text(X12Video *v, SDL_bool enabled)
{
    if (v->text == enabled) return;
    v->text = enabled;
    if (v->window && !v->window->is_destroying && subscribe(v))
        SDL_SetError("X12: text subscription failed");
}

static void start_text(_THIS) { set_text(_this->driverdata, SDL_TRUE); }
static void stop_text(_THIS) { set_text(_this->driverdata, SDL_FALSE); }
static void video_quit(_THIS) { (void)_this; }
static void delete_device(SDL_VideoDevice *device)
{
    X12Video *v = device->driverdata;
    x12_close(v->client);
    SDL_free(v->pixels);
    SDL_free(v);
    SDL_free(device);
}

static SDL_VideoDevice *create_device(void)
{
    const char *path = SDL_getenv("X12_DISPLAY");
    SDL_VideoDevice *d;
    X12Video *v;
    if (!path || !*path) return NULL;
    d = SDL_calloc(1, sizeof(*d));
    v = SDL_calloc(1, sizeof(*v));
    if (!d || !v) {
        SDL_free(d);
        SDL_free(v);
        SDL_OutOfMemory();
        return NULL;
    }
    d->driverdata = v;
    v->client = x12_connect_v02(path, X12_CAP_SCALE | X12_CAP_INPUT | X12_CAP_PIXELS32,
                               X12_CAP_TEXT | X12_CAP_LIVE_SCALE | X12_CAP_REUSE_RGB, &v->features);
    if (!v->client) {
        delete_device(d);
        SDL_SetError("X12: cannot connect to %s", path);
        return NULL;
    }
    d->VideoInit = video_init;
    d->VideoQuit = video_quit;
    d->CreateSDLWindow = create_window;
    d->DestroyWindow = destroy_window;
    d->GetWindowSizeInPixels = pixel_size;
    d->CreateWindowFramebuffer = create_fb;
    d->DestroyWindowFramebuffer = destroy_fb;
    d->UpdateWindowFramebuffer = update_fb;
    d->StartTextInput = start_text;
    d->StopTextInput = stop_text;
    d->PumpEvents = pump;
    d->free = delete_device;
    return d;
}

VideoBootStrap X12_bootstrap = { "x12", "X12 software display", create_device, NULL };
