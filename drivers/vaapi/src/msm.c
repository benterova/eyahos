// SPDX-License-Identifier: MIT
// Kept in C: older libdrm headers use the C++ keyword "or".
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <unistd.h>
#include <xf86drm.h>
#include <msm_drm.h>

// Returns a DMA-BUF that owns new, zeroed GPU memory. Write-combined: Venus does not snoop CPU caches.
int venus_msm_allocate(int drm_fd, uint64_t size) {
    struct drm_msm_gem_new gem = {.size = size, .flags = MSM_BO_WC};
    if (drmIoctl(drm_fd, DRM_IOCTL_MSM_GEM_NEW, &gem) < 0)
        return -1;
    int fd = -1;
    if (drmPrimeHandleToFD(drm_fd, gem.handle, DRM_CLOEXEC | DRM_RDWR, &fd) < 0)
        fd = -1;
    struct drm_gem_close bye = {.handle = gem.handle};
    drmIoctl(drm_fd, DRM_IOCTL_GEM_CLOSE, &bye);
    return fd;
}
