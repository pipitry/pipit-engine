// SPDX-License-Identifier: MIT OR Apache-2.0
// Descriptors and SDL enum values stay on the C side. The small integer
// selectors below are Pipit's repr(u32) enums, not SDL enum discriminants.
#include <SDL3/SDL_gpu.h>

typedef struct { Uint32 x, y, w, h; } PipitRect;

SDL_GPUShader *pipit_stage(SDL_GPUDevice *device, Uint32 format, const Uint8 *code,
                          size_t size, const char *entry, bool vertex, const Uint32 *counts)
{
    SDL_GPUShaderCreateInfo info = {0};
    info.format = format;
    info.code = code;
    info.code_size = size;
    info.entrypoint = entry;
    info.stage = vertex ? SDL_GPU_SHADERSTAGE_VERTEX : SDL_GPU_SHADERSTAGE_FRAGMENT;
    info.num_samplers = counts[0];
    info.num_storage_textures = counts[1];
    info.num_storage_buffers = counts[2];
    info.num_uniform_buffers = counts[3];
    return SDL_CreateGPUShader(device, &info);
}

typedef struct { Uint32 w, h, format, usage, samples; } PipitTexture;
typedef struct {
    Uint32 blend, color, samples, depth, vertex_count, instance_count;
    const Uint32 *vertex, *instance;
} PipitRaster;

static SDL_GPUTextureFormat pixel_format(Uint32 format)
{
    static const SDL_GPUTextureFormat formats[] = {
        SDL_GPU_TEXTUREFORMAT_R8_UNORM, SDL_GPU_TEXTUREFORMAT_R8G8B8A8_UNORM,
        SDL_GPU_TEXTUREFORMAT_R8G8B8A8_UNORM_SRGB, SDL_GPU_TEXTUREFORMAT_BC7_RGBA_UNORM,
        SDL_GPU_TEXTUREFORMAT_BC7_RGBA_UNORM_SRGB, SDL_GPU_TEXTUREFORMAT_ASTC_4x4_UNORM,
        SDL_GPU_TEXTUREFORMAT_ASTC_4x4_UNORM_SRGB, SDL_GPU_TEXTUREFORMAT_D32_FLOAT
    };
    return format < SDL_arraysize(formats) ? formats[format] : SDL_GPU_TEXTUREFORMAT_INVALID;
}

static SDL_GPUSampleCount samples(Uint32 n)
{
    return n == 4 ? SDL_GPU_SAMPLECOUNT_4 : SDL_GPU_SAMPLECOUNT_1;
}

