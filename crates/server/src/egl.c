/* Exercise EGL image sharing without changing the X12 wire protocol.
 * CPU readback verifies both buffers only after the GPU copy and reuse. */
#define _GNU_SOURCE
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES3/gl3.h>
#include <GLES2/gl2ext.h>
#include "egl.h"
#include <fcntl.h>
#include <gbm.h>
#include <poll.h>
#include <xf86drm.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define CHECK(expr) do { if (!(expr)) { \
    fprintf(stderr, "line %d: %s failed (EGL %#x, GL %#x)\n", \
            __LINE__, #expr, eglGetError(), glGetError()); return 1; \
} } while (0)
#define LOAD(type, name) type name = (type)eglGetProcAddress(#name); CHECK(name)

static int extension(const char *list, const char *name) {
    size_t n = strlen(name);
    if (!list) return 0;
    for (const char *p = list; (p = strstr(p, name)); p += n)
        if ((p == list || p[-1] == ' ') && (!p[n] || p[n] == ' ')) return 1;
    return 0;
}

int x12_egl_queue_wait(int fd) {
    EGLDisplay d = eglGetCurrentDisplay();
    if (fd < 0 || d == EGL_NO_DISPLAY || eglGetCurrentContext() == EGL_NO_CONTEXT) return 0;
    const char *ext = eglQueryString(d, EGL_EXTENSIONS);
    if (!extension(ext, "EGL_ANDROID_native_fence_sync") ||
        !extension(ext, "EGL_KHR_wait_sync")) return 0;
    PFNEGLCREATESYNCKHRPROC create = (PFNEGLCREATESYNCKHRPROC)eglGetProcAddress("eglCreateSyncKHR");
    PFNEGLDESTROYSYNCKHRPROC destroy = (PFNEGLDESTROYSYNCKHRPROC)eglGetProcAddress("eglDestroySyncKHR");
    PFNEGLWAITSYNCKHRPROC wait = (PFNEGLWAITSYNCKHRPROC)eglGetProcAddress("eglWaitSyncKHR");
    if (!create || !destroy || !wait) return 0;
    int copy = fcntl(fd, F_DUPFD_CLOEXEC, 0);
    if (copy < 0) return 0;
    const EGLint attrs[] = { EGL_SYNC_NATIVE_FENCE_FD_ANDROID, copy, EGL_NONE };
    EGLSyncKHR ready = create(d, EGL_SYNC_NATIVE_FENCE_ANDROID, attrs);
    if (ready == EGL_NO_SYNC_KHR) {
        close(copy);
        return 0;
    }
    struct pollfd state = { .fd = fd, .events = POLLIN };
    int ok = poll(&state, 1, 0) >= 0 && !(state.revents & ~POLLIN) &&
             wait(d, ready, 0) == EGL_TRUE;
    if (!destroy(d, ready) || !ok) return 0;
    glFlush();
    return glGetError() == GL_NO_ERROR ? (state.revents ? 1 : 2) : 0;
}

enum { SIDE = 64 };

int x12_egl_supports(EGLDisplay d, struct x12_egl_format offer) {
    const char *ext = eglQueryString(d, EGL_EXTENSIONS);
    if (!extension(ext, "EGL_EXT_image_dma_buf_import") ||
        !extension(ext, "EGL_EXT_image_dma_buf_import_modifiers"))
        return 0;
    const struct x12_egl_queries query = {
        (PFNEGLQUERYDMABUFFORMATSEXTPROC)eglGetProcAddress("eglQueryDmaBufFormatsEXT"),
        (PFNEGLQUERYDMABUFMODIFIERSEXTPROC)eglGetProcAddress("eglQueryDmaBufModifiersEXT")
    };
    return x12_egl_select(d, query, &offer, 1) != NULL;
}

EGLImageKHR x12_egl_import(EGLDisplay d, struct x12_egl_format offer,
                           int width, int height, int fd, int stride, int offset) {
    if (width <= 0 || height <= 0 || fd < 0 || stride <= 0 || offset < 0)
        return EGL_NO_IMAGE_KHR;
    if (offer.modifier == DRM_FORMAT_MOD_LINEAR && width > stride / 4)
        return EGL_NO_IMAGE_KHR;
    PFNEGLCREATEIMAGEKHRPROC create =
        (PFNEGLCREATEIMAGEKHRPROC)eglGetProcAddress("eglCreateImageKHR");
    if (!create || !x12_egl_supports(d, offer)) return EGL_NO_IMAGE_KHR;
    const EGLint attrs[] = {
        EGL_WIDTH, width, EGL_HEIGHT, height, EGL_LINUX_DRM_FOURCC_EXT, offer.fourcc,
        EGL_DMA_BUF_PLANE0_FD_EXT, fd, EGL_DMA_BUF_PLANE0_OFFSET_EXT, offset,
        EGL_DMA_BUF_PLANE0_PITCH_EXT, stride,
        EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT, (EGLint)offer.modifier,
        EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT, (EGLint)(offer.modifier >> 32), EGL_NONE
    };
    return create(d, EGL_NO_CONTEXT, EGL_LINUX_DMA_BUF_EXT, NULL, attrs);
}

