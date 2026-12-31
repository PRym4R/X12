/* Display-thread GLES 3.1 compositor for packed snapshots and imported textures. */
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES3/gl31.h>
#include <GLES2/gl2ext.h>
#include "egl.h"
#include <gbm.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct compositor {
    struct gbm_device *device;
    EGLDisplay display;
    EGLContext context;
    GLuint program, buffers[2];
    uint64_t uploads, uploaded_bytes, drawn_pixels;
};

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
    "layout(location=3) uniform bool imported;\n"
    "layout(location=4) uniform ivec4 bounds;\n"
    "layout(location=5) uniform int base;\n"
    "layout(binding=0) uniform highp sampler2D image;\n"
    "uvec3 rgb(uint p) { return (uvec3(p) >> uvec3(16,8,0)) & 255u; }\n"
    "void main() {\n"
    "  ivec2 s = bounds.xy + ivec2(gl_GlobalInvocationID.xy), p = origin + s;\n"
    "  if (any(greaterThanEqual(s,bounds.zw))) return;\n"
    "  int j = s.y * extent.x + s.x;\n"
    "  uint a;\n"
    "  if (imported) {\n"
    "    uvec4 v = uvec4(texelFetch(image,s,0)*255.0 + 0.5);\n"
    "    a = ((255u-v.a)<<24) | (v.r<<16) | (v.g<<8) | v.b;\n"
    "    src[j] = a;\n"
    "  } else { a = src[j]; }\n"
    "  if (any(lessThan(p,ivec2(0))) || any(greaterThanEqual(p,screen))) return;\n"
    "  int i = base + p.y * screen.x + p.x;\n"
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
    c->context = eglCreateContext(d, cfg, EGL_NO_CONTEXT, version);
    if (!c->context || !eglMakeCurrent(d, EGL_NO_SURFACE, EGL_NO_SURFACE, c->context)) goto fail;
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
    glBufferData(target, bytes, out, GL_STREAM_READ);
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
                glUniform1i(5, base);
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
        if (l->texture && l->snapshot) {
            // Scratch storage is reused, so uncached imports still need a copy.
            if (!x12_comp_snapshot(c->buffers[1], l->snapshot, len / sizeof *out)) return 0;
        } else if (l->texture) {
            // Release the client buffer only after all texture reads finish.
            // The output map alone need not wait for offscreen source writes.
            glFinish();
        }
    }
    glMemoryBarrier(GL_BUFFER_UPDATE_BARRIER_BIT);
    glBindBuffer(target, c->buffers[0]);
    if (glGetError() != GL_NO_ERROR) return 0;
    void *result = glMapBufferRange(target, 0, bytes, GL_MAP_READ_BIT);
    if (!result) return 0;
    memcpy(out, result, bytes);
    return glUnmapBuffer(target) && glGetError() == GL_NO_ERROR;
}
