//! Compile the actual, non-static SDL session against generic client code.
#![cfg(all(feature = "gpu", feature = "window"))]

use pipit_gpu::*;
use pipit_sdl::graphics::{ClaimedWindow, GraphicsDevice};

trait Canvas<G: GpuDevice> {
    fn draw<'f, 'tx>(
        &mut self,
        frame: &mut G::Frame<'f, 'tx>,
        slot: &RenderTargets,
    ) -> Result<(), Error>
    where
        G: 'f;
}

struct Clear;
impl<G: GpuDevice> Canvas<G> for Clear {
    fn draw<'f, 'tx>(
        &mut self,
        frame: &mut G::Frame<'f, 'tx>,
        slot: &RenderTargets,
    ) -> Result<(), Error>
    where
        G: 'f,
    {
        frame.attachment_pass(*slot)
    }
}

fn offscreen<G: GpuDevice>(
    gpu: &mut G,
    canvas: &mut dyn Canvas<G>,
    slot: &RenderTargets,
) -> Result<GraphicsStats, Error> {
    let _ = gpu.frame(|f| canvas.draw(f, slot))?;
    Ok(gpu.stats())
}

fn alternate<G: PresentDevice>(
    gpu: &mut G,
    window: &mut G::Target<'_>,
    canvas: &mut dyn Canvas<G>,
    slot: &RenderTargets,
) -> Result<(), Error> {
    window.device_id().check(gpu)?;
    let before = offscreen(gpu, canvas, slot)?;
    gpu.frame_and_present(window, slot.color, |f| canvas.draw(f, slot))??;
    assert!(gpu.stats().submitted > before.submitted);
    offscreen(gpu, canvas, slot)?;
    Ok(())
}

#[test]
fn branded_device_allows_method_level_canvas_and_reborrow() {
    fn session<'id>(
        gpu: &mut GraphicsDevice<'id>,
        window: &mut ClaimedWindow<'_, 'id>,
        slot: &RenderTargets,
    ) -> Result<(), Error> {
        alternate(gpu, window, &mut Clear, slot)?;
        let _ = gpu.stats();
        Ok(())
    }
    let _ = session;
}
