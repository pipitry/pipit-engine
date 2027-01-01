//! Real, main-thread GPU conformance. Only the offline tool makes the PSHD files.
#[path = "../tests/support/allocations.rs"]
mod allocations;
#[path = "support/chain.rs"]
mod chain;
#[path = "support/sampling.rs"]
mod sampling;

use pipit_pshd::{Binding, Kind, Layout, Shader, Stage};
use pipit_sdl::{
    BufferRange, ComputeBinding, ComputeDispatch, ComputeKernel, Error, Receipt, Resource,
    graphics::*,
};
use std::path::Path;

const SIZE: [u32; 2] = [8, 4];
const FULL: Rect = Rect::full(SIZE);
const CLEAR: LoadOp = LoadOp::Clear([0., 0., 0., 1.]);
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];
const COLOR: TextureDesc = TextureDesc {
    size: SIZE,
    usage: TextureUsage::Color,
    format: TextureFormat::Rgba8Unorm,
    samples: SampleCount::One,
};

fn slot(kind: Kind, slot: u32, bytes: u32) -> Binding {
    Binding { kind, slot, bytes }
}

fn bind(slot: u32, resource: Resource<'_>) -> ComputeBinding<'_> {
    ComputeBinding { slot, resource }
}

fn read(buffer: GpuBufferId) -> ComputeBinding<'static> {
    bind(0, Resource::ReadBuffer(buffer.range()))
}

fn write(buffer: GpuBufferId) -> ComputeBinding<'static> {
    bind(0, Resource::WriteBuffer(buffer.range()))
}

fn storage(gpu: &mut GraphicsDevice<'_>, bytes: u32) -> Result<GpuBufferId, Error> {
    gpu.gpu_buffer(BufferKind::Storage, bytes)
}

fn pixels(
    gpu: &mut GraphicsDevice<'_>,
    id: GpuTextureId,
    expected: impl Fn(usize) -> [u8; 4],
) -> Result<(), Error> {
    let mut dst = [[0; 4]; 32];
    gpu.read_texture(id, dst.as_flattened_mut())?;
    for (i, pixel) in dst.into_iter().enumerate() {
        assert_eq!(pixel, expected(i % 8), "pixel {i}");
    }
    println!("32/32 pixels; first row {:?}", &dst[..8]);
    Ok(())
}

fn package(dir: &Path, name: &str) -> Vec<u8> {
    std::fs::read(dir.join(format!("{name}.pshd"))).unwrap()
}

fn kernel(
    gpu: &mut GraphicsDevice<'_>,
    dir: &Path,
    file: &str,
    entry: &str,
    threads: [u32; 3],
    bindings: Vec<Binding>,
    writes: &[WriteTextureFormat],
) -> Result<ComputePipelineId, Error> {
    let code = package(dir, file);
    let abi = Layout::new(Stage::Compute, threads, bindings).map_err(Error::Shader)?;
    gpu.compute_pipeline(&ComputeKernel::parse(&code, entry, &abi)?, writes)
}

fn readback<G: pipit_gpu::GpuDevice>(gpu: &mut G, image: GpuTextureId) -> Result<(), Error> {
    use pipit_gpu::GpuFrame;
    let slot = gpu.reserve_readback(128)?;
    let _ = gpu.frame(|f| f.download_region(image, FULL, slot))?;
    let mut waited = [0; 128];
    let mut polled = [0; 128];
    gpu.map_readback_wait(slot, &mut waited)?;
    assert!(gpu.map_readback(slot, &mut polled)?);
    assert_eq!(waited, polled);
    gpu.read_texture(image, &mut polled)?;
    assert_eq!(waited, polled);
    println!("wait, poll and synchronous texture readback agree: 128 bytes");
    gpu.release_readback(slot)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::path::PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("expected PSHD directory")?,
    );
    let bytes = ["panels", "solid", "labeled", "tint"].map(|name| package(&dir, name));
    let [v, f, label, tint] = bytes.each_ref().map(|b| Shader::from_bytes(b).unwrap());
    let layout = |stage, kind, stride| {
        Layout::new(
            stage,
            [0; 3],
            vec![slot(kind, 0, stride), slot(Kind::Uniform, 0, 16)],
        )
        .unwrap()
    };
    let panels = Program {
        vertex: StageSpec {
            entry: "panels",
            shader: &v,
            layout: &layout(Stage::Vertex, Kind::ReadBuffer, 16),
        },
        fragment: StageSpec {
            entry: "solid",
            shader: &f,
            layout: &layout(Stage::Fragment, Kind::ReadBuffer, 16),
        },
    };
    let labeled = Program {
        vertex: StageSpec {
            entry: "labeled",
            shader: &label,
            layout: &Layout::new(Stage::Vertex, [0; 3], vec![])?,
        },
        fragment: StageSpec {
            entry: "shade",
            shader: &tint,
            layout: &layout(Stage::Fragment, Kind::Sampler, 0),
        },
    };
    GraphicsDevice::with(&panels, 4096, |gpu| {
        unsafe extern "C" {
            fn SDL_GetVersion() -> i32;
        }
        // SAFETY: no parameters or borrowed result.
        let version = unsafe { SDL_GetVersion() };
        println!(
            "SDL {version}, driver={}, payload={:?}",
            gpu.driver(),
            gpu.format()
        );
        let target = gpu.gpu_texture(COLOR)?;
        chain::run(gpu, &dir, &panels, target)?;
        sampling::run(gpu, &dir, &labeled, target)?;
        readback(gpu, target)?;
        GraphicsDevice::with(&panels, 4096, |other| {
            let local = other.gpu_texture(COLOR)?;
            assert_ne!(local, target);
            assert!(other.release_texture(target).is_err());
            Ok(())
        })?;
        gpu.release_texture(target)?;
        assert!(gpu.read_texture(target, &mut [0; 128]).is_err());
        println!(
            "cross-device and expired handles rejected; {:?}",
            gpu.stats()
        );
        Ok(())
    })?;
    Ok(())
}
