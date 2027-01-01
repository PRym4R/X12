/* Display-thread GLES 3.1 compositor for packed snapshots and imported textures. */
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES3/gl31.h>
#include <GLES2/gl2ext.h>
#include "egl.h"
#include <gbm.h>
#include <errno.h>
#include <linux/sync_file.h>
#include <poll.h>
#include <sys/ioctl.h>
#include <time.h>
#include <stdint.h>
#include <unistd.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* Same clock as the KMS callback and benchmark client. */
uint64_t x12_comp_time_ns(void) {
    struct timespec t;
    if (clock_gettime(CLOCK_MONOTONIC, &t)) return 0;
    return (uint64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}

struct compositor {
    struct gbm_device *device;
    EGLDisplay display;
    EGLContext context;
    GLuint program, buffers[2];
    GLuint output_program, fbo[4], textures[4];
    struct gbm_bo *pages[4];
    unsigned outputs, page_width, page_height, split;
    uint32_t ratios[4];
    unsigned width, height, next;
    int retained, fault;
    PFNGLGETGRAPHICSRESETSTATUSKHRPROC reset_status;
    PFNEGLCREATESYNCKHRPROC create_sync;
    PFNEGLDESTROYSYNCKHRPROC destroy_sync;
    PFNEGLDUPNATIVEFENCEFDANDROIDPROC export_sync;
    uint64_t uploads, uploaded_bytes, drawn_pixels;
};

/* A lost context invalidates every GPU-only window. Do not recover from
 * the same storage or release an imported page after an uncertain wait. */
int x12_comp_fault(struct compositor *c) {
    if (!c->fault && c->reset_status) {
        GLenum reset = c->reset_status();
        if (reset != GL_NO_ERROR) {
            fprintf(stderr, "X12 GPU reset status=%#x\n", reset);
            c->fault = 1;
        }
    }
    return c->fault;
}

/* A signaled sync_file can also represent a failed job. Check the
 * kernel status before trusting pixels. EINTR must not restart the budget. */
static int wait_file(int fd) {
    struct timespec start, now;
    if (clock_gettime(CLOCK_MONOTONIC, &start)) return -errno;
    struct pollfd p = { .fd = fd, .events = POLLIN };
    int remaining = 2000;
    for (;;) {
        int rc = poll(&p, 1, remaining);
        if (rc > 0) break;
        if (!rc) return -ETIMEDOUT;
        if (errno != EINTR) return -errno;
        if (clock_gettime(CLOCK_MONOTONIC, &now)) return -errno;
        int64_t elapsed = (now.tv_sec - start.tv_sec) * 1000000000LL + now.tv_nsec - start.tv_nsec;
        if (elapsed >= 2000000000LL) return -ETIMEDOUT;
        remaining = 2000 - elapsed / 1000000;
    }
    struct sync_file_info info = {0};
    if (ioctl(fd, SYNC_IOC_FILE_INFO, &info)) return -errno;
    return info.status == 1 && p.revents == POLLIN ? 0 : (info.status < 0 ? info.status : -EIO);
}

static int native_completion(struct compositor *c) {
    EGLSyncKHR sync = c->create_sync(c->display, EGL_SYNC_NATIVE_FENCE_ANDROID, NULL);
    if (!sync) return -EIO;
    glFlush();
    int fd = c->export_sync(c->display, sync);
    EGLBoolean destroyed = c->destroy_sync(c->display, sync);
    if (fd < 0) return -EIO;
    int status = wait_file(fd);
    if (status) {
        // Sample after the wait. A late signal cannot turn a timeout into success.
        struct sync_fence_info fences[8] = {0};
        struct sync_file_info info = {
            .num_fences = sizeof fences / sizeof fences[0],
            .sync_fence_info = (uintptr_t)fences,
        };
        if (ioctl(fd, SYNC_IOC_FILE_INFO, &info)) {
            fprintf(stderr, "X12 GPU fence details unavailable errno=%d\n", errno);
        } else {
            fprintf(stderr, "X12 GPU post-wait status=%d fences=%u\n",
                    info.status, info.num_fences);
            for (unsigned i = 0; i < info.num_fences && i < 8; ++i)
                fprintf(stderr, "X12 GPU driver=%.32s timeline=%.32s status=%d\n",
                        fences[i].driver_name, fences[i].obj_name, fences[i].status);
        }
    }
    close(fd);
    return destroyed ? status : -EIO;
}

static int complete(struct compositor *c, const char *stage) {
    if (c->fault) return 0;
    if (c->export_sync) {
        int status = native_completion(c);
        if (!x12_comp_fault(c) && !status) return 1;
        fprintf(stderr, "X12 GPU completion failed stage=%s sync_file=%d\n", stage, status);
        c->fault = 1;
        return 0;
    }
    GLsync fence = glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
    GLenum status = fence ? glClientWaitSync(fence, GL_SYNC_FLUSH_COMMANDS_BIT,
                                              2000000000ull) : GL_WAIT_FAILED;
    if (fence) glDeleteSync(fence);
    if (x12_comp_fault(c) ||
        (status != GL_ALREADY_SIGNALED && status != GL_CONDITION_SATISFIED)) {
        fprintf(stderr, "X12 GPU completion failed stage=%s status=%#x\n", stage, status);
        c->fault = 1;
        return 0;
    }
    return 1;
}

/* Each invocation owns one output pixel within a layer. Barriers order
 * overlapping layers. The upper byte stores transparency, not opacity. */
static const char *shader =
    "#version 310 es\n"
    "layout(local_size_x=8, local_size_y=8) in;\n"
    "layout(std430, binding=0) buffer Scene { uint dst[]; };\n"
    "layout(std430, binding=1) buffer Window { uint src[]; };\n"
    "layout(location=0) uniform ivec2 screen;\n"
    "layout(location=1) uniform ivec2 origin;\n"
    "layout(location=2) uniform ivec2 extent;\n"
    "layout(location=3) uniform int mode;\n"
    "layout(location=4) uniform ivec4 bounds;\n"
    "layout(location=5) uniform int base;\n"
    "layout(location=6) uniform int stride;\n"
    "layout(binding=0) uniform highp sampler2D image;\n"
    "uvec3 rgb(uint p) { return (uvec3(p) >> uvec3(16,8,0)) & 255u; }\n"
    "void main() {\n"
    "  ivec2 s = bounds.xy + ivec2(gl_GlobalInvocationID.xy), p = origin + s;\n"
    "  if (any(greaterThanEqual(s,bounds.zw))) return;\n"
    "  if (mode == 2) { dst[base + s.y * stride + s.x] = 0u; return; }\n"
    "  int j = s.y * extent.x + s.x;\n"
    "  uint a;\n"
    "  if (mode == 1 || mode == 3) {\n"
    "    uvec4 v = uvec4(texelFetch(image,s,0)*255.0 + 0.5);\n"
    "    a = ((255u-v.a)<<24) | (v.r<<16) | (v.g<<8) | v.b;\n"
    "    if (mode == 3) { src[j] = a & 0xffffffu; return; }\n"
    "    src[j] = a;\n"
    "  } else { a = src[j]; }\n"
    "  if (any(lessThan(p,ivec2(0))) || any(greaterThanEqual(p,screen))) return;\n"
    "  int i = base + p.y * stride + p.x;\n"
    "  if ((a >> 24) == 0u) { dst[i] = a; return; }\n"
    "  uint t = a >> 24;\n"
    "  uvec3 c = (rgb(a)*(255u-t) + rgb(dst[i])*t + 127u)/255u;\n"
    "  dst[i] = (c.r << 16) | (c.g << 8) | c.b;\n"
    "}\n";

void x12_comp_close(struct compositor *c) {
    if (c->context) {
        eglMakeCurrent(c->display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
        eglDestroyContext(c->display, c->context);
    }
    if (c->display) eglTerminate(c->display);
    for (int i = 0; i < 4; ++i)
        if (c->pages[i]) gbm_bo_destroy(c->pages[i]);
    if (c->device) gbm_device_destroy(c->device);
    free(c);
}

/* fd stays owned by Rust. -1 requests Mesa's surfaceless platform. */
struct compositor *x12_comp_open(int fd) {
    struct compositor *c = calloc(1, sizeof *c);
    if (!c) return NULL;
    if (fd >= 0 && !(c->device = gbm_create_device(fd))) goto fail;
    c->display = eglGetPlatformDisplay(c->device ? EGL_PLATFORM_GBM_KHR :
                                       EGL_PLATFORM_SURFACELESS_MESA, c->device, NULL);
    EGLDisplay d = c->display;
    if (!d || !eglInitialize(d, NULL, NULL) || !eglBindAPI(EGL_OPENGL_ES_API)) goto fail;
    EGLConfig cfg;
    EGLint count;
    const EGLint attrs[] = { EGL_SURFACE_TYPE, 0, EGL_RENDERABLE_TYPE, EGL_OPENGL_ES3_BIT, EGL_NONE };
    if (!eglChooseConfig(d, attrs, &cfg, 1, &count) || count != 1) goto fail;
    const EGLint version[] = { EGL_CONTEXT_MAJOR_VERSION, 3, EGL_CONTEXT_MINOR_VERSION, 1, EGL_NONE };
    const char *ext = eglQueryString(d, EGL_EXTENSIONS);
    if (c->device && ext && strstr(ext, "EGL_EXT_create_context_robustness")) {
        const EGLint robust[] = { EGL_CONTEXT_MAJOR_VERSION, 3, EGL_CONTEXT_MINOR_VERSION, 1,
            EGL_CONTEXT_OPENGL_RESET_NOTIFICATION_STRATEGY_EXT, EGL_LOSE_CONTEXT_ON_RESET_EXT,
            EGL_NONE };
        c->context = eglCreateContext(d, cfg, EGL_NO_CONTEXT, robust);
        if (c->context) {
            c->reset_status = (PFNGLGETGRAPHICSRESETSTATUSKHRPROC)
                eglGetProcAddress("glGetGraphicsResetStatusKHR");
        } else {
            eglGetError();
        }
    }
    if (!c->context) c->context = eglCreateContext(d, cfg, EGL_NO_CONTEXT, version);
    if (!c->context || !eglMakeCurrent(d, EGL_NO_SURFACE, EGL_NO_SURFACE, c->context)) goto fail;
    if (c->reset_status) {
        GLint n = 0, available = 0;
        glGetIntegerv(GL_NUM_EXTENSIONS, &n);
        for (int i = 0; i < n; i++) {
            const char *name = (const char *)glGetStringi(GL_EXTENSIONS, i);
            if (name && !strcmp(name, "GL_KHR_robustness")) available = 1;
        }
        if (!available) c->reset_status = NULL;
    }
    if (c->device && ext && strstr(ext, "EGL_ANDROID_native_fence_sync")) {
        c->create_sync = (PFNEGLCREATESYNCKHRPROC)eglGetProcAddress("eglCreateSyncKHR");
        c->destroy_sync = (PFNEGLDESTROYSYNCKHRPROC)eglGetProcAddress("eglDestroySyncKHR");
        if (c->create_sync && c->destroy_sync)
            c->export_sync = (PFNEGLDUPNATIVEFENCEFDANDROIDPROC)
                eglGetProcAddress("eglDupNativeFenceFDANDROID");
    }
    if (c->device) fprintf(stderr, "X12 GPU reset reporting=%s completion=%s\n",
                           c->reset_status ? "enabled" : "unavailable",
                           c->export_sync ? "sync_file" : "GLsync");
    GLuint stage = glCreateShader(GL_COMPUTE_SHADER);
    glShaderSource(stage, 1, &shader, NULL);
    glCompileShader(stage);
    GLint ok;
    glGetShaderiv(stage, GL_COMPILE_STATUS, &ok);
    if (!ok) {
        char log[1024] = {0};
        glGetShaderInfoLog(stage, sizeof log, NULL, log);
        fprintf(stderr, "X12 compositor shader: %s\n", log);
        goto fail;
    }
    c->program = glCreateProgram();
    glAttachShader(c->program, stage);
    glLinkProgram(c->program);
    glDeleteShader(stage);
    glGetProgramiv(c->program, GL_LINK_STATUS, &ok);
    if (!ok) goto fail;
    glUseProgram(c->program);
    glGenBuffers(2, c->buffers);
    // Both SSBOs are active in the linked program, including for a clear
    // before the first window or a snapshot before the first desktop.
    const uint32_t zero = 0;
    for (unsigned i = 0; i < 2; ++i) {
        glBindBuffer(GL_SHADER_STORAGE_BUFFER, c->buffers[i]);
        glBufferData(GL_SHADER_STORAGE_BUFFER, sizeof zero, &zero, GL_DYNAMIC_COPY);
    }
    if (glGetError() != GL_NO_ERROR) goto fail;
    fprintf(stderr, "X12 EGL compositor: %s\n", glGetString(GL_RENDERER));
    return c;
fail:
    x12_comp_close(c);
    return NULL;
}

static const struct x12_egl_format linear = { DRM_FORMAT_ARGB8888, DRM_FORMAT_MOD_LINEAR, 1 };

int x12_comp_can_import(struct compositor *c) {
    if (!c->device) return 0;
    GLint count = 0;
    glGetIntegerv(GL_NUM_EXTENSIONS, &count);
    int images = 0;
    for (GLint i = 0; i < count; ++i) {
        const char *name = (const char *)glGetStringi(GL_EXTENSIONS, i);
        if (name && !strcmp(name, "GL_OES_EGL_image")) images = 1;
    }
    if (!images ||
        !eglGetProcAddress("eglCreateImageKHR") || !eglGetProcAddress("eglDestroyImageKHR") ||
        !eglGetProcAddress("glEGLImageTargetTexture2DOES")) return 0;
    return x12_egl_supports(c->display, linear);
}

/* A texture sibling keeps the imported storage alive after image destruction. */
GLuint x12_comp_import(struct compositor *c, int fd, int w, int h, int pitch) {
    PFNGLEGLIMAGETARGETTEXTURE2DOESPROC bind_image =
        (PFNGLEGLIMAGETARGETTEXTURE2DOESPROC)eglGetProcAddress("glEGLImageTargetTexture2DOES");
    PFNEGLDESTROYIMAGEKHRPROC destroy =
        (PFNEGLDESTROYIMAGEKHRPROC)eglGetProcAddress("eglDestroyImageKHR");
    if (!bind_image || !destroy) return 0;
    EGLImageKHR im = x12_egl_import(c->display, linear, w, h, fd, pitch, 0);
    if (!im) return 0;
    GLuint tex = 0;
    glGenTextures(1, &tex);
    glBindTexture(GL_TEXTURE_2D, tex);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
    bind_image(GL_TEXTURE_2D, im);
    EGLBoolean closed = destroy(c->display, im);
    if (glGetError() != GL_NO_ERROR || !closed) {
        glDeleteTextures(1, &tex);
        return 0;
    }
    return tex;
}

/* Keep a packed desktop on the GPU. A fullscreen pass converts it to
 * opaque ARGB8888, byte-compatible with the KMS XRGB8888 plane. */
static GLuint output_program(void) {
    const GLenum stages[] = { GL_VERTEX_SHADER, GL_FRAGMENT_SHADER };
    const char *sources[] = {
        "#version 310 es\n"
        "void main(){vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2);"
        "gl_Position=vec4(p*2.0-1.0,0.0,1.0);}",
        "#version 310 es\nprecision highp float; precision highp int;\n"
        "layout(std430,binding=0) readonly buffer Scene {uint pixels[];};"
        "layout(location=0) uniform ivec2 extent; layout(location=1) uniform int base; out vec4 color;"
        "layout(location=2) uniform ivec2 ratio;"
        "void main(){ivec2 p=ivec2(gl_FragCoord.xy);"
        "if(ratio.x!=ratio.y) p=((2*p+1)*ratio.y-1)/(2*ratio.x);"
        "p=clamp(p,ivec2(0),extent-1);"
        "uint v=pixels[p.y*extent.x+p.x+base];"
        "color=vec4((v>>16)&255u,(v>>8)&255u,v&255u,255u)/255.0;}"
    };
    GLuint program = glCreateProgram();
    for (int i = 0; i < 2; ++i) {
        GLuint stage = glCreateShader(stages[i]);
        glShaderSource(stage, 1, &sources[i], NULL);
        glCompileShader(stage);
        glAttachShader(program, stage);
        glDeleteShader(stage);
    }
    glLinkProgram(program);
    GLint ok = 0;
    glGetProgramiv(program, GL_LINK_STATUS, &ok);
    if (!ok) {
        glDeleteProgram(program);
        return 0;
    }
    return program;
}

/* Only after KMS has stopped scanning the old pages. Window SSBOs
 * and the EGL context survive the mode change. */
static void free_output(struct compositor *c) {
    glDeleteFramebuffers(4, c->fbo);
    glDeleteTextures(4, c->textures);
    for (int i = 0; i < 4; ++i) {
        if (c->pages[i]) gbm_bo_destroy(c->pages[i]);
        c->pages[i] = NULL;
    }
    glDeleteProgram(c->output_program);
    c->output_program = 0;
    memset(c->fbo, 0, sizeof c->fbo);
    memset(c->textures, 0, sizeof c->textures);
    c->width = c->height = c->next = c->retained = 0;
}

int x12_comp_enable_output(struct compositor *c, unsigned w, unsigned h, int extended) {
    if (extended && w % 2) return 0;
    if (!x12_comp_can_import(c) || !w || !h ||
        w > 4096 || h > 2160) return 0;
    const char *renderer = (const char *)glGetString(GL_RENDERER);
    if (!renderer || strstr(renderer, "llvmpipe") || strstr(renderer, "softpipe") ||
        strstr(renderer, "swrast")) return 0;
    if (c->output_program) free_output(c);
    c->output_program = output_program();
    if (!c->output_program) goto fail;
    c->outputs = extended ? 2 : 1;
    unsigned width = w / c->outputs;
    c->page_width = c->split = width;
    c->page_height = h;
    for (int i=0; i<4; ++i) c->ratios[i]=1;
    glGenFramebuffers(2 * c->outputs, c->fbo);
    for (unsigned i = 0; i < 2 * c->outputs; ++i) {
        const uint64_t mod = DRM_FORMAT_MOD_LINEAR;
        struct gbm_bo *bo = gbm_bo_create_with_modifiers2(c->device, width, h,
            GBM_FORMAT_ARGB8888, &mod, 1, GBM_BO_USE_RENDERING | GBM_BO_USE_SCANOUT);
        c->pages[i] = bo;
        if (!bo || gbm_bo_get_modifier(bo) != mod || gbm_bo_get_plane_count(bo) != 1 ||
            gbm_bo_get_offset(bo, 0) != 0 || gbm_bo_get_stride(bo) < 4*width ||
            gbm_bo_get_stride(bo) > 32768) goto fail;
        if (i >= 2 && gbm_bo_get_stride(bo) != gbm_bo_get_stride(c->pages[i-2])) goto fail;
        int fd = gbm_bo_get_fd(bo);
        if (fd < 0) goto fail;
        c->textures[i] = x12_comp_import(c, fd, width, h, gbm_bo_get_stride(bo));
        close(fd);
        if (!c->textures[i]) goto fail;
        glBindFramebuffer(GL_FRAMEBUFFER, c->fbo[i]);
        glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0,
                               GL_TEXTURE_2D, c->textures[i], 0);
        if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE) goto fail;
    }
    glBindFramebuffer(GL_FRAMEBUFFER, 0);
    if (glGetError() != GL_NO_ERROR) goto fail;
    c->width = w;
    c->height = h;
    return 1;
fail:
    glBindFramebuffer(GL_FRAMEBUFFER, 0);
    free_output(c);
    glGetError();
    return 0;
}

