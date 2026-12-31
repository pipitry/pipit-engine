use crate::{
    Batch, Bounds, Error, Frame, Image, Kind, Rasterizer, SlotBreak, Surface, Texture, UiInstance,
    css::{Affine2D, CssColor},
    dom::{CanvasSlotInfo, DisplayCommand as Cmd, DisplayList, NodeId},
    frame::UiSurfaceImage,
    layout_read::{Layouts, Run},
    text::{FontBook, GlyphAtlas, GlyphPaint, TextStyle, WorldText, WorldTextLayout, physical_em},
    typography::position,
};
use std::collections::HashMap;

/// Standalone emitter for already resolved display lists, including cached
/// pseudo-class variants. Unlike `UiRuntime`, this always rebuilds: two lists
/// from different documents can have identical version numbers.
pub struct UiEmitter<R> {
    pub(crate) font: FontBook<R>,
    owner: u64,
    scale: Option<f32>,
    atlas: GlyphAtlas,
    #[cfg(feature = "gpu")]
    revision: crate::gpu::Revision,
    size: [u32; 2],
    images: HashMap<String, UiSurfaceImage>,
    pub(crate) labels: HashMap<NodeId, String>,
    instances: Vec<UiInstance>,
    batches: Vec<Batch>,
    slots: Vec<SlotBreak>,
    stack: Vec<(Scope, State)>,
    pub(crate) layouts: Layouts,
    queue: Vec<(Source, UiInstance)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Transform,
    Clip,
    Opacity,
}

#[derive(Clone, Copy)]
pub(crate) enum Source {
    Solid,
    Image(u32),
    Glyph(GlyphPaint, Option<usize>),
    Slot(NodeId),
}

#[derive(Clone, Copy)]
pub(crate) struct State {
    tf: Affine2D,
    clip: Bounds,
    alpha: f32,
}

