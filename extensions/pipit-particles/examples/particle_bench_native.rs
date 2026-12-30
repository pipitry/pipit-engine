//! `forge run --release -p pipit-particles --features sdl --example particle_bench_native -- PSHD_DIR FILE.pfx ...`
//! Uses the same particle_{vertex,fragment}.pshd packages as particle_metal.
//! Time CPU evaluation, batching, upload, drawing and the final GPU fence (no readback).
use pipit_particles::{
    sdl::{Renderer, Shaders, View},
    *,
};
use pipit_sdl::{Error, graphics::*};
use std::{env, fs, path::PathBuf, sync::Arc, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut paths = env::args_os().skip(1).map(PathBuf::from).peekable();
    let dir = paths
        .next()
        .filter(|_| paths.peek().is_some())
        .ok_or("expected PSHD_DIR FILE.pfx ...")?;
    let vertex = fs::read(dir.join("particle_vertex.pshd"))?;
    let fragment = fs::read(dir.join("particle_fragment.pshd"))?;
    let shaders = Shaders::parse(&vertex, &fragment)?;
    for path in paths {
        let effect = Arc::new(ParticleEffect::from_bytes(&fs::read(&path)?)?);
        let capacity: usize = effect
            .description()
            .emitters
            .iter()
            .map(|e| e.capacity as usize)
            .sum();
        let upload = effect.textures().iter().map(|t| t.rgba.len()).fold(
            (capacity * size_of::<ParticleGpuInstance>()).max(1 << 18),
            usize::max,
        );
        println!("{}: 512x512 completed SDL frames", path.display());
        GraphicsDevice::with(&shaders.program(), upload.try_into()?, |gpu| {
            let size = [512; 2];
            let color = gpu.gpu_texture(TextureDesc {
                size,
                usage: TextureUsage::Color,
                format: TextureFormat::Rgba8Unorm,
                samples: SampleCount::One,
            })?;
            let view = View {
                targets: RenderTargets::new(color, LoadOp::Clear([0.; 4])),
                size,
                world_to_clip: [1. / 3., 1. / 3., 0., 0.],
            };
            shaders.with_renderer(gpu, effect.textures(), capacity, |gpu, renderer| {
                for count in [1, 4, 8, 16, 32] {
                    measure(gpu, renderer, view, &effect, count)?;
                }
                Ok(())
            })?;
            gpu.release_texture(color)
        })?;
    }
    Ok(())
}

fn measure(
    gpu: &mut GraphicsDevice<'_>,
    renderer: &mut Renderer<'_>,
    view: View,
    effect: &Arc<ParticleEffect>,
    count: usize,
) -> Result<(), Error> {
    let desc = effect.description();
    let mut streams = (0..count)
        .map(|index| {
            let sim = Simulation::new(
                effect.clone(),
                42 + index as u64,
                vec![0.25; desc.sample_count()],
                [0.; 2],
            )?;
            ParticleBatchEmitter::new(sim, ParticleClockId::Preview, 1_000_000)
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| Error::Graphics("invalid cohort"))?;
    let mut samples = [0.; 90];
    let mut frame = |dt| {
        let clocks = ParticleClocks {
            preview_dt: dt,
            ..Default::default()
        };
        let mut work = Work::default();
        let mut pass = view;
        for stream in &mut streams {
            let draw = stream
                .emit_instances(&clocks, [0.; 2])
                .map_err(|_| Error::Graphics("particle tick"))?;
            if !draw.instances.is_empty() {
                let _ = renderer.submit(gpu, &draw, pass)?;
                work.frames = 1;
                work.submits += 1;
                work.instances += draw.instances.len();
                pass.targets.load = LoadOp::Load;
            }
        }
        gpu.completed(true).map(|_| work)
    };
    let continuous = desc.duration == 0.;
    for _ in 0..120 {
        frame(if continuous { 1. / 60. } else { 0. })?;
    }
    let step = if continuous {
        1. / 60.
    } else {
        desc.duration as f32 / 180.
    };
    let mut total = Work::default();
    for sample in &mut samples {
        let start = Instant::now();
        let work = frame(step)?;
        *sample = start.elapsed().as_secs_f64() * 1000.;
        total.frames += work.frames;
        total.submits += work.submits;
        total.instances += work.instances;
    }
    total.validate()?;
    if streams
        .iter()
        .any(|s| s.simulation().state != InstanceState::Playing)
    {
        return Err(Error::Graphics("timed cohort expired"));
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "streams={count} nonempty_frames={}/{} submits={} instances={} completed_frame_ms p50={:.3} p95={:.3} p99={:.3}",
        total.frames,
        samples.len(),
        total.submits,
        total.instances,
        samples[45],
        samples[85],
        samples[89]
    );
    Ok(())
}

#[derive(Default)]
struct Work {
    frames: usize,
    submits: usize,
    instances: usize,
}
impl Work {
    fn validate(&self) -> Result<(), Error> {
        if self.frames == 0 || self.submits == 0 || self.instances == 0 {
            return Err(Error::Graphics("no particle draws during timed window"));
        }
        Ok(())
    }
}
#[test]
fn empty_window_has_no_score() {
    assert!(Work::default().validate().is_err());
    let busy = Work {
        frames: 1,
        submits: 2,
        instances: 3,
    };
    assert_eq!((busy.frames, busy.submits, busy.instances), (1, 2, 3));
    assert!(busy.validate().is_ok());
}
