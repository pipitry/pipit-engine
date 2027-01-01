//! Ordered straight-alpha draws into an encoded RGBA8 UNORM color target.
//! The host loads trusted PSHD packages (see `tests/metal/host.rs`).
//! Keep one submitter per active UI. Submit at the render clock, not at the
//! input clock. GPU memory is fixed at construction, never grown during draw.
use crate::{Batch, Frame as UiFrame, PhysicalSlot, Texture, UiInstance};
use pipit_gpu::*;

mod resources;
use resources::Resources;

mod canvas;
mod revision;
pub use canvas::Canvas;
pub(crate) use revision::Revision;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Transfers {
    pub instance_bytes: usize,
    /// R8 payload, excluding up to three bytes of word padding.
    pub atlas_bytes: usize,
    pub atlas_rect: Option<Rect>,
}

impl Transfers {
    /// Actual scratch-buffer upload for a patch (full atlas uploads use a texture copy).
    pub fn packed_atlas_bytes(self) -> usize {
        self.atlas_bytes.next_multiple_of(4)
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct View {
    width: f32,
    height: f32,
    base: u32,
    reserved: u32,
}
const _: () = assert!(size_of::<View>() == 16 && std::mem::offset_of!(View, base) == 8);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Initialized,
    NeedsReinitialize,
}

pub struct Submitter<'p> {
    owner: DeviceId,
    gpu: Resources<'p>,
    last: Option<Revision>,
    storage: Storage,
    packed: Vec<u8>,
}

impl<'p> Submitter<'p> {
    /// `uiVertex/uiFragment` and `patchVertex/patchFragment` respectively.
    /// Device transfer capacity must cover both full storage buffers plus
    /// alignment. The atlas dimensions must match the emitter.
    pub fn new(
        device: &mut impl GpuDevice,
        ui: &'p Program<'p>,
        patch: &'p Program<'p>,
        atlas_size: [u32; 2],
        capacity: u32,
    ) -> Result<Self, Error> {
        let mut packed = Vec::new();
        let gpu = Resources::new(device, ui, patch, atlas_size, capacity, &mut packed)?;
        Ok(Self {
            owner: device.identity(),
            gpu,
            last: None,
            storage: Storage::Initialized,
            packed,
        })
    }

    /// Explicit early release. Otherwise device teardown releases all IDs.
    pub fn release(self, device: &mut impl GpuDevice) -> Result<(), Error> {
        self.owner.check(device)?;
        self.gpu.release(device)
    }

