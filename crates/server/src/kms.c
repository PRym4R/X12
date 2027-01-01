/* Single active connector, legacy modesetting, linear XRGB8888 scanout. */
#include <errno.h>
#include <poll.h>
#include <time.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <xf86drm.h>
#include <xf86drmMode.h>
#include <drm_fourcc.h>
#include <sys/stat.h>
#include <unistd.h>

struct buffer {
    uint32_t handle, fb;
    uint64_t size;
    unsigned char *pixels;
};

struct output {
    struct output *secondary;  /* Owned secondary on the same DRM descriptor. */
    int fd, active, front, pending;
    uint32_t pitch;
    int extended;
    uint32_t sequence;
    uint64_t flip_us, callback_ns;
    int verify_flips;
    drmModeCrtc *saved;
    uint32_t connector;
    unsigned other_outputs;
    uint32_t width, height, direct, queued;
    uint32_t primary, fb_prop, fence_prop, release;
    struct buffer buffers[2], cursor;
    uint32_t cursor_plane;
    int cursor_visible;
};

static uint32_t property(int fd, uint32_t id, uint32_t type, const char *name) {
    drmModeObjectProperties *props = drmModeObjectGetProperties(fd, id, type);
    uint32_t result = 0;
    if (!props) return 0;
    for (uint32_t i = 0; i < props->count_props && !result; ++i) {
        drmModePropertyRes *p = drmModeGetProperty(fd, props->props[i]);
        if (!p) continue;
        if (!strcmp(p->name, name)) result = p->prop_id;
        drmModeFreeProperty(p);
    }
    drmModeFreeObjectProperties(props);
    return result;
}

/* Probe only on opt-in KMS sessions. Locate the plane currently driving
   the software framebuffer rather than assuming a fixed plane index. */
int x12_kms_release_capable(struct output *o) {
    uint64_t supported = 0;
    if (drmGetCap(o->fd, DRM_CAP_SYNCOBJ, &supported) || !supported ||
        drmSetClientCap(o->fd, DRM_CLIENT_CAP_ATOMIC, 1)) return 0;
    o->fence_prop = property(o->fd, o->saved->crtc_id, DRM_MODE_OBJECT_CRTC, "OUT_FENCE_PTR");
    if (!o->fence_prop) return 0;
    drmModePlaneRes *planes = drmModeGetPlaneResources(o->fd);
    if (!planes) return 0;
    for (uint32_t i = 0; i < planes->count_planes; ++i) {
        drmModePlane *p = drmModeGetPlane(o->fd, planes->planes[i]);
        if (!p) continue;
        if (p->crtc_id == o->saved->crtc_id && p->fb_id == o->buffers[o->front].fb)
            o->primary = p->plane_id;
        drmModeFreePlane(p);
    }
    drmModeFreePlaneResources(planes);
    if (o->primary) o->fb_prop = property(o->fd, o->primary, DRM_MODE_OBJECT_PLANE, "FB_ID");
    return o->fb_prop != 0;
}

/* Use only a free ARGB cursor plane on the selected CRTC. */
static int plane_value(int fd, uint32_t id, const char *name, uint64_t *value) {
    drmModeObjectProperties *props = drmModeObjectGetProperties(fd, id, DRM_MODE_OBJECT_PLANE);
    if (!props) return 0;
    int found = 0;
    for (uint32_t i = 0; i < props->count_props && !found; ++i) {
        drmModePropertyRes *p = drmModeGetProperty(fd, props->props[i]);
        if (!p) continue;
        if (!strcmp(p->name, name)) {
            *value = props->prop_values[i];
            found = 1;
        }
        drmModeFreeProperty(p);
    }
    drmModeFreeObjectProperties(props);
    return found;
}

