//! Headless frame tests. Opaque tokens are never dereferenced. The only
//! memory accessed through the ABI is a thread-local staging area.
use super::*;
use crate::graphics::tests::Fault;
use std::cell::{Cell, UnsafeCell};
use std::ptr::{dangling_mut, null_mut};

thread_local! {
    pub(in crate::native) static FAULT: Cell<Fault> = const { Cell::new(Fault::None) };
    pub(in crate::native) static ACQUIRED: Cell<u32> = const { Cell::new(0) };
    pub(in crate::native) static BEGUN: Cell<u32> = const { Cell::new(0) };
    pub(in crate::native) static MIPS: Cell<u32> = const { Cell::new(0) };
    pub(in crate::native) static UPLOADS: Cell<u32> = const { Cell::new(0) };
    pub(in crate::native) static DOWNLOADS: Cell<u32> = const { Cell::new(0) };
    pub(in crate::native) static FAIL_DOWNLOAD: Cell<bool> = const { Cell::new(false) };
    static STAGING: UnsafeCell<[u8; 1024]> = const { UnsafeCell::new([0; 1024]) };
}

macro_rules! stub {
    ($($name:ident as $alias:ident ($($arg:ty),*) $(-> $out:ty)? $body:block)*) => {$(
        pub(in crate::native) unsafe extern "C" fn $name($(_: $arg),*) $(-> $out)? $body
        pub(in crate::native) use self::$name as $alias;
    )*};
}

