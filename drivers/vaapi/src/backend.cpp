// SPDX-License-Identifier: MIT
#include "internal.hpp"
#include <drm_fourcc.h>
#include <fcntl.h>
#include <type_traits>
#include <unistd.h>

namespace irisva {
namespace {
// Every size, index and pointer below comes from the client. In a browser that is data from web pages.
constexpr VAProfile PROFILES[] = {VAProfileH264ConstrainedBaseline, VAProfileH264Main,
                                  VAProfileH264High, VAProfileHEVCMain, VAProfileVP9Profile0};
// The decoder is specified for about 1080p30 + 720p30. More streams than this decode in software.
constexpr unsigned MAX_SESSIONS = 3, MAX_SESSION_PIXELS = 2 * 1920 * 1088;

struct Context {
    VAProfile profile{};
    unsigned width = 0, height = 0;
    std::shared_ptr<Decoder> decoder;
    std::shared_ptr<Surface> target;
    Picture h264;
    H264State h264_state;
    HevcPicture hevc;
    HevcState hevc_state;
    Vp9Picture vp9;
};
struct Driver {
    std::recursive_mutex mutex;
    std::string device;
    int render_fd = -1; // belongs to the client's VADisplay
    uint32_t next_id = 1;
    std::map<uint32_t, VAProfile> configs;
    std::map<uint32_t, std::shared_ptr<Context>> contexts;
    std::map<uint32_t, std::shared_ptr<Surface>> surfaces;
    std::map<uint32_t, std::shared_ptr<Buffer>> buffers;
    std::map<uint32_t, VAImage> images;
};
template <class T> T lookup(std::map<uint32_t, T> &table, uint32_t id, VAStatus status) {
    auto it = table.find(id);
    if (it == table.end())
        throw Error(status, "invalid object ID");
    return it->second;
}
template <class F> VAStatus guard(VADriverContextP ctx, F f) noexcept {
    try {
        auto &d = *static_cast<Driver *>(ctx->pDriverData);
        std::lock_guard<std::recursive_mutex> lock(d.mutex);
        return f(d);
    } catch (const Error &e) {
        std::fprintf(stderr, "venus-vaapi: %s (VA status %#x)\n", e.what(), e.status);
        return e.status;
    } catch (const std::bad_alloc &) {
        return VA_STATUS_ERROR_ALLOCATION_FAILED;
    } catch (const std::exception &e) {
        std::fprintf(stderr, "venus-vaapi: %s\n", e.what());
        return VA_STATUS_ERROR_OPERATION_FAILED;
    }
}
void check_profile(VAProfile p) {
    check(std::find(std::begin(PROFILES), std::end(PROFILES), p) != std::end(PROFILES),
          "unsupported profile", VA_STATUS_ERROR_UNSUPPORTED_PROFILE);
}
std::shared_ptr<Surface> surface(Driver &d, VASurfaceID id) {
    return lookup(d.surfaces, id, VA_STATUS_ERROR_INVALID_SURFACE);
}
std::shared_ptr<Context> context(Driver &d, VAContextID id) {
    return lookup(d.contexts, id, VA_STATUS_ERROR_INVALID_CONTEXT);
}
std::shared_ptr<Buffer> buffer(Driver &d, VABufferID id) {
    return lookup(d.buffers, id, VA_STATUS_ERROR_INVALID_BUFFER);
}
void synchronize(Driver &d, const std::shared_ptr<Surface> &s) {
    if (auto decoder = s->decoder.lock(); decoder && s->pending) {
        d.mutex.unlock(); // other streams may go on meanwhile
        try {
            decoder->sync(s);
        } catch (...) {
            d.mutex.lock();
            throw;
        }
        d.mutex.lock();
    }
    check(!s->pending, "surface decoder no longer exists", VA_STATUS_ERROR_INVALID_CONTEXT);
    if (s->status != VA_STATUS_SUCCESS)
        throw Error(s->status, "surface was not decoded");
}
VAImageFormat nv12() {
    VAImageFormat f{};
    f.fourcc = VA_FOURCC_NV12;
    f.byte_order = VA_LSB_FIRST;
    f.bits_per_pixel = 12;
    return f;
}

VAStatus terminate(VADriverContextP ctx) {
    delete static_cast<Driver *>(ctx->pDriverData);
    ctx->pDriverData = nullptr;
    return VA_STATUS_SUCCESS;
}
VAStatus query_profiles(VADriverContextP, VAProfile *out, int *count) {
    std::copy(std::begin(PROFILES), std::end(PROFILES), out);
    *count = int(std::size(PROFILES));
    return VA_STATUS_SUCCESS;
}
VAStatus query_entrypoints(VADriverContextP ctx, VAProfile p, VAEntrypoint *out, int *count) {
    return guard(ctx, [&](Driver &) {
        check_profile(p);
        out[0] = VAEntrypointVLD;
        *count = 1;
        return VA_STATUS_SUCCESS;
    });
}
VAStatus get_attributes(VADriverContextP ctx, VAProfile p, VAEntrypoint e, VAConfigAttrib *a,
                        int n) {
    return guard(ctx, [&](Driver &) {
        check_profile(p);
        check(e == VAEntrypointVLD, "unsupported entrypoint",
              VA_STATUS_ERROR_UNSUPPORTED_ENTRYPOINT);
        for (int i = 0; i < n; ++i)
            switch (a[i].type) {
            case VAConfigAttribRTFormat: a[i].value = VA_RT_FORMAT_YUV420; break;
            case VAConfigAttribDecSliceMode: a[i].value = VA_DEC_SLICE_MODE_NORMAL; break;
            case VAConfigAttribMaxPictureWidth:
            case VAConfigAttribMaxPictureHeight: a[i].value = MAX_SIZE; break;
            default: a[i].value = VA_ATTRIB_NOT_SUPPORTED;
            }
        return VA_STATUS_SUCCESS;
    });
}
VAStatus create_config(VADriverContextP ctx, VAProfile p, VAEntrypoint e, VAConfigAttrib *a, int n,
                       VAConfigID *id) {
    return guard(ctx, [&](Driver &d) {
        check_profile(p);
        check(e == VAEntrypointVLD, "unsupported entrypoint",
              VA_STATUS_ERROR_UNSUPPORTED_ENTRYPOINT);
        for (int i = 0; i < n; ++i)
            if (a[i].type == VAConfigAttribRTFormat)
                check(a[i].value == VA_RT_FORMAT_YUV420, "unsupported format",
                      VA_STATUS_ERROR_UNSUPPORTED_RT_FORMAT);
            else
                check(a[i].type == VAConfigAttribDecSliceMode &&
                          a[i].value == VA_DEC_SLICE_MODE_NORMAL,
                      "unsupported attribute", VA_STATUS_ERROR_ATTR_NOT_SUPPORTED);
        d.configs[*id = d.next_id++] = p;
        return VA_STATUS_SUCCESS;
    });
}
VAStatus destroy_config(VADriverContextP ctx, VAConfigID id) {
    return guard(ctx, [&](Driver &d) {
        check(d.configs.erase(id), "invalid config", VA_STATUS_ERROR_INVALID_CONFIG);
        return VA_STATUS_SUCCESS;
    });
}
VAStatus query_config(VADriverContextP ctx, VAConfigID id, VAProfile *p, VAEntrypoint *e,
                      VAConfigAttrib *a, int *n) {
    return guard(ctx, [&](Driver &d) {
        *p = lookup(d.configs, id, VA_STATUS_ERROR_INVALID_CONFIG);
        *e = VAEntrypointVLD;
        a[0] = {VAConfigAttribRTFormat, VA_RT_FORMAT_YUV420};
        *n = 1;
        return VA_STATUS_SUCCESS;
    });
}
VAStatus query_surfaces(VADriverContextP ctx, VAConfigID id, VASurfaceAttrib *out, unsigned *n) {
    return guard(ctx, [&](Driver &d) {
        lookup(d.configs, id, VA_STATUS_ERROR_INVALID_CONFIG);
        const std::pair<VASurfaceAttribType, int> list[] = {
            {VASurfaceAttribPixelFormat, VA_FOURCC_NV12},
            {VASurfaceAttribMinWidth, MIN_SIZE},
            {VASurfaceAttribMinHeight, MIN_SIZE},
            {VASurfaceAttribMaxWidth, MAX_SIZE},
            {VASurfaceAttribMaxHeight, MAX_SIZE},
            {VASurfaceAttribMemoryType, VA_SURFACE_ATTRIB_MEM_TYPE_VA}};
        const unsigned room = *n;
        *n = std::size(list);
        if (!out)
            return VA_STATUS_SUCCESS;
        if (room < std::size(list))
            return VA_STATUS_ERROR_MAX_NUM_EXCEEDED;
        for (auto [type, value] : list) {
            VASurfaceAttrib a{};
            a.type = type;
            a.flags = VA_SURFACE_ATTRIB_GETTABLE;
            if (type == VASurfaceAttribPixelFormat || type == VASurfaceAttribMemoryType)
                a.flags |= VA_SURFACE_ATTRIB_SETTABLE;
            a.value.type = VAGenericValueTypeInteger;
            a.value.value.i = value;
            *out++ = a;
        }
        return VA_STATUS_SUCCESS;
    });
}
VAStatus create_surfaces(VADriverContextP ctx, unsigned format, unsigned w, unsigned h,
                         VASurfaceID *ids, unsigned count, VASurfaceAttrib *attrs, unsigned n) {
    return guard(ctx, [&](Driver &d) {
        check(format == VA_RT_FORMAT_YUV420, "unsupported surface format",
              VA_STATUS_ERROR_UNSUPPORTED_RT_FORMAT);
        check(w && h && w <= MAX_SIZE && h <= MAX_SIZE && count <= 64, "unsupported surface size",
              VA_STATUS_ERROR_RESOLUTION_NOT_SUPPORTED);
        for (unsigned i = 0; i < n; ++i) {
            const auto &a = attrs[i];
            if (!(a.flags & VA_SURFACE_ATTRIB_SETTABLE))
                continue;
            if (a.type == VASurfaceAttribDRMFormatModifiers) {
                check(a.value.type == VAGenericValueTypePointer && a.value.value.p,
                      "invalid modifiers", VA_STATUS_ERROR_INVALID_PARAMETER);
                auto &l = *static_cast<const VADRMFormatModifierList *>(a.value.value.p);
                check(std::find(l.modifiers, l.modifiers + l.num_modifiers,
                                uint64_t(DRM_FORMAT_MOD_LINEAR)) != l.modifiers + l.num_modifiers,
                      "only linear surfaces", VA_STATUS_ERROR_ATTR_NOT_SUPPORTED);
            } else if (a.type == VASurfaceAttribPixelFormat)
                check(a.value.value.i == VA_FOURCC_NV12, "only NV12 surfaces",
                      VA_STATUS_ERROR_UNSUPPORTED_RT_FORMAT);
            else if (a.type == VASurfaceAttribMemoryType)
                check(a.value.value.i == VA_SURFACE_ATTRIB_MEM_TYPE_VA, "no surface import",
                      VA_STATUS_ERROR_UNSUPPORTED_MEMORY_TYPE);
            else
                check(a.type == VASurfaceAttribUsageHint, "unsupported surface attribute",
                      VA_STATUS_ERROR_ATTR_NOT_SUPPORTED);
        }
        std::vector<std::shared_ptr<Surface>> made;
        for (unsigned i = 0; i < count; ++i) {
            made.push_back(std::make_shared<Surface>());
            made[i]->width = w;
            made[i]->height = h;
            made[i]->memory = std::make_shared<Memory>(d.render_fd, w, h);
        }
        for (unsigned i = 0; i < count; ++i)
            d.surfaces[ids[i] = d.next_id++] = made[i];
        return VA_STATUS_SUCCESS;
    });
}
VAStatus create_surfaces_legacy(VADriverContextP ctx, int w, int h, int format, int n,
                                VASurfaceID *ids) {
    return create_surfaces(ctx, format, w, h, ids, n, nullptr, 0);
}
VAStatus destroy_surfaces(VADriverContextP ctx, VASurfaceID *ids, int count) {
    return guard(ctx, [&](Driver &d) {
        for (int i = 0; i < count; ++i)
            surface(d, ids[i]);
        for (int i = 0; i < count; ++i)
            d.surfaces.erase(ids[i]);
        return VA_STATUS_SUCCESS;
    });
}
VAStatus create_context(VADriverContextP ctx, VAConfigID id, int w, int h, int, VASurfaceID *, int,
                        VAContextID *result) {
    return guard(ctx, [&](Driver &d) {
        auto c = std::make_shared<Context>();
        c->profile = lookup(d.configs, id, VA_STATUS_ERROR_INVALID_CONFIG);
        check(w >= int(MIN_SIZE) && h >= int(MIN_SIZE) && w <= int(MAX_SIZE) && h <= int(MAX_SIZE) &&
                  w * h <= 1920 * 1200,
              "unsupported video size", VA_STATUS_ERROR_RESOLUTION_NOT_SUPPORTED);
        unsigned pixels = w * h;
        for (auto &[other_id, other] : d.contexts)
            pixels += other->width * other->height;
        check(d.contexts.size() < MAX_SESSIONS && pixels <= MAX_SESSION_PIXELS,
              "decoder is busy with other videos", VA_STATUS_ERROR_HW_BUSY);
        c->width = w;
        c->height = h;
        // Opened here, so that a busy decoder shows before the client starts decoding.
        c->decoder = std::make_shared<Decoder>(d.device, w, h, c->profile);
        d.contexts[*result = d.next_id++] = c;
        return VA_STATUS_SUCCESS;
    });
}
VAStatus destroy_context(VADriverContextP ctx, VAContextID id) {
    return guard(ctx, [&](Driver &d) {
        auto c = context(d, id);
        d.contexts.erase(id);
        d.mutex.unlock();
        c->decoder->finish(); // does not throw
        d.mutex.lock();
        return VA_STATUS_SUCCESS;
    });
}
VAStatus create_buffer(VADriverContextP ctx, VAContextID id, VABufferType type, unsigned size,
                       unsigned count, void *data, VABufferID *result) {
    return guard(ctx, [&](Driver &d) {
        context(d, id);
        check(size && count && uint64_t(size) * count <= 16 * 1024 * 1024, "invalid buffer size",
              VA_STATUS_ERROR_INVALID_PARAMETER);
        check(type == VAPictureParameterBufferType || type == VAIQMatrixBufferType ||
                  type == VASliceParameterBufferType || type == VASliceDataBufferType,
              "unsupported buffer type", VA_STATUS_ERROR_UNSUPPORTED_BUFFERTYPE);
        auto b = std::make_shared<Buffer>();
        b->type = type;
        b->element_size = size;
        b->elements = count;
        b->data.resize(size_t(size) * count);
        if (data)
            std::memcpy(b->data.data(), data, b->data.size());
        d.buffers[*result = d.next_id++] = b;
        return VA_STATUS_SUCCESS;
    });
}
VAStatus set_elements(VADriverContextP ctx, VABufferID id, unsigned count) {
    return guard(ctx, [&](Driver &d) {
        auto b = buffer(d, id);
        check(uint64_t(b->element_size) * count <= b->data.size(), "too many buffer elements",
              VA_STATUS_ERROR_INVALID_PARAMETER);
        b->elements = count;
        return VA_STATUS_SUCCESS;
    });
}
VAStatus map_buffer(VADriverContextP ctx, VABufferID id, void **data) {
    return guard(ctx, [&](Driver &d) {
        auto b = buffer(d, id);
        if (b->memory) {
            *data = b->memory->map();
            if (!b->access)
                // vaMapBuffer does not say what for. mpv uploads a test picture, so writing has to work.
                b->access = std::make_unique<CpuAccess>(b->memory->fd, true);
        } else
            *data = b->data.data();
        return VA_STATUS_SUCCESS;
    });
}
VAStatus unmap_buffer(VADriverContextP ctx, VABufferID id) {
    return guard(ctx, [&](Driver &d) {
        buffer(d, id)->access.reset();
        return VA_STATUS_SUCCESS;
    });
}
VAStatus destroy_buffer(VADriverContextP ctx, VABufferID id) {
    return guard(ctx, [&](Driver &d) {
        check(d.buffers.erase(id), "invalid buffer", VA_STATUS_ERROR_INVALID_BUFFER);
        return VA_STATUS_SUCCESS;
    });
}
VAStatus buffer_info(VADriverContextP ctx, VABufferID id, VABufferType *type, unsigned *size,
                     unsigned *n) {
    return guard(ctx, [&](Driver &d) {
        auto b = buffer(d, id);
        *type = b->type;
        *size = b->element_size;
        *n = b->elements;
        return VA_STATUS_SUCCESS;
    });
}
VAStatus begin_picture(VADriverContextP ctx, VAContextID id, VASurfaceID target) {
    return guard(ctx, [&](Driver &d) {
        auto c = context(d, id);
        auto s = surface(d, target);
        check(s->width == c->width && s->height == c->height, "surface and video sizes differ",
              VA_STATUS_ERROR_INVALID_SURFACE);
        if (s->pending)
            synchronize(d, s);
        s->status = VA_STATUS_SUCCESS;
        s->decoder = c->decoder;
        c->target = s;
        c->h264 = {};
        c->hevc = {};
        c->vp9 = {};
        return VA_STATUS_SUCCESS;
    });
}
template <class P> void render_buffer(P &p, const Buffer &b) {
    using Parameter = typename std::decay_t<decltype(p.pending_slices)>::value_type;
    using SliceType = typename std::decay_t<decltype(p.slices)>::value_type;
    constexpr bool vp9 = std::is_same_v<P, Vp9Picture>;
    if (b.type == VAPictureParameterBufferType) {
        check(b.element_size >= sizeof(p.params) && b.elements == 1, "invalid picture parameters",
              VA_STATUS_ERROR_INVALID_BUFFER);
        std::memcpy(&p.params, b.data.data(), sizeof(p.params));
        p.has_params = true;
    } else if (b.type == VAIQMatrixBufferType) {
        if constexpr (!vp9) {
            check(b.element_size >= sizeof(p.iq) && b.elements == 1, "invalid IQ matrix",
                  VA_STATUS_ERROR_INVALID_BUFFER);
            std::memcpy(&p.iq, b.data.data(), sizeof(p.iq));
            p.has_iq = true;
        }
    } else if (b.type == VASliceParameterBufferType) {
        check(b.element_size >= sizeof(Parameter), "invalid slice parameters",
              VA_STATUS_ERROR_INVALID_BUFFER);
        for (unsigned j = 0; j < b.elements; ++j) {
            Parameter s;
            std::memcpy(&s, b.data.data() + size_t(j) * b.element_size, sizeof(s));
            p.pending_slices.push_back(s);
        }
    } else if (b.type == VASliceDataBufferType) {
        check(!p.pending_slices.empty(), "slice data without parameters",
              VA_STATUS_ERROR_INVALID_BUFFER);
        for (const auto &s : p.pending_slices) {
            check(s.slice_data_flag == VA_SLICE_DATA_FLAG_ALL, "fragmented slice",
                  VA_STATUS_ERROR_UNIMPLEMENTED);
            size_t off = s.slice_data_offset, n = s.slice_data_size;
            check(off <= b.data.size() && n <= b.data.size() - off, "slice data range",
                  VA_STATUS_ERROR_INVALID_BUFFER);
            SliceType slice;
            slice.params = s;
            slice.bytes.assign(b.data.begin() + off, b.data.begin() + off + n);
            auto &y = slice.bytes;
            if (!vp9 && y.size() >= 4 && !y[0] && !y[1])
                y.erase(y.begin(), y.begin() + (y[2] == 1 ? 3 : !y[2] && y[3] == 1 ? 4 : 0));
            p.slices.push_back(std::move(slice));
        }
        p.pending_slices.clear();
    }
}
VAStatus render_picture(VADriverContextP ctx, VAContextID id, VABufferID *ids, int count) {
    return guard(ctx, [&](Driver &d) {
        auto c = context(d, id);
        check(bool(c->target), "no open picture");
        for (int i = 0; i < count; ++i) {
            auto b = buffer(d, ids[i]);
            if (is_vp9(c->profile))
                render_buffer(c->vp9, *b);
            else if (is_hevc(c->profile))
                render_buffer(c->hevc, *b);
            else
                render_buffer(c->h264, *b);
        }
        return VA_STATUS_SUCCESS;
    });
}
VAStatus end_picture(VADriverContextP ctx, VAContextID id) {
    return guard(ctx, [&](Driver &d) {
        auto c = context(d, id);
        auto target = std::move(c->target);
        c->target.reset();
        check(bool(target), "no open picture");
        try {
            // Parameter sets are remembered only once the hardware has them.
            if (is_vp9(c->profile)) {
                const auto &p = c->vp9.params;
                check(p.frame_width == c->width && p.frame_height == c->height,
                      "VP9 frame size differs from the context",
                      VA_STATUS_ERROR_RESOLUTION_NOT_SUPPORTED);
                c->decoder->submit(vp9_bitstream(c->profile, c->vp9), target,
                                   !p.pic_fields.bits.show_frame);
            } else if (is_hevc(c->profile)) {
                auto next = c->hevc_state;
                c->decoder->submit(hevc_bitstream(c->profile, c->hevc, next), target);
                c->hevc_state = std::move(next);
            } else {
                auto next = c->h264_state;
                c->decoder->submit(h264_bitstream(c->profile, c->h264, next), target);
                c->h264_state = std::move(next);
            }
            // Chromium hands the surface to the GPU without vaSyncSurface, and Venus sets no fence on it.
            synchronize(d, target);
        } catch (const Error &e) {
            target->status = e.status;
            throw;
        }
        return VA_STATUS_SUCCESS;
    });
}
VAStatus sync_surface(VADriverContextP ctx, VASurfaceID id) {
    return guard(ctx, [&](Driver &d) {
        synchronize(d, surface(d, id));
        return VA_STATUS_SUCCESS;
    });
}
VAStatus query_status(VADriverContextP ctx, VASurfaceID id, VASurfaceStatus *status) {
    return guard(ctx, [&](Driver &d) {
        *status = surface(d, id)->pending ? VASurfaceRendering : VASurfaceReady;
        return VA_STATUS_SUCCESS;
    });
}
VAStatus query_images(VADriverContextP, VAImageFormat *out, int *count) {
    out[0] = nv12();
    *count = 1;
    return VA_STATUS_SUCCESS;
}
VAStatus create_image(VADriverContextP ctx, VAImageFormat *f, int w, int h, VAImage *out) {
    return guard(ctx, [&](Driver &d) {
        check(f->fourcc == VA_FOURCC_NV12, "only NV12 images", VA_STATUS_ERROR_INVALID_IMAGE_FORMAT);
        check(w > 0 && h > 0 && w <= int(MAX_SIZE) && h <= int(MAX_SIZE), "invalid image size",
              VA_STATUS_ERROR_INVALID_PARAMETER);
        VAImage i{};
        i.format = nv12();
        i.width = w;
        i.height = h;
        i.num_planes = 2;
        i.pitches[0] = i.pitches[1] = (w + 63) & ~63;
        i.offsets[1] = i.pitches[0] * h;
        i.data_size = i.offsets[1] + i.pitches[1] * ((h + 1) / 2);
        auto b = std::make_shared<Buffer>();
        b->type = VAImageBufferType;
        b->element_size = i.data_size;
        b->elements = 1;
        b->data.resize(i.data_size);
        d.buffers[i.buf = d.next_id++] = b;
        d.images[i.image_id = d.next_id++] = i;
        *out = i;
        return VA_STATUS_SUCCESS;
    });
}
VAStatus derive_image(VADriverContextP ctx, VASurfaceID id, VAImage *out) {
    return guard(ctx, [&](Driver &d) {
        auto s = surface(d, id);
        synchronize(d, s);
        VAImage i{};
        i.format = nv12();
        i.width = s->width;
        i.height = s->height;
        i.num_planes = 2;
        i.pitches[0] = i.pitches[1] = s->memory->stride;
        i.offsets[1] = s->memory->stride * s->memory->rows;
        i.data_size = s->memory->size;
        auto b = std::make_shared<Buffer>();
        b->type = VAImageBufferType;
        b->element_size = i.data_size;
        b->elements = 1;
        b->memory = s->memory;
        d.buffers[i.buf = d.next_id++] = b;
        d.images[i.image_id = d.next_id++] = i;
        *out = i;
        return VA_STATUS_SUCCESS;
    });
}
VAStatus destroy_image(VADriverContextP ctx, VAImageID id) {
    return guard(ctx, [&](Driver &d) {
        d.buffers.erase(lookup(d.images, id, VA_STATUS_ERROR_INVALID_IMAGE).buf);
        d.images.erase(id);
        return VA_STATUS_SUCCESS;
    });
}
VAStatus get_image(VADriverContextP ctx, VASurfaceID id, int x, int y, unsigned w, unsigned h,
                   VAImageID image_id) {
    return guard(ctx, [&](Driver &d) {
        auto s = surface(d, id);
        synchronize(d, s);
        auto image = lookup(d.images, image_id, VA_STATUS_ERROR_INVALID_IMAGE);
        auto out = buffer(d, image.buf);
        check(!out->memory && x >= 0 && y >= 0 && !(x & 1) && !(y & 1) && w <= image.width &&
                  h <= image.height && uint64_t(x) + w <= s->width && uint64_t(y) + h <= s->height,
              "invalid image region", VA_STATUS_ERROR_INVALID_PARAMETER);
        const auto &m = s->memory;
        const uint8_t *base = m->map();
        CpuAccess access(m->fd);
        for (unsigned r = 0; r < h; ++r)
            std::memcpy(&out->data[image.offsets[0] + r * image.pitches[0]],
                        base + size_t(y + r) * m->stride + x, w);
        for (unsigned r = 0; r < (h + 1) / 2; ++r)
            std::memcpy(&out->data[image.offsets[1] + r * image.pitches[1]],
                        base + size_t(m->rows + y / 2 + r) * m->stride + x, (w + 1) & ~1u);
        return VA_STATUS_SUCCESS;
    });
}
VAStatus export_surface(VADriverContextP ctx, VASurfaceID id, uint32_t type, uint32_t flags,
                        void *out) {
    return guard(ctx, [&](Driver &d) {
        check(type == VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2, "export needs DRM PRIME 2",
              VA_STATUS_ERROR_UNSUPPORTED_MEMORY_TYPE);
        auto s = surface(d, id);
        synchronize(d, s);
        const auto &m = *s->memory;
        VADRMPRIMESurfaceDescriptor desc{};
        desc.fourcc = VA_FOURCC_NV12;
        desc.width = s->width;
        desc.height = s->height;
        desc.num_objects = 1;
        desc.objects[0].size = m.size;
        desc.objects[0].drm_format_modifier = DRM_FORMAT_MOD_LINEAR;
        const bool one = flags & VA_EXPORT_SURFACE_COMPOSED_LAYERS;
        desc.num_layers = one ? 1 : 2;
        for (unsigned plane = 0; plane < 2; ++plane) {
            auto &l = desc.layers[one ? 0 : plane];
            const unsigned k = one ? plane : 0;
            l.drm_format = one ? DRM_FORMAT_NV12 : plane ? DRM_FORMAT_GR88 : DRM_FORMAT_R8;
            l.num_planes = k + 1;
            l.pitch[k] = m.stride;
            l.offset[k] = plane * m.stride * m.rows;
        }
        desc.objects[0].fd = fcntl(m.fd, F_DUPFD_CLOEXEC, 0);
        check(desc.objects[0].fd >= 0, "cannot duplicate the surface",
              VA_STATUS_ERROR_ALLOCATION_FAILED);
        *static_cast<VADRMPRIMESurfaceDescriptor *>(out) = desc;
        return VA_STATUS_SUCCESS;
    });
}
template <class... A> VAStatus unsupported(A...) { return VA_STATUS_ERROR_UNIMPLEMENTED; }
} // namespace
} // namespace irisva

