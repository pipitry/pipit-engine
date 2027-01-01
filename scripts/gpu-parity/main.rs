//! Main-thread conformance host. Only the bootstrap differs across devices.
use pipit_gpu::*;
use pipit_wgpu::{DeviceConfig, GraphicsDevice, ShaderPolicy};
use pshd::{Format, Kind, Layout, Shader, Stage};
use std::cell::RefCell;
mod compute;
mod core_gpu;
mod particles;
mod scene;
mod ui;

struct Sample {
    label: String,
    bytes: Vec<u8>,
    tolerance: u8,
}
thread_local! { static SAMPLES:RefCell<Vec<Sample>>=const {RefCell::new(Vec::new())}; }
fn sample(label: &str, data: &[u8], tolerance: u8) {
    assert!(!data.is_empty());
    SAMPLES.with_borrow_mut(|v| {
        println!(
            "G{:02} {label}: {} bytes tol={tolerance}",
            v.len() + 1,
            data.len()
        );
        v.push(Sample {
            label: label.into(),
            bytes: data.to_vec(),
            tolerance,
        });
    });
}
fn compare(a: &[Sample], b: &[Sample], pair: &str) {
    assert_eq!(a.len(), b.len());
    let mut max = 0;
    let mut count = 0;
    for (i, (left, right)) in a.iter().zip(b).enumerate() {
        assert_eq!(
            (&left.label, left.tolerance, left.bytes.len()),
            (&right.label, right.tolerance, right.bytes.len())
        );
        let delta = left
            .bytes
            .iter()
            .zip(&right.bytes)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or_default();
        assert!(
            delta <= left.tolerance,
            "{pair} {} delta {delta}",
            left.label
        );
        println!(
            "{pair} G{:02} {} max_delta={delta} tolerance={}",
            i + 1,
            left.label,
            left.tolerance
        );
        max = max.max(delta);
        count += left.bytes.len();
    }
    println!(
        "PASS {pair}: {} cases {count} bytes max_delta={max}",
        a.len()
    );
}
fn code(key: &str) -> Vec<u8> {
    std::fs::read(format!("{key}.pshd")).unwrap_or_else(|e| panic!("{key}: {e}"))
}
fn layout(stage: Stage, kinds: &[(Kind, u32, u32)]) -> Layout {
    Layout::new(
        stage,
        if stage == Stage::Compute {
            [1; 3]
        } else {
            [0; 3]
        },
        kinds
            .iter()
            .map(|&(kind, slot, bytes)| pshd::Binding { kind, slot, bytes })
            .collect(),
    )
    .unwrap()
}
fn program<'a>(vs: &'a Shader<'a>, fs: &'a Shader<'a>) -> Program<'a> {
    let spec = |s: &'a Shader<'a>| StageSpec {
        shader: s,
        entry: s.entry(),
        layout: s.layout(),
    };
    Program {
        vertex: spec(vs),
        fragment: spec(fs),
    }
}
fn run(d: &mut impl GpuDevice, format: Format) -> Result<Vec<Sample>, Error> {
    assert_eq!(d.driver(), "metal");
    assert_eq!(d.formats(), [format]);
    println!("Metal {format:?}");
    core_gpu::run(d)?;
    compute::run(d)?;
    scene::run(d)?;
    ui::run(d)?;
    particles::run(d)?;
    let _ = d.completed(true)?;
    let samples = SAMPLES.take();
    assert_eq!(samples.len(), 80);
    println!("{format:?} {:?}", d.stats());
    Ok(samples)
}
fn alternate(policy: ShaderPolicy) -> Result<Vec<Sample>, Error> {
    let mut gpu = GraphicsDevice::new(DeviceConfig {
        shader_policy: policy,
        ..Default::default()
    })?;
    println!("{policy:?} {}", gpu.adapter_info().name);
    let result = run(&mut gpu, policy.formats()[0])?;
    let stats = gpu.metrics();
    let (wg, sp) = (stats.wgsl_pipelines, stats.spirv_pipelines);
    assert_eq!(
        (wg > 0, sp > 0),
        (
            policy == ShaderPolicy::ForceWgsl,
            policy == ShaderPolicy::ForceSpirV
        )
    );
    println!("{policy:?}: actual WGSL={wg} SPIR-V={sp}");
    Ok(result)
}
fn main() -> Result<(), Error> {
    assert_eq!(std::env::var("SDL_AUDIO_DRIVER").as_deref(), Ok("dummy"));
    let bytes = code("Engine-order-initialize");
    let kernel = ComputeKernel::parse(
        &bytes,
        "initialize",
        &layout(Stage::Compute, &[(Kind::WriteBuffer, 0, 16)]),
    )?;
    let sdl = pipit_sdl::graphics::GraphicsDevice::with_compute(&kernel, 4 << 20, |gpu| {
        run(gpu, Format::Msl)
    })?;
    scene::mixed_formats()?;
    let wg = alternate(ShaderPolicy::ForceWgsl)?;
    let sp = alternate(ShaderPolicy::ForceSpirV)?;
    compare(&sdl, &wg, "SDL/WGSL");
    compare(&sdl, &sp, "SDL/SPIR-V");
    compare(&wg, &sp, "WGSL/SPIR-V");
    Ok(())
}