static uint32_t cursor_plane(int fd, uint32_t crtc) {
    if (drmSetClientCap(fd, DRM_CLIENT_CAP_UNIVERSAL_PLANES, 1)) return 0;
    drmModeRes *res = drmModeGetResources(fd);
    if (!res) return 0;
    uint32_t mask = 0, result = 0;
    for (int i = 0; i < res->count_crtcs && i < 32; ++i)
        if (res->crtcs[i] == crtc) mask = 1u << i;
    drmModeFreeResources(res);
    drmModePlaneRes *planes = drmModeGetPlaneResources(fd);
    if (!planes) return 0;
    for (uint32_t i = 0; i < planes->count_planes && !result; ++i) {
        drmModePlane *p = drmModeGetPlane(fd, planes->planes[i]);
        if (!p) continue;
        uint64_t type;
        if (!p->crtc_id && !p->fb_id && (p->possible_crtcs & mask) &&
            plane_value(fd, p->plane_id, "type", &type) && type == DRM_PLANE_TYPE_CURSOR)
            for (uint32_t j = 0; j < p->count_formats; ++j)
                if (p->formats[j] == DRM_FORMAT_ARGB8888) result = p->plane_id;
        drmModeFreePlane(p);
    }
    drmModeFreePlaneResources(planes);
    return result;
}

static int cursor_buffer(int fd, struct buffer *b, const uint32_t *sprite) {
    uint32_t pitch[4] = {0}, handles[4] = {0}, offsets[4] = {0};
    uint64_t offset;
    if (drmModeCreateDumbBuffer(fd, 64, 64, 32, 0, &b->handle, pitch, &b->size)) return 0;
    handles[0] = b->handle;
    if (pitch[0] < 256 || b->size < 64ull * pitch[0] ||
        drmModeMapDumbBuffer(fd, b->handle, &offset)) return 0;
    void *map = mmap(NULL, b->size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, offset);
    if (map == MAP_FAILED) return 0;
    memset(map, 0, b->size);
    for (unsigned y = 0; y < 16; ++y)
        memcpy((unsigned char *)map + (size_t)y * pitch[0], sprite + y * 16, 64);
    munmap(map, b->size);
    return !drmModeAddFB2(fd, 64, 64, DRM_FORMAT_ARGB8888, handles, pitch, offsets, &b->fb, 0);
}

static int hide_cursor(struct output *o) {
    if (!o->cursor_visible) return 0;
    if (drmModeSetPlane(o->fd, o->cursor_plane, o->saved->crtc_id, 0, 0,
                        0, 0, 0, 0, 0, 0, 0, 0)) return errno ? errno : EIO;
    o->cursor_visible = 0;
    if (o->verify_flips) fprintf(stderr, "KMS cursor hidden\n");
    return 0;
}

/* Positive status permits software fallback only after hiding our plane.
   A negative status means that safe cleanup could not be confirmed. */
int x12_kms_cursor(struct output *o, const uint32_t *sprite, int x, int y) {
    if (!sprite) return -hide_cursor(o);
    if (x < 0 || y < 0 || (unsigned)x >= o->width || (unsigned)y >= o->height)
        return -EINVAL;
    const uint32_t crtc = o->saved->crtc_id;
    if (!o->cursor.fb) {
        if (o->verify_flips && drmSetClientCap(o->fd, DRM_CLIENT_CAP_ATOMIC, 1)) return ENOTSUP;
        o->cursor_plane = cursor_plane(o->fd, crtc);
        if (!o->cursor_plane || !cursor_buffer(o->fd, &o->cursor, sprite)) return ENOTSUP;
    }
    if (drmModeSetPlane(o->fd, o->cursor_plane, crtc, o->cursor.fb, 0,
                        x, y, 64, 64, 0, 0, 64u << 16, 64u << 16)) {
        int error = errno ? errno : EIO;
        int stop = hide_cursor(o);
        return stop ? -stop : error;
    }
    o->cursor_visible = 1;
    if (o->verify_flips) {
        uint64_t px, py, id;
        drmModeCrtc *active = drmModeGetCrtc(o->fd, crtc);
        uint32_t main_fb = o->direct ? o->direct : o->buffers[o->front].fb;
        int ok = active && active->buffer_id == main_fb &&
            plane_value(o->fd, o->cursor_plane, "FB_ID", &id) && id == o->cursor.fb &&
            plane_value(o->fd, o->cursor_plane, "CRTC_X", &px) && px == (unsigned)x &&
            plane_value(o->fd, o->cursor_plane, "CRTC_Y", &py) && py == (unsigned)y;
        if (active) drmModeFreeCrtc(active);
        fprintf(stderr, "KMS cursor plane=%u x=%d y=%d primary=%u verified=%d\n",
                o->cursor_plane, x, y, main_fb, ok);
        if (!ok) return -EIO;
    }
    return 0;
}

