use super::*;

/// The transaction lifetime is fresh for every callback; the device can be borrowed again after submit.
pub trait Canvas<G: GpuDevice> {
    fn draw<'f, 'tx>(
        &mut self,
        frame: &mut G::Frame<'f, 'tx>,
        slot: PhysicalSlot<'_>,
    ) -> Result<(), Error>
    where
        G: 'f;
}

pub(super) struct Callback<F>(pub F);
impl<G: GpuDevice, F> Canvas<G> for Callback<F>
where
    F: FnMut(&mut dyn GpuFrame, PhysicalSlot<'_>) -> Result<(), Error>,
{
    fn draw<'f, 'tx>(
        &mut self,
        frame: &mut G::Frame<'f, 'tx>,
        slot: PhysicalSlot<'_>,
    ) -> Result<(), Error>
    where
        G: 'f,
    {
        (self.0)(frame, slot)
    }
}
