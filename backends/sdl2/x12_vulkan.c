/* One fixed-size, tightly packed BGRA export buffer per window. */
#include <sys/stat.h>
#include <sys/sysmacros.h>
#include <unistd.h>
#include <vulkan/vulkan.h>
#include "SDL.h"
#include "x12_vulkan.h"

#define DMA_BUF VK_EXTERNAL_MEMORY_HANDLE_TYPE_DMA_BUF_BIT_EXT
#define CHECK(expr) do { VkResult rc = (expr); if (rc != VK_SUCCESS) \
    return SDL_SetError("X12: %s returned %d", #expr, rc); } while (0)

int x12_vk_init(X12Export *x, VkPhysicalDevice gpu, VkDevice dev, Uint32 family, VkExtent2D size)
{
    VkPhysicalDeviceDrmPropertiesEXT drm = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DRM_PROPERTIES_EXT
    };
    VkPhysicalDeviceProperties2 props = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &drm
    };
    vkGetPhysicalDeviceProperties2(gpu, &props);
    const char *node = SDL_getenv("X12_SDL_RENDER_NODE");
    struct stat st;
    if (!node || stat(node, &st) || !S_ISCHR(st.st_mode) || !drm.hasRender ||
        major(st.st_rdev) != drm.renderMajor || minor(st.st_rdev) != drm.renderMinor ||
        props.properties.deviceType == VK_PHYSICAL_DEVICE_TYPE_CPU)
        return SDL_SetError("X12: Vulkan render node mismatch");
    SDL_Log("X12 Vulkan renderer=%s node=%s driverVersion=%u",
            props.properties.deviceName, node, props.properties.driverVersion);

    VkPhysicalDeviceExternalBufferInfo query = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_BUFFER_INFO,
        .usage = VK_BUFFER_USAGE_TRANSFER_DST_BIT, .handleType = DMA_BUF
    };
    VkExternalBufferProperties result = { .sType = VK_STRUCTURE_TYPE_EXTERNAL_BUFFER_PROPERTIES };
    vkGetPhysicalDeviceExternalBufferProperties(gpu, &query, &result);
    if (!(result.externalMemoryProperties.externalMemoryFeatures &
          VK_EXTERNAL_MEMORY_FEATURE_EXPORTABLE_BIT))
        return SDL_SetError("X12: Vulkan DMA-BUF export unavailable");

    x->size = size;
    x->family = family;
    VkExternalMemoryBufferCreateInfo external = {
        .sType = VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_BUFFER_CREATE_INFO, .handleTypes = DMA_BUF
    };
    VkBufferCreateInfo buffer = {
        .sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .pNext = &external,
        .size = (VkDeviceSize)size.width * size.height * 4, .usage = query.usage,
        .sharingMode = VK_SHARING_MODE_EXCLUSIVE
    };
    CHECK(vkCreateBuffer(dev, &buffer, NULL, &x->buffer));
    VkMemoryRequirements req;
    VkPhysicalDeviceMemoryProperties mem;
    vkGetBufferMemoryRequirements(dev, x->buffer, &req);
    vkGetPhysicalDeviceMemoryProperties(gpu, &mem);
    Uint32 i;
    for (i = 0; i < mem.memoryTypeCount; ++i)
        if ((req.memoryTypeBits & (1u << i)) &&
            (mem.memoryTypes[i].propertyFlags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)) break;
    if (i == mem.memoryTypeCount) return SDL_SetError("X12: no device-local export memory");
    VkMemoryDedicatedAllocateInfo dedicated = {
        .sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO, .buffer = x->buffer
    };
    VkExportMemoryAllocateInfo export = {
        .sType = VK_STRUCTURE_TYPE_EXPORT_MEMORY_ALLOCATE_INFO, .pNext = &dedicated,
        .handleTypes = DMA_BUF
    };
    VkMemoryAllocateInfo alloc = {
        .sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .pNext = &export,
        .allocationSize = req.size, .memoryTypeIndex = i
    };
    CHECK(vkAllocateMemory(dev, &alloc, NULL, &x->memory));
    CHECK(vkBindBufferMemory(dev, x->buffer, x->memory, 0));
    return 0;
}

/* The caller has transitioned the acquired swapchain image to TRANSFER_SRC.
 * The previous synchronous X12 reply guarantees EGL finished reading. */
void x12_vk_copy(X12Export *x, VkCommandBuffer cmd, VkImage image)
{
    VkBufferMemoryBarrier barrier = {
        .sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER, .buffer = x->buffer,
        .size = VK_WHOLE_SIZE, .srcQueueFamilyIndex = VK_QUEUE_FAMILY_FOREIGN_EXT,
        .dstQueueFamilyIndex = x->family, .dstAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT
    };
    if (x->borrowed)
        vkCmdPipelineBarrier(cmd, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                             0, 0, NULL, 1, &barrier, 0, NULL);
    VkBufferImageCopy region = {
        .imageSubresource = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1 },
        .imageExtent = { x->size.width, x->size.height, 1 }
    };
    vkCmdCopyImageToBuffer(cmd, image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, x->buffer, 1, &region);
    barrier.srcQueueFamilyIndex = x->family;
    barrier.dstQueueFamilyIndex = VK_QUEUE_FAMILY_FOREIGN_EXT;
    barrier.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
    barrier.dstAccessMask = 0;
    vkCmdPipelineBarrier(cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT,
                         0, 0, NULL, 1, &barrier, 0, NULL);
}

int x12_vk_publish(X12Export *x, SDL_Window *window, VkDevice dev, VkFence fence)
{
    CHECK(vkWaitForFences(dev, 1, &fence, VK_TRUE, 2000000000ULL));
    PFN_vkGetMemoryFdKHR get_fd = (PFN_vkGetMemoryFdKHR)vkGetDeviceProcAddr(dev, "vkGetMemoryFdKHR");
    if (!get_fd) return SDL_SetError("X12: missing vkGetMemoryFdKHR");
    VkMemoryGetFdInfoKHR info = {
        .sType = VK_STRUCTURE_TYPE_MEMORY_GET_FD_INFO_KHR, .memory = x->memory, .handleType = DMA_BUF
    };
    int fd;
    CHECK(get_fd(dev, &info, &fd));
    int rc = X12_VulkanPresent(window, fd, x->size.width, x->size.height);
    close(fd);
    x->borrowed = 1;
    return rc;
}

void x12_vk_destroy(X12Export *x, VkDevice dev)
{
    vkDestroyBuffer(dev, x->buffer, NULL);
    vkFreeMemory(dev, x->memory, NULL);
}
