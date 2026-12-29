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
    int fd, active, front, pending;
    drmModeCrtc *saved;
    uint32_t connector;
    uint32_t width, height, direct, queued;
    uint32_t primary, fb_prop, fence_prop, release;
    struct buffer buffers[2];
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

int x12_kms_stop(struct output *o) {
    int error = 0;
    drmModeCrtc *c = o->saved;
    if (o->active && drmModeSetCrtc(o->fd, c->crtc_id, c->buffer_id, c->x, c->y,
                                   &o->connector, 1, &c->mode))
        error = errno ? errno : EIO;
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
    return error;
}

struct output *x12_kms_start(int fd, uint32_t width, uint32_t height, uint32_t *pitch) {
    if (!drmIsMaster(fd) && drmSetMaster(fd)) return NULL;
    struct output *o = calloc(1, sizeof(*o));
    if (!o) return NULL;
    o->fd = fd;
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
    o->saved = drmModeGetCrtc(fd, encoder->crtc_id);
    if (!o->saved || !o->saved->mode_valid || !o->saved->buffer_id) {
        errno = ENOTSUP;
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
        *pitch = stride;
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

int x12_kms_copy(struct output *o, size_t offset, const unsigned char *src, size_t len) {
    if (o->pending) return EBUSY;
    struct buffer *b = &o->buffers[1 - o->front];
    if (offset > b->size || len > b->size - offset) return EOVERFLOW;
    memcpy(b->pixels + offset, src, len);
    return 0;
}

static void flipped(int fd, unsigned seq, unsigned sec, unsigned usec, void *data) {
    (void)fd; (void)seq; (void)sec; (void)usec;
    struct output *o = data;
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
static int replace_fenced(struct output *o, uint32_t fb) {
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
        if (fence < 0 || drmSyncobjImportSyncFile(o->fd, o->release, fence)) error = EIO;
        drmSyncobjDestroy(o->fd, o->release);
        o->release = 0;
    }
    if (fence >= 0) close(fence);
    drmModeAtomicFree(req);
    return error;
}

static int switch_fb(struct output *o, uint32_t fb) {
    if (o->pending) return EBUSY;
    if (o->release) {
        int error = replace_fenced(o, fb);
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
    return 0;
}

int x12_kms_flip(struct output *o) {
    return switch_fb(o, o->buffers[1 - o->front].fb);
}

/* Internal trusted-producer path only. The producer guarantees a complete
   linear XRGB8888 frame and keeps it immutable through the NEXT flip.
   Resume composition with a full redraw of both software buffers. */
int x12_kms_prime_flip(struct output *o, int dma, uint32_t pitch) {
    if (o->pending) return EBUSY;
    struct stat st;
    if (fstat(dma, &st)) return errno;
    if (pitch % 4 || pitch < 4ull * o->width || pitch > 32768 ||
        st.st_size < 0 || (uint64_t)st.st_size < (uint64_t)pitch * o->height)
        return EINVAL;
    uint32_t handles[4] = {0}, pitches[4] = {pitch}, offsets[4] = {0};
    if (drmPrimeFDToHandle(o->fd, dma, handles)) return errno ? errno : EIO;
    /* PRIME may return an existing handle on this DRM file description. */
    if (handles[0] == o->buffers[0].handle || handles[0] == o->buffers[1].handle)
        return EINVAL;
    uint32_t fb = 0;
    int rc = drmModeAddFB2(o->fd, o->width, o->height, DRM_FORMAT_XRGB8888,
                           handles, pitches, offsets, &fb, 0);
    int error = rc ? (errno ? errno : EIO) : 0;
    /* The framebuffer now holds its own reference to the storage. */
    drmCloseBufferHandle(o->fd, handles[0]);
    if (error) return error;
    o->queued = fb;
    error = switch_fb(o, fb);
    if (error && !o->pending && o->queued) {
        drmModeRmFB(o->fd, o->queued);
        o->queued = 0;
    }
    return error;
}

int x12_kms_prime_release(struct output *o, int dma, uint32_t pitch, int sync_fd) {
    if (!o->fb_prop) return ENOTSUP;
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
