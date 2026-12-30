use super::{
    CameraTargetId, Document, Error, FaceId, FontBook, Image, Rasterizer, Rect, SafeAreaInsets,
    UiSurface,
};
use std::ops::Deref;

/// Exclusive in-place edits to a mounted [`UiSurface`]. Read through `Deref`;
/// deliberately no `DerefMut`, which would allow replacing the entire surface.
pub struct SurfaceMut<'a, R>(pub(super) &'a mut UiSurface<R>);

impl<R> Deref for SurfaceMut<'_, R> {
    type Target = UiSurface<R>;

    fn deref(&self) -> &Self::Target {
        self.0
    }
}

impl<R: Rasterizer> SurfaceMut<'_, R> {
    pub fn set_camera(&mut self, camera: CameraTargetId) {
        self.0.set_camera(camera);
    }

    pub fn set_z_layer(&mut self, z: i32) {
        self.0.z_layer = z;
    }

    pub fn set_surface_order(&mut self, order: u32) {
        self.0.surface_order = order;
    }

    pub fn set_accepts_keyboard(&mut self, accepts: bool) {
        self.0.accepts_keyboard = accepts;
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.0.set_enabled(enabled);
    }

    pub fn set_accepts_input(&mut self, accepts: bool) {
        self.0.set_accepts_input(accepts);
    }

    pub fn set_viewport(
        &mut self,
        origin: [u32; 2],
        pixels: [u32; 2],
        dpi: f32,
        ui_scale: f32,
    ) -> Result<(), Error> {
        self.0.set_viewport(origin, pixels, dpi, ui_scale)
    }

    pub fn set_viewport_with_metrics(
        &mut self,
        origin: [u32; 2],
        pixels: [u32; 2],
        dpi: f32,
        ui_scale: f32,
        rem_px: f32,
        safe_area: SafeAreaInsets,
    ) -> Result<(), Error> {
        self.0
            .set_viewport_with_metrics(origin, pixels, dpi, ui_scale, rem_px, safe_area)
    }

    /// Replacing the tree retires its old input and presentation binding at
    /// the next tick or frame preparation. Ordinary edits keep the binding.
    pub fn document_mut(&mut self) -> &mut Document {
        self.0.document_mut()
    }

    pub fn register_image(&mut self, src: &str, image: Image, rect: Option<Rect>) {
        self.0.register_image(src, image, rect);
    }

    pub fn register_font(
        &mut self,
        family: &str,
        weight: u16,
        faces: &[FaceId],
        digits: Option<FaceId>,
    ) -> Result<(), Error> {
        self.0.register_font(family, weight, faces, digits)
    }

    pub fn replace_fonts(&mut self, book: FontBook<R>) {
        self.0.replace_fonts(book);
    }

    #[cfg(feature = "hot-reload")]
    pub fn take_hot_reload_error(&mut self) -> Option<String> {
        self.0.last_hot_reload_error.take()
    }
}
