// SPDX-License-Identifier: MIT OR Apache-2.0
// Keep SDL's descriptors, padding, enum widths and pass pointers in C.
#include <SDL3/SDL_gpu.h>

SDL_COMPILE_TIME_ASSERT(spirv, SDL_GPU_SHADERFORMAT_SPIRV == (1u << 1));
SDL_COMPILE_TIME_ASSERT(dxil, SDL_GPU_SHADERFORMAT_DXIL == (1u << 3));
SDL_COMPILE_TIME_ASSERT(msl, SDL_GPU_SHADERFORMAT_MSL == (1u << 4));

SDL_PropertiesID pipit_android_gpu_properties(Uint32 format)
{
    if (!(format & SDL_GPU_SHADERFORMAT_SPIRV)) {
        SDL_SetError("Android Vulkan requires SPIR-V");
        return 0;
    }
    // SPIR-V 1.3 needs Vulkan 1.1. SDL's default instance requests 1.0.
    // SDL borrows this immutable descriptor through device creation.
    static SDL_GPUVulkanOptions options = { .vulkan_api_version = (1u << 22) | (1u << 12) };
    SDL_PropertiesID props = SDL_CreateProperties();
    if (!props) return 0;
    // Direct draws, ordinary samplers, no shader clip distances. Pipit uses
    // depth clipping on Android instead of requiring hardware depth clamp.
    if (!SDL_SetPointerProperty(props, SDL_PROP_GPU_DEVICE_CREATE_VULKAN_OPTIONS_POINTER, &options) ||
        !SDL_SetBooleanProperty(props, SDL_PROP_GPU_DEVICE_CREATE_SHADERS_SPIRV_BOOLEAN, true) ||
        !SDL_SetBooleanProperty(props, SDL_PROP_GPU_DEVICE_CREATE_DEBUGMODE_BOOLEAN, false) ||
        !SDL_SetBooleanProperty(props, SDL_PROP_GPU_DEVICE_CREATE_FEATURE_DEPTH_CLAMPING_BOOLEAN, false) ||
        !SDL_SetBooleanProperty(props, SDL_PROP_GPU_DEVICE_CREATE_FEATURE_CLIP_DISTANCE_BOOLEAN, false) ||
        !SDL_SetBooleanProperty(props, SDL_PROP_GPU_DEVICE_CREATE_FEATURE_INDIRECT_DRAW_FIRST_INSTANCE_BOOLEAN, false) ||
        !SDL_SetBooleanProperty(props, SDL_PROP_GPU_DEVICE_CREATE_FEATURE_ANISOTROPY_BOOLEAN, false)) {
        SDL_DestroyProperties(props);
        return 0;
    }
    return props;
}

SDL_GPUDevice *pipit_gpu_device(Uint32 format)
{
#ifdef SDL_PLATFORM_ANDROID
    SDL_PropertiesID props = pipit_android_gpu_properties(format);
    if (!props) return NULL;
    SDL_GPUDevice *device = SDL_CreateGPUDeviceWithProperties(props);
    SDL_DestroyProperties(props);
    return device;
#else
    return SDL_CreateGPUDevice(format, false, NULL);
#endif
}

SDL_GPUComputePipeline *pipit_gpu_pipeline(SDL_GPUDevice *device, Uint32 format,
                                          const Uint8 *code, size_t size,
                                          const char *entry, const Uint32 *counts, const Uint32 *threads)
{
    SDL_GPUComputePipelineCreateInfo info = {0};
    info.format = format;
    info.code = code;
    info.code_size = size;
    info.entrypoint = entry;
    info.num_samplers = counts[0];
    info.num_readonly_storage_textures = counts[1];
    info.num_readonly_storage_buffers = counts[2];
    info.num_readwrite_storage_textures = counts[3];
    info.num_readwrite_storage_buffers = counts[4];
    info.num_uniform_buffers = counts[5];
    info.threadcount_x = threads[0];
    info.threadcount_y = threads[1];
    info.threadcount_z = threads[2];
    return SDL_CreateGPUComputePipeline(device, &info);
}

SDL_GPUBuffer *pipit_gpu_buffer(SDL_GPUDevice *device, Uint32 bytes, bool writable)
{
    SDL_GPUBufferCreateInfo info = {0};
    info.usage = writable ? SDL_GPU_BUFFERUSAGE_COMPUTE_STORAGE_WRITE
                          : SDL_GPU_BUFFERUSAGE_COMPUTE_STORAGE_READ;
    info.size = bytes;
    return SDL_CreateGPUBuffer(device, &info);
}

SDL_GPUTransferBuffer *pipit_gpu_transfer(SDL_GPUDevice *device, Uint32 bytes, bool download)
{
    SDL_GPUTransferBufferCreateInfo info = {0};
    info.usage = download ? SDL_GPU_TRANSFERBUFFERUSAGE_DOWNLOAD : SDL_GPU_TRANSFERBUFFERUSAGE_UPLOAD;
    info.size = bytes;
    return SDL_CreateGPUTransferBuffer(device, &info);
}

// Never takes ownership, never returns with a live pass. Bind, dispatch, copy
// and end are void in SDL; only pass acquisition can report a failure here.
bool pipit_gpu_encode(SDL_GPUCommandBuffer *cmd, SDL_GPUComputePipeline *pipeline,
                      SDL_GPUBuffer *input, SDL_GPUBuffer *output,
                      SDL_GPUTransferBuffer *upload, SDL_GPUTransferBuffer *download,
                      Uint32 bytes, Uint32 groups)
{
    const SDL_GPUTransferBufferLocation src = {upload, 0}, dst = {download, 0};
    const SDL_GPUBufferRegion in_region = {input, 0, bytes}, out_region = {output, 0, bytes};
    SDL_GPUStorageBufferReadWriteBinding write = {0};
    write.buffer = output;

    SDL_GPUCopyPass *copy = SDL_BeginGPUCopyPass(cmd);
    if (!copy) return false;
    SDL_UploadToGPUBuffer(copy, &src, &in_region, false);
    SDL_EndGPUCopyPass(copy);

    SDL_GPUComputePass *compute = SDL_BeginGPUComputePass(cmd, NULL, 0, &write, 1);
    if (!compute) return false;
    SDL_BindGPUComputePipeline(compute, pipeline);
    SDL_BindGPUComputeStorageBuffers(compute, 0, &input, 1);
    SDL_DispatchGPUCompute(compute, groups, 1, 1);
    SDL_EndGPUComputePass(compute);

    copy = SDL_BeginGPUCopyPass(cmd);
    if (!copy) return false;
    SDL_DownloadFromGPUBuffer(copy, &out_region, &dst);
    SDL_EndGPUCopyPass(copy);
    return true;
}
