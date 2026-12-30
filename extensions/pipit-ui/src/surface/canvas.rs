use super::{CameraTargetId, Rect, SurfaceId, UiSurface};
use crate::{Rasterizer, Surface, dom::CustomSlotId};

/// Transformed XYWH bounds relative to the camera, not the window. Preserve
/// the full destination for projection even when only part of it is visible.
#[derive(Clone, Debug, PartialEq)]
pub struct UiCanvasSlotGeometry {
    pub surface: SurfaceId,
    pub camera: CameraTargetId,
    pub slot_id: CustomSlotId,
    pub logical_rect: Rect,
    pub logical_clip: Option<Rect>,
    pub physical_rect: Rect,
    pub physical_clip: Option<Rect>,
    pub scale_factor: f32,
    pub z_layer: i32,
    pub surface_order: u32,
    pub paint_order: usize,
    pub visible: bool,
}

impl UiCanvasSlotGeometry {
    pub fn effective_logical_rect(&self) -> Rect {
        match self.logical_clip {
            Some(clip) => self.logical_rect.intersection(clip).unwrap_or_default(),
            None => self.logical_rect,
        }
    }

    pub fn is_effectively_visible(&self) -> bool {
        let [_, _, w, h] = self.effective_logical_rect().0;
        self.visible && w > 0. && h > 0.
    }
}

/// Live prefix is in (layer, order, surface, paint) order, including hidden
/// slots. Keep the tail to reuse string allocations across visibility changes.
#[derive(Default, Debug)]
pub struct UiCanvasSlots {
    storage: Vec<UiCanvasSlotGeometry>,
    len: usize,
}

impl UiCanvasSlots {
    pub(super) fn with_capacity(capacity: usize) -> Self {
        Self {
            storage: Vec::with_capacity(capacity),
            len: 0,
        }
    }

    pub(super) fn clear(&mut self) {
        self.len = 0;
    }

    pub(super) fn append<R: Rasterizer>(
        &mut self,
        id: SurfaceId,
        s: &UiSurface<R>,
        target: Surface,
    ) {
        for slot in s.document().canvas_slots() {
            let projected = target.project(slot);
            let mut name = self
                .storage
                .get_mut(self.len)
                .map(|old| std::mem::take(&mut old.slot_id.0))
                .unwrap_or_default();
            name.clone_from(&slot.slot_id.0);
            let geometry = UiCanvasSlotGeometry {
                surface: id,
                camera: s.camera,
                slot_id: CustomSlotId(name),
                logical_rect: slot.rect.into(),
                logical_clip: slot.clip_rect.map(Into::into),
                physical_rect: projected.rect,
                physical_clip: projected.clip_rect,
                scale_factor: target.logical.scale_factor,
                z_layer: s.z_layer,
                surface_order: s.surface_order,
                paint_order: slot.paint_order,
                visible: slot.visible && projected.scissor[2] > 0 && projected.scissor[3] > 0,
            };
            if self.len == self.storage.len() {
                self.storage.push(geometry);
            } else {
                self.storage[self.len] = geometry;
            }
            self.len += 1;
        }
    }

    pub fn all(&self) -> &[UiCanvasSlotGeometry] {
        &self.storage[..self.len]
    }

    pub fn iter(&self) -> std::slice::Iter<'_, UiCanvasSlotGeometry> {
        self.all().iter()
    }

    /// Topmost visible match. `None` means hide the scene target this frame.
    pub fn get(&self, slot_id: &str) -> Option<&UiCanvasSlotGeometry> {
        self.iter()
            .rev()
            .find(|s| s.slot_id.0 == slot_id && s.is_effectively_visible())
    }

    pub fn get_for_camera(
        &self,
        camera: CameraTargetId,
        slot_id: &str,
    ) -> Option<&UiCanvasSlotGeometry> {
        self.iter()
            .rev()
            .find(|s| s.camera == camera && s.slot_id.0 == slot_id && s.is_effectively_visible())
    }

    /// First mounted match on this surface, including hidden geometry.
    pub fn get_for_surface(
        &self,
        surface: SurfaceId,
        slot_id: &str,
    ) -> Option<&UiCanvasSlotGeometry> {
        self.iter()
            .find(|s| s.surface == surface && s.slot_id.0 == slot_id)
    }
}
