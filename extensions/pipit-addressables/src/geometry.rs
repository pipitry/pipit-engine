//! 图集的像素坐标和显示坐标。右下界不包含在区域中。
#![forbid(unsafe_code)]

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct UVec2 {
    pub x: u32,
    pub y: u32,
}

impl UVec2 {
    pub const ONE: Self = Self::splat(1);

    pub const fn new(x: u32, y: u32) -> Self {
        Self { x, y }
    }

    pub const fn splat(value: u32) -> Self {
        Self::new(value, value)
    }

    pub fn as_vec2(&self) -> Vec2 {
        Vec2 {
            x: self.x as f32,
            y: self.y as f32,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Rect {
    pub min: Vec2,
    pub max: Vec2,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct URect {
    pub min: UVec2,
    pub max: UVec2,
}

impl URect {
    pub fn new(x0: u32, y0: u32, x1: u32, y1: u32) -> Self {
        Self {
            min: UVec2::new(x0.min(x1), y0.min(y1)),
            max: UVec2::new(x0.max(x1), y0.max(y1)),
        }
    }

    pub fn width(&self) -> u32 {
        self.max.x.saturating_sub(self.min.x)
    }

    pub fn height(&self) -> u32 {
        self.max.y.saturating_sub(self.min.y)
    }

    pub fn size(&self) -> UVec2 {
        UVec2::new(self.width(), self.height())
    }

    pub fn as_rect(&self) -> Rect {
        Rect {
            min: self.min.as_vec2(),
            max: self.max.as_vec2(),
        }
    }
}
