/* One outstanding fullscreen update. No drawing or logging in timed calls. */
#define _GNU_SOURCE
#include <assert.h>
#include <fcntl.h>
#include <inttypes.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <xf86drm.h>
#include <xf86drmMode.h>
#include <x12.h>

enum { WARM = 10, COUNT = 60 };
static const unsigned colors[] = {0x26384a, 0x293b4d};

static uint64_t now_ns(void) {
    struct timespec ts;
    assert(!clock_gettime(CLOCK_MONOTONIC, &ts));
    return (uint64_t)ts.tv_sec * 1000000000 + ts.tv_nsec;
}

static int page(unsigned w, unsigned h, unsigned color, uint32_t *pitch) {
    int card = open("/dev/dri/card0", O_RDWR | O_CLOEXEC), dma;
    uint32_t handle;
    uint64_t size, offset;
    assert(card >= 0 && !drmModeCreateDumbBuffer(card,w,h,32,0,&handle,pitch,&size));
    assert(!drmModeMapDumbBuffer(card,handle,&offset));
    unsigned char *map = mmap(NULL,size,PROT_READ|PROT_WRITE,MAP_SHARED,card,offset);
    assert(map != MAP_FAILED);
    for (unsigned y=0; y<h; ++y) {
        uint32_t *row = (uint32_t *)(map + (size_t)y * *pitch);
        for (unsigned x=0; x<w; ++x) row[x] = color;
    }
    assert(!munmap(map,size));
    assert(!drmPrimeHandleToFD(card,handle,DRM_CLOEXEC|DRM_RDWR,&dma));
    close(card);
    return dma;
}

static void composed(X12 *c, unsigned window, unsigned cookie, unsigned completion) {
    const unsigned image = 1;
    assert(!x12_queue_present_async(c,window,image,cookie));
    assert(!x12_flush_batch(c) && !x12_next_reply(c));
    for (unsigned i=0; i<2; ++i) {
        X12Event e;
        assert(!x12_next_event(c,&e));
        assert(e.window == window && e.a == image && e.b == cookie);
        assert(e.type == (i ? completion : X12_BUFFER_RELEASE));
    }
}

int main(int argc, char **argv) {
    unsigned w,h;
    assert(argc == 4 && sscanf(argv[2],"%ux%u",&w,&h) == 2);
    int direct = !strcmp(argv[3],"direct");
    int overlay = !strcmp(argv[3],"gpu-overlay") || !strcmp(argv[3],"headless-overlay");
    int check = !strcmp(argv[3],"headless-check") || !strcmp(argv[3],"headless-overlay");
    assert(direct || check || overlay || !strcmp(argv[3],"cpu") || !strcmp(argv[3],"gpu"));
    unsigned feedback = check ? X12_FRAME_DONE_HEADLESS : X12_FRAME_PRESENTED;
    uint32_t caps, pitch[2], pixel;
    int fd[2] = {-1,-1};
    X12 *c = x12_connect_v02(argv[1], X12_CAP_SCALE |
                             (check ? X12_CAP_HEADLESS_PRESENT : X12_CAP_KMS_PRESENT) |
                             (direct ? X12_CAP_PRIME : 0),0,&caps);
    assert(c && !x12_create_window(c,1,0,0,w,h));
    /* X12 permits one mutable image per session. The two direct pages
       are client-owned DMA-BUFs, independent of that image. */
    if (overlay) {
        /* An independent retained foreground covers a quarter of the screen. */
        assert(!x12_create_window(c,2,w/4,h/4,w/2,h/2));
        assert(!x12_create_image(c,1,w/2,h/2));
        assert(!x12_fill(c,1,0,0,w/2,h/2,0x35768a));
        composed(c,2,1,feedback);
        assert(!x12_destroy_image(c,1));
    }
    assert(!x12_create_image(c,1,w,h));
    assert(!x12_fill(c,1,0,0,w,h,colors[1]));
    if (direct) {
        for (unsigned i=0; i<2; ++i) fd[i] = page(w,h,colors[i],&pitch[i]);
    }
    composed(c,1,2,feedback);
    uint64_t start[WARM+COUNT], end[WARM+COUNT];
    for (unsigned i=0; i<WARM+COUNT; ++i) {
        unsigned k = i % 2;
        /* Apply the same untimed preparation before every path. */
        assert(!x12_fill(c,1,0,0,w,h,colors[k]));
        start[i] = now_ns();
        if (direct) assert(!x12_prime_flip(c,1,fd[k],w,h,pitch[k]));
        else composed(c,1,i+3,feedback);
        end[i] = now_ns();
        if (check) assert(!x12_read_output_pixel(c,81,61,&pixel) && pixel == colors[k]);
    }
    if (overlay) {
        assert(!x12_read_output_pixel(c,w/2,h/2,&pixel) && pixel == 0x35768a);
        puts("verified overlay 35768a");
    }
    if (check) {
        printf("PASS headless: %u alternating snapshots, no KMS timing\n", WARM+COUNT);
        x12_close(c);
        return 0;
    }
    if (direct) assert(!x12_prime_end(c,1));
    assert(!x12_read_output_pixel(c,81,61,&pixel) && pixel == colors[1]);
    for (unsigned i=0; i<WARM+COUNT; ++i)
        printf("frame %u %" PRIu64 " %" PRIu64 "\n",i,start[i],end[i]);
    printf("verified final snapshot %06x\n",pixel);
    x12_close(c);
    if (direct) { close(fd[0]); close(fd[1]); }
    return 0;
}
