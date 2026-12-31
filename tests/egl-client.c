/* Core 41 C client. The fixture mode only works with the Rust test binary. */
#define _GNU_SOURCE
#include <assert.h>
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES3/gl3.h>
#include <GLES2/gl2ext.h>
#include <stdlib.h>
#include <fcntl.h>
#include <gbm.h>
#include <linux/dma-buf.h>
#include <sys/ioctl.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <x12.h>

enum { W = 63, H = 17 };

static unsigned frame;

static uint32_t pixel(unsigned x, unsigned y) {
    if (frame && !x) return 0; /* Reveal the lower window. */
    return 0xff000000u | ((x + 1 + frame) << 16) | (y << 8) | (255 - x);
}

static void fill(unsigned char *data, unsigned stride) {
    for (unsigned y = 0; y < H; ++y) {
        for (unsigned x = 0; x < W; ++x) {
            uint32_t p = pixel(x, y);
            memcpy(data + y * stride + x * 4, &p, 4);
        }
    }
}

/* Render directly into the same linear allocation passed to Core 41.
 * Keep this client independent of the server's EGL import adapter. */
static GLuint shader(GLenum stage, const char *source) {
    GLuint id = glCreateShader(stage);
    glShaderSource(id, 1, &source, NULL);
    glCompileShader(id);
    GLint ok;
    glGetShaderiv(id, GL_COMPILE_STATUS, &ok);
    assert(ok);
    return id;
}

struct producer {
    EGLDisplay display;
    EGLContext context;
    GLuint texture, framebuffer, program;
    GLint index;
};

static void start_gpu(struct producer *p, struct gbm_device *dev, int fd, uint32_t pitch) {
    EGLDisplay d = eglGetPlatformDisplay(EGL_PLATFORM_GBM_KHR, dev, NULL);
    assert(d != EGL_NO_DISPLAY && eglInitialize(d, NULL, NULL));
    p->display = d;
    EGLConfig config;
    EGLint count;
    const EGLint cfg[] = { EGL_SURFACE_TYPE, 0, EGL_RENDERABLE_TYPE, EGL_OPENGL_ES3_BIT, EGL_NONE };
    assert(eglChooseConfig(d, cfg, &config, 1, &count) && count == 1);
    const EGLint ctx[] = { EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE };
    p->context = eglCreateContext(d, config, EGL_NO_CONTEXT, ctx);
    assert(p->context && eglMakeCurrent(d, EGL_NO_SURFACE, EGL_NO_SURFACE, p->context));
    const char *name = (const char *)glGetString(GL_RENDERER);
    assert(name && !strcasestr(name, "llvmpipe") && !strcasestr(name, "softpipe") &&
           !strcasestr(name, "swrast"));
    fprintf(stderr, "Core 41 GPU producer: %s\n", name);
    const EGLint attrs[] = {
        EGL_WIDTH, W, EGL_HEIGHT, H, EGL_LINUX_DRM_FOURCC_EXT, GBM_FORMAT_ARGB8888,
        EGL_DMA_BUF_PLANE0_FD_EXT, fd, EGL_DMA_BUF_PLANE0_OFFSET_EXT, 0,
        EGL_DMA_BUF_PLANE0_PITCH_EXT, (EGLint)pitch,
        EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT, 0, EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT, 0, EGL_NONE
    };
    PFNEGLCREATEIMAGEKHRPROC create = (PFNEGLCREATEIMAGEKHRPROC)eglGetProcAddress("eglCreateImageKHR");
    PFNEGLDESTROYIMAGEKHRPROC destroy = (PFNEGLDESTROYIMAGEKHRPROC)eglGetProcAddress("eglDestroyImageKHR");
    PFNGLEGLIMAGETARGETTEXTURE2DOESPROC bind =
        (PFNGLEGLIMAGETARGETTEXTURE2DOESPROC)eglGetProcAddress("glEGLImageTargetTexture2DOES");
    assert(create && destroy && bind);
    EGLImageKHR image = create(d, EGL_NO_CONTEXT, EGL_LINUX_DMA_BUF_EXT, NULL, attrs);
    assert(image != EGL_NO_IMAGE_KHR);
    glGenTextures(1, &p->texture);
    glBindTexture(GL_TEXTURE_2D, p->texture);
    bind(GL_TEXTURE_2D, image);
    assert(glGetError() == GL_NO_ERROR && destroy(d, image));
    glGenFramebuffers(1, &p->framebuffer);
    glBindFramebuffer(GL_FRAMEBUFFER, p->framebuffer);
    glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, p->texture, 0);
    assert(glCheckFramebufferStatus(GL_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE);
    GLuint vs = shader(GL_VERTEX_SHADER,
        "#version 300 es\n"
        "void main(){ vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2);"
        "gl_Position=vec4(p*2.0-1.0,0.0,1.0); }");
    GLuint fs = shader(GL_FRAGMENT_SHADER,
        "#version 300 es\nprecision highp float; uniform int frame; out vec4 color;"
        "void main(){ ivec2 p=ivec2(gl_FragCoord.xy);"
        "color=(frame!=0 && p.x==0) ? vec4(0.0) :"
        "vec4(p.x+1+frame,p.y,255-p.x,255)/255.0; }");
    p->program = glCreateProgram();
    glAttachShader(p->program, vs);
    glAttachShader(p->program, fs);
    glLinkProgram(p->program);
    GLint ok;
    glGetProgramiv(p->program, GL_LINK_STATUS, &ok);
    assert(ok);
    glDeleteShader(vs);
    glDeleteShader(fs);
    glUseProgram(p->program);
    p->index = glGetUniformLocation(p->program, "frame");
    assert(p->index >= 0);
    glViewport(0, 0, W, H);
    glDisable(GL_DITHER);
}

