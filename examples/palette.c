#include "x12.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct { uint32_t x, y, w, h, rgb; } Rect;
#include "art.h"

#define CHECK(call) do { int rc = (call); if (rc) { fprintf(stderr, "%s failed (%d)\n", #call, rc); exit(1); } } while (0)
#define COUNT(a) (sizeof(a) / sizeof((a)[0]))

static unsigned width, height;

static unsigned scale_y(unsigned y, unsigned source, unsigned target) {
    return y <= 24 ? y : 24 + (y - 24) * (target - 24) / (source - 24);
}

static void paint(X12 *client, unsigned id, int first, int alternate) {
    const Rect *art = id == 1 ? art1 : id == 2 ? art2 : art3;
    size_t count = id == 1 ? COUNT(art1) : id == 2 ? COUNT(art2) : COUNT(art3);
    unsigned x = id == 1 ? 0 : id == 2 ? 48 : 348;
    unsigned y = id == 1 ? 0 : id == 2 ? 36 : 196;
    if (first)
        CHECK(x12_create_window(client, id, x, y, art[0].w, art[0].h));
    if (first && id != 1)
        CHECK(x12_select_input(client, id, X12_MASK_CLICK | X12_MASK_KEY | X12_MASK_RESIZE | X12_MASK_CONTROLS, 24));
    unsigned w = width ? width : art[0].w;
    unsigned h = height ? height : art[0].h;
    CHECK(x12_create_image(client, 1, w, h));
    for (size_t i = 0; i < count; ++i) {
        Rect r = art[i];
        if (alternate && id == 2 && r.y >= 24)
            r.rgb = ((r.rgb & 255) << 16) | (r.rgb & 0xff00) | (r.rgb >> 16);
        if (alternate && id == 3 && r.rgb == 0x14786e)
            r.rgb = 0xa33b54;
        unsigned left = r.x * w / art[0].w;
        unsigned right = (r.x + r.w) * w / art[0].w;
        unsigned top = scale_y(r.y, art[0].h, h);
        unsigned bottom = scale_y(r.y + r.h, art[0].h, h);
        if (right > left && bottom > top)
            CHECK(x12_fill(client, 1, left, top, right-left, bottom-top, r.rgb));
    }
    CHECK(x12_present(client, id, 1));
    CHECK(x12_destroy_image(client, 1));
}

enum { PICKER = 42 };

static void open_picker(X12 *client, unsigned panel) {
    CHECK(x12_create_window(client, PICKER, 232, 24, 176, 80));
    CHECK(x12_select_input(client, PICKER, X12_MASK_CLICK | X12_MASK_KEY | X12_MASK_CONTROLS, 20));
    CHECK(x12_create_image(client, 1, 176, 80));
    CHECK(x12_fill(client, 1, 0, 0, 176, 80, 0x132238));
    CHECK(x12_fill(client, 1, 0, 0, 176, 20, 0xfbedD1));
    CHECK(x12_fill(client, 1, 8, 28, 76, 44, panel == 2 ? 0xed8067 : 0x14786e));
    CHECK(x12_fill(client, 1, 92, 28, 76, 44, panel == 2 ? 0x6780ed : 0xa33b54));
    CHECK(x12_present(client, PICKER, 1));
    CHECK(x12_destroy_image(client, 1));
}

int main(int argc, char **argv) {
    if ((argc != 2 && argc != 3) || (strcmp(argv[1],"2") && strcmp(argv[1],"3"))) return 1;
    unsigned panel = argv[1][0] - '0';
    X12 *client = argc == 3 ? x12_connect(argv[2]) : x12_stdio();
    if (!client) return 1;
    if (panel == 2) paint(client, 1, 1, 0);
    paint(client, panel, 1, 0);
    CHECK(x12_sync(client));
    fprintf(stderr, "Panel %u ready\n", panel);
    int alternate = 0;
    int picker = 0;
    X12Event event;
    while (x12_next_event(client, &event) == X12_OK) {
        if (event.type == X12_CLOSE) {
            if (event.window == PICKER && picker) {
                CHECK(x12_destroy_window(client, PICKER));
                picker = 0;
                fprintf(stderr, "Panel %u picker closed\n", panel);
            } else if (event.window == panel) {
                CHECK(x12_destroy_window(client, panel));
                fprintf(stderr, "Panel %u closed\n", panel);
                break;
            }
            continue;
        }
        if (event.type == X12_KEY && event.a == 63) {
            if (picker) {
                CHECK(x12_destroy_window(client, PICKER));
            } else {
                open_picker(client, panel);
            }
            picker = !picker;
            fprintf(stderr, "Panel %u picker %s\n", panel, picker ? "open" : "closed");
            continue;
        }
        if (event.window == PICKER && picker && event.type == X12_CLICK) {
            if (event.b >= 28 && event.b < 72 &&
                ((event.a >= 8 && event.a < 84) || (event.a >= 92 && event.a < 168))) {
                alternate = event.a >= 92;
                paint(client, panel, 0, alternate);
                fprintf(stderr, "Panel %u swatch %d\n", panel, alternate);
            }
            continue;
        }
        if (event.window != panel) continue;
        if (event.type == X12_RESIZE) {
            width = event.a;
            height = event.b;
            paint(client, panel, 0, alternate);
            fprintf(stderr, "Panel %u resized %ux%u\n", panel, width, height);
            continue;
        }
        fprintf(stderr, "Panel %u received %s\n", panel,
                event.type == X12_CLICK ? "click" : "space");
        alternate ^= 1;
        paint(client, panel, 0, alternate);
        fprintf(stderr, "Panel %u theme %d\n", panel, alternate);
    }
    x12_close(client);
    return 0;
}




