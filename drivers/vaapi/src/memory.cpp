// SPDX-License-Identifier: MIT
#include "internal.hpp"
#include <cerrno>
#include <fcntl.h>
#include <linux/dma-buf.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <unistd.h>

extern "C" int venus_msm_allocate(int drm_fd, uint64_t size);

namespace irisva {
Memory::Memory(int render_fd, unsigned width, unsigned height) {
    // Same rules as get_framesize_raw_nv12() in the kernel driver.
    stride = (width + 127) & ~127u;
    rows = (height + 31) & ~31u;
    size = (size_t(stride) * rows * 3 / 2 + 4095) & ~size_t(4095);
    fd = venus_msm_allocate(render_fd, size);
    check(fd >= 0, "cannot allocate a video surface", VA_STATUS_ERROR_ALLOCATION_FAILED);
}
Memory::~Memory() {
    if (mapping)
        munmap(mapping, size);
    if (fd >= 0)
        close(fd);
}
uint8_t *Memory::map() {
    if (!mapping) {
        void *p = mmap(nullptr, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
        check(p != MAP_FAILED, "cannot map a video surface");
        mapping = p;
    }
    return static_cast<uint8_t *>(mapping);
}
static int sync_cpu(int fd, uint64_t flags) {
    dma_buf_sync sync{flags};
    int r;
    do {
        r = ioctl(fd, DMA_BUF_IOCTL_SYNC, &sync);
    } while (r < 0 && errno == EINTR);
    return r;
}
CpuAccess::CpuAccess(int f, bool w) : fd(f), write(w) {
    check(!sync_cpu(fd, DMA_BUF_SYNC_START | (write ? DMA_BUF_SYNC_RW : DMA_BUF_SYNC_READ)),
          "DMA-BUF access failed");
}
CpuAccess::~CpuAccess() {
    sync_cpu(fd, DMA_BUF_SYNC_END | (write ? DMA_BUF_SYNC_RW : DMA_BUF_SYNC_READ));
}
} // namespace irisva
