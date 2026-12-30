use super::{CameraTargetId, SurfaceId, UiCanvasSlotGeometry, UiCanvasSlots, UiStack};
use crate::{Error, Frame, PhysicalSlot, Rasterizer};

/// Exclusive borrow freezes layer order, layout, glyph UVs and slot geometry
/// together. Dropping before drawing consumes no upload and leaves work pending.
pub struct PreparedStack<'a, R> {
    stack: &'a mut UiStack<R>,
}

/// One camera-local draw, suitable for passing `&draw.frame` to the SDL
/// submitter. Use `origin` when compositing the camera target into the window.
pub struct SurfaceFrame<'a> {
    /// Exactly one enabled, drawable layer in the frozen stack.
    pub sole_layer: bool,
    pub surface: SurfaceId,
    pub camera: CameraTargetId,
    pub origin: [u32; 2],
    pub frame: Frame<'a>,
    pub slots: &'a [UiCanvasSlotGeometry],
}

impl SurfaceFrame<'_> {
    /// Resolve an SDL canvas callback by paint index, not by a potentially
    /// duplicated author name. Hidden slots still occupy their original index.
    pub fn geometry(&self, physical: PhysicalSlot<'_>) -> Option<&UiCanvasSlotGeometry> {
        let index = physical.slot.paint_order;
        if !std::ptr::eq(self.frame.canvas_slots.get(index)?, physical.slot) {
            return None;
        }
        self.slots.get(index)
    }
}

impl<R: Rasterizer> UiStack<R> {
    /// Recheck mutations made by action handlers. No slot or partial frame
    /// escapes if a later surface fails, and earlier atlas writes stay pending.
    pub fn prepare_frame(&mut self) -> Result<PreparedStack<'_, R>, Error> {
        // Reuse advance's binding check only while no mutable surface borrow,
        // insertion or removal has been possible since that check.
        if !self.synchronized {
            self.synchronize()?;
        }
        for &id in &self.order {
            let surface = &mut self.surfaces[id].surface;
            if surface.active() {
                surface.runtime.build()?;
            }
        }
        self.slots.clear();
        for &id in &self.order {
            let s = &self.surfaces[id].surface;
            if let Some(target) = s.viewport.filter(|_| s.enabled) {
                self.slots.append(id, s, target);
            }
        }
        Ok(PreparedStack { stack: self })
    }
}

impl<R: Rasterizer> PreparedStack<'_, R> {
    /// Read before propagating scene visibility, including on the first frame.
    pub fn slots(&self) -> &UiCanvasSlots {
        &self.stack.slots
    }

    /// Visit bottom to top, uploading before drawing each frame's batches.
    /// On failed submission the next draw must restore missed uploads from
    /// `atlas_pixels` (the SDL submitter handles this via frame revisions).
    pub fn draw<E>(
        self,
        mut submit: impl FnMut(SurfaceFrame<'_>) -> Result<(), E>,
    ) -> Result<(), E> {
        let sole_layer = self
            .stack
            .order
            .iter()
            .filter(|&&id| self.stack.surfaces[id].surface.active())
            .take(2)
            .count()
            == 1;
        let mut slots = self.stack.slots.all();
        self.stack.composition_dirty = true;
        for &id in &self.stack.order {
            let entry = &mut self.stack.surfaces[id];
            let s = &mut entry.surface;
            if s.active() {
                let frame = s.runtime.take_frame();
                let (current, rest) = slots.split_at(frame.canvas_slots.len());
                slots = rest;
                submit(SurfaceFrame {
                    sole_layer,
                    surface: id,
                    camera: s.camera,
                    origin: s.origin,
                    frame,
                    slots: current,
                })?;
            }
            s.drawn_layer = s.layer();
            entry.host.presented = s.drawn_layer.is_some();
        }
        self.stack.composition_dirty = false;
        Ok(())
    }
}