SDL_GPUGraphicsPipeline *pipit_graphics(SDL_GPUDevice *device, SDL_GPUShader *vertex,
                                       SDL_GPUShader *fragment, const PipitRaster *state)
{
    Uint32 blend = state->blend;
    SDL_GPUColorTargetDescription color = {0};
    color.format = pixel_format(state->color);
    SDL_GPUColorTargetBlendState *b = &color.blend_state;
    b->enable_blend = blend != 0;
    b->src_color_blendfactor = blend == 2 ? SDL_GPU_BLENDFACTOR_SRC_ALPHA : SDL_GPU_BLENDFACTOR_ONE;
    b->src_alpha_blendfactor = SDL_GPU_BLENDFACTOR_ONE;
    b->dst_color_blendfactor = b->dst_alpha_blendfactor = SDL_GPU_BLENDFACTOR_ONE_MINUS_SRC_ALPHA;
    b->color_blend_op = b->alpha_blend_op = SDL_GPU_BLENDOP_ADD;
    if (blend == 3 || blend == 4) { // Add / Subtract: alpha contributes its square.
        b->src_alpha_blendfactor = SDL_GPU_BLENDFACTOR_SRC_ALPHA;
        b->dst_color_blendfactor = b->dst_alpha_blendfactor = SDL_GPU_BLENDFACTOR_ONE;
        if (blend == 4)
            b->color_blend_op = b->alpha_blend_op = SDL_GPU_BLENDOP_REVERSE_SUBTRACT;
    } else if (blend == 5) { // Multiply
        b->src_color_blendfactor = SDL_GPU_BLENDFACTOR_DST_COLOR;
        b->src_alpha_blendfactor = SDL_GPU_BLENDFACTOR_DST_ALPHA;
        b->dst_color_blendfactor = b->dst_alpha_blendfactor = SDL_GPU_BLENDFACTOR_ZERO;
    }
    SDL_GPUGraphicsPipelineCreateInfo info = {0};
    info.vertex_shader = vertex;
    info.fragment_shader = fragment;
    info.primitive_type = SDL_GPU_PRIMITIVETYPE_TRIANGLELIST;
#ifdef SDL_PLATFORM_ANDROID
    // Required when SDL_PROP_GPU_DEVICE_CREATE_FEATURE_DEPTH_CLAMPING_BOOLEAN is false.
    info.rasterizer_state.enable_depth_clip = true;
#endif
    info.target_info.color_target_descriptions = &color;
    info.target_info.num_color_targets = 1;
    info.multisample_state.sample_count = samples(state->samples);
    if (state->depth) {
        info.target_info.has_depth_stencil_target = true;
        info.target_info.depth_stencil_format = SDL_GPU_TEXTUREFORMAT_D32_FLOAT;
        info.depth_stencil_state.enable_depth_test = true;
        info.depth_stencil_state.enable_depth_write = state->depth == 2;
        info.depth_stencil_state.compare_op = SDL_GPU_COMPAREOP_GREATER_OR_EQUAL;
    }
    SDL_GPUVertexBufferDescription buffers[2] = {0};
    SDL_GPUVertexAttribute fields[16] = {0};
    const SDL_GPUVertexElementFormat types[] = {
        SDL_GPU_VERTEXELEMENTFORMAT_FLOAT2, SDL_GPU_VERTEXELEMENTFORMAT_FLOAT3,
        SDL_GPU_VERTEXELEMENTFORMAT_FLOAT4, SDL_GPU_VERTEXELEMENTFORMAT_UBYTE4_NORM,
        SDL_GPU_VERTEXELEMENTFORMAT_UINT
    };
    const Uint32 widths[] = {8, 12, 16, 4, 4};
    SDL_GPUVertexInputState *input = &info.vertex_input_state;
    for (Uint32 stream = 0; stream < 2; stream++) {
        Uint32 count = stream ? state->instance_count : state->vertex_count;
        if (!count) continue;
        const Uint32 *attributes = stream ? state->instance : state->vertex;
        Uint32 slot = input->num_vertex_buffers++;
        SDL_GPUVertexBufferDescription *buffer = &buffers[slot];
        buffer->slot = slot;
        buffer->input_rate = stream ? SDL_GPU_VERTEXINPUTRATE_INSTANCE : SDL_GPU_VERTEXINPUTRATE_VERTEX;
        for (Uint32 i = 0; i < count; i++) {
            Uint32 field = attributes[i], location = input->num_vertex_attributes++;
            if (field >= SDL_arraysize(types) || location >= SDL_arraysize(fields)) return NULL;
            fields[location].location = location;
            fields[location].buffer_slot = slot;
            fields[location].format = types[field];
            fields[location].offset = buffer->pitch;
            buffer->pitch += widths[field];
        }
    }
    if (input->num_vertex_buffers) {
        input->vertex_buffer_descriptions = buffers;
        input->vertex_attributes = fields;
    }
    return SDL_CreateGPUGraphicsPipeline(device, &info);
}

static SDL_GPUTextureUsageFlags texture_usage(const PipitTexture *desc)
{
    switch (desc->usage) {
    case 0: return SDL_GPU_TEXTUREUSAGE_SAMPLER;
    case 4: return SDL_GPU_TEXTUREUSAGE_SAMPLER | SDL_GPU_TEXTUREUSAGE_COLOR_TARGET;
    case 1: return SDL_GPU_TEXTUREUSAGE_COLOR_TARGET |
                   (desc->samples == 1 ? SDL_GPU_TEXTUREUSAGE_SAMPLER : 0);
    case 2: return SDL_GPU_TEXTUREUSAGE_DEPTH_STENCIL_TARGET;
    case 3: return SDL_GPU_TEXTUREUSAGE_GRAPHICS_STORAGE_READ |
                   SDL_GPU_TEXTUREUSAGE_COMPUTE_STORAGE_READ |
                   SDL_GPU_TEXTUREUSAGE_COMPUTE_STORAGE_WRITE;
    default: return 0;
    }
}

bool pipit_supports_texture(SDL_GPUDevice *device, const PipitTexture *desc)
{
    SDL_GPUTextureFormat format = pixel_format(desc->format);
    SDL_GPUTextureUsageFlags usage = texture_usage(desc);
    return usage && SDL_GPUTextureSupportsFormat(device, format, SDL_GPU_TEXTURETYPE_2D, usage) &&
           (desc->samples == 1 || SDL_GPUTextureSupportsSampleCount(device, format, samples(desc->samples)));
}

