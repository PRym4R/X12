#define _POSIX_C_SOURCE 200809L
#include "x12.h"
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <sys/resource.h>

struct usage { double cpu, minor, major; };
static struct usage sample(const char *pid) {
    if (!pid) {
        struct rusage u;
        assert(!getrusage(RUSAGE_SELF, &u));
        return (struct usage){1000.0*(u.ru_utime.tv_sec+u.ru_stime.tv_sec)
            + (u.ru_utime.tv_usec+u.ru_stime.tv_usec)/1000.0, u.ru_minflt, u.ru_majflt};
    }
    char path[128];
    snprintf(path,sizeof path,"/proc/%s/stat",pid);
    FILE *f=fopen(path,"r");
    assert(f);
    double minor, major, user, kernel;
    /* x12-server has no spaces in its comm field. */
    assert(fscanf(f,"%*s %*s %*s %*s %*s %*s %*s %*s %*s %lf %*s %lf %*s %lf %lf",
                  &minor,&major,&user,&kernel)==4);
    fclose(f);
    return (struct usage){(user+kernel)*1000.0/sysconf(_SC_CLK_TCK),minor,major};
}

enum { N = 30 };
static uint8_t rgb[1024 * 1024 * 3];
static uint8_t xrgb[1024 * 1024 * 4];

static void verify_slot(const char *pid, size_t len) {
    char path[128], line[512];
    snprintf(path, sizeof path, "/proc/%s/maps", pid);
    FILE *f = fopen(path, "r");
    assert(f);
    int rgb_count = 0, xrgb_count = 0;
    while (fgets(line, sizeof line, f)) {
        if (!strstr(line, "memfd:x12-rgb")) continue;
        unsigned long start, end;
        assert(sscanf(line, "%lx-%lx", &start, &end) == 2);
        if (end-start == len) rgb_count++;
        else if (end-start == len/3*4) xrgb_count++;
        else assert(0);
    }
    fclose(f);
    assert(rgb_count == 1 && xrgb_count == 1);
}

static double now(void) {
    struct timespec t;
    assert(clock_gettime(CLOCK_MONOTONIC, &t) == 0);
    return t.tv_sec * 1000.0 + t.tv_nsec / 1e6;
}

static int compare(const void *a, const void *b) {
    double x = *(const double *)a, y = *(const double *)b;
    return (x > y) - (x < y);
}

int main(int argc, char **argv) {
    assert(argc == 3);
    enum { MODES = 5 };
    X12 *c[MODES];
    const char *names[] = {"stream", "batch", "shared", "reuse", "reuse-xrgb"};
    for (int m = 0; m < MODES; m++) {
        uint32_t enabled, required = X12_CAP_RGB_RECT | (m == 2 ? X12_CAP_SHM_RGB : m == 3 ? X12_CAP_REUSE_RGB : 0);
        if (m == 4) required = X12_CAP_PIXELS32 | X12_CAP_REUSE_RGB;
        c[m] = x12_connect_v02(argv[1], required, 0, &enabled);
        assert(c[m] && enabled == required);
        assert(!x12_create_image(c[m], 1, 1024, 1024));
    }
    for (size_t i = 0; i < sizeof rgb; i++) rgb[i] = i * 17;
    for (unsigned side = 256; side <= 1024; side *= 2) {
        double results[MODES][N];
        struct usage totals[MODES][2] = {0};
        size_t len = side * side * 3;
        for (size_t i=0; i<len/3; i++) {
            xrgb[i*4] = rgb[i*3+2];
            xrgb[i*4+1] = rgb[i*3+1];
            xrgb[i*4+2] = rgb[i*3];
            xrgb[i*4+3] = 255;
        }
        for (int r = 0; r < N + 3; r++) {
            rgb[len-1] = r;
            xrgb[side*side*4-4] = r;
            for (int j = 0; j < MODES; j++) {
                int m = (r + j) % MODES;
                struct usage before[2];
                before[1]=sample(argv[2]);
                before[0]=sample(NULL);
                double start = now();
                if (m == 1) {
                    size_t count;
                    assert(!x12_queue_rgb(c[m], 1, 0, 0, side, side, rgb, len, &count));
                    assert(!x12_flush_batch(c[m]));
                    for (size_t k = 0; k < count; k++) assert(!x12_next_reply(c[m]));
                } else if (m == 4) {
                    assert(!x12_upload32(c[m], 1, 0, 0, side, side, X12_XRGB8888,
                                         side*4, xrgb, side*side*4));
                } else {
                    assert(!x12_upload_rgb(c[m], 1, 0, 0, side, side, rgb, len));
                }
                double elapsed = now() - start;
                for (int k=0;k<2;k++) {
                    struct usage end=sample(k ? argv[2] : NULL);
                    if (r<3) continue;
                    totals[m][k].cpu += end.cpu-before[k].cpu;
                    totals[m][k].minor += end.minor-before[k].minor;
                    totals[m][k].major += end.major-before[k].major;
                }
                if (r >= 3) results[m][r-3] = elapsed;
                uint32_t color;
                assert(!x12_read_pixel(c[m], 1, side-1, side-1, &color));
                assert(color == (uint32_t)(rgb[len-3] << 16 | rgb[len-2] << 8 | r));
            }
        }
        verify_slot(argv[2], len);
        for (int m = 0; m < MODES; m++) {
            double *v = results[m];
            qsort(v, N, sizeof(double), compare);
            printf("%u %s median %.3f ms p95 %.3f ms\n", side, names[m], (v[14]+v[15])/2, v[28]);
            for (int k=0;k<2;k++) {
                struct usage u=totals[m][k];
                printf(" %s mean CPU %.3f ms minor %.2f major %.2f\n",
                       k ? "server" : "client", u.cpu/N, u.minor/N, u.major/N);
            }
        }
        fflush(stdout);
    }
    for (int m = 0; m < MODES; m++) x12_close(c[m]);
}
