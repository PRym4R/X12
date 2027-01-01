/* Private SDL driver hooks. Headless WSI alone cannot present an X12 window.
 * Only clients that install the explicit DMA-BUF bridge may opt in. */
static SDL_bool vk_bridge;

void X12_EnableVulkanBridge(void)
{
    vk_bridge = SDL_TRUE;
}

static int vk_load(_THIS, const char *path)
{
    X12Video *v = _this->driverdata;
    if (!(v->features & X12_CAP_EGL_PRESENT))
        return SDL_SetError("X12: server EGL import required");
    void *loader = SDL_LoadObject(path ? path : "libvulkan.so.1");
    if (!loader) return -1;
    PFN_vkGetInstanceProcAddr proc = (PFN_vkGetInstanceProcAddr)
        SDL_LoadFunction(loader, "vkGetInstanceProcAddr");
    if (!proc) {
        SDL_UnloadObject(loader);
        return -1;
    }
    _this->vulkan_config.loader_handle = loader;
    _this->vulkan_config.vkGetInstanceProcAddr = proc;
    return 0;
}

static void vk_unload(_THIS)
{
    SDL_UnloadObject(_this->vulkan_config.loader_handle);
    _this->vulkan_config.loader_handle = NULL;
    _this->vulkan_config.vkGetInstanceProcAddr = NULL;
}

static SDL_bool vk_extensions(_THIS, SDL_Window *w, unsigned *count, const char **names)
{
    (void)_this;
    (void)w;
    const char *required[] = { VK_KHR_SURFACE_EXTENSION_NAME, VK_EXT_HEADLESS_SURFACE_EXTENSION_NAME };
    return SDL_Vulkan_GetInstanceExtensions_Helper(count, names, SDL_arraysize(required), required);
}

static SDL_bool vk_surface(_THIS, SDL_Window *w, VkInstance instance, VkSurfaceKHR *surface)
{
    X12Video *v = _this->driverdata;
    X12Window *d = w->driverdata;
    PFN_vkCreateHeadlessSurfaceEXT create = (PFN_vkCreateHeadlessSurfaceEXT)
        _this->vulkan_config.vkGetInstanceProcAddr(instance, "vkCreateHeadlessSurfaceEXT");
    VkHeadlessSurfaceCreateInfoEXT info = { .sType = VK_STRUCTURE_TYPE_HEADLESS_SURFACE_CREATE_INFO_EXT };
    if (!create || v->num != v->den || d->surface.scale != 1 ||
        x12_fill(v->client, d->surface.image, 0, 0, w->w, w->h, 0) ||
        x12_present_surface(v->client, w->id, &d->surface) ||
        create(instance, &info, NULL, surface) != VK_SUCCESS) {
        SDL_SetError("X12: cannot create fixed-size 1:1 Vulkan surface");
        return SDL_FALSE;
    }
    return SDL_TRUE;
}

int X12_VulkanPresent(SDL_Window *w, int fd, Uint32 width, Uint32 height)
{
    X12Video *v = SDL_GetVideoDevice()->driverdata;
    X12Window *d = w->driverdata;
    if (v->lost || v->owner != SDL_ThreadID() || !(w->flags & SDL_WINDOW_VULKAN) ||
        width != d->surface.width || height != d->surface.height ||
        x12_egl_present(v->client, w->id, fd, width, height, width * 4)) {
        v->lost = SDL_TRUE;
        return SDL_SetError("X12: Vulkan presentation failed");
    }
    if (!d->submitted) SDL_Log("X12 Vulkan presented linear DMA-BUF");
    d->submitted = SDL_TRUE;
    return 0;
}
