/* Separate process using the installed-style X12 C API, no server internals. */
#include <assert.h>
#include <errno.h>
#include <time.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/ioctl.h>
#include <linux/sync_file.h>
#include <string.h>
#include <unistd.h>
#include <xf86drm.h>
#include <xf86drmMode.h>
#include <x12.h>

static int fence = -1;
static int asynchronous;
static int retained;
static int sync_card = -1;
static uint32_t sync_handles[16];

static void released(X12 *c, unsigned cookie, unsigned reason) {
    X12Event event;
    if (sync_card >= 0) {
        /* Wait independently of the protocol event and socket reader. */
        struct timespec now;
        assert(!clock_gettime(CLOCK_MONOTONIC, &now));
        int64_t deadline = (now.tv_sec + 5) * 1000000000LL + now.tv_nsec;
        assert(!drmSyncobjWait(sync_card, &sync_handles[cookie], 1, deadline,
                               DRM_SYNCOBJ_WAIT_FLAGS_WAIT_FOR_SUBMIT, NULL));
    }
    assert(!x12_next_event(c, &event));
    assert(event.type == X12_PRIME_RELEASE && event.window == 1);
    assert(event.a == cookie && event.b == reason);
    if (sync_card >= 0) {
        uint32_t *handle = &sync_handles[cookie];
        assert(!drmSyncobjWait(sync_card, handle, 1, 0, DRM_SYNCOBJ_WAIT_FLAGS_WAIT_FOR_SUBMIT, NULL));
        int fd;
        assert(!drmSyncobjExportSyncFile(sync_card, *handle, &fd));
        struct sync_file_info info = {0};
        assert(!ioctl(fd, SYNC_IOC_FILE_INFO, &info) && info.status == 1);
        fprintf(stderr, "Released cookie=%u reason=%u fence=%.*s\n", cookie, reason, 32, info.name);
        close(fd);
        assert(!drmSyncobjDestroy(sync_card, *handle));
    }
    assert(x12_try_next_event(c, &event) == X12_AGAIN);
}

