//! Exercise the real resource tables, frame and queue against a recording ABI.
use super::*;
use crate::graphics::{
    CustomDrawPass, DepthLoad, DrawStream, IndexFormat, IndexStream, LoadOp, Rect, RenderTargets,
    StageSpec, tests::Fault,
};
use crate::{Binding, ComputeBinding, ComputeDispatch, Receipt, Resource};
use TextureFormat::*;
use pipit_pshd::Shader;
use std::{ptr::NonNull, rc::Rc};

const STORAGE: TextureDesc = TextureDesc {
    size: [2; 2],
    usage: TextureUsage::Storage,
    format: Rgba8Unorm,
    samples: SampleCount::One,
};
const UNDEFINED: Error = Error::Graphics("resource not initialized");

fn gpu() -> GraphicsDevice<'static> {
    ffi::FAULT.set(Fault::None);
    let driver = Rc::new(Device {
        handle: NonNull::dangling(),
    });
    GraphicsDevice {
        queue: Queue::new(NativeBackend(driver), 1024, 1024).unwrap(),
        token: DeviceToken::default(),
        resources: table::Resources::default(),
        format: Format::SpirV,
        driver: "recording".into(),
        brand: PhantomData,
    }
}

fn fixture(name: &str) -> Vec<u8> {
    let dir = std::path::PathBuf::from(std::env::var_os("PIPIT_SHADER_DIR").unwrap());
    std::fs::read(dir.join(format!("{name}.pshd"))).unwrap()
}

fn register(
    gpu: &mut GraphicsDevice<'_>,
    formats: &[(u32, TextureFormat)],
) -> Result<ComputePipelineId, Error> {
    let code = fixture("typed");
    let writes = (0..2)
        .map(|slot| Binding {
            kind: Kind::WriteTexture,
            slot,
            bytes: 0,
        })
        .collect();
    let layout = Layout::new(Stage::Compute, [1; 3], writes).unwrap();
    let kernel = ComputeKernel::parse(&code, "typed", &layout)?;
    let writes: Vec<_> = formats
        .iter()
        .map(|&(slot, format)| WriteTextureFormat { slot, format })
        .collect();
    gpu.compute_pipeline(&kernel, &writes)
}

fn dispatch(
    f: &mut Frame<'_, '_>,
    pipe: ComputePipelineId,
    a: GpuTextureId,
    b: GpuTextureId,
) -> Result<(), Error> {
    f.dispatch(
        pipe,
        &ComputeDispatch {
            groups: [2, 2, 1],
            bindings: &[
                ComputeBinding {
                    slot: 0,
                    resource: Resource::WriteTexture(a.key()),
                },
                ComputeBinding {
                    slot: 1,
                    resource: Resource::WriteTexture(b.key()),
                },
            ],
        },
    )
}

#[test]
#[ignore = "PIPIT_SHADER_DIR with typed.pshd"]
fn write_formats_must_cover_exactly_the_write_slots() {
    let mut gpu = gpu();
    let mut invalid = vec![
        vec![],
        vec![(0, Rgba8Unorm)],
        vec![(1, R8Unorm)],
        vec![(0, Rgba8Unorm), (0, R8Unorm)],
        vec![(0, Rgba8Unorm), (2, R8Unorm)],
        vec![(0, Rgba8Unorm), (1, R8Unorm), (u32::MAX, R8Unorm)],
    ];
    for format in [
        Rgba8UnormSrgb,
        Bc7Unorm,
        Bc7UnormSrgb,
        Astc4x4Unorm,
        Astc4x4UnormSrgb,
        Depth32Float,
    ] {
        invalid.push(vec![(0, Rgba8Unorm), (1, format)]);
    }
    let accepted: Vec<_> = invalid
        .into_iter()
        .filter(|formats| register(&mut gpu, formats).is_ok())
        .collect();
    assert!(accepted.is_empty(), "unexpectedly accepted: {accepted:?}");
}