impl State {
    fn push_pop(&mut self, stack: &mut Vec<(Scope, Self)>, cmd: &Cmd) -> Result<bool, Error> {
        match cmd {
            Cmd::PushOpacity(a) => {
                stack.push((Scope::Opacity, *self));
                self.alpha *= a;
            }
            Cmd::PushTransform { matrix } => {
                stack.push((Scope::Transform, *self));
                self.tf = self.tf.concat(Affine2D::from_array(*matrix))
            }
            Cmd::PushClip { rect } => {
                stack.push((Scope::Clip, *self));
                let world = Bounds::from(*rect).world(self.tf);
                self.clip = self.clip.intersection(world).unwrap_or_default();
            }
            Cmd::PopClip | Cmd::PopOpacity | Cmd::PopTransform => {
                let (scope, previous) = stack.pop().ok_or(Error::UnbalancedStack)?;
                if !matches!(
                    (scope, cmd),
                    (Scope::Clip, Cmd::PopClip)
                        | (Scope::Opacity, Cmd::PopOpacity)
                        | (Scope::Transform, Cmd::PopTransform)
                ) {
                    return Err(Error::UnbalancedStack);
                }
                *self = previous;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub fn visible(self, rect: Bounds) -> bool {
        self.alpha > 0. && rect.visible(self.tf, self.clip)
    }

    pub fn tint(self, color: CssColor) -> [f32; 4] {
        [color.r, color.g, color.b, color.a * self.alpha]
    }

    pub fn quad(self, kind: Kind, rect: Bounds, color: CssColor) -> UiInstance {
        let [a, b, c, d, tx, ty] = self.tf.to_array();
        UiInstance {
            rect: rect.0,
            clip_rect: self.clip.0,
            linear: [a, b, c, d],
            translation: [tx, ty],
            kind: kind as u32,
            color: self.tint(color),
            ..UiInstance::default()
        }
    }
}

impl<R: Rasterizer> UiEmitter<R> {
    pub fn new(font: R, size: [u32; 2]) -> Result<Self, Error> {
        Self::with_fonts(FontBook::new(font), size)
    }

    pub fn with_fonts(font: FontBook<R>, size: [u32; 2]) -> Result<Self, Error> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let owner = NEXT.fetch_add(1, Ordering::Relaxed);
        Ok(Self {
            font,
            owner,
            scale: None,
            size,
            atlas: GlyphAtlas::new(size[0], size[1])?,
            #[cfg(feature = "gpu")]
            revision: crate::gpu::Revision::new(owner),
            images: HashMap::new(),
            labels: HashMap::new(),
            instances: Vec::new(),
            batches: Vec::new(),
            slots: Vec::new(),
            stack: Vec::new(),
            layouts: Layouts::default(),
            queue: Vec::new(),
        })
    }

    pub fn atlas(&self) -> &GlyphAtlas {
        &self.atlas
    }

    pub(crate) fn replace_fonts(&mut self, fonts: FontBook<R>) {
        self.font = fonts;
        self.scale = None;
        self.atlas.invalidate();
    }

    pub(crate) fn rescale(&mut self, scale: f32) -> Result<(), Error> {
        if self.scale == Some(scale) {
            return Ok(());
        }
        if !scale.is_finite() || scale <= 0. {
            return Err(crate::text::Error::InvalidSize.into());
        }
        self.scale = None;
        match self.font.set_scale(scale) {
            Ok(false) => (),
            Ok(true) => self.atlas.invalidate(),
            Err(err) => {
                self.atlas.invalidate();
                return Err(err.into());
            }
        }
        self.scale = Some(scale);
        Ok(())
    }

    /// Pure CPU measurement and reusable glyph geometry. No atlas insertion.
    pub fn layout_world(
        &mut self,
        layout: &mut WorldTextLayout,
        text: &str,
        style: TextStyle<'_>,
        scale: f32,
    ) -> Result<(), Error> {
        self.rescale(scale)?;
        layout.cells.clear();
        layout.em = style.size;
        layout.size = style
            .layout(
                &self.font,
                text,
                Some(&mut layout.cells),
                |glyph, _, dx, baseline| {
                    glyph.bounds.0[0] += dx;
                    glyph.bounds.0[1] += baseline;
                },
            )?
            .0;
        layout.stamp = Some((self.owner, scale));
        Ok(())
    }

    pub fn emit_world(
        &mut self,
        labels: &[WorldText<'_>],
        surface: Surface,
    ) -> Result<Frame<'_>, Error> {
        self.layouts.clear();
        self.queue.clear();
        self.rescale(surface.logical.scale_factor)?;
        self.collect_world(labels, surface)?;
        self.finish(surface)?;
        Ok(self.frame(&[], surface, true))
    }

    fn collect_world(&mut self, labels: &[WorldText<'_>], surface: Surface) -> Result<(), Error> {
        for label in labels {
            if !label.transform.to_array().into_iter().all(f32::is_finite)
                || !surface.logical.width.is_finite()
                || !surface.logical.height.is_finite()
            {
                return Err(crate::text::Error::InvalidSize.into());
            }
            if label.layout.stamp != Some((self.owner, surface.logical.scale_factor)) {
                return Err(crate::text::Error::StaleLayout.into());
            }
            let state = State {
                tf: label.transform,
                clip: surface.viewport(),
                alpha: 1.,
            };
            let em = label.layout.em;
            let px = physical_em(em, state.tf, surface);
            for cell in label.layout.glyphs() {
                if label.color.a > 0. && cell.drawable() && state.visible(cell.bounds) {
                    let item = state.quad(Kind::Glyph, cell.bounds, label.color);
                    let paint = GlyphPaint::new(cell.key, self.font.face(cell.key.face), em, px);
                    self.queue.push((Source::Glyph(paint, None), item));
                }
            }
        }
        Ok(())
    }

    pub fn set_image(&mut self, src: &str, image: Image) -> bool {
        self.bind_image(src, UiSurfaceImage { image, rect: None })
    }

    pub(crate) fn image(&self, src: &str) -> Option<UiSurfaceImage> {
        self.images.get(src).copied()
    }

    pub(crate) fn bind_image(&mut self, src: &str, image: UiSurfaceImage) -> bool {
        if self.image(src) == Some(image) {
            return false;
        }
        self.images.insert(src.into(), image);
        true
    }

    /// A paint-only override scoped to a document's NodeId namespace. Clear
    /// overrides with `None` before reusing this emitter on unrelated documents.
    pub fn set_fixed_text(&mut self, node: NodeId, text: Option<&str>) -> bool {
        let Some(s) = text else {
            return self.labels.remove(&node).is_some();
        };
        if let Some(label) = self.labels.get_mut(&node) {
            if label == s {
                return false;
            }
            label.clear();
            label.push_str(s);
        } else {
            self.labels.insert(node, s.to_owned());
        }
        true
    }

    pub(crate) fn frame<'a>(
        &'a mut self,
        canvas_slots: &'a [CanvasSlotInfo],
        surface: Surface,
        dirty: bool,
    ) -> Frame<'a> {
        let (atlas_pixels, upload) = self.atlas.snapshot();
        #[cfg(feature = "gpu")]
        let delta_from = dirty.then(|| {
            let previous = self.revision;
            self.revision.advance();
            previous
        });
        Frame {
            dirty,
            surface,
            instances: &self.instances,
            batches: &self.batches,
            canvas_slots,
            slot_breaks: &self.slots,
            atlas_size: self.size,
            atlas_pixels,
            upload,
            #[cfg(feature = "gpu")]
            revision: self.revision,
            #[cfg(feature = "gpu")]
            delta_from,
        }
    }

    pub fn emit<'a>(
        &'a mut self,
        list: &'a DisplayList,
        surface: Surface,
    ) -> Result<Frame<'a>, Error> {
        self.emit_with_world(list, &[], surface)
    }

    /// World labels paint after the display list, sharing a single pin phase.
    pub fn emit_with_world<'a>(
        &'a mut self,
        list: &'a DisplayList,
        labels: &[WorldText<'_>],
        surface: Surface,
    ) -> Result<Frame<'a>, Error> {
        self.build(list, labels, surface)?;
        Ok(self.frame(&list.canvas_slots, surface, true))
    }

    // Build without consuming atlas deltas. A stack prepares every atlas
    // before publishing slot geometry or borrowing any of the frames.
    pub(crate) fn build(
        &mut self,
        list: &DisplayList,
        labels: &[WorldText<'_>],
        surface: Surface,
    ) -> Result<(), Error> {
        self.rescale(surface.logical.scale_factor)?;
        self.collect(list, surface)?;
        self.collect_world(labels, surface)?;
        self.finish(surface)
    }

    fn finish(&mut self, surface: Surface) -> Result<(), Error> {
        // No cache miss may evict a resident used later in paint order.
        let mut pins = self.atlas.begin_frame();
        for (source, _) in &self.queue {
            if let Source::Glyph(ch, _) = source {
                pins.pin_key(ch.key, true, 255);
            }
        }
        let mut frame = pins.finish_pinning();
        self.instances.clear();
        self.batches.clear();
        self.slots.clear();
        let [w, h] = self.size.map(|n| n as f32);
        for (source, mut data) in self.queue.drain(..) {
            let texture = match source {
                Source::Solid => Texture::Solid,
                Source::Image(id) => Texture::Image(id),
                Source::Slot(node) => {
                    self.slots.push(SlotBreak {
                        node,
                        before_batch: self.batches.len(),
                    });
                    continue;
                }
                Source::Glyph(paint, index) => {
                    let Some(glyph) =
                        frame.resolve(paint.key, || self.font.rasterize(paint.key))?
                    else {
                        continue;
                    };
                    paint.place(&mut data, glyph, surface);
                    let r = glyph.rect;
                    if let Some(index) = index {
                        self.layouts.glyphs[index].cell.key = paint.key;
                        self.layouts.glyphs[index].drawn = true;
                    }
                    data.uv = [
                        r.x as f32 / w,
                        r.y as f32 / h,
                        (r.x + r.width) as f32 / w,
                        (r.y + r.height) as f32 / h,
                    ];
                    Texture::R8
                }
            };
            let scissor = surface.scissor(Bounds(data.clip_rect));
            let after_slot = self
                .slots
                .last()
                .is_some_and(|s| s.before_batch == self.batches.len());
            let i = self.instances.len();
            if !after_slot
                && let Some(batch) = self.batches.last_mut()
                && batch.texture == texture
                && batch.scissor == scissor
            {
                batch.instances.end += 1;
            } else {
                self.batches.push(Batch {
                    texture,
                    scissor,
                    instances: i..i + 1,
                });
            }
            self.instances.push(data);
        }
        frame.end_frame();
        Ok(())
    }

    fn collect(&mut self, list: &DisplayList, surface: Surface) -> Result<(), Error> {
        self.layouts.clear();
        self.queue.clear();
        self.stack.clear();
        let mut state = State {
            tf: Affine2D::IDENTITY,
            clip: surface.viewport(),
            alpha: 1.,
        };
        for cmd in &list.commands {
            if state.push_pop(&mut self.stack, cmd)? {
                continue;
            }
            match cmd {
                Cmd::CustomSlot { node, .. } => self
                    .queue
                    .push((Source::Slot(*node), UiInstance::default())),
                Cmd::TextRun {
                    node,
                    text,
                    font_size,
                    color,
                    shadow,
                    ..
                } => {
                    // The layout box need not contain nowrap text, replacement labels
                    // or offset shadows. Cull their actual cells below, before pinning.
                    if state.alpha <= 0.
                        || state.clip == Bounds::default()
                        || (color.a <= 0. && shadow.is_none_or(|s| s.color.a <= 0.))
                    {
                        continue;
                    }
                    let label = self.labels.get(node).map_or(text.as_str(), String::as_str);
                    let start = self.layouts.glyphs.len();
                    let (size, line_count) =
                        position(&self.font, cmd, label, &mut self.layouts.glyphs)?;
                    self.layouts.runs.push(Run {
                        node: *node,
                        range: start..self.layouts.glyphs.len(),
                        size,
                        line_count,
                        transform: state.tf,
                        clip: state.clip,
                        font_size: *font_size,
                        raster_scale: surface.logical.scale_factor,
                    });
                    let px = physical_em(*font_size, state.tf, surface);
                    let shade = shadow.map(|s| (s.color, s.offset_x, s.offset_y, s.blur, false));
                    for (tint, dx, dy, blur, foreground) in
                        shade.into_iter().chain([(*color, 0., 0., 0., true)])
                    {
                        if ![dx, dy, blur].into_iter().all(f32::is_finite) {
                            return Err(crate::text::Error::InvalidSize.into());
                        }
                        if tint.a * state.alpha <= 0. {
                            continue;
                        }
                        for (i, cell) in self.layouts.glyphs[start..].iter().enumerate() {
                            if !cell.drawable() {
                                continue;
                            }
                            let bounds = cell.bounds.expand(dx, dy, 0.);
                            if state.visible(bounds.expand(0., 0., blur)) {
                                let mut glyph = state.quad(Kind::Glyph, bounds, tint);
                                glyph.effect[0] = blur;
                                self.queue.push((
                                    Source::Glyph(
                                        GlyphPaint::new(
                                            cell.key,
                                            self.font.face(cell.key.face),
                                            *font_size,
                                            px,
                                        ),
                                        foreground.then_some(start + i),
                                    ),
                                    glyph,
                                ));
                            }
                        }
                    }
                }
                _ => crate::paint::paint(state, cmd, &self.images, &mut self.queue)?,
            }
        }
        if !self.stack.is_empty() {
            return Err(Error::UnbalancedStack);
        }
        Ok(())
    }
}
