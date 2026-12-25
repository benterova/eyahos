// SPDX-License-Identifier: MIT
// Small VA-API decoder driver for the Qualcomm Venus stateful V4L2 decoder.
// Derived from qcom-va-driver (see SOURCES.txt); encoder, VPP, AV1, VP8, 10 bit and GPU copies are removed,
// and every picture is decoded straight into the client's surface.
#pragma once
#include <va/va.h>
#include <va/va_backend.h>
#include <va/va_dec_hevc.h>
#include <va/va_dec_vp9.h>
#include <va/va_drmcommon.h>
#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <memory>
#include <mutex>
#include <stdexcept>
#include <string>
#include <vector>

namespace irisva {
struct Error : std::runtime_error {
    VAStatus status;
    Error(VAStatus s, const std::string &m) : std::runtime_error(m), status(s) {}
};
inline void check(bool b, const char *m, VAStatus s = VA_STATUS_ERROR_OPERATION_FAILED) {
    if (!b)
        throw Error(s, m);
}
inline bool debug() {
    static const bool on = std::getenv("VENUS_VAAPI_DEBUG") != nullptr;
    return on;
}
template <class... A> void trace(const char *f, A... a) {
    if (debug()) {
        std::fprintf(stderr, "venus-vaapi: ");
        std::fprintf(stderr, f, a...);
        std::fprintf(stderr, "\n");
    }
}
constexpr unsigned MIN_SIZE = 128, MAX_SIZE = 1920;

// Linear NV12 in MSM GEM memory, laid out exactly as Venus writes it.
struct Memory {
    int fd = -1;
    void *mapping = nullptr;
    size_t size = 0;
    unsigned stride = 0, rows = 0;
    Memory(int render_fd, unsigned width, unsigned height);
    ~Memory();
    uint8_t *map();
};
struct CpuAccess { // CPU access window on a DMA-BUF
    int fd;
    bool write;
    explicit CpuAccess(int fd, bool write = false);
    ~CpuAccess();
};
class Decoder;
struct Surface {
    unsigned width = 0, height = 0;
    std::shared_ptr<Memory> memory;
    std::weak_ptr<Decoder> decoder;
    std::atomic<VAStatus> status{VA_STATUS_SUCCESS};
    std::atomic<bool> pending{false};
};
struct Buffer {
    VABufferType type{};
    unsigned element_size = 0, elements = 0;
    std::vector<uint8_t> data;
    std::shared_ptr<Memory> memory; // derived image
    std::unique_ptr<CpuAccess> access;
};
struct Slice {
    VASliceParameterBufferH264 params{};
    std::vector<uint8_t> bytes;
};
struct Picture {
    VAPictureParameterBufferH264 params{};
    VAIQMatrixBufferH264 iq{};
    bool has_params = false, has_iq = false;
    std::vector<VASliceParameterBufferH264> pending_slices;
    std::vector<Slice> slices;
};
struct H264State {
    std::vector<uint8_t> sps;
    std::map<unsigned, std::vector<uint8_t>> pps;
};
struct HevcSlice {
    VASliceParameterBufferHEVC params{};
    std::vector<uint8_t> bytes;
};
struct HevcPicture {
    VAPictureParameterBufferHEVC params{};
    VAIQMatrixBufferHEVC iq{};
    bool has_params = false, has_iq = false;
    std::vector<VASliceParameterBufferHEVC> pending_slices;
    std::vector<HevcSlice> slices;
};
struct HevcState {
    bool started = false;
    bool no_rasl_output = false;
    std::vector<uint8_t> vps, sps;
    std::map<unsigned, std::vector<uint8_t>> pps;
};
struct Vp9Slice {
    VASliceParameterBufferVP9 params{};
    std::vector<uint8_t> bytes;
};
struct Vp9Picture {
    VADecPictureParameterBufferVP9 params{};
    bool has_params = false;
    std::vector<VASliceParameterBufferVP9> pending_slices;
    std::vector<Vp9Slice> slices;
};
inline bool is_hevc(VAProfile p) { return p == VAProfileHEVCMain; }
inline bool is_vp9(VAProfile p) { return p == VAProfileVP9Profile0; }

std::vector<uint8_t> vp9_bitstream(VAProfile profile, const Vp9Picture &picture);
std::vector<uint8_t> h264_bitstream(VAProfile profile, const Picture &picture, H264State &state);
std::vector<uint8_t> hevc_bitstream(VAProfile profile, const HevcPicture &picture,
                                    HevcState &state);

// One V4L2 session. The firmware runs in decode order and, on this chip, keeps its reference pictures in
// buffers of its own. So each submitted picture queues exactly one CAPTURE buffer, the client's surface, and
// CAPTURE buffers are filled first in, first out.
class Decoder {
    struct Input {
        void *mapping = nullptr;
        size_t size = 0;
        bool queued = false;
    };
    struct Slot {
        std::weak_ptr<Memory> memory;
        const Memory *key = nullptr; // only compared, never followed
        uint64_t used = 0;
        std::shared_ptr<Memory> queued; // holds the memory while the hardware may write it
    };
    int fd_ = -1;
    unsigned width_, height_;
    std::mutex mutex_;
    bool output_on_ = false, capture_on_ = false, source_change_ = false;
    unsigned bad_ = 0; // damaged pictures in a row
    VAStatus failure_ = VA_STATUS_SUCCESS;
    uint64_t next_token_ = 1;
    std::vector<Input> inputs_;
    std::vector<Slot> slots_;
    struct Pending {
        std::shared_ptr<Surface> surface;
        bool hidden; // an invisible VP9 picture, followed by the order to show it
    };
    std::map<uint64_t, Pending> pending_;

    void setup_inputs();
    void setup_capture();
    void stop_capture();
    void queue_capture(const std::shared_ptr<Surface> &surface);
    void pump(int timeout_ms);
    void drain_outputs();
    void drain_captures();
    void complete(uint64_t token, bool good);
    void fail(VAStatus status);

  public:
    Decoder(const std::string &device, unsigned width, unsigned height, VAProfile profile);
    ~Decoder();
    void submit(const std::vector<uint8_t> &bytes, const std::shared_ptr<Surface> &surface,
                bool hidden = false);
    void sync(const std::shared_ptr<Surface> &surface);
    void finish();
};
std::string find_device();
} // namespace irisva
