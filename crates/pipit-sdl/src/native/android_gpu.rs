//! Inspect the real SDL property bag without creating a device or a window.
use std::ffi::{c_char, c_void};

unsafe extern "C" {
    fn pipit_android_gpu_properties(format: u32) -> u32;
    fn SDL_GetBooleanProperty(props: u32, name: *const c_char, default: bool) -> bool;
    fn SDL_GetPointerProperty(props: u32, name: *const c_char, default: *mut c_void)
    -> *mut c_void;
    fn SDL_DestroyProperties(props: u32);
}

#[test]
fn android_requests_vulkan_11_without_unused_optional_features() {
    // SAFETY: properties and the borrowed Vulkan options are live until destroy.
    unsafe {
        let props = pipit_android_gpu_properties(1 << 1);
        assert_ne!(props, 0);
        assert!(SDL_GetBooleanProperty(
            props,
            c"SDL.gpu.device.create.shaders.spirv".as_ptr(),
            false
        ));
        let api = SDL_GetPointerProperty(
            props,
            c"SDL.gpu.device.create.vulkan.options".as_ptr(),
            std::ptr::null_mut(),
        );
        // vulkan_api_version is the first Uint32 of SDL_GPUVulkanOptions.
        assert_eq!(api.cast::<u32>().as_ref(), Some(&0x00401000));
        for name in [
            c"SDL.gpu.device.create.feature.depth_clamping",
            c"SDL.gpu.device.create.feature.clip_distance",
            c"SDL.gpu.device.create.feature.indirect_draw_first_instance",
            c"SDL.gpu.device.create.feature.anisotropy",
        ] {
            assert!(
                !SDL_GetBooleanProperty(props, name.as_ptr(), true),
                "{name:?}"
            );
        }
        SDL_DestroyProperties(props);
        assert_eq!(pipit_android_gpu_properties(1 << 4), 0);
    }
}