fn mismatch(formats: [TextureFormat; 2]) {
    let mut gpu = gpu();
    let pipe = register(&mut gpu, &[(1, R8Unorm), (0, Rgba8Unorm)]).unwrap();
    let [a, b] = formats.map(|format| gpu.gpu_texture(TextureDesc { format, ..STORAGE }).unwrap());
    let before = ffi::ACQUIRED.get();
    let result = gpu.frame(|f| dispatch(f, pipe, a, b));
    assert_eq!(
        (result, ffi::ACQUIRED.get() - before),
        (Err(Error::Graphics("write texture format mismatch")), 0)
    );
    for id in [a, b] {
        assert_eq!(
            gpu.resources
                .textures
                .get(id.key())
                .unwrap()
                .contents
                .value(),
            Err(UNDEFINED)
        );
    }
}

#[test]
#[ignore = "PIPIT_SHADER_DIR with typed.pshd"]
fn rgba_slot_rejects_r8() {
    mismatch([R8Unorm, R8Unorm]);
}
#[test]
#[ignore = "PIPIT_SHADER_DIR with typed.pshd"]
fn r8_slot_rejects_rgba() {
    mismatch([Rgba8Unorm, Rgba8Unorm]);
}
#[test]
#[ignore = "PIPIT_SHADER_DIR with typed.pshd"]
fn swapped_writes_rejected() {
    mismatch([R8Unorm, Rgba8Unorm]);
}

fn cancel_upload(
    gpu: &mut GraphicsDevice<'static>,
    operation: impl FnOnce(&mut Frame<'_, 'static>) -> Result<(), Error>,
) -> Error {
    let x = gpu.gpu_buffer(BufferKind::Storage, 16).unwrap();
    let _ = gpu.frame(|f| f.write_buffer(x, 0, &[7; 16])).unwrap();
    let error = gpu
        .frame(|f| {
            f.write_buffer(x, 0, &[9; 16])?;
            let result = operation(f);
            ffi::FAULT.set(Fault::Cancel);
            result.and(Err(Error::InvalidDispatch))
        })
        .unwrap_err();
    assert!(gpu.stats().recovery_required);
    ffi::FAULT.set(Fault::None);
    gpu.recover().unwrap();
    assert_eq!(gpu.read_buffer(x.range(), &mut [0; 16]), Err(UNDEFINED));
    error
}

fn cleared_pixel<'id>(gpu: &mut GraphicsDevice<'id>) -> Texture2D<'id> {
    let mut color = gpu.texture([1; 2], TextureKind::Color).unwrap();
    let _ = gpu
        .frame(|f| f.pass(&mut color, LoadOp::Clear([0.; 4]), |_| Ok(())))
        .unwrap();
    color
}

#[test]
fn ordinary_color_pass_invalidates_only_after_successful_begin() {
    let mut gpu = gpu();
    let mut color = cleared_pixel(&mut gpu);
    let error = cancel_upload(&mut gpu, |f| {
        ffi::FAULT.set(Fault::Encode);
        f.pass(&mut color, LoadOp::Load, |_| Ok(()))
    });
    assert!(matches!(
        error,
        Error::Driver {
            operation: "begin color pass",
            ..
        }
    ));
    assert!(color.blend_ready());
    let error = cancel_upload(&mut gpu, |f| {
        f.pass(&mut color, LoadOp::Load, |_| Err(Error::Full))
    });
    assert_eq!(error, Error::Full);
    assert!(!color.blend_ready());
}

#[test]
#[ignore = "PIPIT_SHADER_DIR with typed.pshd"]
fn cancelled_dispatch_only_invalidates_encoded_writes() {
    let mut gpu = gpu();
    let pipe = register(&mut gpu, &[(0, Rgba8Unorm), (1, R8Unorm)]).unwrap();
    let a = gpu.gpu_texture(STORAGE).unwrap();
    let mask = TextureDesc {
        format: R8Unorm,
        ..STORAGE
    };
    let b = gpu.gpu_texture(mask).unwrap();
    let expired = gpu.gpu_texture(mask).unwrap();
    gpu.release_texture(expired).unwrap();
    assert_eq!(
        gpu.frame(|f| dispatch(f, pipe, a, b)),
        Ok(Receipt::OffscreenSubmitted)
    );
    let wrong = gpu.gpu_texture(STORAGE).unwrap();
    let _ = gpu.frame(|f| f.write_texture(wrong, &[0; 16])).unwrap();
    for (id, reason) in [
        (expired, "foreign, expired or wrong-kind GPU handle"),
        (wrong, "write texture format mismatch"),
    ] {
        let before = ffi::BEGUN.get();
        assert_eq!(
            cancel_upload(&mut gpu, |f| dispatch(f, pipe, a, id)),
            Error::Graphics(reason)
        );
        assert_eq!(ffi::BEGUN.get(), before);
        assert_eq!(gpu.read_texture(a, &mut [0; 16]), Ok(()));
        assert_eq!(gpu.read_texture(wrong, &mut [0; 16]), Ok(()));
    }
    let error = cancel_upload(&mut gpu, |f| {
        ffi::FAULT.set(Fault::Encode);
        dispatch(f, pipe, a, b)
    });
    assert!(matches!(
        error,
        Error::Driver {
            operation: "begin compute pass",
            ..
        }
    ));
    gpu.read_texture(a, &mut [0; 16]).unwrap();
    gpu.read_texture(b, &mut [0; 4]).unwrap();
    assert_eq!(
        cancel_upload(&mut gpu, |f| dispatch(f, pipe, a, b)),
        Error::InvalidDispatch
    );
    assert_eq!(gpu.read_texture(a, &mut [0; 16]), Err(UNDEFINED));
    assert_eq!(gpu.read_texture(b, &mut [0; 4]), Err(UNDEFINED));
}

