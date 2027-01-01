//! Invariant device brands are minted inside a callback. Even two devices
//! created on the same thread with identical programs are not interchangeable.
mod custom;
mod dispatch;
mod pass;
#[cfg(feature = "window")]
mod present;
mod table;
#[cfg(test)]
mod tests;
mod traits;
mod transfer;

use super::NativeBackend;
use crate::graphics::{ComputePipelineId, GpuBufferId, GpuTextureId, WriteTextureFormat};
pub use pass::{Draw, Input, RenderPass};
use pipit_gpu::{DeviceIdentity, DeviceToken, check_uniforms};
#[cfg(feature = "window")]
pub use present::ClaimedWindow;
pub use transfer::Frame;

use super::{Device, Owned, ffi, flag, shader_code};
use crate::graphics::{
    AddressMode, Attribute, Blend, BufferKind, DepthTest, Filter, GraphicsStats, PipelineDesc,
    Program, SampleCount, TextureDesc, TextureFormat, TextureKind, TextureUsage,
    queue::Queue,
    state::{Image, Stream},
};
use crate::{ComputeKernel, Error, FORMATS, Format, Kind, Layout, Payload, Stage};
use std::marker::PhantomData;

/// SDL session identity. Convert to [pipit_gpu::DeviceId] for generic checks.
#[derive(Clone)]
pub struct DeviceId(pipit_gpu::DeviceId);

impl DeviceId {
    pub fn check(&self, gpu: &GraphicsDevice<'_>) -> Result<(), Error> {
        self.0.check(gpu)
    }
}
impl From<pipit_gpu::DeviceId> for DeviceId {
    fn from(id: pipit_gpu::DeviceId) -> Self {
        Self(id)
    }
}
impl From<DeviceId> for pipit_gpu::DeviceId {
    fn from(id: DeviceId) -> Self {
        id.0
    }
}
impl std::ops::Deref for DeviceId {
    type Target = pipit_gpu::DeviceId;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

type Brand<'id> = PhantomData<fn(&'id ()) -> &'id ()>;

/// The callback owns the entire device session, not just one frame.
///
/// ```compile_fail
/// use pipit_sdl::graphics::*;
/// fn escape(program: &Program<'_>) {
///     let _ = GraphicsDevice::with(program, 1024, |d| d.texture([1,1], TextureKind::Color));
/// }
/// ```
/// ```compile_fail
/// use pipit_sdl::{Error, graphics::*};
/// fn mix<'a,'b>(a: &mut GraphicsDevice<'a>, foreign: &Texture2D<'b>) -> Result<(), Error> {
///     a.read_pixels(foreign, &mut [0;4])
/// }
/// ```
///
/// The generic entry point mints a separate brand even for identical device types.
/// ```compile_fail,E0521
/// use pipit_gpu::{Error, GpuDevice};
/// use pipit_sdl::graphics::GraphicsDevice;
/// fn exchange<'id>(a: &mut GraphicsDevice<'id>, b: &mut GraphicsDevice<'id>) -> Result<(), Error> {
///     let _ = GpuDevice::frame(a, |fa| {
///         let _ = GpuDevice::frame(b, |fb| { std::mem::swap(fa, fb); Ok(()) })?;
///         Ok(())
///     })?;
///     Ok(())
/// }
/// ```
///
/// ```compile_fail,E0521
/// use pipit_gpu::{Error, GpuDevice};
/// use pipit_sdl::graphics::GraphicsDevice;
/// fn escape(d: &mut GraphicsDevice<'_>) -> Result<(), Error> {
///     let mut saved = None;
///     let _ = GpuDevice::frame(d, |f| { saved = Some(f); Ok(()) })?;
///     drop(saved);
///     Ok(())
/// }
/// ```
pub struct GraphicsDevice<'id> {
    queue: Queue<NativeBackend>,
    token: DeviceToken,
    resources: table::Resources<'id>,
    format: Format,
    driver: String,
    brand: Brand<'id>,
}

pub struct GraphicsPipeline<'id> {
    handle: Owned<ffi::GraphicsPipeline>,
    layouts: [Layout; 2],
    stride: u32,
    _brand: Brand<'id>,
}

/// Non-cloneable, one writer per operation. Reading the same attachment in
/// a pass would require a second borrow, even before binding validation.
///
/// ```compile_fail,E0502
/// use pipit_sdl::{Error, graphics::*};
/// fn feedback<'d>(f: &mut Frame<'_, 'd>, t: &mut Texture2D<'d>) -> Result<(),Error> {
///     f.pass(t, LoadOp::Load, |_| { let _ = Input::ReadTexture(t); Ok(()) })
/// }
/// ```
/// ```compile_fail,E0382
/// use pipit_sdl::graphics::*;
/// fn duplicate(t: Texture2D<'_>) { let a = t; let b = t; }
/// ```
pub struct Texture2D<'id> {
    handle: Owned<ffi::Texture>,
    image: Image,
    _brand: Brand<'id>,
}