/* Called before the first draw with validated, top-aligned output ratios.
 * The logical SSBO and physical scanout pages have different dimensions. */
int x12_comp_layout(struct compositor *c, unsigned w, unsigned h, unsigned split,
                    const uint32_t ratios[4]) {
    if (c->outputs != 2 || c->retained) return 0;
    unsigned total = 0, tallest = 0;
    for (int i=0; i<4; i+=2) {
        unsigned n=ratios[i], d=ratios[i+1];
        if (!d || n<d || n>65535 || d>65535 || n>4*d) return 0;
        total += ((2*c->page_width-1)*d-1)/(2*n)+1;
        if (!i && total != split) return 0;
        unsigned rows = ((2*c->page_height-1)*d-1)/(2*n)+1;
        if (rows>tallest) tallest=rows;
    }
    if (w!=total || h!=tallest) return 0;
    memcpy(c->ratios,ratios,sizeof c->ratios);
    c->width=w;
    c->height=h;
    c->split=split;
    return 1;
}

/* The caller must wait for each flip before requesting another page.
 * On submission failure it stops using the GPU output path. */
int x12_comp_export(struct compositor *c, uint32_t *pitch, int *right) {
    *right = -1;
    if (!c->retained) return -1;
    /* The shader storage barrier in draw orders the fragment reads.
       One completion fence covers both dispatch and presentation. */
    unsigned i = c->next;
    glBindTexture(GL_TEXTURE_2D, 0);
    glUseProgram(c->output_program);
    glDisable(GL_DITHER);
    glViewport(0, 0, c->page_width, c->page_height);
    glUniform2i(0, c->width, c->height);
    for (unsigned side = 0; side < c->outputs; ++side) {
        glBindFramebuffer(GL_FRAMEBUFFER, c->fbo[i + 2 * side]);
        glUniform1i(1, side * c->split);
        glUniform2i(2, c->ratios[2*side], c->ratios[2*side+1]);
        glDrawArrays(GL_TRIANGLES, 0, 3);
    }
    if (!complete(c, "output")) return -1;
    glBindFramebuffer(GL_FRAMEBUFFER, 0);
    glUseProgram(c->program);
    if (glGetError() != GL_NO_ERROR) return -1;
    int left = gbm_bo_get_fd(c->pages[i]);
    if (left < 0) return -1;
    if (c->outputs == 2 && (*right = gbm_bo_get_fd(c->pages[i + 2])) < 0) {
        close(left);
        return -1;
    }
    c->next ^= 1;
    *pitch = gbm_bo_get_stride(c->pages[i]);
    return left;
}

