// SPDX-License-Identifier: MIT
#include "internal.hpp"
#include <cerrno>
#include <fcntl.h>
#include <linux/videodev2.h>
#include <poll.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <unistd.h>

namespace irisva {
namespace {
constexpr unsigned OUTPUT = V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE;
constexpr unsigned CAPTURE = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
constexpr unsigned INPUTS = 4, SLOTS = 32, MAX_BAD = 30;
constexpr int STALL_MS = 1500;
int call(int fd, unsigned long command, void *p) {
    int r;
    do {
        r = ioctl(fd, command, p);
    } while (r < 0 && errno == EINTR);
    return r;
}
void checked(int fd, unsigned long command, void *p, const char *name) {
    if (call(fd, command, p) < 0)
        throw Error(VA_STATUS_ERROR_OPERATION_FAILED, std::string(name) + ": " + strerror(errno));
}
struct QueueBuffer {
    v4l2_plane plane{};
    v4l2_buffer buffer{};
    QueueBuffer(unsigned type, unsigned memory, unsigned index = 0) {
        buffer.type = type;
        buffer.index = index;
        buffer.memory = memory;
        buffer.length = 1;
        buffer.m.planes = &plane;
    }
    uint64_t token() const {
        return uint64_t(buffer.timestamp.tv_sec) * 1000000 + buffer.timestamp.tv_usec;
    }
};
struct Deadline {
    std::chrono::steady_clock::time_point end =
        std::chrono::steady_clock::now() + std::chrono::milliseconds(STALL_MS);
    bool passed() const { return std::chrono::steady_clock::now() > end; }
};
// The kernel does not make Venus wait for GPU work that still reads a recycled surface.
void wait_for_readers(int fd) {
    pollfd p{fd, POLLOUT, 0};
    int r;
    do {
        r = poll(&p, 1, STALL_MS);
    } while (r < 0 && errno == EINTR);
    check(r == 1 && (p.revents & POLLOUT), "surface is still being read",
          VA_STATUS_ERROR_SURFACE_BUSY);
}
} // namespace

// Never opens other video nodes: that would power up cameras.
std::string find_device() {
    if (const char *p = std::getenv("VENUS_VAAPI_DEVICE"))
        return p;
    for (int i = 0; i < 32; ++i) {
        std::string n = "video" + std::to_string(i);
        char name[64] = {};
        if (FILE *f = fopen(("/sys/class/video4linux/" + n + "/name").c_str(), "re")) {
            size_t got = fread(name, 1, sizeof(name) - 1, f);
            fclose(f);
            name[got] = 0;
        }
        if (strstr(name, "Venus video decoder") || strstr(name, "qcom-venus-decoder"))
            return "/dev/" + n;
    }
    throw Error(VA_STATUS_ERROR_OPERATION_FAILED, "no Venus decoder");
}

Decoder::Decoder(const std::string &device, unsigned width, unsigned height, VAProfile profile)
    : width_(width), height_(height) {
    fd_ = open(device.c_str(), O_RDWR | O_NONBLOCK | O_CLOEXEC);
    check(fd_ >= 0, "cannot open the decoder", VA_STATUS_ERROR_HW_BUSY);
    try {
        v4l2_capability cap{};
        checked(fd_, VIDIOC_QUERYCAP, &cap, "QUERYCAP");
        check(!strcmp(reinterpret_cast<char *>(cap.driver), "qcom-venus"), "not a Venus decoder");
        v4l2_event_subscription sub{};
        sub.type = V4L2_EVENT_SOURCE_CHANGE;
        checked(fd_, VIDIOC_SUBSCRIBE_EVENT, &sub, "SUBSCRIBE_EVENT");
        const unsigned codec = is_vp9(profile)    ? V4L2_PIX_FMT_VP9
                               : is_hevc(profile) ? V4L2_PIX_FMT_HEVC
                                                  : V4L2_PIX_FMT_H264;
        v4l2_format fmt{};
        fmt.type = OUTPUT;
        fmt.fmt.pix_mp.width = width;
        fmt.fmt.pix_mp.height = height;
        fmt.fmt.pix_mp.pixelformat = codec;
        fmt.fmt.pix_mp.num_planes = 1;
        // Room for a poorly compressed picture; the driver would otherwise allow half of this.
        fmt.fmt.pix_mp.plane_fmt[0].sizeimage = std::max(1024 * 1024u, width * height * 3 / 4);
        checked(fd_, VIDIOC_S_FMT, &fmt, "S_FMT OUTPUT");
        check(fmt.fmt.pix_mp.pixelformat == codec, "codec not supported by the decoder");
        v4l2_control c{};
        c.id = V4L2_CID_MPEG_VIDEO_DEC_DISPLAY_DELAY;
        checked(fd_, VIDIOC_S_CTRL, &c, "DISPLAY_DELAY");
        c.id = V4L2_CID_MPEG_VIDEO_DEC_DISPLAY_DELAY_ENABLE;
        c.value = 1;
        checked(fd_, VIDIOC_S_CTRL, &c, "DISPLAY_DELAY_ENABLE");
        // Clocks are chosen from this rate; the default of 30 is too low for 60 fps video.
        v4l2_streamparm parm{};
        parm.type = OUTPUT;
        parm.parm.output.timeperframe = {1, 60};
        call(fd_, VIDIOC_S_PARM, &parm);
        setup_inputs();
        unsigned type = OUTPUT;
        checked(fd_, VIDIOC_STREAMON, &type, "STREAMON OUTPUT");
        output_on_ = true;
        trace("session %ux%u profile %d", width, height, int(profile));
    } catch (...) {
        fail(VA_STATUS_ERROR_OPERATION_FAILED);
        throw;
    }
}
Decoder::~Decoder() { fail(VA_STATUS_ERROR_DECODING_ERROR); }

void Decoder::setup_inputs() {
    v4l2_requestbuffers req{};
    req.type = OUTPUT;
    req.memory = V4L2_MEMORY_MMAP;
    req.count = INPUTS;
    checked(fd_, VIDIOC_REQBUFS, &req, "REQBUFS OUTPUT");
    check(req.count && req.count <= 32, "bad OUTPUT buffer count");
    for (unsigned i = 0; i < req.count; ++i) {
        QueueBuffer q(OUTPUT, V4L2_MEMORY_MMAP, i);
        checked(fd_, VIDIOC_QUERYBUF, &q.buffer, "QUERYBUF");
        void *p = mmap(nullptr, q.plane.length, PROT_READ | PROT_WRITE, MAP_SHARED, fd_,
                       q.plane.m.mem_offset);
        check(p != MAP_FAILED, "mmap OUTPUT", VA_STATUS_ERROR_ALLOCATION_FAILED);
        inputs_.push_back({p, q.plane.length, false});
    }
}
void Decoder::fail(VAStatus status) {
    failure_ = status;
    for (auto &i : inputs_)
        munmap(i.mapping, i.size);
    inputs_.clear();
    if (fd_ >= 0) {
        unsigned type = OUTPUT;
        if (output_on_)
            call(fd_, VIDIOC_STREAMOFF, &type);
        type = CAPTURE;
        if (capture_on_)
            call(fd_, VIDIOC_STREAMOFF, &type);
        close(fd_);
        fd_ = -1;
    }
    output_on_ = capture_on_ = source_change_ = false;
    slots_.clear(); // only now can the hardware no longer write to the surfaces
    for (auto &[token, p] : pending_) {
        p.surface->status = status;
        p.surface->pending = false;
    }
    pending_.clear();
}
void Decoder::setup_capture() {
    v4l2_format fmt{};
    fmt.type = CAPTURE;
    checked(fd_, VIDIOC_G_FMT, &fmt, "G_FMT CAPTURE");
    fmt.fmt.pix_mp.pixelformat = V4L2_PIX_FMT_NV12;
    checked(fd_, VIDIOC_S_FMT, &fmt, "S_FMT CAPTURE");
    const auto &f = fmt.fmt.pix_mp;
    // Surfaces were allocated from the size that the client gave. The hardware must agree with every number.
    check(f.pixelformat == V4L2_PIX_FMT_NV12 && f.num_planes == 1 &&
              f.plane_fmt[0].bytesperline == ((width_ + 127) & ~127u) &&
              f.height == ((height_ + 31) & ~31u) &&
              f.plane_fmt[0].sizeimage <= f.plane_fmt[0].bytesperline * f.height * 3 / 2 + 4095,
          "stream size does not match the surfaces", VA_STATUS_ERROR_RESOLUTION_NOT_SUPPORTED);
    v4l2_requestbuffers req{};
    req.type = CAPTURE;
    req.memory = V4L2_MEMORY_DMABUF;
    req.count = SLOTS;
    checked(fd_, VIDIOC_REQBUFS, &req, "REQBUFS CAPTURE");
    check(req.count >= 1 && req.count <= 64, "bad CAPTURE buffer count");
    slots_.assign(req.count, {});
    for (auto &[token, p] : pending_)
        queue_capture(p.surface);
    unsigned type = CAPTURE;
    checked(fd_, VIDIOC_STREAMON, &type, "STREAMON CAPTURE");
    capture_on_ = true;
    source_change_ = false;
    trace("capture %ux%u pitch %u slots %u", f.width, f.height, f.plane_fmt[0].bytesperline,
          req.count);
}
void Decoder::stop_capture() {
    unsigned type = CAPTURE;
    checked(fd_, VIDIOC_STREAMOFF, &type, "STREAMOFF CAPTURE");
    capture_on_ = false;
    v4l2_requestbuffers req{};
    req.type = CAPTURE;
    req.memory = V4L2_MEMORY_DMABUF;
    checked(fd_, VIDIOC_REQBUFS, &req, "REQBUFS CAPTURE 0");
    slots_.clear();
}
void Decoder::queue_capture(const std::shared_ptr<Surface> &surface) {
    const auto &memory = surface->memory;
    Slot *best = nullptr;
    for (auto &s : slots_) {
        if (s.queued)
            continue;
        if (s.key == memory.get() && s.memory.lock() == memory) {
            best = &s; // already mapped for the hardware
            break;
        }
        // Prefer a slot whose surface is gone, then the one unused for longest.
        uint64_t age = s.memory.expired() ? 0 : s.used + 1;
        uint64_t best_age = !best ? UINT64_MAX : best->memory.expired() ? 0 : best->used + 1;
        if (age < best_age)
            best = &s;
    }
    check(best, "no free CAPTURE slot", VA_STATUS_ERROR_HW_BUSY);
    wait_for_readers(memory->fd);
    QueueBuffer q(CAPTURE, V4L2_MEMORY_DMABUF, unsigned(best - slots_.data()));
    q.plane.m.fd = memory->fd;
    q.plane.length = memory->size;
    checked(fd_, VIDIOC_QBUF, &q.buffer, "QBUF CAPTURE");
    best->memory = memory;
    best->key = memory.get();
    best->queued = memory;
    best->used = next_token_;
}
void Decoder::complete(uint64_t token, bool good) {
    auto it = pending_.find(token);
    if (it == pending_.end())
        return;
    // A damaged picture is shown as it is: a glitch is better than ending playback. A stream of them is not.
    bad_ = good ? 0 : bad_ + 1;
    it->second.surface->status = VA_STATUS_SUCCESS;
    it->second.surface->pending = false;
    pending_.erase(it);
    check(bad_ < MAX_BAD, "too many damaged pictures", VA_STATUS_ERROR_DECODING_ERROR);
}
void Decoder::drain_outputs() {
    for (;;) {
        QueueBuffer q(OUTPUT, V4L2_MEMORY_MMAP);
        if (call(fd_, VIDIOC_DQBUF, &q.buffer) < 0) {
            check(errno == EAGAIN, "DQBUF OUTPUT failed");
            return;
        }
        check(q.buffer.index < inputs_.size(), "bad OUTPUT index");
        inputs_[q.buffer.index].queued = false;
        if (q.buffer.flags & V4L2_BUF_FLAG_ERROR)
            trace("input of picture %llu had errors", (unsigned long long)q.token());
    }
}
void Decoder::drain_captures() {
    while (capture_on_) {
        QueueBuffer q(CAPTURE, V4L2_MEMORY_DMABUF);
        if (call(fd_, VIDIOC_DQBUF, &q.buffer) < 0) {
            check(errno == EAGAIN || errno == EPIPE, "DQBUF CAPTURE failed");
            return;
        }
        check(q.buffer.index < slots_.size() && slots_[q.buffer.index].queued,
              "bad CAPTURE index");
        auto memory = std::move(slots_[q.buffer.index].queued);
        slots_[q.buffer.index].queued.reset();
        const bool empty = q.plane.bytesused <= q.plane.data_offset;
        const bool error = q.buffer.flags & V4L2_BUF_FLAG_ERROR;
        uint64_t token = q.token();
        auto it = pending_.find(token);
        trace("picture %llu slot %u bytes %u flags %x", (unsigned long long)token, q.buffer.index,
              q.plane.bytesused, q.buffer.flags);
        if (it == pending_.end() || it->second.surface->memory != memory) {
            // A dropped picture loses its time stamp; the surface still tells which one it was.
            check(empty || error, "decoder used the surfaces in another order",
                  VA_STATUS_ERROR_DECODING_ERROR);
            it = std::find_if(pending_.begin(), pending_.end(),
                              [&](const auto &p) { return p.second.surface->memory == memory; });
            if (it == pending_.end())
                continue;
        }
        if (empty && source_change_) {
            // Returned unused because the stream changed; setup_capture() queues it again.
            continue;
        }
        if (empty && it->second.hidden) {
            // The firmware hands back one buffer unused for the invisible picture itself, and fills the next
            // one when it reaches the order to show it.
            it->second.hidden = false;
            queue_capture(it->second.surface);
            continue;
        }
        check(!q.plane.data_offset, "unexpected data offset", VA_STATUS_ERROR_DECODING_ERROR);
        complete(it->first, !empty && !error);
    }
}
void Decoder::pump(int timeout_ms) {
    check(failure_ == VA_STATUS_SUCCESS, "decoder session has failed", failure_);
    if (timeout_ms) {
        pollfd p{fd_, short(POLLPRI | (capture_on_ ? POLLIN : 0)), 0};
        int r;
        do {
            r = poll(&p, 1, timeout_ms);
        } while (r < 0 && errno == EINTR);
        check(r >= 0 && !(p.revents & POLLNVAL), "poll failed");
    }
    for (;;) {
        v4l2_event event{};
        if (call(fd_, VIDIOC_DQEVENT, &event) < 0) {
            check(errno == EAGAIN || errno == ENOENT, "DQEVENT failed");
            break;
        }
        if (event.type == V4L2_EVENT_SOURCE_CHANGE)
            source_change_ = true;
    }
    drain_outputs();
    drain_captures();
    if (source_change_) {
        if (capture_on_)
            stop_capture();
        setup_capture();
    }
}
void Decoder::submit(const std::vector<uint8_t> &bytes, const std::shared_ptr<Surface> &surface,
                     bool hidden) {
    std::lock_guard<std::mutex> lock(mutex_);
    try {
        pump(0);
        Deadline deadline;
        auto free_input = [&] {
            return std::find_if(inputs_.begin(), inputs_.end(),
                                [](const Input &i) { return !i.queued; });
        };
        auto slot = free_input();
        while (slot == inputs_.end()) {
            check(!deadline.passed(), "input queue stalled", VA_STATUS_ERROR_TIMEDOUT);
            pump(10);
            slot = free_input();
        }
        check(!bytes.empty() && bytes.size() <= slot->size, "compressed picture too large",
              VA_STATUS_ERROR_INVALID_BUFFER);
        std::memcpy(slot->mapping, bytes.data(), bytes.size());
        const uint64_t token = next_token_;
        if (capture_on_)
            queue_capture(surface);
        ++next_token_;
        surface->pending = true;
        surface->status = VA_STATUS_SUCCESS;
        pending_[token] = {surface, hidden};
        QueueBuffer q(OUTPUT, V4L2_MEMORY_MMAP, unsigned(slot - inputs_.begin()));
        q.plane.bytesused = bytes.size();
        q.plane.length = slot->size;
        q.buffer.timestamp.tv_sec = token / 1000000;
        q.buffer.timestamp.tv_usec = token % 1000000;
        checked(fd_, VIDIOC_QBUF, &q.buffer, "QBUF OUTPUT");
        slot->queued = true;
        // The first picture carries the stream header; wait until the hardware has read it.
        while (!capture_on_) {
            check(!deadline.passed(), "stream header not recognized", VA_STATUS_ERROR_TIMEDOUT);
            pump(10);
        }
    } catch (const Error &e) {
        fail(e.status);
        throw;
    } catch (...) {
        fail(VA_STATUS_ERROR_ALLOCATION_FAILED);
        throw;
    }
}
void Decoder::sync(const std::shared_ptr<Surface> &surface) {
    std::lock_guard<std::mutex> lock(mutex_);
    try {
        Deadline deadline;
        while (surface->pending) {
            check(!deadline.passed(), "decoder stalled", VA_STATUS_ERROR_TIMEDOUT);
            pump(10);
        }
    } catch (const Error &e) {
        fail(e.status);
        throw;
    } catch (...) {
        fail(VA_STATUS_ERROR_ALLOCATION_FAILED);
        throw;
    }
}
void Decoder::finish() {
    std::lock_guard<std::mutex> lock(mutex_);
    try {
        Deadline deadline;
        while (failure_ == VA_STATUS_SUCCESS && !pending_.empty() && !deadline.passed())
            pump(10);
    } catch (...) {
    }
    fail(VA_STATUS_ERROR_DECODING_ERROR);
}
} // namespace irisva