enum Rejection {
    Depth,
    Scissor,
    Stream,
    Begin,
}

fn rejection_program<'a>(v: &'a Shader<'a>, f: &'a Shader<'a>) -> Program<'a> {
    Program {
        vertex: StageSpec {
            shader: v,
            entry: "position",
            layout: v.layout(),
        },
        fragment: StageSpec {
            shader: f,
            entry: "readInk",
            layout: f.layout(),
        },
    }
}

fn rejected_render(reason: Rejection) {
    let mut gpu = gpu();
    let [v, f] = ["triangle", "read"].map(fixture);
    let [v, f] = [&v, &f].map(|code| Shader::from_bytes(code).unwrap());
    let program = rejection_program(&v, &f);
    let pipe = gpu
        .custom_pipeline(
            &program,
            PipelineDesc {
                samples: SampleCount::Four,
                depth: DepthTest::GreaterEqual { depth_write: true },
                ..Default::default()
            },
        )
        .unwrap();
    let color = TextureDesc {
        usage: TextureUsage::Color,
        ..STORAGE
    };
    let ms = TextureDesc {
        samples: SampleCount::Four,
        ..color
    };
    let a = gpu.gpu_texture(ms).unwrap();
    let b = gpu.gpu_texture(color).unwrap();
    let depth = gpu
        .gpu_texture(TextureDesc {
            usage: TextureUsage::Depth,
            format: Depth32Float,
            ..ms
        })
        .unwrap();
    let source = gpu.gpu_texture(STORAGE).unwrap();
    let clear = RenderTargets {
        resolve: Some(b),
        depth: Some((depth, DepthLoad::Clear(0.))),
        ..RenderTargets::new(a, LoadOp::Clear([0.; 4]))
    };
    let draw = DrawStream::procedural(3, 1, Rect::full(ms.size));
    let pass = CustomDrawPass {
        program: &program,
        size: ms.size,
        blend: Blend::Opaque,
        draws: &[draw],
        vertex: &[],
        fragment: &[ComputeBinding {
            slot: 0,
            resource: Resource::ReadTexture(source.key()),
        }],
    };
    let _ = gpu
        .frame(|f| {
            f.write_texture(source, &[255; 16])?;
            f.custom_pass(pipe, clear, &pass)
        })
        .unwrap();
    let load = RenderTargets {
        load: LoadOp::Load,
        depth: Some((depth, DepthLoad::Load)),
        ..clear
    };
    let initial = ffi::BEGUN.get();
    let _ = gpu
        .frame(|f| {
            f.custom_pass(pipe, clear, &pass)?;
            f.custom_pass(pipe, load, &pass)?;
            assert_eq!(ffi::BEGUN.get() - initial, 1);
            f.custom_pass(pipe, clear, &pass)?;
            f.write_texture(source, &[255; 16])?;
            f.custom_pass(pipe, load, &pass)
        })
        .unwrap();
    assert_eq!(ffi::BEGUN.get() - initial, 3);
    let mut targets = load;
    let mut second = draw;
    match reason {
        Rejection::Depth => targets.depth = Some((depth, DepthLoad::Clear(f32::NAN))),
        Rejection::Scissor => second.scissor.width += 1,
        Rejection::Stream => {
            // A valid CPU range, but the device index stream was released.
            let id = gpu.gpu_buffer(BufferKind::Index16, 6).unwrap();
            gpu.release_buffer(id).unwrap();
            second.indices =
                Some(IndexStream::from_buffer(&[0; 6], id.range(), IndexFormat::U16).unwrap());
            second.validate(ms.size).unwrap();
        }
        Rejection::Begin => {}
    }
    let before = ffi::BEGUN.get();
    let err = cancel_upload(&mut gpu, |f| {
        if matches!(reason, Rejection::Begin) {
            ffi::FAULT.set(Fault::Encode);
        }
        f.custom_pass(
            pipe,
            targets,
            &CustomDrawPass {
                draws: &[draw, second],
                ..pass
            },
        )
    });
    if matches!(reason, Rejection::Begin) {
        assert!(matches!(
            err,
            Error::Driver {
                operation: "begin custom render pass",
                ..
            }
        ));
    } else {
        assert!(matches!(err, Error::Graphics(_)));
    }
    let resolve = gpu.read_texture(b, &mut [0; 16]);
    let attempts = ffi::BEGUN.get() - before;
    let reload = gpu.frame(|f| f.custom_pass(pipe, load, &pass));
    assert_eq!(
        (attempts, resolve, reload),
        (0, Ok(()), Ok(Receipt::OffscreenSubmitted))
    );
    assert_eq!(
        cancel_upload(&mut gpu, |f| f.custom_pass(pipe, load, &pass)),
        Error::InvalidDispatch
    );
    assert_eq!(gpu.read_texture(b, &mut [0; 16]), Err(UNDEFINED));
    assert_eq!(
        gpu.frame(|f| f.custom_pass(pipe, load, &pass)),
        Err(UNDEFINED)
    );
}

