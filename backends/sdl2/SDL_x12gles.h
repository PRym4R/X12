/* Included by SDL_x12video.c. Only the display thread may use the X12 client. */
static int gl_load(_THIS, const char *path)
{
    X12Video *v = _this->driverdata;
    const char *node = SDL_getenv("X12_SDL_RENDER_NODE");
    if (path || !node || !(v->features & X12_CAP_EGL_PRESENT))
        return SDL_SetError("X12: GLES requires a render node and server EGL imports");
    v->fd = open(node, O_RDWR | O_CLOEXEC | O_NONBLOCK);
    if (v->fd < 0 || drmGetNodeTypeFromFd(v->fd) != DRM_NODE_RENDER ||
        !(v->gbm = gbm_create_device(v->fd)))
        return SDL_SetError("X12: cannot open GBM device %s", node);
    v->display = eglGetPlatformDisplay(EGL_PLATFORM_GBM_KHR, v->gbm, NULL);
    if (!v->display || !eglInitialize(v->display, NULL, NULL) || !eglBindAPI(EGL_OPENGL_ES_API))
        return SDL_SetError("X12: EGL initialization failed (%#x)", eglGetError());
    const char *extensions = eglQueryString(v->display, EGL_EXTENSIONS);
    v->export_fence = (PFNEGLDUPNATIVEFENCEFDANDROIDPROC)
        eglGetProcAddress("eglDupNativeFenceFDANDROID");
    if (!extensions || !SDL_strstr(extensions, "EGL_ANDROID_native_fence_sync") || !v->export_fence)
        return SDL_SetError("X12: missing EGL native fence support");
    return 0;
}

static void gl_unload(_THIS)
{
    X12Video *v = _this->driverdata;
    if (v->display) eglTerminate(v->display);
    if (v->gbm) gbm_device_destroy(v->gbm);
    if (v->fd >= 0) close(v->fd);
    v->display = EGL_NO_DISPLAY;
    v->gbm = NULL;
    v->fd = -1;
}

static void *gl_proc(_THIS, const char *name)
{
    (void)_this;
    return (void *)eglGetProcAddress(name);
}

static void gl_destroy_surface(X12Video *v, X12Window *d)
{
    if (d->egl) eglDestroySurface(v->display, d->egl);
    if (d->gbm) gbm_surface_destroy(d->gbm);
    d->egl = EGL_NO_SURFACE;
    d->gbm = NULL;
}

static int gl_window(_THIS, SDL_Window *w)
{
    X12Video *v = _this->driverdata;
    X12Window *d = w->driverdata;
    EGLConfig configs[128];
    EGLint count, i, visual;
    const uint64_t linear = DRM_FORMAT_MOD_LINEAR;
    const EGLint attrs[] = {
        EGL_SURFACE_TYPE, EGL_WINDOW_BIT, EGL_RENDERABLE_TYPE, EGL_OPENGL_ES2_BIT,
        EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8, EGL_ALPHA_SIZE, 8,
        EGL_DEPTH_SIZE, _this->gl_config.depth_size,
        EGL_STENCIL_SIZE, _this->gl_config.stencil_size, EGL_NONE
    };
    if (_this->gl_config.profile_mask != SDL_GL_CONTEXT_PROFILE_ES ||
        _this->gl_config.major_version != 2 || _this->gl_config.minor_version ||
        _this->gl_config.multisamplebuffers || _this->gl_config.flags ||
        _this->gl_config.framebuffer_srgb_capable || _this->gl_config.share_with_current_context ||
        d->surface.scale != 1 || v->num != v->den)
        return SDL_SetError("X12: expected GLES 2.0, 1:1, no sharing or multisampling");
    if (!eglChooseConfig(v->display, attrs, configs, SDL_arraysize(configs), &count))
        return SDL_SetError("X12: EGL configuration query failed");
    for (i = 0; i < count; ++i) {
        EGLint samples;
        if (eglGetConfigAttrib(v->display, configs[i], EGL_NATIVE_VISUAL_ID, &visual) &&
            visual == GBM_FORMAT_ARGB8888 &&
            eglGetConfigAttrib(v->display, configs[i], EGL_SAMPLES, &samples) && !samples)
            break;
    }
    if (i == count) return SDL_SetError("X12: no ARGB8888 EGL config");
    d->config = configs[i];
    d->gbm = gbm_surface_create_with_modifiers2(v->gbm, w->w, w->h,
              GBM_FORMAT_ARGB8888, &linear, 1, GBM_BO_USE_RENDERING);
    if (!d->gbm) return SDL_SetError("X12: linear GBM surface unavailable");
    d->egl = eglCreatePlatformWindowSurface(v->display, d->config, d->gbm, NULL);
    if (!d->egl) return SDL_SetError("X12: EGL window failed (%#x)", eglGetError());
    /* The import protocol requires a valid prior window snapshot. */
    if (x12_fill(v->client, d->surface.image, 0, 0, w->w, w->h, 0) ||
        x12_present_surface(v->client, w->id, &d->surface))
        return SDL_SetError("X12: initial presentation failed");
    return 0;
}