static void submit(X12 *c, unsigned phase, unsigned cookie) {
    if (retained && cookie == 13) {
        /* Reuse the first registration after replacement and local fd close. */
        assert(!x12_prime_present(c, 1, 11, cookie));
        assert(!x12_prime_forget(c, 11));
        assert(x12_prime_present(c, 1, 11, 99) == X12_UNKNOWN);
        puts("PRIME 0");
        assert(getchar() == '\n');
        return;
    }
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
    uint32_t direct = 99;
    if (cookie == 15) {
        assert(!x12_fill(c, 1, 0, 0, 800, 600, 0x1a6555));
        assert(!x12_present_auto(c, 1, 1, dma, pitch, cookie, &direct));
        assert(direct == 0);
        close(dma);
        puts("COMPOSED");
        assert(getchar() == '\n');
        return;
    }
    assert(x12_prime_flip(c, 2, dma, 800, 600, pitch) == 4);
    assert(x12_prime_flip(c, 1, dma, 799, 600, pitch) == 2);
    assert(x12_prime_flip(c, 1, dma, 800, 600, 3196) == 2);
    assert(x12_present_auto(c, 1, 1, dma, 3196, 99, &direct) == 2 && direct == 99);
    int rc;
    if (retained && cookie) {
        assert(x12_prime_register(c, 0, dma, 800, 600, pitch) == X12_INVALID);
        assert(!x12_prime_register(c, cookie, dma, 800, 600, pitch));
        assert(x12_prime_register(c, cookie, dma, 800, 600, pitch) == X12_INVALID);
        assert(x12_prime_present(c, 1, cookie, 0) == X12_INVALID);
        if (cookie == 11) {
            /* Aliases consume a registration each. Failure preserves ID 11. */
            for (unsigned id = 1; id <= 3; ++id)
                assert(!x12_prime_register(c, id, dma, 800, 600, pitch));
            assert(x12_prime_register(c, 4, dma, 800, 600, pitch) == X12_LIMIT);
            for (unsigned id = 1; id <= 3; ++id)
                assert(!x12_prime_forget(c, id));
        }
        if (cookie == 12)
            assert(x12_prime_present(c, 1, cookie, 11) == X12_INVALID);
        rc = x12_prime_present(c, 1, cookie, cookie);
        direct = 1;
        assert(!rc);
        assert(x12_prime_present(c, 1, cookie, cookie+100) == X12_INVALID);
        if (cookie == 12) {
            assert(!x12_prime_forget(c, cookie));
            assert(x12_prime_forget(c, cookie) == X12_UNKNOWN);
            assert(!x12_prime_register(c, cookie, dma, 800, 600, pitch));
            assert(x12_prime_present(c, 1, cookie, 99) == X12_INVALID);
            assert(!x12_prime_forget(c, cookie));
        }
    } else if (asynchronous && cookie) {
        if (cookie == 12)
            assert(x12_prime_async(c, 1, dma, 800, 600, pitch, 11) == X12_INVALID);
        assert(!x12_prime_async(c, 1, dma, 800, 600, pitch, cookie));
        X12Event outcome;
        assert(!x12_next_event(c, &outcome));
        assert(outcome.type == X12_PRIME_DONE && outcome.window == 1 && outcome.a == cookie);
        if (cookie == 16) {
            assert(outcome.b == X12_PRIME_DROPPED);
            released(c, cookie, X12_PRIME_DISCARDED);
            close(dma);
            return;
        }
        assert(outcome.b == X12_PRIME_PRESENTED);
        direct = 1;
        rc = 0;
    } else if (sync_card >= 0 && cookie) {
        uint32_t *sync = &sync_handles[cookie];
        int out;
        assert(!drmSyncobjCreate(sync_card, 0, sync));
        assert(!drmSyncobjHandleToFD(sync_card, *sync, &out));
        assert(x12_prime_syncobj(c, 1, dma, 800, 600, pitch, cookie, dma) == 2);
        assert(!drmSyncobjSignal(sync_card, sync, 1));
        assert(x12_prime_syncobj(c, 1, dma, 800, 600, pitch, cookie, out) == 2);
        assert(!drmSyncobjReset(sync_card, sync, 1));
        if (cookie == 12 && fence >= 0) {
            assert(x12_prime_fenced(c, 1, dma, 800, 600, pitch, cookie, dma, out) == 2);
            assert(x12_prime_fenced(c, 1, dma, 800, 600, pitch, cookie, fence, out) == 3);
            X12Event event;
            assert(x12_try_next_event(c, &event) == X12_AGAIN);
            assert(drmSyncobjWait(sync_card, sync, 1, 0, DRM_SYNCOBJ_WAIT_FLAGS_WAIT_FOR_SUBMIT, NULL) != 0);
            assert(errno == ETIME);
            puts("TIMEOUT");
            assert(getchar() == '\n');
            rc = x12_prime_fenced(c, 1, dma, 800, 600, pitch, cookie, fence, out);
        } else {
            rc = x12_prime_syncobj(c, 1, dma, 800, 600, pitch, cookie, out);
        }
        close(out);
        direct = 1;
        assert(drmSyncobjWait(sync_card, sync, 1, 0, DRM_SYNCOBJ_WAIT_FLAGS_WAIT_FOR_SUBMIT, NULL) != 0);
        assert(errno == ETIME);
    } else if (cookie == 12 && fence >= 0) {
        assert(x12_prime_acquire(c, 1, dma, 800, 600, pitch, cookie, dma) == 2);
        assert(x12_prime_acquire(c, 1, dma, 800, 600, pitch, cookie, fence) == 3);
        X12Event event;
        assert(x12_try_next_event(c, &event) == X12_AGAIN);
        puts("TIMEOUT");
        assert(getchar() == '\n');
        rc = x12_prime_acquire(c, 1, dma, 800, 600, pitch, cookie, fence);
        direct = 1;
    } else {
        rc = cookie ? x12_present_auto(c, 1, 1, dma, pitch, cookie, &direct)
                    : x12_prime_flip(c, 1, dma, 800, 600, pitch);
    }
    if (rc) fprintf(stderr, "PRIME error %d\n", rc);
    assert(!rc);
    if (cookie) {
        assert(direct == 1);
        assert(x12_prime_tracked(c, 1, dma, 800, 600, pitch, cookie+100) == 2);
        assert(!x12_sync(c));
        if (cookie == 12) released(c, 11, X12_PRIME_REPLACED);
        X12Event e;
        assert(x12_try_next_event(c, &e) == X12_AGAIN);
    }
    close(dma);
    printf("PRIME %u\n", phase);
    assert(getchar() == '\n');
}