    /// `image` resolves the host's encoded, straight-alpha image IDs. `canvas`
    /// runs between passes, including consecutive or trailing slots. The target
    /// is initialized, so host passes must Load, respecting the slot scissor.
    /// A callback or submission failure does not advance the upload cursor.
    /// If `device.stats().recovery_required`, call `device.recover()` and
    /// restore host resources (including a fresh target or Clear) before retrying.
    pub fn submit<G: GpuDevice>(
        &mut self,
        device: &mut G,
        frame: &UiFrame<'_>,
        target: GpuTextureId,
        load: LoadOp,
        image: impl FnMut(u32) -> Result<GpuTextureId, Error>,
        canvas: impl FnMut(&mut dyn GpuFrame, PhysicalSlot<'_>) -> Result<(), Error>,
    ) -> Result<(Receipt, Transfers), Error> {
        self.submit_with(
            device,
            frame,
            target,
            load,
            image,
            &mut canvas::Callback(canvas),
        )
    }
    /// For applications needing the backend's branded frame type.
    pub fn submit_with<G: GpuDevice>(
        &mut self,
        device: &mut G,
        frame: &UiFrame<'_>,
        target: GpuTextureId,
        load: LoadOp,
        mut image: impl FnMut(u32) -> Result<GpuTextureId, Error>,
        canvas: &mut impl Canvas<G>,
    ) -> Result<(Receipt, Transfers), Error> {
        self.begin(device, frame)?;
        let mut transfers = Transfers::default();
        let result = device.frame(|cmd| {
            self.paint(
                cmd,
                frame,
                (target, load),
                &mut image,
                |cmd, slot| canvas.draw(cmd, slot),
                &mut transfers,
            )
        });
        self.finish(device, frame, result, transfers)
    }
    pub(crate) fn begin(
        &mut self,
        device: &mut impl GpuDevice,
        frame: &UiFrame<'_>,
    ) -> Result<(), Error> {
        self.owner.check(device)?;
        let size = frame.surface.physical;
        Rect::full(size).validate(size)?;
        if frame.atlas_size != self.gpu.size || frame.bytes().len() > self.gpu.capacity() {
            return Err(Error::Graphics(
                "UI atlas size or instance capacity mismatch",
            ));
        }

        if self.storage == Storage::NeedsReinitialize {
            // Restore scratch in a separate command so recovery fits the same
            // transfer budget as construction. Neither step commits the cursor
            // until the draw succeeds. Retry both even after ordinary cancellation.
            self.packed.clear();
            self.packed
                .resize(self.gpu.rows.range().capacity as usize, 0);
            let _ = device.frame(|cmd| cmd.write_buffer(self.gpu.rows, 0, &self.packed))?;
        }
        Ok(())
    }
    pub(crate) fn paint<F: GpuFrame>(
        &mut self,
        cmd: &mut F,
        frame: &UiFrame<'_>,
        (target, load): (GpuTextureId, LoadOp),
        image: &mut impl FnMut(u32) -> Result<GpuTextureId, Error>,
        mut canvas: impl FnMut(&mut F, PhysicalSlot<'_>) -> Result<(), Error>,
        transfers: &mut Transfers,
    ) -> Result<(), Error> {
        let size = frame.surface.physical;
        self.upload(cmd, frame, transfers)?;
        let mut targets = RenderTargets::new(target, load);
        targets.viewport = Some(Rect::full(size));
        let mut slots = frame.slot_breaks.iter().peekable();
        // DOM exports slots in paint order, including invisible ones.
        let mut canvases = frame.physical_slots();
        // An empty pass is only needed when there is no leading UI draw.
        if frame.batches.is_empty() || slots.peek().is_some_and(|s| s.before_batch == 0) {
            self.draw(cmd, targets, frame, None, self.gpu.atlas)?;
            targets.load = LoadOp::Load;
        }
        for index in 0..=frame.batches.len() {
            while let Some(entry) = slots.next_if(|s| s.before_batch == index) {
                let slot = canvases
                    .find(|s| s.slot.node == entry.node)
                    .ok_or(Error::Graphics("missing UI canvas slot"))?;
                if slot.scissor[2] != 0 && slot.scissor[3] != 0 {
                    canvas(cmd, slot)?;
                }
            }
            if let Some(batch) = frame.batches.get(index) {
                let texture = match batch.texture {
                    Texture::Image(key) => image(key)?,
                    _ => self.gpu.atlas,
                };
                self.draw(cmd, targets, frame, Some(batch), texture)?;
                targets.load = LoadOp::Load;
            }
        }
        if slots.next().is_some() {
            return Err(Error::Graphics("invalid UI canvas order"));
        }
        Ok(())
    }
    pub(crate) fn finish(
        &mut self,
        device: &impl GpuDevice,
        frame: &UiFrame<'_>,
        result: Result<Receipt, Error>,
        transfers: Transfers,
    ) -> Result<(Receipt, Transfers), Error> {
        let receipt = result.inspect_err(|_| {
            // A failed cancellation can return the original callback error.
            // The queue, not the error variant, tells us whether writes were lost.
            if device.stats().recovery_required {
                self.storage = Storage::NeedsReinitialize;
            }
        })?;
        self.storage = Storage::Initialized;
        self.last = Some(frame.revision);
        Ok((receipt, transfers))
    }

    fn draw(
        &self,
        cmd: &mut impl GpuFrame,
        targets: RenderTargets,
        frame: &UiFrame<'_>,
        batch: Option<&Batch>,
        texture: GpuTextureId,
    ) -> Result<(), Error> {
        let logical = frame.surface.logical;
        let mut view = View {
            width: logical.width,
            height: logical.height,
            base: 0,
            reserved: 0,
        };
        let mut draw = None;
        if let Some(batch) = batch {
            let [x, y, width, height] = batch.scissor;
            let range = &batch.instances;
            if range.is_empty() || range.end > frame.instances.len() {
                return Err(Error::Graphics("UI draw exceeds uploaded records"));
            }
            view.base = range.start as u32;
            draw = Some(DrawStream::procedural(
                6,
                range.len() as u32,
                Rect {
                    x,
                    y,
                    width,
                    height,
                },
            ));
        }
        let sampled = |slot, id: GpuTextureId| DrawBinding {
            slot,
            resource: Resource::Sampled {
                texture: id.key(),
                sampler: self.gpu.sampler.key(),
            },
        };
        let vertex = bindings(self.gpu.instances, bytemuck::bytes_of(&view));
        cmd.custom_pass(
            self.gpu.ui,
            targets,
            &CustomDrawPass {
                program: self.gpu.program,
                vertex: &vertex,
                fragment: &[sampled(0, texture), sampled(1, self.gpu.atlas)],
                blend: Blend::Straight,
                size: frame.surface.physical,
                draws: draw.as_slice(),
            },
        )
    }

    fn upload(
        &mut self,
        cmd: &mut impl GpuFrame,
        frame: &UiFrame<'_>,
        stats: &mut Transfers,
    ) -> Result<(), Error> {
        let restore = self.storage == Storage::NeedsReinitialize;
        if !restore && self.last == Some(frame.revision) {
            return Ok(());
        }
        let instances = if restore {
            self.packed.clear();
            self.packed.extend_from_slice(frame.bytes());
            self.packed.resize(self.gpu.capacity(), 0);
            &self.packed[..]
        } else {
            frame.bytes()
        };
        if !instances.is_empty() {
            cmd.write_buffer(self.gpu.instances, 0, instances)?;
            stats.instance_bytes = instances.len();
        }
        let incremental = !restore && self.last.is_some() && self.last == frame.delta_from;
        if !incremental {
            cmd.write_texture(self.gpu.atlas, frame.atlas_pixels)?;
            stats.atlas_bytes = frame.atlas_pixels.len();
            stats.atlas_rect = Some(Rect::full(frame.atlas_size));
        } else if let Some(upload) = frame.uploads().first() {
            let r = upload.rect();
            let patch = Rect {
                x: r.x,
                y: r.y,
                width: r.width,
                height: r.height,
            };
            patch.validate(self.gpu.size)?;
            self.packed.clear();
            for row in upload.rows() {
                self.packed.extend_from_slice(row);
            }
            stats.atlas_bytes = self.packed.len();
            stats.atlas_rect = Some(patch);
            self.packed.resize(stats.packed_atlas_bytes(), 0);
            cmd.write_buffer(self.gpu.rows, 0, &self.packed)?;
            let rect = [r.x, r.y, r.width, r.height];
            cmd.custom_pass(
                self.gpu.patch,
                RenderTargets::new(self.gpu.atlas, LoadOp::Load),
                &CustomDrawPass {
                    program: self.gpu.patch_program,
                    vertex: &[],
                    fragment: &bindings(self.gpu.rows, bytemuck::bytes_of(&rect)),
                    blend: Blend::Opaque,
                    size: self.gpu.size,
                    draws: &[DrawStream::procedural(3, 1, patch)],
                },
            )?;
        }
        Ok(())
    }
}

fn bindings(buffer: GpuBufferId, uniform: &[u8]) -> [DrawBinding<'_>; 2] {
    [
        DrawBinding {
            slot: 0,
            resource: Resource::ReadBuffer(buffer.range()),
        },
        DrawBinding {
            slot: 0,
            resource: Resource::Uniform(uniform),
        },
    ]
}
