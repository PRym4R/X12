/* Surfaceless GLES regression for retained composition. No KMS or GBM pages. */
#include <assert.h>
#include "../crates/server/src/compositor.c"

int main(void) {
    enum { W=37, H=23 };
    struct compositor *c = x12_comp_open(-1);
    assert(c);
    c->width = W;
    c->height = H;
    uint32_t bg[W*H], fg[7*5], actual[W*H];
    struct layer layers[] = {
        {.w=W, .h=H, .pixels=bg, .opaque=1},
        {.x=8, .y=6, .w=7, .h=5, .pixels=fg, .opaque=1}
    };
    const uint32_t full[][4] = {{0,0,W,H}}, patch[][4] = {{8,6,7,5}};
    for (unsigned i=0; i<W*H; ++i) bg[i] = (i*7069) & 0xffffff;
    for (unsigned i=0; i<7*5; ++i) fg[i] = 0x336699;
    for (int step=0; step<4; ++step) {
        if (step==1) {
            /* A translucent overlay must see the base, not the old overlay. */
            layers[1].opaque = 0;
            for (unsigned i=0; i<7*5; ++i) fg[i] = 0xff123456;
        }
        if (step==2) {
            /* The base no longer covers the screen. Reveal black at left. */
            layers[0].x = 1;
        }
        if (step==3) {
            layers[0].x = 0;
            layers[0].opaque = 0;
            bg[100] = 0xff112233;
        }
        assert(x12_comp_draw(c, step==1 ? patch : full, 1, step==1 ? 35 : W*H,
                             NULL, layers, 2));
        assert(x12_comp_recover_output(c, actual, W*H));
        for (int y=0; y<H; ++y) for (int x=0; x<W; ++x) {
            int i=y*W+x;
            unsigned expected = step==2 ? (x ? bg[i-1] : 0) : bg[i];
            if (!step && x>=8 && x<15 && y>=6 && y<11) expected=0x336699;
            if (step==3 && i==100) expected=0;
            assert(actual[i]==expected);
        }
    }
    GLuint output = output_program();
    assert(output);
    glDeleteProgram(output);
    x12_comp_close(c);
    puts("PASS: 4 retained scenes including partial updates, exposure and transparency");
}