struct layer {
    int32_t x, y, w, h;
    const uint32_t *pixels;
    GLuint texture;
    uint32_t *snapshot;
    GLuint buffer;
    uint32_t opaque;
};

uint64_t x12_comp_drawn_pixels(const struct compositor *c) {
    return c->drawn_pixels;
}

struct box { int left, top, right, bottom; };
enum { MAX_PIECES = 16 };

/* Work in source coordinates. Bound both CPU work and extra dispatches.
 * If a cut would overflow, the previous set still covers all visible pixels. */
static size_t visible(struct box *pieces, const struct layer *l, size_t above) {
    size_t n = 1;
    if (l->texture) return n; // Also populates the private snapshot.
    for (size_t k = 1; k <= above && k <= MAX_PIECES && n; ++k) {
        const struct layer *cover = l + k;
        if (!cover->opaque) continue;
        int64_t x = (int64_t)cover->x - l->x, y = (int64_t)cover->y - l->y;
        struct box next[MAX_PIECES];
        size_t used = 0;
        for (size_t i = 0; i < n; ++i) {
            struct box b = pieces[i];
            if (x >= b.right || y >= b.bottom || x + cover->w <= b.left ||
                y + cover->h <= b.top) {
                if (used == MAX_PIECES) return n;
                next[used++] = b;
                continue;
            }
            int left = x > b.left ? x : b.left;
            int right = x + cover->w < b.right ? x + cover->w : b.right;
            int top = y > b.top ? y : b.top;
            int bottom = y + cover->h < b.bottom ? y + cover->h : b.bottom;
            struct box strips[] = {
                {b.left, b.top, b.right, top}, {b.left, bottom, b.right, b.bottom},
                {b.left, top, left, bottom}, {right, top, b.right, bottom}
            };
            for (size_t j = 0; j < 4; ++j) {
                struct box a = strips[j];
                if (a.left >= a.right || a.top >= a.bottom) continue;
                if (used == MAX_PIECES) return n;
                next[used++] = a;
            }
        }
        memcpy(pieces, next, used * sizeof *pieces);
        n = used;
    }
    return n;
}

