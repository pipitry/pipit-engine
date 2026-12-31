//! Legacy callbacks retain their concrete SDL frame and device lifetime.
use crate::{Frame as UiFrame, PhysicalSlot, gpu};
pub use gpu::Transfers;
use pipit_sdl::{Error, Receipt, graphics::*};

pub struct Submitter<'p>(gpu::Submitter<'p>);
impl<'p> Submitter<'p> {
    pub fn new(
        device: &mut GraphicsDevice<'_>,
        ui: &'p Program<'p>,
        patch: &'p Program<'p>,
        atlas_size: [u32; 2],
        capacity: u32,
    ) -> Result<Self, Error> {
        gpu::Submitter::new(device, ui, patch, atlas_size, capacity).map(Self)
    }
    pub fn release(self, device: &mut GraphicsDevice<'_>) -> Result<(), Error> {
        self.0.release(device)
    }
    pub fn submit<'id>(
        &mut self,
        device: &mut GraphicsDevice<'id>,
        frame: &UiFrame<'_>,
        target: GpuTextureId,
        load: LoadOp,
        mut image: impl FnMut(u32) -> Result<GpuTextureId, Error>,
        canvas: impl FnMut(&mut Frame<'_, 'id>, PhysicalSlot<'_>) -> Result<(), Error>,
    ) -> Result<(Receipt, Transfers), Error> {
        self.0.begin(device, frame)?;
        let mut transfers = Transfers::default();
        let result = device.frame(|cmd| {
            self.0.paint(
                cmd,
                frame,
                (target, load),
                &mut image,
                canvas,
                &mut transfers,
            )
        });
        self.0.finish(device, frame, result, transfers)
    }
}