impl Texture2D<'_> {
    pub fn size(&self) -> [u32; 2] {
        self.image.size
    }
    pub fn kind(&self) -> TextureKind {
        self.image.kind
    }
    /// The previous color can be loaded and blended over.
    pub fn blend_ready(&self) -> bool {
        self.image.blend_ready()
    }
    /// Defined and usable with a sampler outside a write pass.
    pub fn sample_ready(&self) -> bool {
        self.image.sample_ready()
    }
}

pub struct Sampler<'id> {
    handle: Owned<ffi::Sampler>,
    _brand: Brand<'id>,
}

pub struct Buffer<'id> {
    handle: Owned<ffi::Buffer>,
    stream: Stream,
    _brand: Brand<'id>,
}

impl GraphicsDevice<'_> {
    /// Advertise only formats present in both stages of the bootstrap program.
    pub fn with<R>(
        program: &Program<'_>,
        transfer_bytes: u32,
        run: impl for<'id> FnOnce(&mut GraphicsDevice<'id>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        Self::with_transfer_limits(program, transfer_bytes, transfer_bytes, run)
    }

    /// Keep at most two reusable sets of `baseline` bytes. Larger frames use
    /// fence-owned staging, up to `max_bytes` including 512-byte slice alignment.
    /// Both limits also apply to synchronous downloads, not readback slots.
    pub fn with_transfer_limits<R>(
        program: &Program<'_>,
        baseline: u32,
        max_bytes: u32,
        run: impl for<'id> FnOnce(&mut GraphicsDevice<'id>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        program.select(&FORMATS)?;
        Self::open(baseline, max_bytes, |f| program.select(&[f]).is_ok(), run)
    }

    /// Start a session from compute payloads without a placeholder graphics program.
    pub fn with_compute<R>(
        kernel: &ComputeKernel<'_>,
        transfer_bytes: u32,
        run: impl for<'id> FnOnce(&mut GraphicsDevice<'id>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        Self::open(
            transfer_bytes,
            transfer_bytes,
            |f| kernel.select(&[f]).is_ok(),
            run,
        )
    }

    fn open<R>(
        baseline: u32,
        max_bytes: u32,
        available: impl Fn(Format) -> bool,
        run: impl for<'id> FnOnce(&mut GraphicsDevice<'id>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let mask = FORMATS
            .into_iter()
            .filter(|&f| available(f))
            .fold(0, |mask, f| mask | flag(f));
        let device = Device::open(mask)?;
        let driver = device.driver()?;
        // SAFETY: live device; do not choose a backend outside the advertised set.
        let supported = unsafe { ffi::SDL_GetGPUShaderFormats(device.raw()) };
        let format = FORMATS
            .into_iter()
            .find(|&f| mask & supported & flag(f) != 0)
            .ok_or(Error::Shader("no compatible GPU shader format"))?;
        run(&mut GraphicsDevice {
            queue: Queue::new(NativeBackend(device), baseline, max_bytes)?,
            token: DeviceToken::default(),
            resources: table::Resources::default(),
            format,
            driver,
            brand: PhantomData,
        })
    }

    pub fn format(&self) -> Format {
        self.format
    }
    pub fn formats(&self) -> &[Format] {
        std::slice::from_ref(&self.format)
    }
    pub fn driver(&self) -> &str {
        &self.driver
    }
    pub fn identity(&self) -> DeviceId {
        DeviceIdentity::identity(self).into()
    }
    /// Pad without changing whether a slice fits the baseline or frame limit.
    pub fn padded_upload(&self, bytes: u32) -> Result<u32, Error> {
        self.queue.padded_upload(bytes)
    }
    pub fn stats(&self) -> GraphicsStats {
        self.queue.stats()
    }
    pub fn recover(&mut self) -> Result<(), Error> {
        self.queue.recover()
    }
}