/* Read cached connector status. No forced EDID probe on the render loop.
   Only the connector owned at startup may be driven by this session. */
static int connector_state(struct output *o) {
    drmModeRes *res = drmModeGetResources(o->fd);
    if (!res) return DRM_MODE_UNKNOWNCONNECTION;
    int state = DRM_MODE_DISCONNECTED;
    unsigned others = 0;
    int complete = 1;
    for (int i = 0; i < res->count_connectors; i++) {
        uint32_t id = res->connectors[i];
        drmModeConnector *c = drmModeGetConnectorCurrent(o->fd, id);
        if (!c) {
            complete = 0;
            if (id == o->connector) state = DRM_MODE_UNKNOWNCONNECTION;
            continue;
        }
        if (id == o->connector) state = c->connection;
        else if (c->connection == DRM_MODE_CONNECTED) others++;
        drmModeFreeConnector(c);
    }
    drmModeFreeResources(res);
    if (complete && others != o->other_outputs) {
        o->other_outputs = others;
        fprintf(stderr, "KMS other connected outputs=%u\n", others);
    }
    return state;
}

/* Verify synchronous modesets before trusting the new geometry or
 * authorizing reuse of the previous scanout buffer. */
static int check_crtc(struct output *o, uint32_t fb, uint32_t x, uint32_t y,
                      uint32_t width, uint32_t height) {
    uint32_t id = o->saved->crtc_id;
    drmModeCrtc *active = drmModeGetCrtc(o->fd, id);
    if (!active) return EIO;
    int ok = active->crtc_id == id && active->mode_valid && active->buffer_id == fb &&
             active->x == x && active->y == y &&
             active->mode.hdisplay == width && active->mode.vdisplay == height;
    if (!ok || o->verify_flips)
        fprintf(stderr, "KMS crtc=%u fb=%u origin=%u,%u size=%ux%u verified=%d\n",
                id, active->buffer_id, active->x, active->y,
                active->mode.hdisplay, active->mode.vdisplay, ok);
    drmModeFreeCrtc(active);
    return ok ? 0 : EIO;
}

/* A legacy modeset with one connector would detach any cloned output.
 * Refuse the change if another route shares the CRTC or cannot be read. */
static int exclusive_crtc(int fd, uint32_t connector, uint32_t crtc) {
    drmModeRes *res = drmModeGetResources(fd);
    if (!res) return 0;
    int ok = 1;
    for (int i = 0; ok && i < res->count_connectors; ++i) {
        uint32_t id = res->connectors[i];
        if (id == connector) continue;
        drmModeConnector *c = drmModeGetConnectorCurrent(fd, id);
        if (!c) { ok = 0; break; }
        if (c->encoder_id) {
            drmModeEncoder *e = drmModeGetEncoder(fd, c->encoder_id);
            ok = e && e->crtc_id != crtc;
            if (e) drmModeFreeEncoder(e);
        }
        drmModeFreeConnector(c);
    }
    drmModeFreeResources(res);
    return ok;
}

/* 0 unchanged online, 1 offline, 2 reconnected, negative fatal error.
   Never infer buffer retirement from a disconnected cable alone. */
static int poll_connector(struct output *o) {
    if (o->pending || o->queued) return -EBUSY;
    int state = connector_state(o);
    uint32_t crtc = o->saved->crtc_id;
    if (o->active) {
        if (state != DRM_MODE_DISCONNECTED) return 0;
        int error = hide_cursor(o);
        if (error) return -error;
        if (drmModeSetCrtc(o->fd, crtc, 0, 0, 0, NULL, 0, NULL))
            return -(errno ? errno : EIO);
        o->active = 0;
        if (o->release) {
            if (drmSyncobjSignal(o->fd, &o->release, 1)) return -EIO;
            drmSyncobjDestroy(o->fd, o->release);
            o->release = 0;
        }
        if (o->direct && drmModeRmFB(o->fd, o->direct)) return -EIO;
        o->direct = 0;
        fprintf(stderr, "KMS connector=%u disconnected, scanout disabled\n", o->connector);
        return 1;
    }
    if (state != DRM_MODE_CONNECTED || !exclusive_crtc(o->fd, o->connector, crtc)) return 1;
    drmModeConnector *c = drmModeGetConnectorCurrent(o->fd, o->connector);
    if (!c) return 1;
    int restored = 0;
    for (int i = 0; c->connection == DRM_MODE_CONNECTED && i < c->count_modes; i++) {
        drmModeModeInfo *mode = &c->modes[i];
        if (mode->hdisplay != o->width || mode->vdisplay != o->height ||
            (mode->flags & DRM_MODE_FLAG_INTERLACE)) continue;
        /* Do not show a stale window while waiting for a fresh full redraw. */
        memset(o->buffers[0].pixels, 0, o->buffers[0].size);
        restored = !drmModeSetCrtc(o->fd, crtc, o->buffers[0].fb, 0, 0,
                                   &o->connector, 1, mode);
        break;
    }
    drmModeFreeConnector(c);
    if (!restored) return 1;
    o->active = 1;
    o->front = 0;
    if (check_crtc(o, o->buffers[0].fb, 0, 0, o->width, o->height)) return -EIO;
    fprintf(stderr, "KMS connector=%u reconnected %ux%u\n", o->connector, o->width, o->height);
    return 2;
}