stub! {
    create as pipit_gpu_device(u32) -> *mut Device { null_mut() }
    destroy as SDL_DestroyGPUDevice(*mut Device) {}
    formats as SDL_GetGPUShaderFormats(*mut Device) -> u32 { 0 }
    driver as SDL_GetGPUDeviceDriver(*mut Device) -> *const c_char { std::ptr::null() }
    query as SDL_QueryGPUFence(*mut Device, *mut Fence) -> bool { true }
    acquire as SDL_AcquireGPUCommandBuffer(*mut Device) -> *mut Command {
        ACQUIRED.set(ACQUIRED.get()+1);
        dangling_mut()
    }
    cancel as SDL_CancelGPUCommandBuffer(*mut Command) -> bool { FAULT.get() != Fault::Cancel }
    submit as SDL_SubmitGPUCommandBufferAndAcquireFence(*mut Command) -> *mut Fence { dangling_mut() }
    wait as SDL_WaitForGPUFences(*mut Device, bool, *const *mut Fence, u32) -> bool { true }
    idle as SDL_WaitForGPUIdle(*mut Device) -> bool { true }
    map as SDL_MapGPUTransferBuffer(*mut Device, *mut Transfer, bool) -> *mut c_void {
        STAGING.with(|s| s.get().cast())
    }
    unmap as SDL_UnmapGPUTransferBuffer(*mut Device, *mut Transfer) {}
    fence as SDL_ReleaseGPUFence(*mut Device, *mut Fence) {}
    buffer as SDL_ReleaseGPUBuffer(*mut Device, *mut Buffer) {}
    transfer as SDL_ReleaseGPUTransferBuffer(*mut Device, *mut Transfer) {}
    compute as SDL_ReleaseGPUComputePipeline(*mut Device, *mut Pipeline) {}
    shader as SDL_ReleaseGPUShader(*mut Device, *mut Shader) {}
    graphics as SDL_ReleaseGPUGraphicsPipeline(*mut Device, *mut GraphicsPipeline) {}
    texture as SDL_ReleaseGPUTexture(*mut Device, *mut Texture) {}
    sampler as SDL_ReleaseGPUSampler(*mut Device, *mut Sampler) {}
    end as SDL_EndGPURenderPass(*mut RenderPass) {}
    bind as SDL_BindGPUGraphicsPipeline(*mut RenderPass, *mut GraphicsPipeline) {}
    pipeline as pipit_gpu_pipeline(*mut Device, u32, *const u8, usize, *const c_char, *const u32, *const u32) -> *mut Pipeline { dangling_mut() }
    offscreen_buffer as pipit_gpu_buffer(*mut Device, u32, bool) -> *mut Buffer { null_mut() }
    encode as pipit_gpu_encode(*mut Command, *mut Pipeline, *mut Buffer, *mut Buffer, *mut Transfer, *mut Transfer, u32, u32) -> bool { false }
    dispatch as pipit_dispatch(*mut Command, *mut Pipeline, *const Bindings, *const u32) -> bool {
        if FAULT.get() == Fault::Encode { return false; }
        BEGUN.set(BEGUN.get()+1);
        true
    }
    inputs as pipit_inputs(*mut Command, *mut RenderPass, bool, *const Bindings) {}
    stage as pipit_stage(*mut Device, u32, *const u8, usize, *const c_char, bool, *const u32) -> *mut Shader { dangling_mut() }
    raster as pipit_graphics(*mut Device, *mut Shader, *mut Shader, *const Raster) -> *mut GraphicsPipeline { dangling_mut() }
    supported as pipit_supports_texture(*mut Device, *const TextureDesc) -> bool { true }
    image as pipit_texture(*mut Device, *const TextureDesc) -> *mut Texture { dangling_mut() }
    sampling as pipit_sampler(*mut Device, bool, bool) -> *mut Sampler { dangling_mut() }
    stream as pipit_stream(*mut Device, u32, u32) -> *mut Buffer { dangling_mut() }
    mipmaps as SDL_GenerateMipmapsForGPUTexture(*mut Command,*mut Texture) { MIPS.set(MIPS.get()+1); }
    copy_image as pipit_image_copy(*mut Command, *mut Transfer, u32, *mut Texture, Rect, bool) -> bool { true }
    begin_copy as SDL_BeginGPUCopyPass(*mut Command) -> *mut CopyPass { dangling_mut() }
    end_copy as SDL_EndGPUCopyPass(*mut CopyPass) {}
    write_buf as pipit_write_buffer(*mut CopyPass, *mut Transfer, u32, *mut Buffer, u32, u32) {}
    copy_buffer as pipit_buffer_copy(*mut Command, *mut Transfer, u32, *mut Buffer, u32, u32, bool) -> bool { true }
    begin as pipit_begin(*mut Command, *mut Texture, *const f32, *mut Texture, *mut Texture, *const f32) -> *mut RenderPass {
        if FAULT.get() == Fault::Encode { return null_mut(); }
        BEGUN.set(BEGUN.get()+1);
        dangling_mut()
    }
    region as pipit_region(*mut RenderPass, Rect, bool) {}
    bind_texture as pipit_bind_texture(*mut RenderPass, bool, u32, *mut Texture, *mut Sampler) {}
    bind_buffer as pipit_bind_buffer(*mut RenderPass, bool, u32, *mut Buffer) {}
    push_vertex as SDL_PushGPUVertexUniformData(*mut Command, u32, *const c_void, u32) {}
    push_fragment as SDL_PushGPUFragmentUniformData(*mut Command, u32, *const c_void, u32) {}
    draw as pipit_draw(*mut RenderPass, *const Streams, u32, u32, u32) {}
}

#[cfg(feature = "window")]
stub! {
    claim as SDL_ClaimWindowForGPUDevice(*mut Device, *mut c_void) -> bool { false }
    release as SDL_ReleaseWindowFromGPUDevice(*mut Device, *mut c_void) {}
    visible as pipit_visible(*mut c_void) -> bool { false }
    present as pipit_present(*mut Command, *mut c_void, *mut Texture, u32, u32) -> i32 { -1 }
}

pub(in crate::native) unsafe fn pipit_gpu_transfer(
    _: *mut Device,
    bytes: u32,
    download: bool,
) -> *mut Transfer {
    if download {
        DOWNLOADS.set(DOWNLOADS.get() + 1);
        if FAIL_DOWNLOAD.get() {
            return null_mut();
        }
    } else {
        UPLOADS.set(UPLOADS.get() + 1);
    }
    if bytes <= 1024 {
        dangling_mut()
    } else {
        null_mut()
    }
}
