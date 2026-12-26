#include "x12.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include <poll.h>

static void wait_ready(X12 *c, short events) {
    struct pollfd fd = {x12_poll_fd(c), events, 0};
    assert(fd.fd >= 0 && poll(&fd, 1, 5000) == 1);
    assert(fd.revents & events);
}

static void surface_test(const char *path) {
    uint32_t bits, output[4], pixel;
    X12 *c = x12_connect_v02(path, X12_CAP_INPUT | X12_CAP_SCALE | X12_CAP_LIVE_SCALE, 0, &bits);
    assert(c && !x12_get_output(c, output));
    X12Surface s;
    assert(!x12_prepare_surface(c, 1, 600, 20, 2, 1, &s));
    assert(s.scale == 1 && s.pixel_width == 600);
    assert(!x12_create_window_at(c, 7, 0, 0, 40, 40));
    assert(!x12_subscribe(c, 7, X12_MASK_CLICK | X12_MASK_RESIZE));
    assert(!x12_prepare_surface(c, 1, 40, 40, output[2], output[3], &s));
    assert(s.scale == 1 && s.width == 40 && s.height == 40);
    assert(!x12_fill(c, 1, 0, 0, 40, 40, 0x112233));
    assert(!x12_prepare_surface(c, 1, 40, 40, 1, 1, &s));
    assert(!x12_read_pixel(c, 1, 0, 0, &pixel) && pixel == 0x112233);
    assert(x12_prepare_surface(c, 2, 40, 40, 1, 1, &s) == 3);
    assert(x12_prepare_surface(c, 1, 40, 40, 1, 0, &s) == 2);
    assert(!x12_present_surface(c, 7, &s));
    X12Surface old = s;
    X12Event e;
    puts("ready");
    fflush(stdout);
    assert(!x12_next_event(c, &e) && e.type == X12_OUTPUT_SCALE_CHANGED && e.a == 5 && e.b == 4);
    assert(!x12_prepare_surface(c, 1, 40, 40, e.a, e.b, &s));
    assert(s.scale == 2 && s.pixel_width == 80 && s.pixel_height == 80);
    assert(x12_present_surface(c, 7, &old) == 4);
    assert(!x12_read_output_pixel(c, 49, 49, &pixel) && pixel == 0x112233);
    assert(!x12_fill(c, 1, 0, 0, 80, 80, 0x445566));
    assert(!x12_present_surface(c, 7, &s));
    puts("scaled");
    fflush(stdout);
    assert(!x12_next_event(c, &e) && e.type == X12_CLICK && e.window == 7 && e.a == 39 && e.b == 0);
    assert(!x12_next_event(c, &e) && e.type == X12_RESIZE && e.a == 72 && e.b == 60);
    assert(!x12_prepare_surface(c, 1, e.a, e.b, 5, 4, &s));
    assert(s.pixel_width == 144 && s.pixel_height == 120);
    assert(!x12_fill(c, 1, 0, 0, 144, 120, 0x778899));
    assert(!x12_present_surface(c, 7, &s));
    assert(!x12_read_output_pixel(c, 89, 74, &pixel) && pixel == 0x778899);
    assert(!x12_read_output_pixel(c, 90, 74, &pixel) && pixel == 0);
    puts("resized");
    fflush(stdout);
    assert(!x12_next_event(c, &e) && e.type == X12_OUTPUT_SCALE_CHANGED);
    assert(!x12_prepare_surface(c, 1, s.width, s.height, e.a, e.b, &s));
    assert(s.scale == 1 && s.pixel_width == 72 && s.pixel_height == 60);
    assert(!x12_fill(c, 1, 0, 0, 72, 60, 0xabcdef));
    assert(!x12_present_surface(c, 7, &s));
    assert(!x12_read_output_pixel(c, 71, 59, &pixel) && pixel == 0xabcdef);
    x12_close(c);
}

