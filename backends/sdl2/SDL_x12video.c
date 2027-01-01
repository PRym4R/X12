/* X12 software, GLES2 and Vulkan video driver for SDL 2.32.4, Linux x86-64. */
#define _GNU_SOURCE
#include <fcntl.h>
#include <sys/ioctl.h>
#include <linux/sync_file.h>
#include <xf86drm.h>
#include <unistd.h>
#include <gbm.h>
#include <drm_fourcc.h>
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES2/gl2.h>
#include "SDL_internal.h"
#include "SDL.h"
#include "video/SDL_sysvideo.h"
#include "events/SDL_events_c.h"
#include "events/scancodes_linux.h"
#include "x12.h"

typedef struct {
    X12Surface surface;
    struct gbm_surface *gbm;
    EGLSurface egl;
    EGLConfig config;
    SDL_bool submitted;
    Uint8 *pixels;
    int pitch, height;
} X12Window;

typedef struct {
    X12 *client;
    int fd;
    struct gbm_device *gbm;
    EGLDisplay display;
    PFNEGLDUPNATIVEFENCEFDANDROIDPROC export_fence;
    SDL_threadID owner;
    Uint32 num, den, features;
    SDL_bool text, lost;
} X12Video;

#include "SDL_x12gles.h"
#include "SDL_x12vulkan.h"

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

static int prepare(X12Video *v, SDL_Window *win, int w, int h)
{
    X12Window *d = win->driverdata;
    SDL_bool dense = (win->flags & SDL_WINDOW_ALLOW_HIGHDPI) != 0;
    int rc = x12_prepare_surface(v->client, 1, w, h, dense ? v->num : 1,
                                 dense ? v->den : 1, &d->surface);
    return rc ? SDL_SetError("X12: backing image error %d", rc) : 0;
}

static int subscribe(X12Video *v, SDL_Window *w)
{
    Uint32 mask = X12_MASK_CLICK | X12_MASK_KEYBOARD | X12_MASK_DRAG;
    if (v->features & X12_CAP_INPUT_STATE) mask |= X12_MASK_STATE;
    if ((w->flags & SDL_WINDOW_RESIZABLE) && !(w->flags & (SDL_WINDOW_OPENGL | SDL_WINDOW_VULKAN))) mask |= X12_MASK_RESIZE;
    if (v->text && (v->features & X12_CAP_TEXT)) mask |= X12_MASK_TEXT;
    return x12_subscribe(v->client, w->id, mask);
}

static int create_window(_THIS, SDL_Window *w)
{
    X12Video *v = _this->driverdata;
    X12Window *d = SDL_calloc(1, sizeof(*d));
    if (!d) return SDL_OutOfMemory();
    if (x12_create_window_at(v->client, w->id, w->x, w->y, w->w, w->h)) {
        SDL_free(d);
        return SDL_SetError("X12: window creation failed");
    }
    w->driverdata = d;
    if (subscribe(v, w)) return SDL_SetError("X12: input subscription failed");
    if (prepare(v, w, w->w, w->h)) return -1;
    return (w->flags & SDL_WINDOW_OPENGL) ? gl_window(_this, w) : 0;
}

static void destroy_window(_THIS, SDL_Window *w)
{
    X12Video *v = _this->driverdata;
    X12Window *d = w->driverdata;
    if (!d) return;
    gl_destroy_surface(v, d);
    x12_destroy_window(v->client, w->id);
    SDL_free(d->pixels);
    SDL_free(d);
    w->driverdata = NULL;
}

static void pixel_size(_THIS, SDL_Window *w, int *width, int *height)
{
    X12Window *d = w->driverdata;
    (void)_this;
    *width = d ? (int)d->surface.pixel_width : w->w;
    *height = d ? (int)d->surface.pixel_height : w->h;
}

static void destroy_fb(_THIS, SDL_Window *w)
{
    X12Window *d = w->driverdata;
    (void)_this;
    if (d) {
        SDL_free(d->pixels);
        d->pixels = NULL;
    }
}