SDL_GPUTexture *pipit_texture(SDL_GPUDevice *device, const PipitTexture *desc)
{
    SDL_GPUTextureCreateInfo info = {0};
    info.type = SDL_GPU_TEXTURETYPE_2D;
    info.format = pixel_format(desc->format);
    info.sample_count = samples(desc->samples);
    info.usage = texture_usage(desc);
    if (!pipit_supports_texture(device, desc)) {
        SDL_SetError("unsupported texture format %u, usage %u, samples %u", desc->format, desc->usage, desc->samples);
        return NULL;
    }
    info.width = desc->w;
    info.height = desc->h;
    info.layer_count_or_depth = 1;
    info.num_levels = 1;
    if (desc->usage == 4) {
        for (Uint32 side = SDL_max(desc->w, desc->h); side > 1; side >>= 1) info.num_levels++;
    }
    return SDL_CreateGPUTexture(device, &info);
}

SDL_GPUSampler *pipit_sampler(SDL_GPUDevice *device, bool linear, bool repeat)
{
    SDL_GPUSamplerCreateInfo info = {0};
    info.mipmap_mode = linear ? SDL_GPU_SAMPLERMIPMAPMODE_LINEAR : SDL_GPU_SAMPLERMIPMAPMODE_NEAREST;
    info.max_lod = 32.0f;
    info.min_filter = info.mag_filter = linear ? SDL_GPU_FILTER_LINEAR : SDL_GPU_FILTER_NEAREST;
    info.address_mode_u = info.address_mode_v = info.address_mode_w =
        repeat ? SDL_GPU_SAMPLERADDRESSMODE_REPEAT : SDL_GPU_SAMPLERADDRESSMODE_CLAMP_TO_EDGE;
    return SDL_CreateGPUSampler(device, &info);
}

SDL_GPUBuffer *pipit_stream(SDL_GPUDevice *device, Uint32 bytes, Uint32 kind)
{
    SDL_GPUBufferCreateInfo info = {0};
    info.size = bytes;
    switch (kind) {
    case 0: info.usage = SDL_GPU_BUFFERUSAGE_VERTEX; break;
    case 1: case 3: info.usage = SDL_GPU_BUFFERUSAGE_INDEX; break;
    case 2: info.usage = SDL_GPU_BUFFERUSAGE_GRAPHICS_STORAGE_READ |
                         SDL_GPU_BUFFERUSAGE_COMPUTE_STORAGE_READ |
                         SDL_GPU_BUFFERUSAGE_COMPUTE_STORAGE_WRITE; break;
    default: return NULL;
    }
    return SDL_CreateGPUBuffer(device, &info);
}

bool pipit_image_copy(SDL_GPUCommandBuffer *cmd, SDL_GPUTransferBuffer *staging, Uint32 offset,
                      SDL_GPUTexture *texture, PipitRect rect, bool download)
{
    SDL_GPUCopyPass *copy = SDL_BeginGPUCopyPass(cmd);
    if (!copy) return false;
    SDL_GPUTextureTransferInfo memory = {staging, offset, 0, 0};
    SDL_GPUTextureRegion region = {texture, 0, 0, rect.x, rect.y, 0, rect.w, rect.h, 1};
    if (download) SDL_DownloadFromGPUTexture(copy, &region, &memory);
    else SDL_UploadToGPUTexture(copy, &memory, &region, false);
    SDL_EndGPUCopyPass(copy);
    return true;
}

void pipit_write_buffer(SDL_GPUCopyPass *copy, SDL_GPUTransferBuffer *staging, Uint32 start,
                        SDL_GPUBuffer *buffer, Uint32 offset, Uint32 bytes)
{
    SDL_GPUTransferBufferLocation src = {staging, start};
    SDL_GPUBufferRegion dst = {buffer, offset, bytes};
    SDL_UploadToGPUBuffer(copy, &src, &dst, false);
}

bool pipit_buffer_copy(SDL_GPUCommandBuffer *cmd, SDL_GPUTransferBuffer *staging, Uint32 start,
                        SDL_GPUBuffer *buffer, Uint32 offset, Uint32 bytes, bool download)
{
    SDL_GPUCopyPass *copy = SDL_BeginGPUCopyPass(cmd);
    if (!copy) return false;
    SDL_GPUTransferBufferLocation src = {staging, start};
    SDL_GPUBufferRegion dst = {buffer, offset, bytes};
    if (download) SDL_DownloadFromGPUBuffer(copy, &dst, &src);
    else SDL_UploadToGPUBuffer(copy, &src, &dst, false);
    SDL_EndGPUCopyPass(copy);
    return true;
}