#[test]
#[ignore = "PIPIT_SHADER_DIR with triangle and read"]
fn invalid_depth_does_not_invalidate_msaa_or_resolve() {
    rejected_render(Rejection::Depth);
}
#[test]
#[ignore = "PIPIT_SHADER_DIR with triangle and read"]
fn invalid_second_draw_does_not_begin_or_invalidate_msaa_or_resolve() {
    rejected_render(Rejection::Scissor);
    rejected_render(Rejection::Stream);
}

#[test]
#[ignore = "PIPIT_SHADER_DIR with triangle and read"]
fn failed_begin_does_not_invalidate_msaa_or_resolve() {
    rejected_render(Rejection::Begin);
}

#[test]
fn cold_readback_only_allocates_download_until_first_upload() {
    let mut gpu = gpu();
    ffi::UPLOADS.set(0);
    ffi::DOWNLOADS.set(0);
    let mut image = cleared_pixel(&mut gpu);
    gpu.read_pixels(&image, &mut [0; 4]).unwrap();
    assert_eq!((ffi::UPLOADS.get(), ffi::DOWNLOADS.get()), (0, 1));
    assert_eq!(gpu.stats().allocated_sets, 1);
    let result = gpu.frame(|f| f.upload_texture(&mut image, Rect::full([1; 2]), &[1; 4]));
    assert_eq!(result, Ok(Receipt::OffscreenSubmitted));
    assert_eq!((ffi::UPLOADS.get(), ffi::DOWNLOADS.get()), (1, 1));
    assert_eq!(
        (gpu.stats().allocated_sets, gpu.stats().reused_sets),
        (1, 1)
    );
}

#[test]
fn upload_only_frames_do_not_require_download_memory() {
    let mut gpu = gpu();
    ffi::DOWNLOADS.set(0);
    ffi::FAIL_DOWNLOAD.set(true);
    let image = gpu.gpu_texture(STORAGE).unwrap();
    for n in 0..3 {
        let _ = gpu.frame(|f| f.write_texture(image, &[n; 16])).unwrap();
    }
    assert_eq!(gpu.stats().allocated_sets, 2);
    assert_eq!(ffi::DOWNLOADS.get(), 0);
    let mut dst = [0; 16];
    assert!(matches!(
        gpu.read_texture(image, &mut dst),
        Err(Error::Driver {
            operation: "create transfer buffer",
            ..
        })
    ));
    ffi::FAIL_DOWNLOAD.set(false);
    gpu.read_texture(image, &mut dst).unwrap();
    gpu.read_texture(image, &mut dst).unwrap();
    assert_eq!(
        ffi::DOWNLOADS.get(),
        2,
        "one failure, one allocation, then reuse"
    );
    assert_eq!(gpu.stats().download_maps, 2);
}