static void stop_gpu(struct producer *p) {
    glDeleteProgram(p->program);
    glDeleteFramebuffers(1, &p->framebuffer);
    glDeleteTextures(1, &p->texture);
    assert(eglMakeCurrent(p->display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT));
    assert(eglDestroyContext(p->display, p->context));
    assert(eglTerminate(p->display));
}

/* The exported plane is verified linear, with offset zero. Synchronize
 * CPU writes explicitly even on drivers without GBM transfer mappings. */
static void paint(struct producer *gpu, int fd, uint32_t pitch) {
    if (gpu->context) {
        glUniform1i(gpu->index, frame);
        glDrawArrays(GL_TRIANGLES, 0, 3);
        glFinish(); /* Core 41 requires completed writes before submission. */
        assert(glGetError() == GL_NO_ERROR);
        return;
    }
    assert(pitch >= W * 4 && pitch <= 32768);
    size_t len = pitch * H;
    void *data = mmap(NULL, len, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    assert(data != MAP_FAILED);
    struct dma_buf_sync sync = { .flags = DMA_BUF_SYNC_START | DMA_BUF_SYNC_WRITE };
    assert(!ioctl(fd, DMA_BUF_IOCTL_SYNC, &sync));
    fill(data, pitch);
    sync.flags = DMA_BUF_SYNC_END | DMA_BUF_SYNC_WRITE;
    assert(!ioctl(fd, DMA_BUF_IOCTL_SYNC, &sync));
    assert(!munmap(data, len));
}

/* The test server writes a 640x400 XRGB8888 file after replying. */
static void check_output(int output) {
    for (unsigned attempt = 0; attempt < 500; ++attempt) {
        unsigned y;
        for (y = 0; y < H; ++y) {
            uint32_t row[W];
            if (pread(output, row, sizeof row, y * 2560) != sizeof row) break;
            unsigned x;
            for (x = 0; x < W; ++x) {
                uint32_t expected = frame && !x ? 0x123456 : pixel(x, y) & 0xffffff;
                if (row[x] != expected) break;
            }
            if (x != W) break;
        }
        if (y == H) return;
        usleep(10000);
    }
    assert(0 && "composited output mismatch");
}

int main(int argc, char **argv) {
    assert(argc == 3 || argc == 4);
    uint32_t bits = X12_CAP_EGL_PRESENT | X12_CAP_SCALE, enabled;
    X12 *c = x12_connect_v02(argv[1], bits, 0, &enabled);
    assert(c && enabled == bits);
    assert(!x12_create_window(c, 1, 0, 0, W, H));
    assert(!x12_create_image(c, 1, W, H));
    assert(!x12_present(c, 1, 1));
    struct producer gpu = {0};
    int card = -1, fd;
    struct gbm_device *dev = NULL;
    struct gbm_bo *bo = NULL;
    uint32_t pitch = W * 4;
    if (!strcmp(argv[2], "--fixture")) {
        unsigned char data[W * H * 4];
        fill(data, pitch);
        fd = memfd_create("egl-test", MFD_ALLOW_SEALING | MFD_CLOEXEC);
        assert(fd >= 0 && write(fd, data, sizeof data) == sizeof data);
        assert(!fcntl(fd, F_ADD_SEALS, F_SEAL_WRITE | F_SEAL_GROW | F_SEAL_SHRINK));
    } else {
        assert(!strncmp(argv[2], "/dev/dri/renderD", 16));
        card = open(argv[2], O_RDWR | O_CLOEXEC);
        assert(card >= 0);
        dev = gbm_create_device(card);
        assert(dev);
        uint64_t linear = 0;
        bo = gbm_bo_create_with_modifiers(dev, W, H, GBM_FORMAT_ARGB8888, &linear, 1);
        assert(bo && gbm_bo_get_modifier(bo) == linear);
        assert(gbm_bo_get_plane_count(bo) == 1 && gbm_bo_get_offset(bo, 0) == 0);
        pitch = gbm_bo_get_stride(bo);
        fd = gbm_bo_get_fd(bo);
        assert(fd >= 0);
        if (getenv("X12_EGL_GPU_SOURCE")) start_gpu(&gpu, dev, fd, pitch);
        paint(&gpu, fd, pitch);
    }
    assert(!x12_egl_present(c, 1, fd, W, H, pitch));
    if (argc == 4) {
        assert(bo);
        int output = open(argv[3], O_RDONLY | O_CLOEXEC);
        assert(output >= 0);
        check_output(output);
        ++frame;
        paint(&gpu, fd, pitch);
        assert(!x12_egl_present(c, 1, fd, W, H, pitch));
        check_output(output);
        close(output);
    }
    close(fd);
    if (bo) {
        printf("Core 41 source=%s frames=%u\n", gpu.context ? "gpu" : "cpu", frame + 1);
        if (gpu.context) stop_gpu(&gpu);
        gbm_bo_destroy(bo);
        gbm_device_destroy(dev);
        close(card);
    }
    for (unsigned y = 0; y < H; ++y) {
        for (unsigned x = 0; x < W; ++x) {
            uint32_t rgb;
            assert(!x12_read_output_pixel(c, x, y, &rgb));
            assert(rgb == (pixel(x, y) & 0xffffff));
        }
    }
    x12_close(c);
    puts("PASS: Core 41 C client, non-square ARGB8888 snapshot after fd close");
}
