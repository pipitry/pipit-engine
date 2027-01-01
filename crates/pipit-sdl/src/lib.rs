#![doc = include_str!("../README.md")]

mod allocation_probe;
pub mod audio;
pub use pipit_gpu::Error;
pub use pipit_gpu::{BufferRange, ComputeBinding, ComputeDispatch, ComputeKernel, Resource};
pub mod graphics;
pub mod platform;
#[cfg(any(feature = "gpu", feature = "audio", feature = "window"))]
mod sdl;
pub mod window;

#[cfg(feature = "gpu")]
use pipit_pshd::Stage;
use pipit_pshd::{Binding, Format, Kind, Layout, Payload};

#[cfg(feature = "gpu")]
mod native;
#[cfg(any(feature = "gpu", test))]
mod ring;

#[cfg(feature = "gpu")]
pub use native::Offscreen;
#[cfg(any(feature = "gpu", test))]
pub use pipit_gpu::Receipt;
#[cfg(any(feature = "gpu", test))]
pub use ring::Stats;

/// One input and one output float4 per invocation, in X order.
pub type Element = [f32; 4];

/// A trusted offline package matched against the pipeline author's independent ABI.
#[derive(Debug)]
pub struct Kernel<'a>(ComputeKernel<'a>);

const FORMATS: [Format; 3] = [Format::SpirV, Format::Msl, Format::Dxil];

impl<'a> Kernel<'a> {
    /// Requires exactly two storage buffers, and 1..=128 threads on the X axis.
    pub fn parse(bytes: &'a [u8], entry: &'a str, expected: &'a Layout) -> Result<Self, Error> {
        let kernel = ComputeKernel::parse(bytes, entry, expected)?;
        kernel.select(&FORMATS)?;
        let storage = [Kind::ReadBuffer, Kind::WriteBuffer].map(|kind| Binding {
            kind,
            slot: 0,
            bytes: size_of::<Element>() as u32,
        });
        if !matches!(expected.workgroup(), [1..=128, 1, 1]) || expected.bindings() != storage {
            return Err(Error::Shader("unsupported offscreen compute layout"));
        }
        Ok(Self(kernel))
    }

    /// Checks format availability without creating a device.
    pub fn select(&self, supported: &[Format]) -> Result<Payload<'a>, Error> {
        supported
            .iter()
            .filter(|f| FORMATS.contains(f))
            .find_map(|f| self.0.select(std::slice::from_ref(f)).ok())
            .ok_or(Error::Shader("no compatible GPU shader format"))
    }
}