#[test]
fn download_slots_follow_journal_and_fence_not_just_serial() {
    let mut gpu = gpu();
    let image = gpu
        .gpu_texture(TextureDesc {
            usage: TextureUsage::Sampled,
            format: R8Unorm,
            ..STORAGE
        })
        .unwrap();
    let slot = gpu.reserve_readback(1).unwrap();
    let pixel = Rect::full([1, 1]);
    assert_eq!(
        gpu.frame(|f| f.patch_texture(image, pixel, &[1])),
        Err(UNDEFINED)
    );
    let cancelled = gpu.frame(|f| {
        f.write_texture(image, &[1; 4])?;
        f.download_region(image, pixel, slot)?;
        Err(Error::InvalidDispatch)
    });
    assert_eq!(cancelled, Err(Error::InvalidDispatch));
    assert_eq!(gpu.stats().downloads, 0);
    let _ = gpu.frame(|f| f.write_texture(image, &[1; 4])).unwrap();
    assert_eq!(gpu.completed(false), Ok(1));
    assert_eq!(gpu.map_readback(slot, &mut [0]), Err(UNDEFINED));
    let _ = gpu
        .frame(|f| {
            f.patch_texture(image, pixel, &[7])?;
            f.download_region(image, pixel, slot)
        })
        .unwrap();
    assert!(
        gpu.frame(|f| f.download_region(image, pixel, slot))
            .is_err()
    );
    assert!(gpu.map_readback(slot, &mut [0; 2]).is_err());
    assert_eq!(gpu.stats().download_maps, 0);
    assert_eq!(gpu.map_readback(slot, &mut [0]), Ok(true));
    assert_eq!(gpu.stats().downloads, 1);
    assert_eq!(gpu.stats().download_maps, 1);
    gpu.release_readback(slot).unwrap();
    assert!(gpu.map_readback(slot, &mut [0]).is_err());
}

#[test]
fn generic_readback_wait_matches_poll_after_fence() -> Result<(), Error> {
    use pipit_gpu::{GpuDevice, GpuFrame};
    let mut device = gpu();
    let other = gpu();
    assert!(device.identity().check(&other).is_err());
    assert_eq!(GpuDevice::formats(&device), &[device.format()]);
    let buffer = GpuDevice::gpu_buffer(&mut device, BufferKind::Storage, 16)?;
    let slot = device.reserve_readback(16)?;
    let mut waited = [0; 16];
    assert_eq!(device.map_readback_wait(slot, &mut waited), Err(UNDEFINED));
    let _ = GpuDevice::frame(&mut device, |f| {
        f.write_buffer(buffer, 0, &[7; 16])?;
        f.download_buffer(buffer.range(), slot)
    })?;
    GpuDevice::map_readback_wait(&mut device, slot, &mut waited)?;
    let mut polled = [0; 16];
    assert!(device.map_readback(slot, &mut polled)?);
    assert_eq!(waited, polled);
    assert_eq!(device.stats().download_maps, 2);
    device.release_readback(slot)?;
    assert!(device.map_readback_wait(slot, &mut waited).is_err());
    Ok(())
}

#[test]
fn mipmaps_require_color_levels_and_follow_both_upload_paths() {
    let mut gpu = gpu();
    let desc = TextureDesc {
        usage: TextureUsage::Mipmapped,
        ..STORAGE
    };
    assert!(
        TextureDesc {
            size: [1; 2],
            ..desc
        }
        .validate()
        .is_err()
    );
    assert!(
        TextureDesc {
            format: Bc7Unorm,
            ..desc
        }
        .validate()
        .is_err()
    );
    assert!(
        TextureDesc {
            samples: SampleCount::Four,
            ..desc
        }
        .validate()
        .is_err()
    );
    let id = gpu.gpu_texture(desc).unwrap();
    let n = ffi::MIPS.get();
    let _ = gpu
        .frame(|f| {
            f.write_texture(id, &[255; 16])?;
            f.patch_texture(id, Rect::full([1; 2]), &[255; 4])
        })
        .unwrap();
    assert_eq!(ffi::MIPS.get() - n, 2);
}