SDL_GPURenderPass *pipit_begin(SDL_GPUCommandBuffer *cmd, SDL_GPUTexture *texture, const float *clear,
                               SDL_GPUTexture *resolve, SDL_GPUTexture *depth, const float *z)
{
    SDL_GPUColorTargetInfo info = {0};
    info.texture = texture;
    info.load_op = clear ? SDL_GPU_LOADOP_CLEAR : SDL_GPU_LOADOP_LOAD;
    info.resolve_texture = resolve;
    info.store_op = resolve ? SDL_GPU_STOREOP_RESOLVE_AND_STORE : SDL_GPU_STOREOP_STORE;
    if (clear) {
        info.clear_color.r = clear[0];
        info.clear_color.g = clear[1];
        info.clear_color.b = clear[2];
        info.clear_color.a = clear[3];
    }
    SDL_GPUDepthStencilTargetInfo ds = {0};
    ds.texture = depth;
    ds.load_op = z ? SDL_GPU_LOADOP_CLEAR : SDL_GPU_LOADOP_LOAD;
    ds.clear_depth = z ? *z : 0.f;
    ds.store_op = SDL_GPU_STOREOP_STORE;
    ds.stencil_load_op = SDL_GPU_LOADOP_DONT_CARE;
    ds.stencil_store_op = SDL_GPU_STOREOP_DONT_CARE;
    return SDL_BeginGPURenderPass(cmd, &info, 1, depth ? &ds : NULL);
}

void pipit_region(SDL_GPURenderPass *pass, PipitRect r, bool viewport)
{
    if (viewport) {
        SDL_GPUViewport v = {(float)r.x, (float)r.y, (float)r.w, (float)r.h, 0.f, 1.f};
        SDL_SetGPUViewport(pass, &v);
    } else {
        SDL_Rect s = {(int)r.x, (int)r.y, (int)r.w, (int)r.h};
        SDL_SetGPUScissor(pass, &s);
    }
}

void pipit_bind_texture(SDL_GPURenderPass *pass, bool vertex, Uint32 slot,
                        SDL_GPUTexture *texture, SDL_GPUSampler *sampler)
{
    if (sampler) {
        SDL_GPUTextureSamplerBinding pair = {texture, sampler};
        if (vertex) SDL_BindGPUVertexSamplers(pass, slot, &pair, 1);
        else SDL_BindGPUFragmentSamplers(pass, slot, &pair, 1);
    } else if (vertex) SDL_BindGPUVertexStorageTextures(pass, slot, &texture, 1);
    else SDL_BindGPUFragmentStorageTextures(pass, slot, &texture, 1);
}

void pipit_bind_buffer(SDL_GPURenderPass *pass, bool vertex, Uint32 slot, SDL_GPUBuffer *buffer)
{
    if (vertex) SDL_BindGPUVertexStorageBuffers(pass, slot, &buffer, 1);
    else SDL_BindGPUFragmentStorageBuffers(pass, slot, &buffer, 1);
}

typedef struct {
    SDL_GPUTexture *sampled[16];
    SDL_GPUSampler *samplers[16];
    SDL_GPUTexture *textures[8];
    SDL_GPUBuffer *buffers[8];
    SDL_GPUTexture *write_textures[8];
    SDL_GPUBuffer *write_buffers[8];
    const Uint8 *uniforms[4];
    Uint32 sizes[4], counts[6];
} PipitBindings;

void pipit_inputs(SDL_GPUCommandBuffer *cmd, SDL_GPURenderPass *pass, bool vertex, const PipitBindings *b)
{
    for (Uint32 i = 0; i < b->counts[0]; ++i)
        pipit_bind_texture(pass, vertex, i, b->sampled[i], b->samplers[i]);
    for (Uint32 i = 0; i < b->counts[1]; ++i)
        pipit_bind_texture(pass, vertex, i, b->textures[i], NULL);
    if (b->counts[2]) {
        if (vertex) SDL_BindGPUVertexStorageBuffers(pass, 0, b->buffers, b->counts[2]);
        else SDL_BindGPUFragmentStorageBuffers(pass, 0, b->buffers, b->counts[2]);
    }
    for (Uint32 i = 0; i < b->counts[5]; ++i) {
        if (vertex) SDL_PushGPUVertexUniformData(cmd, i, b->uniforms[i], b->sizes[i]);
        else SDL_PushGPUFragmentUniformData(cmd, i, b->uniforms[i], b->sizes[i]);
    }
}