impl<'id> GraphicsDevice<'id> {
    pub fn texture(&self, size: [u32; 2], kind: TextureKind) -> Result<Texture2D<'id>, Error> {
        let image = Image::new(size, kind)?;
        let handle = self.create_texture(TextureDesc {
            size,
            format: if kind == TextureKind::R8 {
                TextureFormat::R8Unorm
            } else {
                TextureFormat::Rgba8Unorm
            },
            usage: match kind {
                TextureKind::Color => TextureUsage::Color,
                TextureKind::Storage => TextureUsage::Storage,
                _ => TextureUsage::Sampled,
            },
            samples: SampleCount::One,
        })?;
        Ok(Texture2D {
            handle,
            image,
            _brand: self.brand,
        })
    }

    /// Query format, usage and sample support without allocating a texture.
    pub fn supports_texture(&self, desc: TextureDesc) -> bool {
        // SAFETY: live device, validated repr(C) descriptor borrowed only for this call.
        desc.validate().is_ok()
            && unsafe { ffi::pipit_supports_texture(self.queue.backend.raw(), &desc) }
    }

    fn create_texture(&self, desc: TextureDesc) -> Result<Owned<ffi::Texture>, Error> {
        desc.validate()?;
        let d = &self.queue.backend;
        // SAFETY: bounded nonzero extent, validated mip usage, matched device/release.
        unsafe {
            d.own(
                ffi::pipit_texture(d.raw(), &desc),
                ffi::SDL_ReleaseGPUTexture,
                "create 2D texture",
            )
        }
    }

    pub fn sampler(&self, filter: Filter) -> Result<Sampler<'id>, Error> {
        self.addressed_sampler(filter, AddressMode::ClampToEdge)
    }

    pub fn addressed_sampler(
        &self,
        filter: Filter,
        address: AddressMode,
    ) -> Result<Sampler<'id>, Error> {
        let d = &self.queue.backend;
        // SAFETY: new sampler retained on its creating device.
        let handle = unsafe {
            d.own(
                ffi::pipit_sampler(
                    d.raw(),
                    filter == Filter::Linear,
                    address == AddressMode::Repeat,
                ),
                ffi::SDL_ReleaseGPUSampler,
                "create sampler",
            )?
        };
        Ok(Sampler {
            handle,
            _brand: self.brand,
        })
    }

    pub fn buffer(&self, kind: BufferKind, bytes: u32) -> Result<Buffer<'id>, Error> {
        self.create_buffer(Stream::new(kind, bytes)?)
    }

    fn create_buffer(&self, stream: Stream) -> Result<Buffer<'id>, Error> {
        let d = &self.queue.backend;
        // SAFETY: validated size and usage, one matching release.
        let handle = unsafe {
            d.own(
                ffi::pipit_stream(d.raw(), stream.bytes, stream.kind as u32),
                ffi::SDL_ReleaseGPUBuffer,
                "create graphics buffer",
            )?
        };
        Ok(Buffer {
            handle,
            stream,
            _brand: self.brand,
        })
    }

    fn shader(&self, payload: Payload<'_>, layout: &Layout) -> Result<Owned<ffi::Shader>, Error> {
        let counts = [
            Kind::Sampler,
            Kind::ReadTexture,
            Kind::ReadBuffer,
            Kind::Uniform,
        ]
        .map(|k| layout.count(k));
        check_uniforms(layout)?;
        let d = &self.queue.backend;
        // SAFETY: validated program; code, entry and four counts are borrowed
        // synchronously and SDL copies the shader data before returning.
        shader_code(payload, |code, entry| unsafe {
            d.own(
                ffi::pipit_stage(
                    d.raw(),
                    flag(payload.format),
                    code,
                    payload.code.len(),
                    entry,
                    layout.stage() == Stage::Vertex,
                    counts.as_ptr(),
                ),
                ffi::SDL_ReleaseGPUShader,
                "create graphics shader",
            )
        })
    }

    /// Triangle lists with a single RGBA8 color output. An empty vertex layout
    /// allows procedural geometry from vertex ID and/or storage buffers.
    pub fn pipeline(
        &self,
        program: &Program<'_>,
        attributes: &[Attribute],
        blend: Blend,
    ) -> Result<GraphicsPipeline<'id>, Error> {
        self.create_graphics(
            program,
            PipelineDesc {
                vertex: attributes,
                blend,
                ..Default::default()
            },
        )
    }

    fn create_graphics(
        &self,
        program: &Program<'_>,
        desc: PipelineDesc<'_>,
    ) -> Result<GraphicsPipeline<'id>, Error> {
        let stride = Attribute::stride(desc.vertex)?;
        Attribute::stride(desc.instance)?;
        if desc.vertex.len() + desc.instance.len() > 16 {
            return Err(Error::Graphics("too many vertex attributes"));
        }
        TextureDesc {
            size: [1; 2],
            format: desc.color,
            usage: TextureUsage::Color,
            samples: desc.samples,
        }
        .validate()?;
        let state = ffi::Raster {
            blend: desc.blend,
            color: desc.color,
            samples: desc.samples,
            depth: match desc.depth {
                DepthTest::Disabled => 0,
                DepthTest::GreaterEqual { depth_write } => 1 + u32::from(depth_write),
            },
            vertex_count: desc.vertex.len() as u32,
            instance_count: desc.instance.len() as u32,
            vertex: desc.vertex.as_ptr(),
            instance: desc.instance.as_ptr(),
        };
        let [v, f] = program.select(&[self.format])?;
        let vertex = self.shader(v, program.vertex.layout)?;
        let fragment = self.shader(f, program.fragment.layout)?;
        let d = &self.queue.backend;
        // SAFETY: both stages alive through creation. Attribute is repr(u32);
        // SDL consumes the descriptions before returning the owned pipeline.
        let handle = unsafe {
            d.own(
                ffi::pipit_graphics(d.raw(), vertex.raw(), fragment.raw(), &state),
                ffi::SDL_ReleaseGPUGraphicsPipeline,
                "create graphics pipeline",
            )?
        };
        Ok(GraphicsPipeline {
            handle,
            layouts: [
                program.vertex.layout.clone(),
                program.fragment.layout.clone(),
            ],
            stride,
            _brand: self.brand,
        })
    }
}