uint64_t x12_comp_uploads(const struct compositor *c) {
    return c->uploads;
}

uint64_t x12_comp_uploaded_bytes(const struct compositor *c) {
    return c->uploaded_bytes;
}

/* Pixel offsets refer to the packed window, independent of output clipping.
 * The draw checks GL errors before dispatching any work. */
void x12_comp_patch(struct compositor *c, GLuint buffer, size_t first,
                    size_t count, const uint32_t *pixels) {
    glBindBuffer(GL_SHADER_STORAGE_BUFFER, buffer);
    glBufferSubData(GL_SHADER_STORAGE_BUFFER, first * sizeof *pixels,
                    count * sizeof *pixels, pixels);
    ++c->uploads;
    c->uploaded_bytes += count * sizeof *pixels;
}

/* Preserve an opaque client page for later composition without touching
 * the desktop or interpreting the unused XRGB byte as transparency. */
GLuint x12_comp_keep_xrgb(struct compositor *c, int fd, uint32_t pitch) {
    if (!c->width || !c->height) return 0;
    GLuint tex = x12_comp_import(c, fd, c->width, c->height, pitch);
    if (!tex) return 0;
    GLuint buffer = 0;
    glGenBuffers(1, &buffer);
    glBindBufferBase(GL_SHADER_STORAGE_BUFFER, 0, c->buffers[0]);
    glBindBufferBase(GL_SHADER_STORAGE_BUFFER, 1, buffer);
    glBufferData(GL_SHADER_STORAGE_BUFFER, (size_t)c->width * c->height * 4,
                 NULL, GL_DYNAMIC_COPY);
    glBindTexture(GL_TEXTURE_2D, tex);
    glUniform2i(2, c->width, c->height);
    glUniform1i(3, 3);
    glUniform4i(4, 0, 0, c->width, c->height);
    if (buffer && glGetError() == GL_NO_ERROR) {
        glDispatchCompute((c->width+7)/8, (c->height+7)/8, 1);
        glMemoryBarrier(GL_SHADER_STORAGE_BARRIER_BIT | GL_BUFFER_UPDATE_BARRIER_BIT);
        if (!complete(c, "direct snapshot")) {
            glDeleteBuffers(1, &buffer);
            buffer = 0;
        }
    } else {
        glDeleteBuffers(1, &buffer);
        buffer = 0;
    }
    glDeleteTextures(1, &tex);
    if (glGetError() == GL_NO_ERROR) return buffer;
    glDeleteBuffers(1, &buffer);
    return 0;
}

