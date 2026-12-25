#include <stdio.h>
#include <x12.h>

int main(int argc, char **argv) {
    if (argc != 2) {
        fprintf(stderr, "Usage: %s PATH_TO_DISPLAY_SOCKET\n", argv[0]);
        return 1;
    }
    X12 *c = x12_connect(argv[1]);
    if (!c) {
        fprintf(stderr, "Cannot connect to %s\n", argv[1]);
        return 1;
    }
    uint32_t pixel = 0;
    int failed = x12_create_window(c, 1, 200, 128, 240, 144) ||
                 x12_create_image(c, 1, 240, 144) ||
                 x12_fill(c, 1, 0, 0, 240, 144, 0x14263d) ||
                 x12_fill(c, 1, 48, 48, 144, 48, 0x42d6ac) ||
                 x12_present(c, 1, 1) || x12_sync(c) ||
                 x12_read_pixel(c, 1, 120, 72, &pixel) || pixel != 0x42d6ac;
    if (failed) {
        fprintf(stderr, "Drawing or pixel verification failed\n");
    } else {
        puts("Hello X12! Center pixel #42d6ac. Press Enter to close.");
        getchar();
    }
    x12_close(c);
    return failed;
}
