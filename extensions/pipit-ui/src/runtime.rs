use crate::{
    Error, FontBook, Frame, Image, Rasterizer, Surface, UiEmitter,
    dom::{Document, FrameState, Key, NodeId, UiInputEvent, Viewport, event::NodeActivated},
    frame::UiSurfaceImage,
    kit::{FocusDirection, spatial_navigate},
    text::{FaceId, GlyphAtlas},
    typography::Measure,
};

/// A retained document and a font book. An input tick may produce
/// many DOM versions before the host requests another presentation.
pub struct UiRuntime<R> {
    doc: Document,
    surface: Surface,
    now: u64,
    emitter: UiEmitter<R>,
    pending: bool,
    version: u64,
    builds: u64,
    wake: Option<u64>,
    scale_error: Option<Error>,
}

impl<R: Rasterizer> UiRuntime<R> {
    pub fn new(doc: Document, font: R, atlas_size: [u32; 2]) -> Result<Self, Error> {
        Self::with_fonts(doc, FontBook::new(font), atlas_size)
    }

    pub fn with_fonts(
        mut doc: Document,
        font: FontBook<R>,
        atlas_size: [u32; 2],
    ) -> Result<Self, Error> {
        // Also invalidate a previously solved document measured with another font.
        doc.mark_layout_dirty();
        Ok(Self {
            doc,
            surface: Viewport::default().into(),
            now: 0,
            emitter: UiEmitter::with_fonts(font, atlas_size)?,
            scale_error: None,
            pending: true,
            version: 0,
            builds: 0,
            wake: None,
        })
    }

