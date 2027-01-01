/* Physical transition check. Build once as the client and once as a
 * read-only observer of the test server's framebuffer registrations. */
#define _GNU_SOURCE
#include <assert.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <linux/dma-buf.h>
#include <stdio.h>
#include <sys/mman.h>
#include <sys/ioctl.h>
#include <sys/stat.h>
#include <unistd.h>
#include <xf86drm.h>
#include <xf86drmMode.h>
#include <drm_fourcc.h>

static uint32_t color(unsigned x, unsigned y, unsigned phase) {
    const uint32_t rgb[] = {0x123456, 0x27cfad, 0xf3ba48, 0x8949cb};
    return rgb[((x / 160) + (y / 120) + phase) % 4];
}

#ifdef OBSERVE
/* Validate all visible pixels before submission, ignoring X and padding.
 * The log checker pairs this ID with the active CRTC after the event. */
int drmModeAddFB2(int fd, uint32_t w, uint32_t h, uint32_t format,
                  const uint32_t handles[4], const uint32_t pitches[4],
                  const uint32_t offsets[4], uint32_t *id, uint32_t flags) {
    __typeof__(&drmModeAddFB2) add = dlsym(RTLD_NEXT, "drmModeAddFB2");
    assert(add);
    int rc = add(fd, w, h, format, handles, pitches, offsets, id, flags);
    if (rc || format != DRM_FORMAT_XRGB8888) return rc;
    int dma;
    if (drmPrimeHandleToFD(fd, handles[0], DRM_CLOEXEC, &dma)) return rc;
    struct stat st;
    size_t bytes = (size_t)pitches[0]*h;
    struct dma_buf_sync sync = { .flags = DMA_BUF_SYNC_READ | DMA_BUF_SYNC_START };
    if (!fstat(dma, &st) && st.st_size >= (off_t)bytes && !ioctl(dma, DMA_BUF_IOCTL_SYNC, &sync)) {
        unsigned char *map = mmap(NULL, bytes, PROT_READ, MAP_SHARED, dma, 0);
        if (map != MAP_FAILED) {
            unsigned first = 0, covered = 0, second = 0;
            for (unsigned y=0; y<h; ++y) {
                uint32_t *row = (uint32_t *)(map + (size_t)pitches[0]*y);
                for (unsigned x=0; x<w; ++x) {
                    uint32_t pixel = row[x] & 0xffffff;
                    first += pixel != color(x,y,0);
                    second += pixel != color(x,y,1);
                    covered += pixel != ((x>=80 && x<320 && y>=60 && y<204)
                                         ? 0xee3366 : color(x,y,0));
                }
            }
            fprintf(stderr, "TEST page=%u inode=%lu scene=%s\n", *id, (unsigned long)st.st_ino,
                    !first ? "first" : !covered ? "covered" : !second ? "second" : "other");
            munmap(map,bytes);
        }
        sync.flags = DMA_BUF_SYNC_READ | DMA_BUF_SYNC_END;
        if (ioctl(dma, DMA_BUF_IOCTL_SYNC, &sync)) fprintf(stderr, "TEST sync failed\n");
    }
    close(dma);
    return rc;
}
#else
#include <x12.h>
static int page(unsigned w, unsigned h, unsigned phase, uint32_t *pitch) {
    int fd = open("/dev/dri/card0", O_RDWR|O_CLOEXEC), dma;
    uint32_t handle;
    uint64_t bytes, offset;
    assert(fd >= 0 && !drmModeCreateDumbBuffer(fd,w,h,32,0,&handle,pitch,&bytes));
    assert(!drmModeMapDumbBuffer(fd,handle,&offset));
    unsigned char *map = mmap(NULL,bytes,PROT_READ|PROT_WRITE,MAP_SHARED,fd,offset);
    assert(map != MAP_FAILED);
    for (unsigned y=0; y<h; ++y) {
        uint32_t *row = (uint32_t *)(map+(size_t)y * *pitch);
        for (unsigned x=0; x<w; ++x) row[x]=color(x,y,phase);
    }
    munmap(map,bytes);
    assert(!drmPrimeHandleToFD(fd,handle,DRM_CLOEXEC|DRM_RDWR,&dma));
    struct stat st;
    assert(!fstat(dma,&st));
    printf("client phase=%u inode=%lu\n",phase,(unsigned long)st.st_ino);
    close(fd);
    return dma;
}

int main(int argc, char **argv) {
    unsigned w,h;
    assert(argc==3 && sscanf(argv[2],"%ux%u",&w,&h)==2);
    uint32_t caps, pitch[2], pixel;
    X12 *c=x12_connect_v02(argv[1],X12_CAP_PRIME|X12_CAP_SCALE,0,&caps);
    assert(c && caps==(X12_CAP_PRIME|X12_CAP_SCALE));
    int a=page(w,h,0,&pitch[0]), b=page(w,h,1,&pitch[1]);
    assert(!x12_create_window(c,1,0,0,w,h));
    assert(!x12_create_image(c,1,w,h));
    assert(!x12_fill(c,1,0,0,w,h,0x454545));
    assert(!x12_present(c,1,1));
    sleep(1);
    assert(!x12_prime_flip(c,1,a,w,h,pitch[0]));
    sleep(2);
    X12 *overlay=x12_connect(argv[1]);
    assert(overlay && !x12_create_window(overlay,1,80,60,240,144));
    assert(!x12_create_image(overlay,1,240,144));
    assert(!x12_fill(overlay,1,0,0,240,144,0xee3366));
    assert(!x12_present(overlay,1,1));
    assert(x12_prime_flip(c,1,b,w,h,pitch[1])==4);
    sleep(2);
    x12_close(overlay);
    sleep(2);
    assert(!x12_prime_flip(c,1,b,w,h,pitch[1]));
    sleep(2);
    assert(!x12_prime_end(c,1));
    assert(!x12_read_output_pixel(c,81,61,&pixel) && pixel==color(81,61,1));
    close(a);
    close(b);
    x12_close(c);
    puts("PASS direct overlap and resubmission");
    return 0;
}
#endif
