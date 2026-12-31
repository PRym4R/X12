/* Deterministic EGL capability queries, independent of installed drivers. */
#include "../crates/server/src/egl.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>

#define TILED 0x0100000000000001ULL
static enum { NORMAL, ABGR_ONLY, NO_FORMATS, TOO_MANY, FAILED, NO_MODS, MOD_OVERFLOW } mode;

static EGLBoolean formats(EGLDisplay d, EGLint max, EGLint *out, EGLint *n) {
    assert(d == EGL_NO_DISPLAY && max >= 3);
    out[0] = DRM_FORMAT_ABGR8888;
    out[1] = DRM_FORMAT_ARGB8888;
    out[2] = DRM_FORMAT_NV12;
    *n = mode == ABGR_ONLY ? 1 : mode == NO_FORMATS ? 0 : mode == TOO_MANY ? max : 3;
    return EGL_TRUE;
}

static EGLBoolean modifiers(EGLDisplay d, EGLint format, EGLint max,
                            EGLuint64KHR *out, EGLBoolean *external, EGLint *n) {
    assert(d == EGL_NO_DISPLAY && max >= 3);
    assert(format == DRM_FORMAT_ARGB8888 || format == DRM_FORMAT_ABGR8888);
    if (mode == FAILED) return EGL_FALSE;
    out[0] = format == DRM_FORMAT_ARGB8888 ? TILED : DRM_FORMAT_MOD_LINEAR;
    external[0] = EGL_FALSE;
    out[1] = 7;
    external[1] = EGL_TRUE;
    out[2] = DRM_FORMAT_MOD_INVALID;
    external[2] = EGL_FALSE;
    *n = mode == NO_MODS ? 0 : mode == MOD_OVERFLOW ? max : 3;
    return EGL_TRUE;
}

/* Interpose only the EGL calls used by the server import adapter. */
static int imports;

const char *EGLAPIENTRY eglQueryString(EGLDisplay d, EGLint name) {
    assert(d == EGL_NO_DISPLAY && name == EGL_EXTENSIONS);
    return "EGL_EXT_image_dma_buf_import EGL_EXT_image_dma_buf_import_modifiers";
}

static EGLImageKHR EGLAPIENTRY capture(EGLDisplay d, EGLContext c, EGLenum target,
                                       EGLClientBuffer buffer, const EGLint *attrs) {
    assert(d == EGL_NO_DISPLAY && c == EGL_NO_CONTEXT);
    assert(target == EGL_LINUX_DMA_BUF_EXT && !buffer);
    const EGLint expected[] = {
        EGL_WIDTH, 32, EGL_HEIGHT, 16, EGL_LINUX_DRM_FOURCC_EXT, DRM_FORMAT_ARGB8888,
        EGL_DMA_BUF_PLANE0_FD_EXT, 9, EGL_DMA_BUF_PLANE0_OFFSET_EXT, 64,
        EGL_DMA_BUF_PLANE0_PITCH_EXT, 256,
        EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT, 1,
        EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT, 0x01000000, EGL_NONE
    };
    assert(!memcmp(attrs, expected, sizeof expected));
    ++imports;
    return &imports;
}

__eglMustCastToProperFunctionPointerType EGLAPIENTRY eglGetProcAddress(const char *name) {
    if (!strcmp(name, "eglQueryDmaBufFormatsEXT"))
        return (__eglMustCastToProperFunctionPointerType)formats;
    if (!strcmp(name, "eglQueryDmaBufModifiersEXT"))
        return (__eglMustCastToProperFunctionPointerType)modifiers;
    if (!strcmp(name, "eglCreateImageKHR"))
        return (__eglMustCastToProperFunctionPointerType)capture;
    return NULL;
}

int main(void) {
    struct x12_egl_queries q = { formats, modifiers };
    const struct x12_egl_format offers[] = {
        { DRM_FORMAT_NV12, 0, 1 },
        { DRM_FORMAT_ARGB8888, 0, 1 },
        { DRM_FORMAT_ABGR8888, TILED, 1 },
        { DRM_FORMAT_ARGB8888, 1, 1 }, /* low half matches */
        { DRM_FORMAT_ABGR8888, 7, 1 }, /* external only */
        { DRM_FORMAT_ARGB8888, DRM_FORMAT_MOD_INVALID, 1 },
        { DRM_FORMAT_ARGB8888, TILED, 2 },
        { DRM_FORMAT_ARGB8888, TILED, 1 },
        { DRM_FORMAT_ABGR8888, 0, 1 },
    };
    assert(!x12_egl_select(EGL_NO_DISPLAY, q, offers, 7));
    assert(x12_egl_select(EGL_NO_DISPLAY, q, offers, 9) == offers + 7);
    assert(x12_egl_select(EGL_NO_DISPLAY, q, offers + 8, 1) == offers + 8);
    assert(!x12_egl_select(EGL_NO_DISPLAY, q, offers, 0));
    assert(!x12_egl_select(EGL_NO_DISPLAY, q, offers, 257));
    assert(x12_egl_import(EGL_NO_DISPLAY, offers[7], 32, 16, 9, 256, 64) == &imports);
    assert(!x12_egl_import(EGL_NO_DISPLAY, offers[8], 32, 16, 9, 127, 0));
    assert(!x12_egl_import(EGL_NO_DISPLAY, offers[7], 32, 16, -1, 256, 64));
    assert(!x12_egl_import(EGL_NO_DISPLAY, offers[6], 32, 16, 9, 256, 64));
    assert(!x12_egl_import(EGL_NO_DISPLAY, offers[3], 32, 16, 9, 256, 64));
    assert(imports == 1);
    mode = ABGR_ONLY;
    assert(x12_egl_select(EGL_NO_DISPLAY, q, offers, 9) == offers + 8);
    for (mode = NO_FORMATS; mode <= MOD_OVERFLOW; ++mode)
        assert(!x12_egl_select(EGL_NO_DISPLAY, q, offers, 9));
    puts("PASS: EGL format preference, modifier matching and fallback");
}
