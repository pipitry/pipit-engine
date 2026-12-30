//! Private C ABI subset from SDL_gpu.h (3.4.22) and bridge.c.
use std::ffi::{c_char, c_void};

// Keep the recording backend disjoint: no mock token ever reaches SDL.
#[cfg(test)]
mod mock;
#[cfg(test)]
pub(super) use mock::*;

macro_rules! opaque {
    ($($name:ident),+) => {$(
        #[repr(C)]
        pub(super) struct $name { _private: [u8; 0] }
    )+};
}

opaque!(
    Device,
    Pipeline,
    Command,
    Buffer,
    Transfer,
    Fence,
    Texture,
    Sampler,
    Shader,
    GraphicsPipeline,
    RenderPass,
    CopyPass
);

#[cfg(not(test))]
unsafe extern "C" {
    pub(super) fn pipit_gpu_device(formats: u32) -> *mut Device;
    pub(super) fn SDL_DestroyGPUDevice(device: *mut Device);
    pub(super) fn SDL_GetGPUShaderFormats(device: *mut Device) -> u32;
    pub(super) fn SDL_GetGPUDeviceDriver(device: *mut Device) -> *const c_char;
    pub(super) fn SDL_AcquireGPUCommandBuffer(device: *mut Device) -> *mut Command;
    pub(super) fn SDL_CancelGPUCommandBuffer(cmd: *mut Command) -> bool;
    pub(super) fn SDL_SubmitGPUCommandBufferAndAcquireFence(cmd: *mut Command) -> *mut Fence;
    pub(super) fn SDL_QueryGPUFence(device: *mut Device, fence: *mut Fence) -> bool;
    pub(super) fn SDL_WaitForGPUFences(
        device: *mut Device,
        all: bool,
        fences: *const *mut Fence,
        count: u32,
    ) -> bool;
    pub(super) fn SDL_WaitForGPUIdle(device: *mut Device) -> bool;
    pub(super) fn SDL_MapGPUTransferBuffer(
        device: *mut Device,
        buffer: *mut Transfer,
        cycle: bool,
    ) -> *mut c_void;
    pub(super) fn SDL_UnmapGPUTransferBuffer(device: *mut Device, buffer: *mut Transfer);
    pub(super) fn SDL_ReleaseGPUFence(device: *mut Device, fence: *mut Fence);
    pub(super) fn SDL_ReleaseGPUBuffer(device: *mut Device, buffer: *mut Buffer);
    pub(super) fn SDL_ReleaseGPUTransferBuffer(device: *mut Device, buffer: *mut Transfer);
    pub(super) fn SDL_ReleaseGPUComputePipeline(device: *mut Device, pipeline: *mut Pipeline);

    pub(super) fn pipit_gpu_pipeline(
        device: *mut Device,
        format: u32,
        code: *const u8,
        size: usize,
        entry: *const c_char,
        counts: *const u32,
        threads: *const u32,
    ) -> *mut Pipeline;
    pub(super) fn pipit_gpu_buffer(device: *mut Device, bytes: u32, writable: bool) -> *mut Buffer;
    pub(super) fn pipit_gpu_transfer(
        device: *mut Device,
        bytes: u32,
        download: bool,
    ) -> *mut Transfer;
    pub(super) fn pipit_gpu_encode(
        cmd: *mut Command,
        pipeline: *mut Pipeline,
        input: *mut Buffer,
        output: *mut Buffer,
        upload: *mut Transfer,
        download: *mut Transfer,
        bytes: u32,
        groups: u32,
    ) -> bool;
}

use crate::graphics::{Attribute, Blend, Rect, SampleCount, TextureDesc, TextureFormat};

#[repr(C)]
pub(super) struct Raster {
    pub blend: Blend,
    pub color: TextureFormat,
    pub samples: SampleCount,
    pub depth: u32,
    pub vertex_count: u32,
    pub instance_count: u32,
    pub vertex: *const Attribute,
    pub instance: *const Attribute,
}

#[repr(C)]
#[derive(Default)]
pub(super) struct Streams {
    pub vertex: *mut Buffer,
    pub instance: *mut Buffer,
    pub index: *mut Buffer,
    pub vertex_offset: u32,
    pub instance_offset: u32,
    pub index_width: u32,
}

// Slots are dense and bounded by Layout::new. Only live prefixes are used.
#[repr(C)]
#[derive(Default)]
pub(super) struct Bindings {
    pub sampled: [*mut Texture; 16],
    pub samplers: [*mut Sampler; 16],
    pub textures: [*mut Texture; 8],
    pub buffers: [*mut Buffer; 8],
    pub write_textures: [*mut Texture; 8],
    pub write_buffers: [*mut Buffer; 8],
    pub uniforms: [*const u8; 4],
    pub sizes: [u32; 4],
    pub counts: [u32; 6],
}

