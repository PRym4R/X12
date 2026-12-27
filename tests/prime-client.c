/* Separate process using the installed-style X12 C API, no server internals. */
#include <assert.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <sys/mman.h>
#include <unistd.h>
#include <xf86drm.h>
#include <xf86drmMode.h>
#include <x12.h>

static void submit(X12 *c, unsigned phase) {
    int card = open("/dev/dri/card0", O_RDWR | O_CLOEXEC);
    uint32_t handle, pitch;
    uint64_t size, offset;
    assert(card >= 0);
    assert(!drmModeCreateDumbBuffer(card, 800, 600, 32, 0, &handle, &pitch, &size));
    assert(!drmModeMapDumbBuffer(card, handle, &offset));
    unsigned char *p = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, card, offset);
    assert(p != MAP_FAILED);
    const uint32_t colors[] = {0x12263a, 0x39d7ae, 0xffb44c, 0x755ede};
    for (unsigned y = 0; y < 600; ++y) {
        uint32_t *row = (uint32_t *)(p + pitch * y);
        for (unsigned x = 0; x < 800; ++x)
            row[x] = colors[((x >= 400) + 2 * (y >= 300) + phase) % 4];
    }
    assert(!munmap(p, size));
    int dma;
    assert(!drmPrimeHandleToFD(card, handle, O_CLOEXEC | O_RDWR, &dma));
    close(card);
    assert(x12_prime_flip(c, 2, dma, 800, 600, pitch) == 4);
    assert(x12_prime_flip(c, 1, dma, 799, 600, pitch) == 2);
    assert(x12_prime_flip(c, 1, dma, 800, 600, 3196) == 2);
    int rc = x12_prime_flip(c, 1, dma, 800, 600, pitch);
    if (rc) fprintf(stderr, "PRIME error %d\n", rc);
    assert(!rc);
    close(dma);
    printf("PRIME %u\n", phase);
    assert(getchar() == '\n');
}

int main(int argc, char **argv) {
    assert(argc == 2);
    setbuf(stdout, NULL);
    uint32_t caps;
    X12 *c = x12_connect_v02(argv[1], X12_CAP_PRIME, 0, &caps);
    assert(c && caps == X12_CAP_PRIME);
    assert(!x12_create_window(c, 1, 0, 0, 800, 600));
    assert(x12_prime_end(c, 1) == 4);
    assert(!x12_create_image(c, 1, 800, 600));
    assert(!x12_fill(c, 1, 0, 0, 800, 600, 0x2255aa));
    assert(!x12_present(c, 1, 1));
    assert(!x12_create_window(c, 2, 0, 0, 32, 32));
    assert(x12_prime_end(c, 1) == 4);
    assert(!x12_destroy_window(c, 2));
    submit(c, 0);
    submit(c, 1);
    assert(!x12_prime_end(c, 1));
    puts("SOFTWARE");
    assert(getchar() == '\n');
    submit(c, 0);
    x12_close(c);
    return 0;
}
