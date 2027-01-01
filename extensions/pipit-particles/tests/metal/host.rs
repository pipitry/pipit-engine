#[path = "../support/fixture.rs"]
mod fixture;
use pipit_particles::{sdl::BallisticShaders, *};
use pipit_sdl::{Error, Resource, graphics::*};

use pipit_gpu::{GpuDevice, GpuFrame};
include!("motion.rs");

fn main() -> Result<(), Error> {
    let [vs, fs] =
        ["vertex", "fragment"].map(|s| std::fs::read(format!("ballistic_{s}.pshd")).unwrap());
    let shaders = BallisticShaders::parse(&vs, &fs)?;
    assert!(BallisticShaders::parse(&fs, &vs).is_err());
    let program = shaders.program();
    for format in [pshd::Format::SpirV, pshd::Format::Msl, pshd::Format::Dxil] {
        program.select(&[format])?;
    }
    GraphicsDevice::with(&program, 1 << 18, |gpu| {
        assert_eq!((gpu.driver(), gpu.format()), ("metal", pshd::Format::Msl));
        for local in [false, true] {
            motion(gpu, &program, local, |_, _| {})?;
        }
        Ok(())
    })
}
