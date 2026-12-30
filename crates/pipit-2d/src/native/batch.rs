use super::{Camera2d, QuadInstance, QuadUniform, Scissor, Viewport};

/// Blend state only. Straight requires non-premultiplied fragment RGB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlendMode {
    Opaque,
    #[default]
    Premultiplied,
    Straight,
    Add,
    Subtract,
    Multiply,
}

/// Painter's order is ascending (layer, z, submission index). Neither the
/// texture table nor a pipeline change can reorder overlapping sprites.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sprite2d {
    pub layer: i32,
    pub z: f32,
    pub instance: QuadInstance,
    pub blend: BlendMode,
    /// Optional sub-viewport for the same projection, inside the camera view.
    pub viewport: Option<Viewport>,
    /// Target pixels. Intersected with the viewport and camera scissor.
    pub scissor: Option<Scissor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchError {
    /// The instance storage buffer would exceed the backend's u32 byte size.
    TooManySprites,
    /// Index in the original input, before sorting or clipping.
    InvalidSprite(usize),
    InvalidRegion(usize),
}

impl Sprite2d {
    fn validate(&self, camera: &Camera2d, index: usize) -> Result<(), BatchError> {
        if !self.z.is_finite() || !self.instance.valid() {
            return Err(BatchError::InvalidSprite(index));
        }
        if self
            .viewport
            .is_some_and(|v| camera.viewport().intersection(v) != Some(v))
            || self.scissor.is_some_and(|s| !s.fits(camera.target()))
        {
            return Err(BatchError::InvalidRegion(index));
        }
        Ok(())
    }

    fn region(&self, camera: &Camera2d) -> Option<(Viewport, Scissor)> {
        let viewport = self.viewport.unwrap_or(camera.viewport());
        let clip = viewport.intersection(camera.scissor())?;
        let scissor = match self.scissor {
            Some(rect) => clip.intersection(rect)?,
            None => clip,
        };
        Some((viewport, scissor))
    }
}

/// Bind the full instance stream and issue `draw_primitives(6, count, 0)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawBatch {
    pub first_instance: u32,
    pub count: u32,
    pub texture_slot: u32,
    pub blend: BlendMode,
    pub viewport: Viewport,
    pub scissor: Scissor,
}

impl DrawBatch {
    pub fn uniform(&self, camera: &Camera2d) -> QuadUniform {
        let [w, h] = camera.area().size;
        let units = (w / self.viewport.width as f32).max(h / self.viewport.height as f32);
        QuadUniform {
            projection: camera.projection(),
            first_instance: self.first_instance,
            edge_width: (units / camera.zoom()).min(f32::MAX),
            reserved: [0; 2],
        }
    }
}

/// Borrowed until the next preparation. A clean instance buffer does not
/// imply that a clear, new target, or presentation can be skipped.
#[derive(Debug)]
pub struct PreparedScene<'a> {
    pub camera: Camera2d,
    pub instances: &'a [QuadInstance],
    pub batches: &'a [DrawBatch],
    pub rebuilt: bool,
    pub dirty: bool,
}

impl PreparedScene<'_> {
    /// Only the active prefix. Never requests a zero-byte upload.
    pub fn upload(&self) -> Option<&[u8]> {
        self.dirty.then(|| bytemuck::cast_slice(self.instances))
    }
}

/// One cache per independently retained instance buffer. Compares complete
/// inputs (no hash collisions or caller-maintained generation counters).
#[derive(Default)]
pub struct Scene2dBatcher {
    camera: Option<Camera2d>,
    previous: Vec<Sprite2d>,
    order: Vec<usize>,
    instances: Vec<QuadInstance>,
    batches: Vec<DrawBatch>,
    invalidated: bool,
}

impl Scene2dBatcher {
    /// Reserve for the worst case of a separate draw per sprite.
    pub fn with_capacity(sprites: usize) -> Self {
        Self {
            previous: Vec::with_capacity(sprites),
            order: Vec::with_capacity(sprites),
            instances: Vec::with_capacity(sprites),
            batches: Vec::with_capacity(sprites),
            ..Self::default()
        }
    }

    /// Call after a skipped/failed upload or buffer loss. CPU data stays valid.
    pub fn invalidate_upload(&mut self) {
        self.invalidated = true;
    }

    pub fn prepare(
        &mut self,
        camera: &Camera2d,
        sprites: &[Sprite2d],
    ) -> Result<PreparedScene<'_>, BatchError> {
        let rebuilt = self.camera.as_ref() != Some(camera) || self.previous != sprites;
        let mut dirty = self.invalidated;
        if rebuilt {
            if sprites.len() > u32::MAX as usize / size_of::<QuadInstance>() {
                return Err(BatchError::TooManySprites);
            }
            // Errors must not poison the last successful frame or its retry flag.
            for (i, sprite) in sprites.iter().enumerate() {
                sprite.validate(camera, i)?;
            }
            self.order.clear();
            self.order.extend(0..sprites.len());
            self.order.sort_unstable_by(|&i, &j| {
                let (a, b) = (&sprites[i], &sprites[j]);
                a.layer
                    .cmp(&b.layer)
                    .then_with(|| a.z.partial_cmp(&b.z).expect("finite depth"))
                    .then(i.cmp(&j))
            });
            dirty |= self.emit(camera, sprites);
            self.previous.clear();
            self.previous.extend_from_slice(sprites);
            self.camera = Some(*camera);
        }
        self.invalidated = false;
        Ok(PreparedScene {
            camera: *camera,
            instances: &self.instances,
            batches: &self.batches,
            rebuilt,
            dirty: dirty && !self.instances.is_empty(),
        })
    }

    fn emit(&mut self, camera: &Camera2d, sprites: &[Sprite2d]) -> bool {
        self.batches.clear();
        let mut dirty = false;
        let mut len = 0;
        for &i in &self.order {
            let sprite = &sprites[i];
            let Some((viewport, scissor)) = sprite.region(camera) else {
                continue;
            };
            let texture_slot = sprite.instance.texture_slot;
            if let Some(last) = self.batches.last_mut()
                && last.texture_slot == texture_slot
                && last.blend == sprite.blend
                && last.viewport == viewport
                && last.scissor == scissor
            {
                last.count += 1;
            } else {
                self.batches.push(DrawBatch {
                    first_instance: len as u32,
                    count: 1,
                    texture_slot,
                    blend: sprite.blend,
                    viewport,
                    scissor,
                });
            }
            // Camera, clipping and blend changes need not rewrite storage.
            if let Some(old) = self.instances.get_mut(len) {
                if *old != sprite.instance {
                    *old = sprite.instance;
                    dirty = true;
                }
            } else {
                self.instances.push(sprite.instance);
                dirty = true;
            }
            len += 1;
        }
        dirty |= len != self.instances.len();
        self.instances.truncate(len);
        dirty
    }
}
