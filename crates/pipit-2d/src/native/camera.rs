/// Pixel coordinates from the target's top left. Same bounds as the SDL
/// graphics pass, including the 16K limit on the *target*, not just the rect.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub type Viewport = Rect;
pub type Scissor = Rect;

impl Rect {
    pub const fn full([width, height]: [u32; 2]) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    pub fn fits(self, [w, h]: [u32; 2]) -> bool {
        w.max(h) <= 16_384
            && self.width != 0
            && self.height != 0
            && self.x.checked_add(self.width).is_some_and(|r| r <= w)
            && self.y.checked_add(self.height).is_some_and(|b| b <= h)
    }

    pub fn intersection(self, other: Self) -> Option<Self> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self
            .x
            .checked_add(self.width)?
            .min(other.x.checked_add(other.width)?);
        let bottom = self
            .y
            .checked_add(self.height)?
            .min(other.y.checked_add(other.height)?);
        (x < right && y < bottom).then(|| Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }
}

/// Logical screen rectangle. The right and bottom edges are exclusive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub origin: [f32; 2],
    pub size: [f32; 2],
}

impl Area {
    fn valid(self) -> bool {
        self.origin.into_iter().zip(self.size).all(|(start, size)| {
            let end = start + size;
            start.is_finite() && end.is_finite() && start < end
        })
    }

    fn end(self) -> [f32; 2] {
        std::array::from_fn(|i| self.origin[i] + self.size[i])
    }

    fn contains(self, point: [f32; 2], end: [f32; 2]) -> bool {
        (0..2).all(|i| point[i] >= self.origin[i] && point[i] < end[i])
    }
}

impl From<Viewport> for Area {
    fn from(v: Viewport) -> Self {
        Self {
            origin: [v.x as f32, v.y as f32],
            size: [v.width as f32, v.height as f32],
        }
    }
}

/// Applied once to the whole attachment, not once per draw or scissor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LoadOp {
    Clear([f32; 4]),
    /// The host must have initialized this attachment.
    Load,
}

/// Validated orthographic camera. World Y points up; logical screen and
/// physical pixel Y point down. Clipping restricts drawing, not projection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera2d {
    target: [u32; 2],
    viewport: Viewport,
    scissor: Scissor,
    area: Area,
    logical_end: [f32; 2],
    position: [f32; 2],
    zoom: f32,
    load: LoadOp,
}

impl Camera2d {
    /// `position` is the world point at the viewport center. `zoom` is the
    /// number of logical screen units per world unit, independent of DPI.
    pub fn new(
        target: [u32; 2],
        viewport: Viewport,
        area: Area,
        position: [f32; 2],
        zoom: f32,
        load: LoadOp,
    ) -> Option<Self> {
        if !viewport.fits(target)
            || !area.valid()
            || !zoom.is_finite()
            || zoom <= 0.
            || matches!(load, LoadOp::Clear(c) if !c.into_iter().all(f32::is_finite))
        {
            return None;
        }
        let camera = Self {
            target,
            viewport,
            scissor: viewport,
            logical_end: area.end(),
            area,
            position,
            zoom,
            load,
        };
        let matrix = camera.projection();
        // Reject non-representable views (including centers too large to
        // distinguish either edge from the center in world space).
        (0..2)
            .all(|i| {
                let half = (0.5 * f64::from(area.size[i]) / f64::from(zoom)) as f32;
                let min = position[i] - half;
                let max = position[i] + half;
                min.is_finite()
                    && max.is_finite()
                    && min < position[i]
                    && position[i] < max
                    && matrix[i][i] > 0.
                    && matrix[i][i].is_finite()
                    && matrix[3][i].is_finite()
            })
            .then_some(camera)
    }

    /// Like `new`, but preserve independently rounded logical endpoints for
    /// half-open clipping. `area().size` is their rounded difference, not
    /// necessarily an exact way to reconstruct the exclusive end at fractional DPI.
    pub fn from_bounds(
        target: [u32; 2],
        viewport: Viewport,
        [origin, end]: [[f32; 2]; 2],
        position: [f32; 2],
        zoom: f32,
        load: LoadOp,
    ) -> Option<Self> {
        let area = Area {
            origin,
            size: std::array::from_fn(|i| end[i] - origin[i]),
        };
        let mut camera = Self::new(target, viewport, area, position, zoom, load)?;
        camera.logical_end = end;
        Some(camera)
    }

