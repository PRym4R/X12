/* Core 41 C client. The fixture mode only works with the Rust test binary. */
#define _GNU_SOURCE
#include <assert.h>
#include <fcntl.h>
#include <gbm.h>
#include <linux/dma-buf.h>
#include <sys/ioctl.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <x12.h>

enum { W = 63, H = 17 };

static unsigned frame;

static uint32_t pixel(unsigned x, unsigned y) {
    if (frame && !x) return 0; /* Reveal the lower window. */
    return 0xff000000u | ((x + 1 + frame) << 16) | (y << 8) | (255 - x);
}

static void fill(unsigned char *data, unsigned stride) {
    for (unsigned y = 0; y < H; ++y) {
        for (unsigned x = 0; x < W; ++x) {
            uint32_t p = pixel(x, y);
            memcpy(data + y * stride + x * 4, &p, 4);
        }
    }
}

/* The exported plane is verified linear, with offset zero. Synchronize
 * CPU writes explicitly even on drivers without GBM transfer mappings. */
static void paint(int fd, uint32_t pitch) {
    assert(pitch >= W * 4 && pitch <= 32768);
    size_t len = pitch * H;
    void *data = mmap(NULL, len, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    assert(data != MAP_FAILED);
    struct dma_buf_sync sync = { .flags = DMA_BUF_SYNC_START | DMA_BUF_SYNC_WRITE };
    assert(!ioctl(fd, DMA_BUF_IOCTL_SYNC, &sync));
    fill(data, pitch);
    sync.flags = DMA_BUF_SYNC_END | DMA_BUF_SYNC_WRITE;
    assert(!ioctl(fd, DMA_BUF_IOCTL_SYNC, &sync));
    assert(!munmap(data, len));
}

/* The test server writes a 640x400 XRGB8888 file after replying. */
static void check_output(int output) {
    for (unsigned attempt = 0; attempt < 500; ++attempt) {
        unsigned y;
        for (y = 0; y < H; ++y) {
            uint32_t row[W];
            if (pread(output, row, sizeof row, y * 2560) != sizeof row) break;
            unsigned x;
            for (x = 0; x < W; ++x) {
                uint32_t expected = frame && !x ? 0x123456 : pixel(x, y) & 0xffffff;
                if (row[x] != expected) break;
            }
            if (x != W) break;
        }
        if (y == H) return;
        usleep(10000);
    }
    assert(0 && "composited output mismatch");
}

int main(int argc, char **argv) {
    assert(argc == 3 || argc == 4);
    uint32_t bits = X12_CAP_EGL_PRESENT | X12_CAP_SCALE, enabled;
    X12 *c = x12_connect_v02(argv[1], bits, 0, &enabled);
    assert(c && enabled == bits);
    assert(!x12_create_window(c, 1, 0, 0, W, H));
    assert(!x12_create_image(c, 1, W, H));
    assert(!x12_present(c, 1, 1));
    int card = -1, fd;
    struct gbm_device *dev = NULL;
    struct gbm_bo *bo = NULL;
    uint32_t pitch = W * 4;
    if (!strcmp(argv[2], "--fixture")) {
        unsigned char data[W * H * 4];
        fill(data, pitch);
        fd = memfd_create("egl-test", MFD_ALLOW_SEALING | MFD_CLOEXEC);
        assert(fd >= 0 && write(fd, data, sizeof data) == sizeof data);
        assert(!fcntl(fd, F_ADD_SEALS, F_SEAL_WRITE | F_SEAL_GROW | F_SEAL_SHRINK));
    } else {
        assert(!strncmp(argv[2], "/dev/dri/renderD", 16));
        card = open(argv[2], O_RDWR | O_CLOEXEC);
        assert(card >= 0);
        dev = gbm_create_device(card);
        assert(dev);
        uint64_t linear = 0;
        bo = gbm_bo_create_with_modifiers(dev, W, H, GBM_FORMAT_ARGB8888, &linear, 1);
        assert(bo && gbm_bo_get_modifier(bo) == linear);
        assert(gbm_bo_get_plane_count(bo) == 1 && gbm_bo_get_offset(bo, 0) == 0);
        pitch = gbm_bo_get_stride(bo);
        fd = gbm_bo_get_fd(bo);
        assert(fd >= 0);
        paint(fd, pitch);
    }
    assert(!x12_egl_present(c, 1, fd, W, H, pitch));
    if (argc == 4) {
        assert(bo);
        int output = open(argv[3], O_RDONLY | O_CLOEXEC);
        assert(output >= 0);
        check_output(output);
        ++frame;
        paint(fd, pitch);
        assert(!x12_egl_present(c, 1, fd, W, H, pitch));
        check_output(output);
        close(output);
    }
    close(fd);
    if (bo) {
        gbm_bo_destroy(bo);
        gbm_device_destroy(dev);
        close(card);
    }
    for (unsigned y = 0; y < H; ++y) {
        for (unsigned x = 0; x < W; ++x) {
            uint32_t rgb;
            assert(!x12_read_output_pixel(c, x, y, &rgb));
            assert(rgb == (pixel(x, y) & 0xffffff));
        }
    }
    x12_close(c);
    puts("PASS: Core 41 C client, non-square ARGB8888 snapshot after fd close");
}
