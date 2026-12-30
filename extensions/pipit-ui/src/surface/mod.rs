//! One window per stack. Configure cameras and viewports, call [`UiStack::advance`]
//! for each ordered input tick, then consume actions and edit documents. On the
//! render clock call [`UiStack::prepare_frame`], synchronize scene visibility
//! from [`PreparedStack::slots`] and draw bottom to top with [`PreparedStack::draw`].
//! Finally call [`UiStack::clear_frame_events`], including on skipped frames.

mod canvas;
mod input;
mod mounted;
mod prepare;

pub use crate::Bounds as Rect;
pub use crate::frame::{ImageId, UiSurfaceImage};
pub use canvas::{UiCanvasSlotGeometry, UiCanvasSlots};
pub use input::{MouseAction, SurfaceInput, TouchPhase, WheelDelta};
pub use mounted::SurfaceMut;
pub use prepare::{PreparedStack, SurfaceFrame};

use crate::{
    Error, FontBook, Image, Rasterizer, Surface, UiRuntime,
    dom::{Document, FrameState, SafeAreaInsets, UiInputEvent, Viewport},
    text::FaceId,
};
use input::Capture;
use slotmap::{SlotMap, new_key_type};

new_key_type! {
    /// Generational key local to one stack. Removing a surface retires its key.
    pub struct SurfaceId;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CameraTargetId(pub u64);

#[derive(Clone, Copy, PartialEq)]
struct Layer {
    camera: CameraTargetId,
    z: i32,
    order: u32,
    origin: [u32; 2],
}

/// Retained UI hosted on a camera-local render target. Changes to the input
/// gates go through setters so even a disable/re-enable between ticks cancels.
pub struct UiSurface<R> {
    host_token: u64,
    runtime: UiRuntime<R>,
    camera: CameraTargetId,
    pub z_layer: i32,
    pub surface_order: u32,
    enabled: bool,
    accepts_input: bool,
    pub accepts_keyboard: bool,
    viewport: Option<Surface>,
    origin: [u32; 2],
    cancelled: bool,
    // Local change detector for needs_redraw(), not ownership of window pixels.
    drawn_layer: Option<Layer>,
    #[cfg(feature = "hot-reload")]
    last_poll: u64,
    #[cfg(feature = "hot-reload")]
    pub last_hot_reload_error: Option<String>,
}

impl<R: Rasterizer> UiSurface<R> {
    pub fn new(camera: CameraTargetId, runtime: UiRuntime<R>) -> Self {
        let mut surface = Self {
            host_token: 0,
            runtime,
            camera,
            z_layer: 0,
            surface_order: 0,
            enabled: true,
            accepts_input: true,
            accepts_keyboard: true,
            viewport: Some(Viewport::default().into()),
            origin: [0; 2],
            cancelled: false,
            drawn_layer: None,
            #[cfg(feature = "hot-reload")]
            last_poll: 0,
            #[cfg(feature = "hot-reload")]
            last_hot_reload_error: None,
        };
        // An already warmed runtime cannot transfer physical ownership.
        surface.cancel();
        surface
    }

    pub fn with_z_layer(mut self, z: i32) -> Self {
        self.z_layer = z;
        self
    }

    pub fn with_surface_order(mut self, order: u32) -> Self {
        self.surface_order = order;
        self
    }

    pub fn with_accepts_keyboard(mut self, accepts: bool) -> Self {
        self.accepts_keyboard = accepts;
        self
    }

    pub fn camera(&self) -> CameraTargetId {
        self.camera
    }

    pub fn set_camera(&mut self, camera: CameraTargetId) {
        if self.camera != camera {
            self.cancel();
            self.camera = camera;
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if !enabled {
            self.cancel();
        }
        self.enabled = enabled;
    }

    pub fn accepts_input(&self) -> bool {
        self.accepts_input
    }

    pub fn set_accepts_input(&mut self, accepts: bool) {
        if !accepts {
            self.cancel();
        }
        self.accepts_input = accepts;
    }

    fn cancel(&mut self) {
        // Latch gate/transform changes even if restored before the next sync.
        self.cancelled = true;
        if self.host_token != self.document().host_token {
            // Don't cancel a parked tree. Force a rebind even if our tree
            // returns before sync. NEXT never issues MAX; zero is a fresh tree.
            self.host_token = u64::MAX;
            return;
        }
        self.cancel_press();
    }

    fn cancel_press(&mut self) {
        // Includes PointerLeave; preserves focus and already committed actions.
        self.document_mut()
            .dispatch_input(UiInputEvent::TouchCancel);
    }

    fn active(&self) -> bool {
        self.enabled && self.viewport.is_some()
    }

    fn layer(&self) -> Option<Layer> {
        self.active().then_some(Layer {
            camera: self.camera,
            z: self.z_layer,
            order: self.surface_order,
            origin: self.origin,
        })
    }

    pub fn viewport(&self) -> Option<Surface> {
        self.viewport
    }

    pub fn viewport_origin(&self) -> [u32; 2] {
        self.origin
    }

    pub fn effective_scale(&self) -> Option<f32> {
        Some(self.viewport?.logical.scale_factor)
    }

    /// Physical origin in the window and exact pixel extent of the target.
    /// A bad resize suspends this surface until the next valid configuration;
    /// never reuse a stale hit tree or synthesize a tiny positive scale.
    pub fn set_viewport(
        &mut self,
        origin: [u32; 2],
        pixels: [u32; 2],
        dpi: f32,
        ui_scale: f32,
    ) -> Result<(), Error> {
        let defaults = Viewport::default();
        self.set_viewport_with_metrics(
            origin,
            pixels,
            dpi,
            ui_scale,
            defaults.rem_px,
            defaults.safe_area,
        )
    }

    /// Like [`Self::set_viewport`], with explicit CSS rem and safe-area insets
    /// in logical pixels. The host still derives the dimensions and scale.
    pub fn set_viewport_with_metrics(
        &mut self,
        origin: [u32; 2],
        pixels: [u32; 2],
        dpi: f32,
        ui_scale: f32,
        rem_px: f32,
        safe_area: SafeAreaInsets,
    ) -> Result<(), Error> {
        let scale_factor = dpi * ui_scale;
        let [width, height] = pixels.map(|n| n as f32 / scale_factor);
        let next = Surface {
            logical: Viewport {
                width,
                height,
                scale_factor,
                rem_px,
                safe_area,
            },
            physical: pixels,
        };
        // Rounded logical dimensions can overflow the actual projection even
        // when the requested DPI product and both extents are finite.
        let [sx, sy] = next.scale();
        let valid_axis = |extent: f32, ratio: f32, pixels: u32| {
            [extent, ratio, extent * ratio, pixels as f32 / ratio]
                .into_iter()
                .all(|v| v.is_finite() && v > 0.)
        };
        let valid_metrics = [dpi, ui_scale, scale_factor, rem_px]
            .into_iter()
            .all(|v| v.is_finite() && v > 0.)
            && next
                .logical
                .style_context()
                .safe_area
                .into_iter()
                .all(|v| v.is_finite() && v >= 0.);
        if !valid_metrics || !valid_axis(width, sx, pixels[0]) || !valid_axis(height, sy, pixels[1])
        {
            self.cancel();
            self.viewport = None;
            return Err(crate::text::Error::InvalidSize.into());
        }
        if self.origin != origin || self.viewport.is_some_and(|old| old.scale() != [sx, sy]) {
            self.cancel();
        }
        self.origin = origin;
        self.viewport = Some(next);
        Ok(())
    }

    /// Window physical pixels to viewport-local logical coordinates. Like the
    /// scissor and canvas projection, use the actual per-axis target ratios.
    pub fn physical_to_logical(&self, [x, y]: [f32; 2]) -> Option<[f32; 2]> {
        let [sx, sy] = self.viewport?.scale();
        finite([
            (x - self.origin[0] as f32) / sx,
            (y - self.origin[1] as f32) / sy,
        ])
    }

    pub fn logical_to_physical(&self, [x, y]: [f32; 2]) -> Option<[f32; 2]> {
        let [sx, sy] = self.viewport?.scale();
        finite([
            x * sx + self.origin[0] as f32,
            y * sy + self.origin[1] as f32,
        ])
    }

    pub fn window_logical_to_logical(&self, pos: [f32; 2], dpi: f32) -> Option<[f32; 2]> {
        if !dpi.is_finite() || dpi <= 0. {
            return None;
        }
        self.physical_to_logical(pos.map(|n| n * dpi))
    }

    pub fn text_layout(&self, node: crate::dom::NodeId) -> Option<crate::TextLayoutRead<'_>> {
        if !self.active() || self.host_token != self.document().host_token {
            return None;
        }
        self.runtime.text_layout(node)
    }

    pub fn document(&self) -> &Document {
        self.runtime.document()
    }

    pub fn document_mut(&mut self) -> &mut Document {
        self.runtime.document_mut()
    }

    pub fn register_image(&mut self, src: &str, image: Image, rect: Option<Rect>) {
        self.runtime.bind_image(src, UiSurfaceImage { image, rect });
    }

    pub fn image(&self, src: &str) -> Option<UiSurfaceImage> {
        self.runtime.image(src)
    }

    /// Face keys are local to the runtime's font book. Unbound families use
    /// its fallback chain, including while the host is loading a replacement.
    pub fn register_font(
        &mut self,
        family: &str,
        weight: u16,
        faces: &[FaceId],
        digits: Option<FaceId>,
    ) -> Result<(), Error> {
        self.runtime.bind_font(family, weight, faces, digits)
    }

    /// Install a freshly loaded book, invalidating both measurement and R8 keys.
    pub fn replace_fonts(&mut self, book: FontBook<R>) {
        self.runtime.replace_fonts(book);
    }

    #[cfg(feature = "hot-reload")]
    fn poll(&mut self, now_ms: u64) {
        if now_ms.saturating_sub(self.last_poll) >= 250 {
            self.last_poll = now_ms;
            let _ = self.document_mut().poll_hot_reload();
            self.last_hot_reload_error = self
                .document()
                .hot_reload_errors()
                .first()
                .map(ToString::to_string);
        }
    }

    pub fn frame_state(&self) -> FrameState {
        if self.active() {
            let mut state = self.runtime.state();
            state.needs_redraw |= self.host_token != self.document().host_token;
            state
        } else {
            FrameState::default()
        }
    }

    pub fn needs_redraw(&self) -> bool {
        self.active() && (self.layer() != self.drawn_layer || self.frame_state().needs_redraw)
    }
}

fn finite(p: [f32; 2]) -> Option<[f32; 2]> {
    p.into_iter().all(f32::is_finite).then_some(p)
}

struct Entry<R> {
    surface: UiSurface<R>,
    host: Host,
}

// Physical presses and the obligation to erase old pixels belong to the slot.
struct Host {
    bound_token: u64,
    capture: Option<Capture>,
    presented: bool,
}

impl Host {
    fn bind<R: Rasterizer>(surface: &mut UiSurface<R>, previous: Option<&Self>) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        // One generation per binding, not per object: even a round trip through
        // another window before this slot's next tick must break the old pair.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let bound_token = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .expect("UI host generation exhausted");
        if surface.host_token != surface.document().host_token {
            // Display versions are document-local; even an equal version may
            // need different font metrics and entirely different instances.
            surface.document_mut().mark_layout_dirty();
            #[cfg(feature = "hot-reload")]
            {
                surface.last_hot_reload_error = None;
                surface.last_poll = 0;
            }
        }
        surface.host_token = bound_token;
        let doc = surface.document_mut();
        if previous.is_some_and(|host| host.bound_token == doc.host_token) {
            // Same slot and tree: renew the generation without losing focus.
            doc.host_token = bound_token;
        } else {
            doc.bind_host(bound_token);
        }
        surface.cancel();
        surface.drawn_layer = None;
        Self {
            bound_token,
            capture: None,
            presented: false,
        }
    }
}