bool pipit_dispatch(SDL_GPUCommandBuffer *cmd, SDL_GPUComputePipeline *pipeline,
                    const PipitBindings *b, const Uint32 *groups)
{
    SDL_GPUStorageTextureReadWriteBinding images[8] = {0};
    SDL_GPUStorageBufferReadWriteBinding buffers[8] = {0};
    for (Uint32 i = 0; i < b->counts[3]; ++i) images[i].texture = b->write_textures[i];
    for (Uint32 i = 0; i < b->counts[4]; ++i) buffers[i].buffer = b->write_buffers[i];
    SDL_GPUComputePass *pass = SDL_BeginGPUComputePass(cmd, images, b->counts[3], buffers, b->counts[4]);
    if (!pass) return false;
    SDL_BindGPUComputePipeline(pass, pipeline);
    for (Uint32 i = 0; i < b->counts[0]; ++i) {
        SDL_GPUTextureSamplerBinding pair = {b->sampled[i], b->samplers[i]};
        SDL_BindGPUComputeSamplers(pass, i, &pair, 1);
    }
    if (b->counts[1]) SDL_BindGPUComputeStorageTextures(pass, 0, b->textures, b->counts[1]);
    if (b->counts[2]) SDL_BindGPUComputeStorageBuffers(pass, 0, b->buffers, b->counts[2]);
    for (Uint32 i = 0; i < b->counts[5]; ++i)
        SDL_PushGPUComputeUniformData(cmd, i, b->uniforms[i], b->sizes[i]);
    SDL_DispatchGPUCompute(pass, groups[0], groups[1], groups[2]);
    SDL_EndGPUComputePass(pass);
    return true;
}

typedef struct {
    SDL_GPUBuffer *vertex, *instance, *index;
    Uint32 vertex_offset, instance_offset, index_width;
} PipitStreams;

void pipit_draw(SDL_GPURenderPass *pass, const PipitStreams *streams,
                Uint32 count, Uint32 instances, Uint32 first)
{
    SDL_GPUBufferBinding buffers[2] = {0};
    Uint32 n = 0;
    if (streams->vertex) {
        buffers[n].buffer = streams->vertex;
        buffers[n++].offset = streams->vertex_offset;
    }
    if (streams->instance) {
        buffers[n].buffer = streams->instance;
        buffers[n++].offset = streams->instance_offset;
    }
    if (n) SDL_BindGPUVertexBuffers(pass, 0, buffers, n);
    if (streams->index) {
        SDL_GPUBufferBinding i = {streams->index, 0};
        SDL_BindGPUIndexBuffer(pass, &i, streams->index_width == 2 ?
                               SDL_GPU_INDEXELEMENTSIZE_16BIT : SDL_GPU_INDEXELEMENTSIZE_32BIT);
        SDL_DrawGPUIndexedPrimitives(pass, count, instances, first, 0, 0);
    } else SDL_DrawGPUPrimitives(pass, count, instances, first, 0);
}

bool pipit_visible(SDL_Window *window)
{
    return !(SDL_GetWindowFlags(window) & (SDL_WINDOW_HIDDEN | SDL_WINDOW_MINIMIZED));
}

// Once a non-null swapchain texture has been acquired the command MUST be
// submitted. No operations that can report failure after this point.
int pipit_present(SDL_GPUCommandBuffer *cmd, SDL_Window *window, SDL_GPUTexture *src, Uint32 w, Uint32 h)
{
    SDL_GPUBlitInfo info = {0};
    if (!SDL_AcquireGPUSwapchainTexture(cmd, window, &info.destination.texture,
                                       &info.destination.w, &info.destination.h)) return -1;
    if (!info.destination.texture) return 0;
    info.source.texture = src;
    info.source.w = w;
    info.source.h = h;
    info.load_op = SDL_GPU_LOADOP_DONT_CARE;
    info.filter = SDL_GPU_FILTER_LINEAR;
    SDL_BlitGPUTexture(cmd, &info);
    return 1;
}

bool pipit_sampleable(SDL_GPUDevice *d, Uint32 format)
{
    return SDL_GPUTextureSupportsFormat(d, pixel_format(format), SDL_GPU_TEXTURETYPE_2D,
                                        SDL_GPU_TEXTUREUSAGE_SAMPLER);
}
