/* Test-only interposer for the three hello clients in test-kms-tty.sh.
 * Call the real driver with an invalid pitch on the fourth PRIME import.
 * Inspect each subsequent CPU page before the unmodified page flip. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <stdio.h>
#include <sys/mman.h>
#include <xf86drm.h>
#include <xf86drmMode.h>
#include <drm_fourcc.h>

static unsigned imports, frames;
static struct page {
    int fd;
    uint32_t id, handle, pitch, width, height;
} pages[2];
static unsigned count;

int drmModeAddFB(int fd, uint32_t w, uint32_t h, uint8_t depth, uint8_t bpp,
                 uint32_t stride, uint32_t handle, uint32_t *id) {
    __typeof__(&drmModeAddFB) add = dlsym(RTLD_NEXT, "drmModeAddFB");
    if (!add) { errno = ENOSYS; return -1; }
    int rc = add(fd, w, h, depth, bpp, stride, handle, id);
    if (!rc && count < 2 && bpp == 32)
        pages[count++] = (struct page){fd, *id, handle, stride, w, h};
    return rc;
}

int drmModeAddFB2(int fd, uint32_t w, uint32_t h, uint32_t format,
                  const uint32_t handles[4], const uint32_t strides[4],
                  const uint32_t offsets[4], uint32_t *id, uint32_t flags) {
    __typeof__(&drmModeAddFB2) add = dlsym(RTLD_NEXT, "drmModeAddFB2");
    if (!add) { errno = ENOSYS; return -1; }
    if (count == 2 && fd == pages[0].fd && format == DRM_FORMAT_XRGB8888 &&
        w == pages[0].width && h == pages[0].height && ++imports == 4) {
        const uint32_t invalid[4] = {0};
        int rc = add(fd, w, h, format, handles, invalid, offsets, id, flags);
        int saved = errno;
        fprintf(stderr, "TEST invalid pitch import=4 errno=%d\n", rc ? saved : 0);
        errno = saved;
        return rc;
    }
    return add(fd, w, h, format, handles, strides, offsets, id, flags);
}

static void check_page(const struct page *p) {
    uint64_t offset;
    if (drmModeMapDumbBuffer(p->fd, p->handle, &offset)) return;
    size_t size = (size_t)p->pitch * p->height;
    unsigned char *map = mmap(NULL, size, PROT_READ, MAP_SHARED, p->fd, offset);
    if (map == MAP_FAILED) return;
    unsigned bad = 0;
    /* hello.c alternates a visible window with an empty desktop. */
    for (unsigned y = 0; y < p->height; y++) {
        const uint32_t *row = (const uint32_t *)(map + (size_t)y * p->pitch);
        for (unsigned x = 0; x < p->width; x++) {
            uint32_t rgb = 0;
            if (!(frames % 2) && x >= 200 && x < 440 && y >= 128 && y < 272)
                rgb = x >= 248 && x < 392 && y >= 176 && y < 224 ? 0x42d6ac : 0x14263d;
            bad += (row[x] & 0xffffff) != rgb;
        }
    }
    munmap(map, size);
    fprintf(stderr, "TEST CPU fb=%u pixels=%u mismatches=%u\n",
            p->id, p->width * p->height, bad);
    frames++;
}

int drmModePageFlip(int fd, uint32_t crtc, uint32_t fb, uint32_t flags, void *data) {
    __typeof__(&drmModePageFlip) flip = dlsym(RTLD_NEXT, "drmModePageFlip");
    if (!flip) { errno = ENOSYS; return -1; }
    for (unsigned i = 0; i < count; i++)
        if (pages[i].id == fb && pages[i].fd == fd) check_page(&pages[i]);
    return flip(fd, crtc, fb, flags, data);
}