int x12_kms_poll_output(struct output *o) {
    int primary = poll_connector(o);
    if (primary < 0 || !o->secondary) return primary;
    int secondary = poll_connector(o->secondary);
    if (secondary < 0) return secondary;
    /* Pause the pair until both connectors can accept the same full repaint. */
    if (primary == 1 || secondary == 1) return 1;
    return primary == 2 || secondary == 2 ? 2 : 0;
}

int x12_kms_stop(struct output *o) {
    int secondary = o->secondary ? x12_kms_stop(o->secondary) : 0;
    int error = hide_cursor(o);
    if (o->cursor.fb) drmModeRmFB(o->fd, o->cursor.fb);
    if (o->cursor.handle) drmModeDestroyDumbBuffer(o->fd, o->cursor.handle);
    drmModeCrtc *c = o->saved;
    if (o->active) {
        if (drmModeSetCrtc(o->fd, c->crtc_id, c->buffer_id, c->x, c->y,
                           &o->connector, 1, &c->mode))
            error = errno ? errno : EIO;
        else if (check_crtc(o, c->buffer_id, c->x, c->y, c->mode.hdisplay, c->mode.vdisplay))
            error = EIO;
    }
    if (o->release) {
        /* VT restoration is synchronous. Never signal on a failed restore. */
        if (!error && drmSyncobjSignal(o->fd, &o->release, 1)) error = EIO;
        drmSyncobjDestroy(o->fd, o->release);
    }
    if (o->queued) drmModeRmFB(o->fd, o->queued);
    if (o->direct) drmModeRmFB(o->fd, o->direct);
    for (int i = 0; i < 2; i++) {
        struct buffer *b = &o->buffers[i];
        if (b->pixels != MAP_FAILED) munmap(b->pixels, b->size);
        if (b->fb) drmModeRmFB(o->fd, b->fb);
        if (b->handle) drmModeDestroyDumbBuffer(o->fd, b->handle);
    }
    if (c) drmModeFreeCrtc(c);
    free(o);
    return error ? error : secondary;
}