/// Surfaces in one window share input arbitration but not glyph atlases.
pub struct UiStack<R> {
    surfaces: SlotMap<SurfaceId, Entry<R>>,
    order: Vec<SurfaceId>,
    slots: UiCanvasSlots,
    cursor: Option<[f32; 2]>,
    // Physical identity survives a miss or loss of the surface's UI capture.
    primary_touch: Option<(u64, u64)>,
    focused: bool,
    synchronized: bool,
    composition_dirty: bool,
    now_ms: u64,
}

impl<R: Rasterizer> Default for UiStack<R> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R: Rasterizer> UiStack<R> {
    pub fn new() -> Self {
        Self::with_capacity(4, 8)
    }

    pub fn with_capacity(surfaces: usize, slots: usize) -> Self {
        Self {
            surfaces: SlotMap::with_capacity_and_key(surfaces),
            order: Vec::with_capacity(surfaces),
            slots: UiCanvasSlots::with_capacity(slots),
            cursor: None,
            primary_touch: None,
            focused: true,
            synchronized: false,
            composition_dirty: false,
            now_ms: 0,
        }
    }

    /// Includes mounted surfaces not drawn during the last frame.
    pub fn mounted_surfaces(&self) -> usize {
        self.surfaces.len()
    }

    pub fn insert(&mut self, mut surface: UiSurface<R>) -> SurfaceId {
        self.synchronized = false;
        let host = Host::bind(&mut surface, None);
        let id = self.surfaces.insert(Entry { surface, host });
        self.order.push(id);
        id
    }

