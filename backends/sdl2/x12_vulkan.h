/* Explicit bridge for the private SDL build. Include after SDL and Vulkan. */
typedef struct {
    VkBuffer buffer;
    VkDeviceMemory memory;
    VkExtent2D size;
    Uint32 family;
    int borrowed;
} X12Export;

void X12_EnableVulkanBridge(void);
int X12_VulkanPresent(SDL_Window *, int fd, Uint32 width, Uint32 height);
int x12_vk_init(X12Export *, VkPhysicalDevice, VkDevice, Uint32 family, VkExtent2D);
void x12_vk_copy(X12Export *, VkCommandBuffer, VkImage);
int x12_vk_publish(X12Export *, SDL_Window *, VkDevice, VkFence);
void x12_vk_destroy(X12Export *, VkDevice);