static struct output *start_mode(int fd, uint32_t width, uint32_t height,
                                 uint32_t *pitch, uint32_t wanted, const struct output *old) {
    if (!drmIsMaster(fd) && drmSetMaster(fd)) return NULL;
    struct output *o = calloc(1, sizeof(*o));
    if (!o) return NULL;
    o->fd = fd;
    const char *verify = getenv("X12_KMS_VERIFY_FLIPS");
    o->verify_flips = verify && !strcmp(verify, "1");
    o->width = width;
    o->height = height;
    o->buffers[0].pixels = o->buffers[1].pixels = MAP_FAILED;
    drmModeRes *resources = drmModeGetResources(fd);
    drmModeConnector *selected = NULL;
    drmModeEncoder *encoder = NULL;
    drmModeModeInfo *mode = NULL;
    int error;
    if (!resources) goto fail;
    for (int i = 0; i < resources->count_connectors; i++) {
        if (wanted && resources->connectors[i] != wanted) continue;
        drmModeConnector *c = drmModeGetConnector(fd, resources->connectors[i]);
        if (!c) goto fail;
        if (c->connection == DRM_MODE_CONNECTED) {
            if (selected) {
                drmModeFreeConnector(c);
                errno = ENOTSUP;
                goto fail;
            }
            selected = c;
        } else {
            drmModeFreeConnector(c);
        }
    }
    if (!selected || !selected->encoder_id) { errno = ENODEV; goto fail; }
    o->connector = selected->connector_id;
    encoder = drmModeGetEncoder(fd, selected->encoder_id);
    if (!encoder) goto fail;
    if (!encoder->crtc_id || !exclusive_crtc(fd, o->connector, encoder->crtc_id)) {
        errno = EBUSY;
        goto fail;
    }
    o->saved = drmModeGetCrtc(fd, encoder->crtc_id);
    if (!o->saved || !o->saved->mode_valid || !o->saved->buffer_id) {
        errno = ENOTSUP;
        goto fail;
    }
    if (old && (old->connector != o->connector ||
                old->saved->crtc_id != o->saved->crtc_id ||
                o->saved->buffer_id != (old->direct ? old->direct : old->buffers[old->front].fb))) {
        errno = EBUSY;
        goto fail;
    }
    for (int i = 0; i < selected->count_modes; i++) {
        drmModeModeInfo *m = &selected->modes[i];
        if (m->hdisplay == width && m->vdisplay == height &&
            !(m->flags & DRM_MODE_FLAG_INTERLACE)) {
            mode = m;
            break;
        }
    }
    if (!mode) { errno = EINVAL; goto fail; }
    for (int i = 0; i < 2; i++) {
        struct buffer *b = &o->buffers[i];
        uint32_t stride;
        if (drmModeCreateDumbBuffer(fd, width, height, 32, 0, &b->handle, &stride, &b->size))
            goto fail;
        if (stride < 4 * width || stride > 32768 || b->size < (uint64_t)stride * height ||
            (i && stride != *pitch)) {
            errno = EOVERFLOW;
            goto fail;
        }
        o->pitch = *pitch = stride;
        if (drmModeAddFB(fd, width, height, 24, 32, stride, b->handle, &b->fb)) goto fail;
        uint64_t offset;
        if (drmModeMapDumbBuffer(fd, b->handle, &offset)) goto fail;
        b->pixels = mmap(NULL, b->size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, offset);
        if (b->pixels == MAP_FAILED) goto fail;
        memset(b->pixels, 0, b->size);
    }
    if (drmModeSetCrtc(fd, o->saved->crtc_id, o->buffers[0].fb, 0, 0, &o->connector, 1, mode))
        goto fail;
    o->active = 1;
    if (o->verify_flips) {
        uint64_t monotonic = 0;
        if (drmGetCap(fd, DRM_CAP_TIMESTAMP_MONOTONIC, &monotonic)) monotonic = 0;
        fprintf(stderr, "KMS timing monotonic=%d clock_khz=%u htotal=%u vtotal=%u flags=%u vscan=%u\n",
                monotonic == 1, mode->clock, mode->htotal, mode->vtotal, mode->flags, mode->vscan);
    }
    fprintf(stderr, "KMS connector=%u crtc=%u buffers=%u,%u mode=%ux%u pitch=%u\n",
            o->connector, encoder->crtc_id, o->buffers[0].fb, o->buffers[1].fb, width, height, *pitch);
fail:
    error = errno;
    if (encoder) drmModeFreeEncoder(encoder);
    if (selected) drmModeFreeConnector(selected);
    if (resources) drmModeFreeResources(resources);
    if (o->active) return o;
    x12_kms_stop(o);
    errno = error ? error : EIO;
    return NULL;
}

struct output *x12_kms_start(int fd, uint32_t width, uint32_t height, uint32_t *pitch,
                                 uint32_t *connector) {
    struct output *o = start_mode(fd, width, height, pitch, *connector, NULL);
    if (o) *connector = o->connector;
    return o;
}

/* The second output uses its own pair of mapped pages and saved console state.
 * Never share a framebuffer ID between the two controllers. */