static int gl_current(_THIS, SDL_Window *w, SDL_GLContext context)
{
    X12Video *v = _this->driverdata;
    EGLSurface surface = w ? ((X12Window *)w->driverdata)->egl : EGL_NO_SURFACE;
    if (SDL_ThreadID() != v->owner)
        return SDL_SetError("X12: GLES requires the video thread");
    return eglMakeCurrent(v->display, surface, surface, context) ? 0 :
           SDL_SetError("X12: eglMakeCurrent failed (%#x)", eglGetError());
}

static SDL_GLContext gl_create(_THIS, SDL_Window *w)
{
    X12Video *v = _this->driverdata;
    X12Window *d = w->driverdata;
    EGLint attrs[] = { EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE };
    EGLContext ctx = eglCreateContext(v->display, d->config, EGL_NO_CONTEXT, attrs);
    if (!ctx) {
        SDL_SetError("X12: eglCreateContext failed (%#x)", eglGetError());
        return NULL;
    }
    if (gl_current(_this, w, ctx) < 0) {
        eglDestroyContext(v->display, ctx);
        return NULL;
    }
    const char *renderer = (const char *)glGetString(GL_RENDERER);
    if (!renderer || SDL_strstr(renderer, "llvmpipe") || SDL_strstr(renderer, "softpipe") ||
        SDL_strstr(renderer, "swrast")) {
        gl_current(_this, NULL, NULL);
        eglDestroyContext(v->display, ctx);
        SDL_SetError("X12: hardware GLES renderer required");
        return NULL;
    }
    SDL_Log("X12 GLES renderer=%s", renderer);
    return ctx;
}

static void gl_delete(_THIS, SDL_GLContext context)
{
    X12Video *v = _this->driverdata;
    eglDestroyContext(v->display, context);
}

/* EGL's wait alone cannot distinguish a failed kernel job from a
 * successful signal. Check the sync_file before lending the page. */
static SDL_bool gl_complete(X12Video *v)
{
    struct sync_file_info info = {0};
    EGLSync sync = eglCreateSync(v->display, EGL_SYNC_NATIVE_FENCE_ANDROID, NULL);
    if (!sync) return SDL_FALSE;
    glFlush();
    int fd = v->export_fence(v->display, sync);
    EGLint status = eglClientWaitSync(v->display, sync, 0, 2000000000ULL);
    EGLBoolean closed = eglDestroySync(v->display, sync);
    if (fd < 0) return SDL_FALSE;
    int rc = ioctl(fd, SYNC_IOC_FILE_INFO, &info);
    close(fd);
    return closed && status == EGL_CONDITION_SATISFIED && !rc && info.status == 1;
}

static int gl_swap(_THIS, SDL_Window *w)
{
    X12Video *v = _this->driverdata;
    X12Window *d = w->driverdata;
    struct gbm_bo *bo;
    int fd, rc;
    if (v->lost || SDL_ThreadID() != v->owner)
        return SDL_SetError("X12: inactive GLES window");
    if (!eglSwapBuffers(v->display, d->egl)) goto failed;
    bo = gbm_surface_lock_front_buffer(d->gbm);
    if (!bo || gbm_bo_get_modifier(bo) != DRM_FORMAT_MOD_LINEAR ||
        gbm_bo_get_plane_count(bo) != 1 || gbm_bo_get_offset(bo, 0) ||
        gbm_bo_get_format(bo) != GBM_FORMAT_ARGB8888 ||
        gbm_bo_get_width(bo) != d->surface.width || gbm_bo_get_height(bo) != d->surface.height)
        goto failed;
    if (!gl_complete(v)) goto failed;
    fd = gbm_bo_get_fd(bo);
    if (fd < 0) goto failed;
    rc = x12_egl_present(v->client, w->id, fd, d->surface.width, d->surface.height,
                         gbm_bo_get_stride(bo));
    close(fd);
    if (rc) goto failed;
    gbm_surface_release_buffer(d->gbm, bo);
    if (!d->submitted) SDL_Log("X12 GLES presented linear DMA-BUF");
    d->submitted = SDL_TRUE;
    return 0;
failed:
    /* SDL_GL_SwapWindow is void. Stop the loop and never recycle an uncertain page. */
    v->lost = SDL_TRUE;
    SDL_LogError(SDL_LOG_CATEGORY_VIDEO, "X12: GLES presentation failed");
    SDL_SendQuit();
    return SDL_SetError("X12: GLES presentation failed");
}