    /// Require a nonempty clip wholly inside the physical viewport.
    pub fn with_scissor(self, scissor: Scissor) -> Option<Self> {
        (self.viewport.intersection(scissor)? == scissor).then_some(Self { scissor, ..self })
    }

    pub fn target(&self) -> [u32; 2] {
        self.target
    }
    pub fn viewport(&self) -> Viewport {
        self.viewport
    }
    pub fn scissor(&self) -> Scissor {
        self.scissor
    }
    pub fn area(&self) -> Area {
        self.area
    }
    pub fn position(&self) -> [f32; 2] {
        self.position
    }
    pub fn zoom(&self) -> f32 {
        self.zoom
    }
    pub fn load(&self) -> LoadOp {
        self.load
    }

    /// Column-major world-to-clip matrix. Depth is ordered on the CPU.
    pub fn projection(&self) -> [[f32; 4]; 4] {
        let [sx, sy] = self
            .area
            .size
            .map(|n| (2. * f64::from(self.zoom) / f64::from(n)) as f32);
        let [x, y] = self.position;
        [
            [sx, 0., 0., 0.],
            [0., sy, 0., 0.],
            [0., 0., 1., 0.],
            [-x * sx, -y * sy, 0., 1.],
        ]
    }

    pub fn screen_to_world(&self, screen: [f32; 2]) -> Option<[f32; 2]> {
        self.unproject(screen, self.area, self.logical_end)
    }

    /// Pick the last visible camera under a logical pointer. Supply cameras in
    /// painter order, using `None` for passes not displayed on this surface.
    pub fn pick<'a, Id>(
        screen: [f32; 2],
        passes: impl DoubleEndedIterator<Item = (Id, Option<&'a Self>)>,
    ) -> Option<(Id, [f32; 2])> {
        passes
            .rev()
            .find_map(|(id, camera)| Some((id, camera?.screen_to_world(screen)?)))
    }

    pub fn world_to_screen(&self, world: [f32; 2]) -> Option<[f32; 2]> {
        self.project(world, self.area, self.logical_end)
    }

    pub fn physical_to_world(&self, pixel: [f32; 2]) -> Option<[f32; 2]> {
        let rect = Area::from(self.viewport);
        self.unproject(pixel, rect, rect.end())
    }

    pub fn world_to_physical(&self, world: [f32; 2]) -> Option<[f32; 2]> {
        let rect = Area::from(self.viewport);
        self.project(world, rect, rect.end())
    }

    fn project(&self, world: [f32; 2], rect: Area, end: [f32; 2]) -> Option<[f32; 2]> {
        let mut screen = [0.; 2];
        for i in 0..2 {
            let offset = f64::from(world[i]) - f64::from(self.position[i]);
            let logical = offset * [1., -1.][i] * f64::from(self.zoom);
            let fraction = 0.5 + logical / f64::from(self.area.size[i]);
            if !(0.0..1.0).contains(&fraction) {
                return None;
            }
            screen[i] = (f64::from(rect.origin[i]) + fraction * f64::from(rect.size[i])) as f32;
        }
        rect.contains(screen, end).then_some(screen)
    }

    fn unproject(&self, screen: [f32; 2], rect: Area, end: [f32; 2]) -> Option<[f32; 2]> {
        if !rect.contains(screen, end) {
            return None;
        }
        let world = std::array::from_fn(|i| {
            let offset = f64::from(screen[i]) - f64::from(rect.origin[i]);
            let fraction = offset / f64::from(rect.size[i]);
            let logical = (fraction - 0.5) * f64::from(self.area.size[i]) * [1., -1.][i];
            (f64::from(self.position[i]) + logical / f64::from(self.zoom)) as f32
        });
        world.into_iter().all(f32::is_finite).then_some(world)
    }
}