int x12_kms_attach(struct output *o, uint32_t connector, uint32_t pitch, int extended) {
    if (extended && o->width > 2048) return EINVAL;
    if (!connector || connector == o->connector || o->secondary) return EINVAL;
    if (!o->active || o->pending || o->queued || o->direct || o->release) return EBUSY;
    uint32_t stride = 0;
    struct output *m = start_mode(o->fd, o->width, o->height, &stride, connector, NULL);
    if (!m) return errno ? errno : EIO;
    if (stride != pitch || m->saved->crtc_id == o->saved->crtc_id ||
        check_crtc(m, m->buffers[0].fb, 0, 0, m->width, m->height) ||
        check_crtc(o, o->buffers[0].fb, 0, 0, o->width, o->height)) {
        int error = x12_kms_stop(m);
        return error ? error : EIO;
    }
    o->secondary = m;
    o->extended = extended;
    fprintf(stderr, "KMS %s connectors=%u,%u pitch=%u\n",
            extended ? "extended" : "mirror", o->connector, m->connector, pitch);
    return 0;
}

/* Build both replacement pages before changing the active CRTC. Keep
 * the original VT restoration target across any number of modesets. */
int x12_kms_resize(struct output *o, uint32_t width, uint32_t height, uint32_t *pitch) {
    if (o->secondary) return ENOTSUP;
    if (!o->active || o->pending || o->queued || o->release) return EBUSY;
    struct output *next = start_mode(o->fd, width, height, pitch, o->connector, o);
    if (!next) return errno ? errno : EIO;
    struct output old = *o;
    *o = *next;
    *next = old;
    next->saved = o->saved;
    o->saved = old.saved;
    next->active = 0;
    /* The modeset completed synchronously. Negative errors after commit
       require shutdown with the new state, never retry the old geometry. */
    if (x12_kms_stop(next)) return -EIO;
    return -check_crtc(o, o->buffers[0].fb, 0, 0, width, height);
}

int x12_kms_copy(struct output *o, size_t offset, const unsigned char *src, size_t len) {
    if (o->pending) return EBUSY;
    if (o->extended) {
        /* Damage can start inside either half and span multiple padded rows. */
        if (o->secondary->pending) return EBUSY;
        size_t half = (size_t)o->width * 4, total = half * 2 * o->height;
        if (offset > total || len > total - offset) return EOVERFLOW;
        while (len) {
            size_t column = offset % half;
            size_t chunk = half - column;
            if (chunk > len) chunk = len;
            struct output *dst = (offset / half) % 2 ? o->secondary : o;
            size_t row = offset / (2 * half);
            memcpy(dst->buffers[1 - dst->front].pixels + row * dst->pitch + column, src, chunk);
            offset += chunk;
            src += chunk;
            len -= chunk;
        }
        return 0;
    }
    struct buffer *b = &o->buffers[1 - o->front];
    if (offset > b->size || len > b->size - offset) return EOVERFLOW;
    if (o->secondary) {
        int error = x12_kms_copy(o->secondary, offset, src, len);
        if (error) return error;
    }
    memcpy(b->pixels + offset, src, len);
    return 0;
}

static void flipped(int fd, unsigned seq, unsigned sec, unsigned usec, void *data) {
    (void)fd;
    struct output *o = data;
    o->sequence = seq;
    o->flip_us = (uint64_t)sec * 1000000 + usec;
    /* Match the actual callback to the client interval independently
       of the kernel's vblank timestamp, which may lead delivery. */
    if (o->verify_flips) {
        struct timespec ts;
        o->callback_ns = clock_gettime(CLOCK_MONOTONIC, &ts) ? 0 :
            (uint64_t)ts.tv_sec * 1000000000 + ts.tv_nsec;
    }
    if (!o->queued) o->front = 1 - o->front;
    o->pending = 0;
}

static int64_t now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

/* The replacement commit's OUT_FENCE retires the previous scanout.
   Publish it immediately, before waiting for the page flip event. */
typedef int (*queue_wait_fn)(int);
static int replace_fenced(struct output *o, uint32_t fb, queue_wait_fn queue_wait) {
    drmModeAtomicReq *req = drmModeAtomicAlloc();
    if (!req) return ENOMEM;
    int fence = -1, error = 0;
    if (drmModeAtomicAddProperty(req, o->primary, o->fb_prop, fb) < 0 ||
        drmModeAtomicAddProperty(req, o->saved->crtc_id, o->fence_prop,
                                 (uintptr_t)&fence) < 0 ||
        drmModeAtomicCommit(o->fd, req, DRM_MODE_ATOMIC_NONBLOCK | DRM_MODE_PAGE_FLIP_EVENT, o)) {
        error = errno ? errno : EIO;
    } else {
        o->pending = 1;
        if (queue_wait) {
            /* On the display thread, order all future page writes after
               retirement, before blocking for the flip event. */
            int state = fence < 0 ? 0 : queue_wait(fence);
            if (!state) error = EIO;
            if (o->verify_flips || error)
                fprintf(stderr, "KMS release retired=%u next=%u EGL_wait=%s\n",
                        o->direct ? o->direct : o->buffers[o->front].fb, fb,
                        state == 2 ? "pending" : state == 1 ? "signaled" : "failed");
        } else {
            if (fence < 0 || drmSyncobjImportSyncFile(o->fd, o->release, fence)) error = EIO;
            drmSyncobjDestroy(o->fd, o->release);
            o->release = 0;
        }
    }
    if (fence >= 0) close(fence);
    drmModeAtomicFree(req);
    return error;
}