int main(int argc, char **argv) {
    assert(argc == 2 || argc == 3 || (argc == 4 && !strcmp(argv[2], "release")));
    setbuf(stdout, NULL);
    uint32_t caps;
    unsigned required = X12_CAP_PRIME | X12_CAP_PRIME_RELEASE;
    if (argc >= 3 && !strcmp(argv[2], "release")) {
        sync_card = open("/dev/dri/card0", O_RDWR | O_CLOEXEC);
        assert(sync_card >= 0);
        required |= X12_CAP_PRIME_SYNCOBJ;
    }
    if (argc == 3 && !strcmp(argv[2], "retained")) {
        retained = 1;
        required |= X12_CAP_PRIME_RETAINED;
    } else if (argc == 3 && !strcmp(argv[2], "async")) {
        asynchronous = 1;
        required |= X12_CAP_PRIME_ASYNC;
    } else if (argc == 4 || (argc == 3 && sync_card < 0)) {
        if (argc == 4) required |= X12_CAP_PRIME_FENCED;
        fence = atoi(argv[argc - 1]);
        required |= X12_CAP_PRIME_ACQUIRE;
    }
    X12 *c = x12_connect_v02(argv[1], required, 0, &caps);
    assert(c && caps == required);
    assert(!x12_create_window(c, 1, 0, 0, 800, 600));
    assert(x12_prime_end(c, 1) == 4);
    assert(!x12_create_image(c, 1, 800, 600));
    assert(!x12_fill(c, 1, 0, 0, 800, 600, 0x2255aa));
    assert(!x12_present(c, 1, 1));
    assert(!x12_create_window(c, 2, 0, 0, 32, 32));
    assert(x12_prime_end(c, 1) == 4);
    assert(!x12_destroy_window(c, 2));
    submit(c, 0, 11);
    submit(c, 1, 12);
    assert(!x12_prime_end(c, 1));
    released(c, 12, X12_PRIME_COMPOSED);
    puts("SOFTWARE");
    assert(getchar() == '\n');
    submit(c, 0, 13);
    released(c, 13, X12_PRIME_COMPOSED);
    assert(x12_prime_end(c, 1) == 4);
    puts("OVERLAP");
    assert(getchar() == '\n');
    submit(c, 0, 15);
    submit(c, 1, 14);
    released(c, 14, X12_PRIME_PAUSED);
    /* The harness holds tty2 until PAUSED. Each discarded submission
       must permit immediate cookie reuse without a second release. */
    if (asynchronous) {
        submit(c, 0, 16);
        submit(c, 0, 16);
    }
    puts("PAUSED");
    assert(getchar() == '\n');
    submit(c, 0, sync_card >= 0 || retained ? 10 : 0);
    x12_close(c);
    if (sync_card >= 0) {
        struct timespec now;
        assert(!clock_gettime(CLOCK_MONOTONIC, &now));
        int64_t deadline = (now.tv_sec + 5) * 1000000000LL + now.tv_nsec;
        assert(!drmSyncobjWait(sync_card, &sync_handles[10], 1, deadline,
                               DRM_SYNCOBJ_WAIT_FLAGS_WAIT_FOR_SUBMIT, NULL));
        assert(!drmSyncobjDestroy(sync_card, sync_handles[10]));
        close(sync_card);
    }
    return 0;
}