/* Called on the context owner before CPU access or cache retirement. */
int x12_comp_snapshot(GLuint buffer, uint32_t *out, size_t count) {
    const GLenum target = GL_SHADER_STORAGE_BUFFER;
    size_t bytes = count * sizeof *out;
    glBindBuffer(target, buffer);
    if (glGetError() != GL_NO_ERROR) return 0;
    void *pixels = glMapBufferRange(target, 0, bytes, GL_MAP_READ_BIT);
    if (!pixels) return 0;
    memcpy(out, pixels, bytes);
    return glUnmapBuffer(target) && glGetError() == GL_NO_ERROR;
}

/* Rectangles are clipped, disjoint and packed consecutively for one readback. */
int x12_comp_draw(struct compositor *c, const uint32_t (*rects)[4], size_t rect_count,
                  size_t pixels, uint32_t *out, const struct layer *layers, size_t count) {
    const GLenum target = GL_SHADER_STORAGE_BUFFER;
    c->drawn_pixels = 0;
    const size_t bytes = pixels * sizeof *out;
    glBindBufferBase(target, 0, c->buffers[0]);
    if (out) {
        c->retained = 0;
        glBufferData(target, bytes, out, GL_STREAM_READ);
    } else {
        if (!c->width || !rect_count) return 0;
        if (!c->retained) {
            if (rect_count != 1 || rects[0][0] || rects[0][1] ||
                rects[0][2] != c->width || rects[0][3] != c->height) return 0;
            glBufferData(target, (size_t)c->width * c->height * sizeof *out,
                         NULL, GL_DYNAMIC_COPY);
        }
        // A known opaque base replaces every damaged pixel. Any cutouts
        // made by visible() are covered by another known opaque layer.
        int covered = count && layers[0].opaque && !layers[0].texture &&
            layers[0].x <= 0 && layers[0].y <= 0 &&
            (int64_t)layers[0].x + layers[0].w >= c->width &&
            (int64_t)layers[0].y + layers[0].h >= c->height;
        // Clear only damaged spans, without sampling an imported page.
        glBindTexture(GL_TEXTURE_2D, 0);
        glBindBufferBase(target, 1, c->buffers[1]);
        glUniform1i(3, 2);
        glUniform1i(6, c->width);
        for (size_t j = 0; j < rect_count; ++j) {
            const uint32_t *r = rects[j];
            if (r[0] >= c->width || r[1] >= c->height || !r[2] || !r[3] ||
                r[2] > c->width - r[0] || r[3] > c->height - r[1]) return 0;
            if (covered) continue;
            glUniform4i(4, 0, 0, r[2], r[3]);
            glUniform1i(5, r[1] * c->width + r[0]);
            glDispatchCompute((r[2]+7)/8, (r[3]+7)/8, 1);
        }
        if (!covered) glMemoryBarrier(GL_SHADER_STORAGE_BARRIER_BIT);
    }
    for (size_t i = 0; i < count; ++i) {
        const struct layer *l = layers + i;
        // Uncached layers share a scratch buffer. A cache hit already owns
        // the packed pixels, including those written by the import shader.
        glBindBufferBase(target, 1, l->buffer ? l->buffer : c->buffers[1]);
        size_t len = (size_t)l->w * l->h * sizeof *out;
        if (l->texture) {
            glBufferData(target, len, NULL, GL_DYNAMIC_COPY);
        } else if (l->pixels) {
            glBufferData(target, len, l->pixels, l->buffer ? GL_STATIC_DRAW : GL_STREAM_DRAW);
            ++c->uploads;
            c->uploaded_bytes += len;
        } else if (!l->buffer) {
            return 0;
        }
        glUniform1i(3, l->texture != 0);
        glBindTexture(GL_TEXTURE_2D, l->texture);
        glUniform2i(2, l->w, l->h);
        if (glGetError() != GL_NO_ERROR) return 0;
        int base = 0;
        for (size_t j = 0; j < rect_count; ++j) {
            const uint32_t *r = rects[j];
            int x = l->x - (int)r[0], y = l->y - (int)r[1];
            int w = r[2], h = r[3];
            int left = 0, top = 0, right = l->w, bottom = l->h;
            if (!l->texture) {
                if (x < 0) left = -x;
                if (y < 0) top = -y;
                if (x + right > w) right = w - x;
                if (y + bottom > h) bottom = h - y;
            }
            if (right > left && bottom > top) {
                glUniform2i(0, w, h);
                glUniform2i(1, x, y);
                glUniform1i(5, out ? base : (int)(r[1] * c->width + r[0]));
                glUniform1i(6, out ? w : (int)c->width);
                struct box pieces[MAX_PIECES] = {{left, top, right, bottom}};
                size_t n = visible(pieces, l, count - i - 1);
                for (size_t k = 0; k < n; ++k) {
                    struct box b = pieces[k];
                    int width = b.right - b.left, height = b.bottom - b.top;
                    c->drawn_pixels += (uint64_t)width * height;
                    glUniform4i(4, b.left, b.top, b.right, b.bottom);
                    glDispatchCompute((width + 7) / 8, (height + 7) / 8, 1);
                }
            }
            base += w * h;
        }
        glMemoryBarrier(GL_SHADER_STORAGE_BARRIER_BIT | GL_BUFFER_UPDATE_BARRIER_BIT);
        if (l->texture && !complete(c, "import")) return 0;
        if (l->texture && l->snapshot) {
            // Scratch storage is reused, so uncached imports still need a copy.
            if (!x12_comp_snapshot(c->buffers[1], l->snapshot, len / sizeof *out)) return 0;
        }
    }
    if (!out) {
        if (glGetError() != GL_NO_ERROR) return 0;
        c->retained = 1;
        return 1;
    }
    glMemoryBarrier(GL_BUFFER_UPDATE_BARRIER_BIT);
    if (c->device && !complete(c, "scene readback")) return 0;
    glBindBuffer(target, c->buffers[0]);
    if (glGetError() != GL_NO_ERROR) return 0;
    void *result = glMapBufferRange(target, 0, bytes, GL_MAP_READ_BIT);
    if (!result) return 0;
    memcpy(out, result, bytes);
    return glUnmapBuffer(target) && glGetError() == GL_NO_ERROR;
}

int x12_comp_recover_output(struct compositor *c, uint32_t *out, size_t count) {
    if (!c->retained || count != (size_t)c->width * c->height) return 0;
    glMemoryBarrier(GL_BUFFER_UPDATE_BARRIER_BIT);
    return complete(c, "output recovery") && x12_comp_snapshot(c->buffers[0], out, count);
}