static int switch_fb(struct output *o, uint32_t fb, queue_wait_fn queue_wait) {
    if (!o->active) return ENODEV;
    if (o->pending) return EBUSY;
    if (o->release || queue_wait) {
        int error = replace_fenced(o, fb, queue_wait);
        if (error) return error;
    } else if (drmModePageFlip(o->fd, o->saved->crtc_id, fb,
                        DRM_MODE_PAGE_FLIP_EVENT, o))
        return errno ? errno : EIO;
    o->pending = 1;
    drmEventContext events = { .version = 2, .page_flip_handler = flipped };
    struct pollfd pfd = { .fd = o->fd, .events = POLLIN };
    int64_t deadline = now_ms() + 2000;
    while (o->pending) {
        int64_t remaining = deadline - now_ms();
        if (remaining <= 0) return ETIMEDOUT;
        int result = poll(&pfd, 1, (int)remaining);
        if (result < 0 && errno == EINTR) continue;
        if (result < 0) return EIO;
        if (!result) return ETIMEDOUT;
        if (!(pfd.revents & POLLIN) || drmHandleEvent(o->fd, &events)) return EIO;
    }
    /* Only the completed flip retires the old scanout. On timeout keep
       both FBs pinned until stop restores the saved CRTC. */
    uint32_t retired = o->direct;
    o->direct = o->queued;
    o->queued = 0;
    /* The new buffer is already live. Never report a recoverable import
       error to the caller after the page flip has completed. */
    if (retired && drmModeRmFB(o->fd, retired)) return EIO;
    if (o->verify_flips) {
        drmModeCrtc *current = drmModeGetCrtc(o->fd, o->saved->crtc_id);
        int match = current && current->mode_valid && current->buffer_id == fb;
        fprintf(stderr, "KMS flip seq=%u crtc=%u flip_us=%llu callback_ns=%llu path=%s expected=%u active=%u verified=%d\n",
                o->sequence, o->saved->crtc_id, (unsigned long long)o->flip_us,
                (unsigned long long)o->callback_ns, o->direct ? "prime" : "dumb",
                fb, current ? current->buffer_id : 0, match);
        if (current) drmModeFreeCrtc(current);
        if (!match) return EIO;
    }
    return 0;
}

int x12_kms_flip(struct output *o) {
    /* One outstanding event per descriptor. A second failure must propagate
     * even if the primary already changed. Never acknowledge a partial pair. */
    struct output *m = o->secondary;
    if (m && (!m->active || m->pending)) return m->pending ? EBUSY : ENODEV;
    int error = switch_fb(o, o->buffers[1 - o->front].fb, NULL);
    if (error || !m) return error;
    return switch_fb(m, m->buffers[1 - m->front].fb, NULL);
}

/* Internal trusted-producer path only. The producer guarantees a complete
   linear XRGB8888 frame and keeps it immutable through the NEXT flip.
   Resume composition with a full redraw of both software buffers. */