static void text_test(const char *path) {
    uint32_t bits;
    X12 *c = x12_connect_v02(path, X12_CAP_INPUT | X12_CAP_TEXT, 0, &bits);
    assert(c && !x12_create_window_at(c, 7, 0, 0, 32, 32));
    assert(!x12_create_image(c, 1, 32, 32));
    assert(!x12_present(c, 7, 1));
    assert(!x12_subscribe(c, 7, X12_MASK_TEXT));
    puts("text-ready");
    fflush(stdout);
    X12Event e;
    size_t length;
    assert(!x12_next_event(c, &e) && e.type == X12_TEXT_PREEDIT && e.window == 7);
    assert(!x12_next_event(c, &e) && e.type == X12_TEXT_COMMIT && e.window == 7);
    const uint8_t *p = x12_event_text(c, &length);
    assert(length == 2 && !memcmp(p, "\xc3\xa9", 2));
    assert(!x12_next_event(c, &e) && e.type == X12_TEXT_PREEDIT && e.a == 2 && e.b == 2);
    p = x12_event_text(c, &length);
    assert(length == 2 && !memcmp(p, "\xc2\xb4", 2));
    /* Cancellation arrives before the unsubscribe reply and must stay queued. */
    assert(!x12_subscribe(c, 7, 0));
    assert(!memcmp(p, "\xc2\xb4", 2));
    assert(!x12_next_event(c, &e) && e.type == X12_TEXT_CANCEL);
    x12_event_text(c, &length);
    assert(length == 0);
    x12_close(c);
}

