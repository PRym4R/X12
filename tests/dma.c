/* Public C API. The Python harness owns the DMA-BUF and server. */
#include <assert.h>
#include <stdlib.h>
#include <x12.h>

int main(int argc, char **argv) {
    assert(argc == 4);
    int fd = atoi(argv[2]);
    uint32_t caps, pixel;
    X12 *c = x12_connect_v02(argv[1], X12_CAP_PIXELS32, X12_CAP_DMA_SYSTEM, &caps);
    assert(c && !!(caps & X12_CAP_DMA_SYSTEM) == atoi(argv[3]));
    assert(!x12_create_image(c, 1, 3, 2));
    assert(!x12_fill(c, 1, 0, 0, 3, 2, 0xabbacc));
    assert(x12_import_dma_system(c, 1, X12_XRGB8888, fd, 4, 16, 1) == 1);
    assert(!x12_read_pixel(c, 1, 0, 0, &pixel) && pixel == 0xabbacc);
    const uint8_t fallback[] = {0x56, 0x34, 0x12, 0};
    assert(!x12_upload32(c, 1, 0, 0, 1, 1, X12_XRGB8888, 4, fallback, 4));
    assert(!x12_read_pixel(c, 1, 0, 0, &pixel) && pixel == 0x123456);
    if (caps & X12_CAP_DMA_SYSTEM) {
        assert(!x12_import_dma_system(c, 1, X12_XRGB8888, fd, 4, 16, 0));
        assert(!x12_read_pixel(c, 1, 2, 1, &pixel) && pixel == 0x667788);
    }
    x12_close(c);
    return 0;
}