static int create_fb(_THIS, SDL_Window *w, Uint32 *format, void **pixels, int *pitch)
{
    X12Video *v = _this->driverdata;
    X12Window *d = w->driverdata;
    if (!d || v->lost) return SDL_SetError("X12: no active window");
    destroy_fb(_this, w);
    d->pitch = 4 * d->surface.pixel_width;
    d->height = d->surface.pixel_height;
    d->pixels = SDL_calloc(d->height, d->pitch);
    if (!d->pixels) return SDL_OutOfMemory();
    *format = SDL_PIXELFORMAT_RGB888;
    *pixels = d->pixels;
    *pitch = d->pitch;
    return 0;
}

static int update_fb(_THIS, SDL_Window *w, const SDL_Rect *rects, int count)
{
    X12Window *d = w->driverdata;
    X12Video *v = _this->driverdata;
    X12Surface *s;
    int rc;
    (void)rects;
    (void)count;
    if (!d || !d->pixels || v->lost) return SDL_SetError("X12: no framebuffer");
    /* Present retains a snapshot. Restore the shared staging image before a full upload. */
    s = &d->surface;
    if (prepare(v, w, s->width, s->height)) return -1;
    if (d->pitch != (int)s->pixel_width * 4 || d->height != (int)s->pixel_height)
        return SDL_SetError("X12: stale framebuffer");
    rc = x12_upload32(v->client, 1, 0, 0, s->pixel_width, s->pixel_height,
                      X12_XRGB8888, d->pitch, d->pixels, (size_t)d->pitch * d->height);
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
    SDL_Window *w;
    X12Event e;
    int n;
    if (v->lost) return;
    for (n = 0; n < 64; n++) {
        int rc = x12_try_next_event(v->client, &e);
        if (rc == X12_AGAIN) return;
        if (rc) goto lost;
        if (e.type == X12_OUTPUT_SCALE_CHANGED) {
            for (w = _this->windows; w; w = w->next)
                if (w->driverdata && (w->flags & (SDL_WINDOW_OPENGL | SDL_WINDOW_VULKAN))) {
                    SDL_LogError(SDL_LOG_CATEGORY_VIDEO, "X12: GPU output changes unsupported");
                    goto lost;
                }
            Uint32 size[4];
            v->num = e.a;
            v->den = e.b;
            if (x12_get_display(v->client, size)) goto lost;
            _this->displays[0].current_mode.w = size[0];
            _this->displays[0].current_mode.h = size[1];
            for (w = _this->windows; w; w = w->next) {
                X12Window *d = w->driverdata;
                Uint32 before;
                if (!d || w->is_destroying || !(w->flags & SDL_WINDOW_ALLOW_HIGHDPI)) continue;
                before = d->surface.scale;
                if (prepare(v, w, w->w, w->h)) goto lost;
                if (before != d->surface.scale) SDL_OnWindowResized(w);
            }
            continue;
        }
        /* Replies can queue input for a window that has since closed. */
        w = SDL_GetWindowFromID(e.window);
        if (!w || !w->driverdata || w->is_destroying) continue;
        switch (e.type) {
        case X12_WHEEL:
            SDL_SendMouseWheel(w, 0, (Sint32)e.a, (Sint32)e.b, SDL_MOUSEWHEEL_NORMAL);
            break;
        case X12_HOVER:
        case X12_LEFT_UP:
        case X12_CLICK:
        case X12_DRAG:
            SDL_SetMouseFocus(w);
            SDL_SendMouseMotion(w, 0, 0, e.a, e.b);
            if (e.type == X12_CLICK) {
                SDL_SetKeyboardFocus(w);
                SDL_SendMouseButton(w, 0, SDL_PRESSED, SDL_BUTTON_LEFT);
                if (!(v->features & X12_CAP_INPUT_STATE))
                    SDL_SendMouseButton(w, 0, SDL_RELEASED, SDL_BUTTON_LEFT);
            } else if (e.type == X12_LEFT_UP) {
                SDL_SendMouseButton(w, 0, SDL_RELEASED, SDL_BUTTON_LEFT);
            }
            break;
        case X12_KEY_UP:
        case X12_KEY:
            if (e.a < SDL_arraysize(linux_scancode_table)) {
                SDL_Scancode k = linux_scancode_table[e.a];
                if (e.type == X12_KEY) SDL_SetKeyboardFocus(w);
                if (k != SDL_SCANCODE_UNKNOWN) {
                    if (v->features & X12_CAP_INPUT_STATE) {
                        SDL_SendKeyboardKey(e.type == X12_KEY ? SDL_PRESSED : SDL_RELEASED, k);
                        break;
                    }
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
            if (SDL_GetKeyboardFocus() == w) text_event(v, e);
            break;
        case X12_RESIZE:
            if (prepare(v, w, e.a, e.b)) goto lost;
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

static void set_text(_THIS, SDL_bool enabled)
{
    X12Video *v = _this->driverdata;
    SDL_Window *w;
    if (v->text == enabled) return;
    v->text = enabled;
    for (w = _this->windows; w; w = w->next) {
        if (w->driverdata && !w->is_destroying && subscribe(v, w))
            SDL_SetError("X12: text subscription failed");
    }
}

static void start_text(_THIS) { set_text(_this, SDL_TRUE); }
static void stop_text(_THIS) { set_text(_this, SDL_FALSE); }
static void video_quit(_THIS) { (void)_this; }
static void delete_device(SDL_VideoDevice *device)
{
    X12Video *v = device->driverdata;
    x12_close(v->client);
    SDL_free(v);
    SDL_free(device);
}

static int set_clipboard(_THIS, const char *text)
{
    X12Video *v = _this->driverdata;
    int rc = x12_set_clipboard(v->client, text);
    return rc ? SDL_SetError("X12: clipboard write error %d", rc) : 0;
}

static char *get_clipboard(_THIS)
{
    X12Video *v = _this->driverdata;
    char *text = SDL_malloc(X12_CLIPBOARD_LIMIT + 1);
    int rc;
    if (!text) {
        SDL_OutOfMemory();
        return NULL;
    }
    rc = x12_get_clipboard(v->client, text, X12_CLIPBOARD_LIMIT + 1);
    if (rc) SDL_SetError("X12: clipboard read error %d", rc);
    return text;
}

static SDL_bool has_clipboard(_THIS)
{
    char *text = get_clipboard(_this);
    SDL_bool result = text && *text ? SDL_TRUE : SDL_FALSE;
    SDL_free(text);
    return result;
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
    v->fd = -1;
    v->owner = SDL_ThreadID();
    if (SDL_getenv("X12_SDL_RENDER_NODE")) {
        d->GL_LoadLibrary = gl_load;
        d->GL_UnloadLibrary = gl_unload;
        d->GL_GetProcAddress = gl_proc;
        d->GL_CreateContext = gl_create;
        d->GL_DeleteContext = gl_delete;
        d->GL_MakeCurrent = gl_current;
        d->GL_SwapWindow = gl_swap;
        d->GL_GetDrawableSize = pixel_size;
    }
    if (vk_bridge) {
        d->Vulkan_LoadLibrary = vk_load;
        d->Vulkan_UnloadLibrary = vk_unload;
        d->Vulkan_GetInstanceExtensions = vk_extensions;
        d->Vulkan_CreateSurface = vk_surface;
        d->Vulkan_GetDrawableSize = pixel_size;
    }
    v->client = x12_connect_v02(path, X12_CAP_SCALE | X12_CAP_INPUT | X12_CAP_PIXELS32,
                               X12_CAP_TEXT | X12_CAP_LIVE_SCALE | X12_CAP_REUSE_RGB |
                               X12_CAP_INPUT_STATE | X12_CAP_CLIPBOARD |
                               (d->GL_CreateContext || vk_bridge ? X12_CAP_EGL_PRESENT : 0), &v->features);
    if (!v->client) {
        delete_device(d);
        SDL_SetError("X12: cannot connect to %s", path);
        return NULL;
    }
    d->VideoInit = video_init;
    if (v->features & X12_CAP_CLIPBOARD) {
        d->SetClipboardText = set_clipboard;
        d->GetClipboardText = get_clipboard;
        d->HasClipboardText = has_clipboard;
    }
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

VideoBootStrap X12_bootstrap = { "x12", "X12 display", create_device, NULL };
