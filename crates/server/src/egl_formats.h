/* Optional EGL adapter for the single-plane RGBA framebuffer path.
 * DRM fourcc values here are independent of X12 upload format numbers. */
#ifndef X12_EGL_FORMATS_H
#define X12_EGL_FORMATS_H
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <drm_fourcc.h>
#include <stddef.h>

struct x12_egl_format {
    EGLint fourcc;
    EGLuint64KHR modifier;
    int planes;
};

struct x12_egl_queries {
    PFNEGLQUERYDMABUFFORMATSEXTPROC formats;
    PFNEGLQUERYDMABUFMODIFIERSEXTPROC modifiers;
};

/* Return the first compatible producer offer, or NULL for fallback.
 * Ask for one extra entry to detect truncation even on drivers that return
 * only the number written. Never select from an incomplete capability list. */
static inline const struct x12_egl_format *x12_egl_select(
    EGLDisplay display, struct x12_egl_queries query,
    const struct x12_egl_format *offers, size_t count) {
    enum { limit = 256 };
    if (!query.formats || !query.modifiers || !offers || !count || count > limit)
        return NULL;
    EGLint formats[limit + 1], n = 0;
    if (!query.formats(display, limit + 1, formats, &n) || n <= 0 || n > limit)
        return NULL;

    const EGLint packed[] = { DRM_FORMAT_ABGR8888, DRM_FORMAT_ARGB8888 };
    size_t best = count;
    for (size_t f = 0; f < sizeof packed / sizeof packed[0]; ++f) {
        EGLint i = 0;
        while (i < n && formats[i] != packed[f]) ++i;
        if (i == n) continue;
        size_t j = 0;
        while (j < best && offers[j].fourcc != packed[f]) ++j;
        if (j == best) continue;

        EGLuint64KHR mods[limit + 1];
        EGLBoolean external[limit + 1];
        EGLint m = 0;
        if (!query.modifiers(display, packed[f], limit + 1, mods, external, &m)
            || m < 0 || m > limit) return NULL;
        for (; j < best; ++j) {
            if (offers[j].fourcc != packed[f] || offers[j].planes != 1 ||
                offers[j].modifier == DRM_FORMAT_MOD_INVALID) continue;
            for (i = 0; i < m; ++i) {
                if (!external[i] && offers[j].modifier == mods[i]) {
                    best = j;
                    break;
                }
            }
        }
    }
    return best == count ? NULL : offers + best;
}
#endif