int main(int argc, char **argv) {
    assert(argc == 2 || argc == 3);
    if (argc == 3 && strcmp(argv[2], "text") == 0) {
        text_test(argv[1]);
        return 0;
    }
    if (argc == 3 && strcmp(argv[2], "surface") == 0) {
        surface_test(argv[1]);
        return 0;
    }
    if (argc == 3 && strcmp(argv[2], "capture") == 0) {
        uint32_t flags;
        X12 *client = x12_connect_v02(argv[1], X12_CAP_PIXELS32, 0, &flags);
        assert(client && !x12_create_image(client, 7, 3, 2));
        uint8_t rows[25];
        const uint8_t first[] = {0x56,0x34,0x12,0xff, 1,2,3,4, 5,6,7,8};
        const uint8_t last[] = {9,10,11,12, 13,14,15,16, 17,18,19,20};
        memcpy(rows, first, 12);
        memcpy(rows+13, last, 12);
        /* Byte 12 is deliberately uninitialized. No trailing row padding. */
        assert(!x12_upload32(client,7,0,0,3,2,X12_ARGB8888,13,rows,sizeof rows));
        rows[12]=0xde;
        assert(!x12_upload32(client,7,0,0,3,2,X12_XRGB8888,13,rows,sizeof rows));
        x12_close(client);
        return 0;
    }
    if (argc == 3) {
        uint32_t flags = 0;
        assert(!x12_connect_v02(argv[1], 0, 0, &flags));
    }
    X12 *c = x12_connect(argv[1]);
    assert(c);
    uint32_t bounds[4];
    assert(x12_get_display(c, bounds) == X12_OK);
    assert(bounds[0] == 640 && bounds[1] == 400 && bounds[2] == 16 && bounds[3] == 16377);
    assert(x12_create_window(c, 7, 5, 4, 32, 24) == X12_OK);
    assert(x12_create_image(c, 9, 32, 24) == X12_OK);
    assert(x12_fill(c, 9, 0, 0, 33, 24, 0) == X12_INVALID);
    assert(x12_fill(c, 9, 0, 0, 32, 24, 0x1248ac) == X12_OK);
    uint32_t pixel = 0;
    assert(x12_read_pixel(c, 9, 31, 23, &pixel) == X12_OK);
    assert(pixel == 0x1248ac);
    assert(x12_present(c, 7, 9) == X12_OK);
    assert(x12_destroy_image(c, 9) == X12_OK);
    assert(x12_destroy_window(c, 7) == X12_OK);
    assert(x12_destroy_window(c, 7) == X12_UNKNOWN);
    assert(x12_sync(c) == X12_OK);
    x12_close(c);
    if (argc == 3) {
        puts("PASS: legacy server declined 0.2, explicit reconnect completed 0.1 drawing");
        return 0;
    }
    uint32_t enabled = 0;
    assert(!x12_connect_v02(argv[1], X12_CAP_INPUT, 0, &enabled));
    c = x12_connect_v02(argv[1], X12_CAP_BITMAP, X12_CAP_INPUT, &enabled);
    assert(c && enabled == X12_CAP_BITMAP);
    assert(x12_create_window_at(c, 7, INT32_MIN, 0, 3, 3) == X12_INVALID);
    assert(x12_create_window_at(c, 7, -2, -2, 3, 3) == X12_OK);
    assert(x12_subscribe(c, 7, 1) == X12_UNSUPPORTED);
    assert(x12_sync(c) == X12_OK);
    x12_close(c);
    c = x12_connect_v02(argv[1], X12_CAP_RGB_RECT, X12_CAP_SHM_RGB, &enabled);
    assert(c && (enabled & X12_CAP_RGB_RECT));
#if defined(__linux__) && defined(__x86_64__)
    assert(enabled & X12_CAP_SHM_RGB);
#endif
    static uint8_t buf[1024*1024*3];
    for (unsigned y=0; y<1024; ++y) {
        for (unsigned x=0; x<1024; ++x) {
            unsigned i=3*(y*1024+x);
            buf[i]=x;
            buf[i+1]=y;
            buf[i+2]=(y>>8)*4+(x>>8);
        }
    }
    assert(x12_create_image(c,1,1024,1024)==0);
    assert(x12_upload_rgb(c,1,0,0,1024,1024,buf,sizeof buf)==0);
    for (unsigned y=0; y<1024; ++y) {
        if (y%21!=0 && y%21!=20 && y!=1023) continue;
        for (unsigned x=0; x<1024; x+=1023) {
            unsigned i=3*(y*1024+x);
            assert(x12_read_pixel(c,1,x,y,&pixel)==0);
            assert(pixel==((uint32_t)buf[i]<<16 | (uint32_t)buf[i+1]<<8 | buf[i+2]));
        }
    }
    assert(x12_upload_rgb(c,1,0,1,1024,1024,buf,sizeof buf)==X12_INVALID);
    assert(x12_upload_rgb(c,1,0,0,1024,1024,buf,sizeof buf-1)==X12_INVALID);
    assert(x12_read_pixel(c,1,1023,1023,&pixel)==0 && pixel==0xffff0f);
    size_t replies=0;
    assert(x12_fill(c,1,0,0,1024,1024,0)==0);
    assert(x12_queue_rgb(c,1,0,0,1024,1024,buf,sizeof buf,&replies)==0);
    assert(replies==49);
    assert(x12_queue_sync(c)==0);
    int status;
    while ((status=x12_try_flush_batch(c))==X12_AGAIN) wait_ready(c,POLLOUT);
    assert(status==0);
    for (size_t i=0; i<replies+1; i++) {
        while ((status=x12_try_next_reply(c))==X12_AGAIN) wait_ready(c,POLLIN);
        assert(status==0);
    }
    X12Event event;
    assert(x12_try_next_event(c,&event)==X12_AGAIN);
    assert(x12_read_pixel(c,1,1023,1023,&pixel)==0 && pixel==0xffff0f);
    puts("PASS: poll-driven RGB batch, 49 strips, Sync and return to blocking calls");
    assert(x12_destroy_image(c,1)==0);
    assert(x12_create_image(c,1,128,64)==0);
    assert(x12_create_window_at(c,1,0,0,128,64)==0);
    for (unsigned round=0;round<100;round++) {
        for (unsigned j=0;j<62;j++)
            assert(x12_queue_fill(c,1,j,0,j==31?0:1,64,round)==0);
        assert(x12_queue_present(c,1,1)==0);
        assert(x12_queue_sync(c)==0);
        assert(x12_queue_sync(c)==X12_LIMIT);
        assert(x12_flush_batch(c)==0);
        assert(x12_sync(c)==X12_BUSY);
        for (unsigned j=0;j<64;j++)
            assert(x12_next_reply(c)==(j==31?X12_INVALID:0));
    }
    assert(x12_sync(c)==0);
    assert(x12_read_pixel(c,1,61,63,&pixel)==0 && pixel==99);
    puts("PASS: 6400 batched commands, ordered errors, Present and Sync");
    assert(x12_queue_present_async(c,1,1,0)==X12_UNSUPPORTED);
    x12_close(c);
    c = x12_connect_v02(argv[1], X12_CAP_HEADLESS_PRESENT, 0, &enabled);
    assert(c && enabled == X12_CAP_HEADLESS_PRESENT);
    assert(!x12_create_image(c,2,4,4));
    assert(!x12_create_window(c,3,0,0,4,4));
    assert(!x12_queue_present_async(c,3,2,42));
    assert(!x12_queue_present_async(c,9,2,43));
    assert(!x12_queue_sync(c));
    assert(!x12_flush_batch(c));
    assert(!x12_next_reply(c));
    assert(x12_next_reply(c)==X12_UNKNOWN);
    assert(!x12_next_reply(c));
    for (unsigned i=0; i<2; ++i) {
        X12Event ev;
        assert(!x12_next_event(c,&ev));
        assert(ev.type==(i ? X12_FRAME_DONE_HEADLESS : X12_BUFFER_RELEASE));
        assert(ev.window==3 && ev.a==2 && ev.b==42);
    }
    assert(!x12_destroy_image(c,2));
    assert(!x12_create_image(c,2,4,4));
    assert(!x12_queue_present_async(c,3,2,44));
    assert(!x12_flush_batch(c));
    assert(!x12_next_reply(c));
    X12Event ev;
    assert(!x12_next_event(c,&ev) && ev.type==X12_BUFFER_RELEASE && ev.b==44);
    assert(!x12_next_event(c,&ev) && ev.type==X12_FRAME_DONE_HEADLESS && ev.b==44);
    x12_close(c);
    puts("PASS: headless release and completion, ordered errors and ID reuse");
    c = x12_connect_v02(argv[1], X12_CAP_SCALE | X12_CAP_DAMAGE | X12_CAP_HEADLESS_PRESENT, 0, &enabled);
    assert(c && !x12_get_output(c,bounds) && bounds[2]==1 && bounds[3]==1);
    assert(!x12_create_image(c,1,640,400));
    assert(!x12_create_window(c,2,0,0,320,200));
    assert(!x12_fill(c,1,638,398,2,2,0x134578));
    assert(!x12_present_scaled(c,2,1,320,200,2,1));
    assert(!x12_read_output_pixel(c,319,199,&pixel) && pixel==0x134578);
    assert(!x12_queue_present_scaled(c,2,1,77,320,200,2,1));
    assert(!x12_flush_batch(c) && !x12_next_reply(c));
    assert(!x12_next_event(c,&ev) && ev.type==X12_BUFFER_RELEASE && ev.b==77);
    assert(!x12_next_event(c,&ev) && ev.type==X12_FRAME_DONE_HEADLESS && ev.b==77);
    X12DamageRect rects[] = {{-1,-1,3,3},{638,398,2,2}};
    uint32_t cookie=78;
    assert(!x12_fill(c,1,0,0,640,400,0x135799));
    assert(x12_present_damage(c,2,1,320,200,2,1,rects,65,NULL)==X12_INVALID);
    assert(!x12_present_damage(c,2,1,320,200,2,1,rects,1,NULL));
    assert(!x12_read_output_pixel(c,0,0,&pixel) && pixel==0x135799);
    assert(!x12_read_output_pixel(c,319,199,&pixel) && pixel==0x134578);
    assert(!x12_present_damage(c,2,1,320,200,2,1,rects,2,&cookie));
    assert(!x12_flush_batch(c) && !x12_next_reply(c));
    assert(!x12_next_event(c,&ev) && ev.type==X12_BUFFER_RELEASE && ev.b==78);
    assert(!x12_next_event(c,&ev) && ev.type==X12_FRAME_DONE_HEADLESS && ev.b==78);
    assert(!x12_read_output_pixel(c,319,199,&pixel) && pixel==0x135799);
    x12_close(c);
    c = x12_connect_v02(argv[1], X12_CAP_PIXELS32, 0, &enabled);
    assert(c && !x12_create_image(c,1,1024,1024));
    const uint8_t padded[] = {1,2,3,0,99,99,4,5,6,255};
    assert(!x12_upload32(c,1,0,0,1,2,X12_XRGB8888,6,padded,sizeof padded));
    assert(!x12_read_pixel(c,1,0,1,&pixel) && pixel==0x060504);
    assert(x12_upload32(c,1,0,0,1,2,1,SIZE_MAX,padded,sizeof padded)==X12_INVALID);
    assert(x12_upload32(c,1,0,0,1,2,1,3,padded,sizeof padded)==X12_INVALID);
    assert(x12_upload32(c,1,0,0,1,2,1,6,padded,9)==X12_INVALID);
    assert(!x12_upload32(c,1,0,0,1024,768,X12_ARGB8888,4096,buf,sizeof buf));
    assert(!x12_read_pixel(c,1,1023,767,&pixel));
    assert(pixel==(uint32_t)(buf[sizeof buf-2]<<16 | buf[sizeof buf-3]<<8 | buf[sizeof buf-4]));
    x12_close(c);
    puts("PASS: 1024x1024 RGB24 upload, first and last pixels of each strip");
    puts("PASS: C ABI over Unix socket, exact RGB and recovery from errors");
}