    /// Read the last emitted layout, never a fresh measurement of the current DOM.
    pub fn text_layout(&self, node: NodeId) -> Option<crate::TextLayoutRead<'_>> {
        if self.pending
            || !self.doc.contains(node)
            || self.doc.display_list().version != self.version
        {
            return None;
        }
        self.emitter.layouts.read(node)
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    /// Mutate the retained tree here. Let the runtime drive `Document::update`.
    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.doc
    }

    /// Read the CPU mirror, e.g. for a full restore after loss of the GPU texture.
    pub fn atlas(&self) -> &GlyphAtlas {
        self.emitter.atlas()
    }

    /// Transfer the warmed renderer to a host replaying resolved HUD states.
    pub fn into_parts(self) -> (Document, UiEmitter<R>) {
        (self.doc, self.emitter)
    }

    pub fn rebuild_count(&self) -> u64 {
        self.builds
    }

    pub fn pop_action<A: Send + Sync + 'static>(&mut self) -> Option<A> {
        self.doc.pop_action()
    }

    pub fn drain_activated(&mut self) -> Vec<NodeActivated> {
        self.doc.drain_activated()
    }

    pub fn set_image(&mut self, src: &str, image: Image) {
        self.pending |= self.emitter.set_image(src, image);
    }

    pub(crate) fn bind_image(&mut self, src: &str, image: UiSurfaceImage) {
        self.pending |= self.emitter.bind_image(src, image);
    }

    pub(crate) fn image(&self, src: &str) -> Option<UiSurfaceImage> {
        self.emitter.image(src)
    }

    pub(crate) fn replace_fonts(&mut self, fonts: FontBook<R>) {
        self.emitter.replace_fonts(fonts);
        self.doc.mark_layout_dirty();
        self.pending = true;
    }

    pub(crate) fn bind_font(
        &mut self,
        family: &str,
        weight: u16,
        faces: &[FaceId],
        digits: Option<FaceId>,
    ) -> Result<(), Error> {
        self.emitter.font.chain(family, weight, faces, digits)?;
        self.doc.mark_layout_dirty();
        self.pending = true;
        Ok(())
    }

    /// Override the paint text of an existing, nonempty TextRun, without
    /// changing layout or the document string. Use for fixed-size counters.
    /// `None` restores the DOM text; `Some("")` hides it.
    pub fn set_fixed_text(&mut self, node: NodeId, text: Option<&str>) -> bool {
        if text.is_some() && self.doc.text(node).is_empty() {
            return false;
        }
        let changed = self.emitter.set_fixed_text(node, text);
        self.pending |= changed;
        changed
    }

    /// Input is in logical coordinates. Never gate this call on render cadence.
    /// The wake deadline includes animations and deferred reaping. `needs_redraw`
    /// stays set across skipped presentations, not just on the first dirty tick.
    pub fn advance(
        &mut self,
        now_ms: u64,
        surface: impl Into<Surface>,
        input: &[UiInputEvent],
    ) -> FrameState {
        if let Err(error) = self.begin_tick(now_ms, surface.into()) {
            // Preserve the first unreported error even across skipped presentations.
            self.scale_error.get_or_insert(error);
        } else {
            for &event in input {
                self.send(event);
            }
        }
        self.state()
    }

    // A stack has to know about resize failure *before* it chooses an input target.
    pub(crate) fn begin_tick(&mut self, now_ms: u64, surface: Surface) -> Result<(), Error> {
        self.now = now_ms;
        self.pending |= self.surface != surface;
        self.surface = surface;
        if let Err(error) = self.emitter.rescale(surface.logical.scale_factor) {
            // No hit test. Cancel even if the release arrives on a skipped tick;
            // preserve focus and already queued actions.
            self.doc.dispatch_input(UiInputEvent::TouchCancel);
            self.pending = true;
            self.wake = None;
            self.doc.mark_layout_dirty();
            return Err(error);
        }
        // update compares the whole Viewport and invalidates style/layout on
        // any change, before hit testing. It is O(1) on an idle tick.
        self.sync();
        Ok(())
    }

    pub(crate) fn send(&mut self, event: UiInputEvent) {
        self.dispatch(event);
        // A wheel, focus navigation or pseudo rule may move the next target
        // within this same batch. Never coalesce press/release into a state.
        if !self.doc.dirty_flags().is_empty() {
            self.sync();
        }
    }

    pub(crate) fn state(&self) -> FrameState {
        FrameState {
            needs_redraw: self.pending || !self.doc.dirty_flags().is_empty(),
            next_wake_ms: self.wake,
        }
    }

    fn dispatch(&mut self, event: UiInputEvent) {
        let direction = match event {
            UiInputEvent::KeyDown {
                key: Key::ArrowUp, ..
            } => Some(FocusDirection::Up),
            UiInputEvent::KeyDown {
                key: Key::ArrowDown,
                ..
            } => Some(FocusDirection::Down),
            UiInputEvent::KeyDown {
                key: Key::ArrowLeft,
                ..
            } => Some(FocusDirection::Left),
            UiInputEvent::KeyDown {
                key: Key::ArrowRight,
                ..
            } => Some(FocusDirection::Right),
            _ => None,
        };
        if let Some(dir) = direction {
            spatial_navigate(&mut self.doc, dir);
        } else {
            self.doc.dispatch_input(event);
            if matches!(event, UiInputEvent::KeyDown { key: Key::Tab, .. }) {
                self.doc.scroll_focus_into_view();
            }
        }
    }

    fn sync(&mut self) {
        let state = self.doc.update(
            self.now,
            self.surface.logical,
            &mut Measure(&self.emitter.font),
        );
        self.wake = state.next_wake_ms;
        self.pending |= state.needs_redraw || self.doc.display_list().version != self.version;
    }

    /// Build only the latest presentation. If a miss fails, leave both the
    /// pending bit and all previous atlas writes intact for the next attempt.
    pub fn prepare_frame(&mut self) -> Result<Frame<'_>, Error> {
        self.build()?;
        Ok(self.take_frame())
    }

    pub(crate) fn build(&mut self) -> Result<(), Error> {
        if let Some(err) = self.scale_error.take() {
            return Err(err);
        }
        self.emitter.rescale(self.surface.logical.scale_factor)?;
        if !self.doc.dirty_flags().is_empty() {
            self.sync();
        }
        let list = self.doc.display_list();
        self.pending |= list.version != self.version;
        if !self.pending {
            return Ok(());
        }
        self.emitter.labels.retain(|id, _| self.doc.contains(*id));
        self.emitter.build(list, &[], self.surface)?;
        self.builds = self.builds.saturating_add(1);
        self.version = list.version;
        Ok(())
    }

    pub(crate) fn take_frame(&mut self) -> Frame<'_> {
        let dirty = std::mem::take(&mut self.pending);
        self.emitter
            .frame(self.doc.canvas_slots(), self.surface, dirty)
    }
}
