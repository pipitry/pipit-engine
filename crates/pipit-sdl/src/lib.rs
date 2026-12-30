#![doc = include_str!("../README.md")]

mod allocation_probe;
pub mod audio;
mod compute;
pub use compute::{BufferRange, ComputeBinding, ComputeDispatch, ComputeKernel, Resource};
pub mod graphics;
pub mod platform;
#[cfg(any(feature = "gpu", feature = "audio", feature = "window"))]
mod sdl;
pub mod window;

use pipit_pshd::{Binding, Format, Kind, Layout, Payload, Shader, Stage};

#[cfg(feature = "gpu")]
mod native;
#[cfg(any(feature = "gpu", test))]
mod ring;

#[cfg(feature = "gpu")]
pub use native::Offscreen;
#[cfg(any(feature = "gpu", test))]
pub use ring::{Receipt, Stats};

/// One input and one output float4 per invocation, in X order.
pub type Element = [f32; 4];

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Shader(&'static str),
    Graphics(&'static str),
    InvalidLimits,
    InvalidDispatch,
    Full,
    RecoveryRequired,
    Driver {
        operation: &'static str,
        detail: String,
    },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Shader(reason) | Self::Graphics(reason) => f.write_str(reason),
            Self::InvalidLimits => f.write_str("invalid ring depth or buffer capacity"),
            Self::InvalidDispatch => f.write_str("expected whole workgroups within capacity"),
            Self::Full => f.write_str("read an outstanding frame before submitting again"),
            Self::RecoveryRequired => f.write_str("recover the device before submitting again"),
            Self::Driver { operation, detail } => write!(f, "{operation}: {detail}"),
        }
    }
}

impl std::error::Error for Error {}

/// A trusted offline package matched against the pipeline author's independent ABI.
#[derive(Debug)]
pub struct Kernel<'a>(ComputeKernel<'a>);

const FORMATS: [Format; 3] = [Format::SpirV, Format::Msl, Format::Dxil];

impl<'a> Kernel<'a> {
    /// Requires exactly two storage buffers, and 1..=128 threads on the X axis.
    pub fn parse(bytes: &'a [u8], entry: &'a str, expected: &'a Layout) -> Result<Self, Error> {
        let kernel = ComputeKernel::parse(bytes, entry, expected)?;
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
        self.0.select(supported)
    }
}