static int import_page(struct output *o, int dma, uint32_t pitch, uint32_t *page) {
    if (o->pending) return EBUSY;
    struct stat st;
    if (fstat(dma, &st)) return errno;
    if (pitch % 4 || pitch < 4ull * o->width || pitch > 32768 ||
        st.st_size < 0 || (uint64_t)st.st_size < (uint64_t)pitch * o->height)
        return EINVAL;
    uint32_t handles[4] = {0}, pitches[4] = {pitch}, offsets[4] = {0};
    if (drmPrimeFDToHandle(o->fd, dma, handles)) return errno ? errno : EIO;
    /* PRIME may return an existing handle on this DRM file description. */
    if (handles[0] == o->buffers[0].handle || handles[0] == o->buffers[1].handle ||
        (o->secondary && (handles[0] == o->secondary->buffers[0].handle ||
                       handles[0] == o->secondary->buffers[1].handle)))
        return EINVAL;
    uint32_t fb = 0;
    int rc = drmModeAddFB2(o->fd, o->width, o->height, DRM_FORMAT_XRGB8888,
                           handles, pitches, offsets, &fb, 0);
    int error = rc ? (errno ? errno : EIO) : 0;
    /* The framebuffer now holds its own reference to the storage. */
    drmCloseBufferHandle(o->fd, handles[0]);
    if (!error) *page = fb;
    return error;
}

/* Hardware diagnostic. Register and immediately remove our own inactive
   framebuffer. No master request, modeset, plane update or page flip. */
int x12_kms_check_page(int fd, int dma, uint32_t w, uint32_t h, uint32_t pitch) {
    struct output probe = { .fd = fd, .width = w, .height = h };
    uint32_t page;
    int error = import_page(&probe, dma, pitch, &page);
    if (error) return error;
    return drmModeRmFB(fd, page) ? (errno ? errno : EIO) : 0;
}

/* An accepted commit may still own the page. Only undo registrations
 * which were never submitted, and never turn an uncertain flip into a
 * recoverable import rejection. */
static int discard_queued(struct output *o) {
    if (!o->queued || o->pending) return EIO;
    if (drmModeRmFB(o->fd, o->queued)) return EIO;
    o->queued = 0;
    return 0;
}

int x12_kms_present_pages(struct output *o, int dma, int right, uint32_t pitch, queue_wait_fn queue_wait) {
    if ((right >= 0) != o->extended) return EINVAL;
    struct output *m = o->secondary;
    if (o->queued || o->pending || (m && (m->queued || m->pending))) return EBUSY;
    if (!o->active || (m && !m->active)) return ENODEV;
    if (queue_wait && (o->release || (!o->fb_prop && !x12_kms_release_capable(o)) ||
        (m && (m->release || (!m->fb_prop && !x12_kms_release_capable(m)))))) return ENOTSUP;

    /* A mirror shares storage. An extended desktop has one page per side. */
    int error = import_page(o, dma, pitch, &o->queued);
    if (error) return error;
    if (m) {
        error = import_page(o, o->extended ? right : dma, pitch, &m->queued);
        if (error) return discard_queued(o) ? EIO : error;
    }
    error = switch_fb(o, o->queued, queue_wait);
    if (error) {
        if (m && discard_queued(m)) error = EIO;
        return discard_queued(o) ? EIO : error;
    }
    if (!m) return 0;

    /* After the first commit the pair cannot safely retry or reuse the
     * page on a second-controller failure. Stop and restore both CRTCs. */
    error = switch_fb(m, m->queued, queue_wait);
    if (error) {
        if (m->queued && !m->pending) discard_queued(m);
        fprintf(stderr, "KMS GPU secondary failed errno=%d\n", error);
        return EIO;
    }
    return 0;
}

int x12_kms_prime_wait(struct output *o, int dma, uint32_t pitch, queue_wait_fn queue_wait) {
    return x12_kms_present_pages(o, dma, -1, pitch, queue_wait);
}

int x12_kms_prime_flip(struct output *o, int dma, uint32_t pitch) {
    return x12_kms_prime_wait(o, dma, pitch, NULL);
}

int x12_kms_prime_release(struct output *o, int dma, uint32_t pitch, int sync_fd) {
    if (o->secondary || !o->fb_prop) return ENOTSUP;
    uint32_t handle;
    if (drmSyncobjFDToHandle(o->fd, sync_fd, &handle)) return EBADF;
    /* Only a fresh, empty binary syncobj is a valid destination. */
    int previous = -1;
    if (!drmSyncobjExportSyncFile(o->fd, handle, &previous) || errno != EINVAL) {
        if (previous >= 0) close(previous);
        drmSyncobjDestroy(o->fd, handle);
        return EBADF;
    }
    int rc = x12_kms_prime_flip(o, dma, pitch);
    if (rc) drmSyncobjDestroy(o->fd, handle);
    else o->release = handle;
    return rc;
}