    pub fn remove(&mut self, id: SurfaceId) -> Option<UiSurface<R>> {
        let Entry { mut surface, host } = self.surfaces.remove(id)?;
        self.synchronized = false;
        self.order.retain(|&key| key != id);
        self.composition_dirty |= host.presented;
        surface.drawn_layer = None;
        surface.cancel();
        Some(surface)
    }

    pub fn text_layout(
        &self,
        surface: SurfaceId,
        node: crate::dom::NodeId,
    ) -> Option<crate::TextLayoutRead<'_>> {
        self.get(surface)?.text_layout(node)
    }

    pub fn get(&self, id: SurfaceId) -> Option<&UiSurface<R>> {
        Some(&self.surfaces.get(id)?.surface)
    }

    /// Edit a mounted surface in place. Move it only with [`Self::remove`]
    /// followed by [`Self::insert`], so the old window can erase its pixels.
    ///
    /// ```compile_fail,E0308
    /// use pipit_ui::{Rasterizer, SurfaceId, UiStack};
    /// fn swap<R: Rasterizer>(a: &mut UiStack<R>, b: &mut UiStack<R>, x: SurfaceId, y: SurfaceId) {
    ///     std::mem::swap(a.get_mut(x).unwrap(), b.get_mut(y).unwrap());
    /// }
    /// ```
    ///
    /// ```compile_fail,E0594
    /// use pipit_ui::{Rasterizer, SurfaceId, UiStack, UiSurface};
    /// fn replace<R: Rasterizer>(a: &mut UiStack<R>, id: SurfaceId, replacement: UiSurface<R>) {
    ///     *a.get_mut(id).unwrap() = replacement;
    /// }
    /// ```
    pub fn get_mut(&mut self, id: SurfaceId) -> Option<SurfaceMut<'_, R>> {
        self.synchronized = false;
        Some(SurfaceMut(&mut self.surfaces.get_mut(id)?.surface))
    }

    /// Borrow two distinct mounted surfaces without detaching either document.
    pub fn edit_with_peer(
        &mut self,
        id: SurfaceId,
        peer: SurfaceId,
    ) -> Option<(SurfaceMut<'_, R>, &UiSurface<R>)> {
        let [view, other] = self.surfaces.get_disjoint_mut([id, peer])?;
        self.synchronized = false;
        Some((SurfaceMut(&mut view.surface), &other.surface))
    }

    pub fn focused(&self) -> bool {
        self.focused
    }

    fn synchronize(&mut self) -> Result<(), Error> {
        // Validate the entire input batch / prepared frame under one exclusive
        // borrow. Include disabled layers: they may still own old pixels.
        for Entry { surface, host } in self.surfaces.values_mut() {
            if host.bound_token != surface.host_token
                || host.bound_token != surface.document().host_token
            {
                self.composition_dirty |= host.presented;
                *host = Host::bind(surface, Some(host));
            }
            if std::mem::take(&mut surface.cancelled) {
                host.capture = None;
                surface.cancel_press();
            }
        }
        self.synchronized = false;
        self.order.sort_unstable_by_key(|&id| {
            let s = &self.surfaces[id].surface;
            (s.z_layer, s.surface_order, id)
        });
        for &id in &self.order {
            let s = &mut self.surfaces[id].surface;
            if let Some(target) = s.viewport.filter(|_| s.enabled) {
                #[cfg(feature = "hot-reload")]
                s.poll(self.now_ms);
                if let Err(err) = s.runtime.begin_tick(self.now_ms, target) {
                    // Do not route through a partially resized stack. A release
                    // in the discarded input batch must not strand another owner.
                    self.cancel_all();
                    return Err(err);
                }
            }
        }
        self.reconcile();
        self.synchronized = true;
        Ok(())
    }

    /// All events are edges in delivery order, not an end-of-frame snapshot.
    /// On resize failure retain only physical finger and focus transitions.
    pub fn advance(&mut self, now_ms: u64, input: &[SurfaceInput]) -> Result<FrameState, Error> {
        self.now_ms = now_ms;
        let sync = self.synchronize();
        for &event in input {
            if self.track_window_input(event) && sync.is_ok() {
                self.route(event);
            }
        }
        sync?;
        if !input.is_empty() {
            self.reconcile();
        }
        let mut state = FrameState {
            needs_redraw: self.composition_dirty,
            next_wake_ms: None,
        };
        for Entry { surface: s, host } in self.surfaces.values() {
            state.needs_redraw |= host.presented != s.active() || s.drawn_layer != s.layer();
            if !s.active() {
                continue;
            }
            let tick = s.runtime.state();
            state.needs_redraw |= tick.needs_redraw;
            if let Some(next) = tick.next_wake_ms {
                state.next_wake_ms = Some(state.next_wake_ms.map_or(next, |old| old.min(next)));
            }
        }
        Ok(state)
    }

    /// Clear ephemeral activations, not typed actions awaiting consumption.
    pub fn clear_frame_events(&mut self) {
        for entry in self.surfaces.values_mut() {
            entry.surface.document_mut().clear_frame_events();
        }
    }
}