#[cfg(not(test))]
unsafe extern "C" {
    pub(super) fn pipit_dispatch(
        cmd: *mut Command,
        pipeline: *mut Pipeline,
        bindings: *const Bindings,
        groups: *const u32,
    ) -> bool;
    pub(super) fn pipit_inputs(
        cmd: *mut Command,
        pass: *mut RenderPass,
        vertex: bool,
        bindings: *const Bindings,
    );
    pub(super) fn pipit_stage(
        d: *mut Device,
        format: u32,
        code: *const u8,
        size: usize,
        entry: *const c_char,
        vertex: bool,
        counts: *const u32,
    ) -> *mut Shader;
    pub(super) fn pipit_graphics(
        d: *mut Device,
        v: *mut Shader,
        f: *mut Shader,
        state: *const Raster,
    ) -> *mut GraphicsPipeline;
    pub(super) fn pipit_supports_texture(d: *mut Device, desc: *const TextureDesc) -> bool;
    pub(super) fn pipit_texture(d: *mut Device, desc: *const TextureDesc) -> *mut Texture;
    pub(super) fn pipit_sampler(d: *mut Device, linear: bool, repeat: bool) -> *mut Sampler;
    pub(super) fn pipit_stream(d: *mut Device, bytes: u32, kind: u32) -> *mut Buffer;
    pub(super) fn SDL_ReleaseGPUShader(d: *mut Device, shader: *mut Shader);
    pub(super) fn SDL_ReleaseGPUGraphicsPipeline(d: *mut Device, p: *mut GraphicsPipeline);
    pub(super) fn SDL_ReleaseGPUTexture(d: *mut Device, t: *mut Texture);
    pub(super) fn SDL_ReleaseGPUSampler(d: *mut Device, s: *mut Sampler);
    pub(super) fn SDL_GenerateMipmapsForGPUTexture(cmd: *mut Command, t: *mut Texture);
    pub(super) fn pipit_image_copy(
        cmd: *mut Command,
        staging: *mut Transfer,
        offset: u32,
        t: *mut Texture,
        rect: Rect,
        download: bool,
    ) -> bool;
    pub(super) fn SDL_BeginGPUCopyPass(cmd: *mut Command) -> *mut CopyPass;
    pub(super) fn SDL_EndGPUCopyPass(pass: *mut CopyPass);
    pub(super) fn pipit_write_buffer(
        pass: *mut CopyPass,
        staging: *mut Transfer,
        start: u32,
        b: *mut Buffer,
        offset: u32,
        bytes: u32,
    );
    pub(super) fn pipit_buffer_copy(
        cmd: *mut Command,
        staging: *mut Transfer,
        start: u32,
        b: *mut Buffer,
        offset: u32,
        bytes: u32,
        download: bool,
    ) -> bool;
    pub(super) fn pipit_begin(
        cmd: *mut Command,
        t: *mut Texture,
        clear: *const f32,
        resolve: *mut Texture,
        depth: *mut Texture,
        z: *const f32,
    ) -> *mut RenderPass;
    pub(super) fn SDL_EndGPURenderPass(pass: *mut RenderPass);
    pub(super) fn pipit_region(pass: *mut RenderPass, r: Rect, viewport: bool);
    pub(super) fn SDL_BindGPUGraphicsPipeline(pass: *mut RenderPass, p: *mut GraphicsPipeline);
    pub(super) fn pipit_bind_texture(
        pass: *mut RenderPass,
        vertex: bool,
        slot: u32,
        t: *mut Texture,
        s: *mut Sampler,
    );
    pub(super) fn pipit_bind_buffer(pass: *mut RenderPass, vertex: bool, slot: u32, b: *mut Buffer);
    pub(super) fn SDL_PushGPUVertexUniformData(
        cmd: *mut Command,
        slot: u32,
        data: *const c_void,
        bytes: u32,
    );
    pub(super) fn SDL_PushGPUFragmentUniformData(
        cmd: *mut Command,
        slot: u32,
        data: *const c_void,
        bytes: u32,
    );
    pub(super) fn pipit_draw(
        pass: *mut RenderPass,
        streams: *const Streams,
        count: u32,
        instances: u32,
        first: u32,
    );
}

#[cfg(feature = "window")]
#[cfg(not(test))]
unsafe extern "C" {
    pub(super) fn SDL_ClaimWindowForGPUDevice(d: *mut Device, w: *mut c_void) -> bool;
    pub(super) fn SDL_ReleaseWindowFromGPUDevice(d: *mut Device, w: *mut c_void);
    pub(super) fn pipit_visible(w: *mut c_void) -> bool;
    pub(super) fn pipit_present(
        cmd: *mut Command,
        window: *mut c_void,
        src: *mut Texture,
        w: u32,
        h: u32,
    ) -> i32;
}
