/* Disposable Linux VM only. Build against the same KMS backend as the server. */
#include <stdlib.h>
#include <fcntl.h>
#include <unistd.h>
#include "../crates/server/src/kms.c"

static struct output *active;

static void restore(void) {
    if (active) x12_kms_stop(active);
}

#define CHECK(expr) do { if (!(expr)) { \
    fprintf(stderr, "Failed at line %d: %s\n", __LINE__, #expr); \
    exit(1); \
} } while (0)

static uint32_t current(struct output *o) {
    drmModeCrtc *c = drmModeGetCrtc(o->fd, o->saved->crtc_id);
    CHECK(c);
    uint32_t id = c->buffer_id;
    drmModeFreeCrtc(c);
    return id;
}

static void frame(struct output *o, unsigned phase) {
    int client = open("/dev/dri/card0", O_RDWR | O_CLOEXEC);
    uint32_t handle, pitch;
    uint64_t size, offset;
    CHECK(client >= 0);
    CHECK(!drmModeCreateDumbBuffer(client, 800, 600, 32, 0, &handle, &pitch, &size));
    CHECK(!drmModeMapDumbBuffer(client, handle, &offset));
    unsigned char *map = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, client, offset);
    CHECK(map != MAP_FAILED);
    const uint32_t colors[] = {0x12263a, 0x39d7ae, 0xffb44c, 0x755ede};
    for (unsigned y = 0; y < 600; ++y) {
        uint32_t *row = (uint32_t *)(map + y * pitch);
        for (unsigned x = 0; x < 800; ++x)
            row[x] = colors[((x >= 400) + 2 * (y >= 300) + phase) % 4];
    }
    CHECK(!munmap(map, size));
    int dma;
    CHECK(!drmPrimeHandleToFD(client, handle, O_CLOEXEC | O_RDWR, &dma));
    close(client);
    uint32_t previous = current(o);
    CHECK(x12_kms_prime_flip(o, dma, 3196) == EINVAL);
    CHECK(current(o) == previous);
    int result = x12_kms_prime_flip(o, dma, pitch);
    close(dma);
    if (result) fprintf(stderr, "PRIME flip: %s\n", strerror(result));
    CHECK(!result && o->direct && current(o) == o->direct && o->direct != previous);
    printf("PRIME %u fb=%u\n", phase, o->direct);
}

int main(int argc, char **argv) {
    if (argc != 2 || strcmp(argv[1], "--disposable-vm")) return 2;
    setbuf(stdout, NULL);
    int fd = open("/dev/dri/card0", O_RDWR | O_CLOEXEC);
    CHECK(fd >= 0);
    CHECK(!atexit(restore));
    uint32_t pitch;
    struct output *o = x12_kms_start(fd, 800, 600, &pitch, &(uint32_t){0});
    if (!o) { perror("KMS start"); return 1; }
    active = o;
    uint32_t crtc = o->saved->crtc_id, original = o->saved->buffer_id;
    frame(o, 0);
    sleep(3);
    frame(o, 1);
    sleep(3);
    uint32_t *row = calloc(1, pitch);
    CHECK(row);
    for (unsigned x = 0; x < 800; ++x) row[x] = 0x2255aa;
    for (int i = 0; i < 2; ++i) {
        for (unsigned y = 0; y < 600; ++y)
            CHECK(!x12_kms_copy(o, y * pitch, (unsigned char *)row, pitch));
        CHECK(!x12_kms_flip(o));
        CHECK(!o->direct && current(o) == o->buffers[o->front].fb);
    }
    free(row);
    puts("SOFTWARE");
    sleep(3);
    active = NULL;
    CHECK(!x12_kms_stop(o));
    drmModeCrtc *restored = drmModeGetCrtc(fd, crtc);
    CHECK(restored && restored->buffer_id == original);
    drmModeFreeCrtc(restored);
    close(fd);
    puts("PASS: PRIME replacement, software resume and CRTC restoration");
}