static int attach(GLenum target, GLuint fb, GLuint texture) {
    glBindFramebuffer(target, fb);
    glFramebufferTexture2D(target, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, texture, 0);
    return glCheckFramebufferStatus(target) == GL_FRAMEBUFFER_COMPLETE;
}

/* Diagnostic failures return directly to the process entry point. */
static int check_images(const char *node, int native) {
    int software = node == NULL;
    if (software) CHECK(setenv("LIBGL_ALWAYS_SOFTWARE", "1", 1) == 0);
    int card = -1, fd = -1;
    struct gbm_device *device = NULL;
    if (!software) {
        CHECK(!strncmp(node, "/dev/dri/renderD", 16));
        card = open(node, O_RDWR | O_CLOEXEC);
        if (card < 0) {
            perror(node);
            return 1;
        }
        device = gbm_create_device(card);
        CHECK(device);
    }
    EGLDisplay d = eglGetPlatformDisplay(software ? EGL_PLATFORM_SURFACELESS_MESA :
                                         EGL_PLATFORM_GBM_KHR, device, NULL);
    CHECK(d != EGL_NO_DISPLAY && eglInitialize(d, NULL, NULL));
    const char *ext = eglQueryString(d, EGL_EXTENSIONS);
    CHECK(extension(ext, "EGL_KHR_surfaceless_context"));
    CHECK(extension(ext, "EGL_KHR_gl_texture_2D_image"));
    if (!software) {
        CHECK(extension(ext, "EGL_MESA_image_dma_buf_export"));
        CHECK(extension(ext, "EGL_EXT_image_dma_buf_import"));
        CHECK(extension(ext, "EGL_EXT_image_dma_buf_import_modifiers"));
    }
    EGLConfig config;
    EGLint count;
    const EGLint cfg[] = { EGL_SURFACE_TYPE, 0, EGL_RENDERABLE_TYPE,
                           EGL_OPENGL_ES3_BIT, EGL_NONE };
    CHECK(eglChooseConfig(d, cfg, &config, 1, &count) && count == 1);
    const EGLint ctx[] = { EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE };
    EGLContext c = eglCreateContext(d, config, EGL_NO_CONTEXT, ctx);
    CHECK(c != EGL_NO_CONTEXT && eglMakeCurrent(d, EGL_NO_SURFACE, EGL_NO_SURFACE, c));
    printf("Renderer: %s\n", glGetString(GL_RENDERER));
    CHECK(extension((const char *)glGetString(GL_EXTENSIONS), "GL_OES_EGL_image"));
    LOAD(PFNEGLCREATEIMAGEKHRPROC, eglCreateImageKHR);
    LOAD(PFNEGLDESTROYIMAGEKHRPROC, eglDestroyImageKHR);
    LOAD(PFNGLEGLIMAGETARGETTEXTURE2DOESPROC, glEGLImageTargetTexture2DOES);

    /* Textures and sync objects are shared. Framebuffer objects are local. */
    EGLContext consumer = eglCreateContext(d, config, c, ctx);
    CHECK(consumer != EGL_NO_CONTEXT);
    GLuint tex[3], fb[2];
    glGenTextures(1, &tex[0]);
    glGenFramebuffers(1, &fb[0]);
    glBindTexture(GL_TEXTURE_2D, tex[0]);
    glTexStorage2D(GL_TEXTURE_2D, 1, GL_RGBA8, SIDE, SIDE);
    CHECK(attach(GL_FRAMEBUFFER, fb[0], tex[0]));
    glClearColor(1, 0, 0, 1);
    glClear(GL_COLOR_BUFFER_BIT);
    glEnable(GL_SCISSOR_TEST);
    glScissor(0, 0, SIDE / 2, SIDE / 4);
    glClearColor(0, 1, 0, 1);
    glClear(GL_COLOR_BUFFER_BIT);
    glDisable(GL_SCISSOR_TEST);
    glFinish();
    CHECK(glGetError() == GL_NO_ERROR);

    const EGLint preserve[] = { EGL_IMAGE_PRESERVED_KHR, EGL_TRUE, EGL_NONE };
    EGLImageKHR source = eglCreateImageKHR(d, c, EGL_GL_TEXTURE_2D_KHR,
                                          (EGLClientBuffer)(uintptr_t)tex[0], preserve);
    CHECK(source != EGL_NO_IMAGE_KHR);
    EGLImageKHR image = source;
    if (!software) {
        LOAD(PFNEGLEXPORTDMABUFIMAGEQUERYMESAPROC, eglExportDMABUFImageQueryMESA);
        LOAD(PFNEGLEXPORTDMABUFIMAGEMESAPROC, eglExportDMABUFImageMESA);
        int format, planes;
        EGLuint64KHR modifiers[4];
        CHECK(eglExportDMABUFImageQueryMESA(d, source, &format, &planes, modifiers));
        CHECK(planes == 1);
        const struct x12_egl_format offer = { format, modifiers[0], planes };
        EGLint stride, offset;
        CHECK(eglExportDMABUFImageMESA(d, source, &fd, &stride, &offset));
        printf("fourcc=%#x modifier=%#llx stride=%d offset=%d\n",
               format, (unsigned long long)offer.modifier, stride, offset);
        image = x12_egl_import(d, offer, SIDE, SIDE, fd, stride, offset);
    }
    CHECK(image != EGL_NO_IMAGE_KHR);
    CHECK(eglMakeCurrent(d, EGL_NO_SURFACE, EGL_NO_SURFACE, consumer));
    GLuint read_fb;
    glGenFramebuffers(1, &read_fb);
    glGenFramebuffers(1, &fb[1]);
    glGenTextures(2, &tex[1]);
    glBindTexture(GL_TEXTURE_2D, tex[1]);
    glTexStorage2D(GL_TEXTURE_2D, 1, GL_RGBA8, SIDE, SIDE);
    CHECK(attach(GL_DRAW_FRAMEBUFFER, fb[1], tex[1]));
    glBindTexture(GL_TEXTURE_2D, tex[2]);
    glEGLImageTargetTexture2DOES(GL_TEXTURE_2D, image);
    CHECK(glGetError() == GL_NO_ERROR);
    CHECK(attach(GL_READ_FRAMEBUFFER, read_fb, tex[2]));
    GLuint scratch = 0, scratch_fb = 0;
    if (native) {
        /* Queue real source reads to make pending fences observable even
         * on a small test image. Timing remains driver dependent. */
        glGenTextures(1, &scratch);
        glBindTexture(GL_TEXTURE_2D, scratch);
        glTexStorage2D(GL_TEXTURE_2D, 1, GL_RGBA8, 2048, 2048);
        glGenFramebuffers(1, &scratch_fb);
        CHECK(attach(GL_DRAW_FRAMEBUFFER, scratch_fb, scratch));
        for (int i = 0; i < 8; ++i)
            glBlitFramebuffer(0, 0, SIDE, SIDE, 0, 0, 2048, 2048, GL_COLOR_BUFFER_BIT, GL_NEAREST);
        glBindFramebuffer(GL_DRAW_FRAMEBUFFER, fb[1]);
    }
    glBlitFramebuffer(0, 0, SIDE, SIDE, 0, 0, SIDE, SIDE, GL_COLOR_BUFFER_BIT, GL_NEAREST);
    GLsync release = NULL;
    int observed = -1;
    if (native) {
        /* Exercise publication to a client-owned syncobj on a second DRM
         * file. This fence comes from GLES, never from a display flip. */
        CHECK(extension(ext, "EGL_ANDROID_native_fence_sync"));
        CHECK(extension(ext, "EGL_KHR_wait_sync"));
        LOAD(PFNEGLCREATESYNCKHRPROC, eglCreateSyncKHR);
        LOAD(PFNEGLDESTROYSYNCKHRPROC, eglDestroySyncKHR);
        LOAD(PFNEGLDUPNATIVEFENCEFDANDROIDPROC, eglDupNativeFenceFDANDROID);

        int client = open(node, O_RDWR | O_CLOEXEC);
        uint32_t local, remote;
        int obj, wait_fd;
        CHECK(client >= 0 && !drmSyncobjCreate(client, 0, &local));
        CHECK(!drmSyncobjHandleToFD(client, local, &obj));
        CHECK(!drmSyncobjFDToHandle(card, obj, &remote));
        close(obj);
        EGLSyncKHR done = eglCreateSyncKHR(d, EGL_SYNC_NATIVE_FENCE_ANDROID, NULL);
        CHECK(done != EGL_NO_SYNC_KHR);
        glFlush();
        int fence = eglDupNativeFenceFDANDROID(d, done);
        CHECK(fence >= 0 && eglDestroySyncKHR(d, done));
        CHECK(!drmSyncobjImportSyncFile(card, remote, fence));
        close(fence);
        CHECK(!drmSyncobjDestroy(card, remote));
        CHECK(!drmSyncobjExportSyncFile(client, local, &wait_fd));
        CHECK(!drmSyncobjDestroy(client, local));
        close(client);
        CHECK(eglMakeCurrent(d, EGL_NO_SURFACE, EGL_NO_SURFACE, c));
        observed = wait_fd;
        int status = x12_egl_queue_wait(observed);
        CHECK(status);
        printf("Before eglWaitSyncKHR: %s\n", status == 1 ? "signaled" : "pending");
    } else {
        release = glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
        CHECK(release);
        glFlush();
        CHECK(eglMakeCurrent(d, EGL_NO_SURFACE, EGL_NO_SURFACE, c));
        glWaitSync(release, 0, GL_TIMEOUT_IGNORED);
    }
    CHECK(glGetError() == GL_NO_ERROR);
    /* Reuse the producer storage before checking the independent copy. */
    glBindFramebuffer(GL_FRAMEBUFFER, fb[0]);
    glClearColor(0, 0, 1, 1);
    glClear(GL_COLOR_BUFFER_BIT);
    unsigned char reused[4];
    glReadPixels(0, 0, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, reused);
    CHECK(glGetError() == GL_NO_ERROR);
    CHECK(reused[0] == 0 && reused[1] == 0 && reused[2] == 255 && reused[3] == 255);

    /* The producer readback completed behind the queued wait. Only now
     * retire the consumer's reference and close the exported descriptor. */
    if (native) {
        struct pollfd state = { .fd = observed, .events = POLLIN };
        CHECK(poll(&state, 1, 0) == 1 && state.revents == POLLIN);
        close(observed);
    } else {
        GLenum status = glClientWaitSync(release, 0, 0);
        CHECK(status == GL_ALREADY_SIGNALED || status == GL_CONDITION_SATISFIED);
        glDeleteSync(release);
    }
    glDeleteFramebuffers(1, &fb[0]);
    CHECK(eglMakeCurrent(d, EGL_NO_SURFACE, EGL_NO_SURFACE, consumer));
    if (native) {
        glDeleteFramebuffers(1, &scratch_fb);
        glDeleteTextures(1, &scratch);
    }
    glDeleteFramebuffers(1, &read_fb);
    glDeleteTextures(1, &tex[2]);
    if (!software) {
        CHECK(eglDestroyImageKHR(d, image));
        CHECK(close(fd) == 0);
    }
    CHECK(eglDestroyImageKHR(d, source));

    unsigned char pixels[SIDE][SIDE][4];
    glBindFramebuffer(GL_READ_FRAMEBUFFER, fb[1]);
    glReadPixels(0, 0, SIDE, SIDE, GL_RGBA, GL_UNSIGNED_BYTE, pixels);
    CHECK(glGetError() == GL_NO_ERROR);
    for (int y = 0; y < SIDE; ++y)
        for (int x = 0; x < SIDE; ++x) {
            int green = x < SIDE / 2 && y < SIDE / 4;
            unsigned char *p = pixels[y][x];
            CHECK(p[0] == (green ? 0 : 255) && p[1] == (green ? 255 : 0) &&
                  p[2] == 0 && p[3] == 255);
        }
    glDeleteFramebuffers(1, &fb[1]);
    glDeleteTextures(2, tex);
    CHECK(eglMakeCurrent(d, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT));
    CHECK(eglDestroyContext(d, consumer));
    CHECK(eglDestroyContext(d, c) && eglTerminate(d));
    if (device) {
        gbm_device_destroy(device);
        close(card);
    }
    if (native) puts("PASS: EGL native fence via DRM syncobj and queued reuse (no KMS)");
    puts(software ? "PASS: EGLImage sharing, fenced blit and reuse (no DMA-BUF)" :
                    "PASS: DMA-BUF export, import, fenced blit and reuse");
    return 0;
}

int x12_egl_check(const char *node) {
    return check_images(node, 0);
}

int x12_egl_check_native(const char *node) {
    return node ? check_images(node, 1) : 1;
}