extern "C" __attribute__((visibility("default"))) VAStatus __vaDriverInit_1_0(VADriverContextP ctx) {
    using namespace irisva;
    try {
        check(ctx->drm_state, "needs a DRM display");
        auto d = std::make_unique<Driver>();
        d->device = find_device();
        d->render_fd = static_cast<drm_state *>(ctx->drm_state)->fd;
        ctx->version_major = VA_MAJOR_VERSION;
        ctx->version_minor = VA_MINOR_VERSION;
        ctx->max_profiles = std::size(PROFILES);
        ctx->max_entrypoints = 1;
        ctx->max_attributes = 8;
        ctx->max_image_formats = 1;
        ctx->max_subpic_formats = 1; // libva wants numbers above zero
        ctx->max_display_attributes = 1;
        ctx->str_vendor = "Qualcomm Venus decoder over V4L2 (brave-video)";
        auto &v = *ctx->vtable;
        v.vaTerminate = terminate;
        v.vaQueryConfigProfiles = query_profiles;
        v.vaQueryConfigEntrypoints = query_entrypoints;
        v.vaGetConfigAttributes = get_attributes;
        v.vaCreateConfig = create_config;
        v.vaDestroyConfig = destroy_config;
        v.vaQueryConfigAttributes = query_config;
        v.vaQuerySurfaceAttributes = query_surfaces;
        v.vaCreateSurfaces2 = create_surfaces;
        v.vaCreateSurfaces = create_surfaces_legacy;
        v.vaDestroySurfaces = destroy_surfaces;
        v.vaCreateContext = create_context;
        v.vaDestroyContext = destroy_context;
        v.vaCreateBuffer = create_buffer;
        v.vaBufferSetNumElements = set_elements;
        v.vaMapBuffer = map_buffer;
        v.vaUnmapBuffer = unmap_buffer;
        v.vaDestroyBuffer = destroy_buffer;
        v.vaBufferInfo = buffer_info;
        v.vaBeginPicture = begin_picture;
        v.vaRenderPicture = render_picture;
        v.vaEndPicture = end_picture;
        v.vaSyncSurface = sync_surface;
        v.vaQuerySurfaceStatus = query_status;
        v.vaQueryImageFormats = query_images;
        v.vaCreateImage = create_image;
        v.vaDestroyImage = destroy_image;
        v.vaDeriveImage = derive_image;
        v.vaGetImage = get_image;
        v.vaExportSurfaceHandle = export_surface;
        v.vaQuerySurfaceError = unsupported;
        v.vaPutImage = unsupported;
        v.vaPutSurface = unsupported;
        v.vaSetImagePalette = unsupported;
        v.vaCreateSubpicture = unsupported;
        v.vaDestroySubpicture = unsupported;
        v.vaSetSubpictureImage = unsupported;
        v.vaSetSubpictureChromakey = unsupported;
        v.vaSetSubpictureGlobalAlpha = unsupported;
        v.vaAssociateSubpicture = unsupported;
        v.vaDeassociateSubpicture = unsupported;
        v.vaQuerySubpictureFormats = [](VADriverContextP, VAImageFormat *, unsigned *,
                                        unsigned *n) -> VAStatus {
            *n = 0;
            return VA_STATUS_SUCCESS;
        };
        v.vaQueryDisplayAttributes = [](VADriverContextP, VADisplayAttribute *,
                                        int *n) -> VAStatus {
            *n = 0;
            return VA_STATUS_SUCCESS;
        };
        v.vaGetDisplayAttributes = unsupported;
        v.vaSetDisplayAttributes = unsupported;
        trace("using %s", d->device.c_str());
        ctx->pDriverData = d.release();
        return VA_STATUS_SUCCESS;
    } catch (const std::exception &e) {
        std::fprintf(stderr, "venus-vaapi: %s\n", e.what());
        return VA_STATUS_ERROR_OPERATION_FAILED;
    }
}
