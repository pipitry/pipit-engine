/// Window-relative logical units, not physical pixels or display scale points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SafeAreaInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl SafeAreaInsets {
    /// Intersect SDL's client rectangle with the window. Empty and stale
    /// (disjoint) axes have the same fallback as SDL's empty safe rectangle.
    pub fn from_rect([w, h]: [i32; 2], [x, y, width, height]: [i32; 4]) -> Self {
        fn axis(size: i32, start: i32, extent: i32) -> (f32, f32) {
            let lo = start.max(0);
            let hi = start.saturating_add(extent).min(size);
            if lo < hi {
                (lo as f32, (size - hi) as f32)
            } else {
                (0., 0.)
            }
        }
        let (left, right) = axis(w, x, width);
        let (top, bottom) = axis(h, y, height);
        Self {
            top,
            right,
            bottom,
            left,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn client_coordinates_clip_without_overflow_or_collapsing() {
        let size = [900, 400];
        let area = SafeAreaInsets::from_rect(size, [60, 24, 820, 360]);
        assert_eq!(
            [area.top, area.right, area.bottom, area.left],
            [24., 20., 16., 60.]
        );
        for rect in [
            [0, 0, 900, 400],
            [-20, -4, i32::MAX, 404],
            [900, 400, 50, 1],
            [0, 0, 0, -1],
        ] {
            assert_eq!(
                SafeAreaInsets::from_rect(size, rect),
                SafeAreaInsets::default()
            );
        }
        let area = SafeAreaInsets::from_rect(size, [899, -10, i32::MAX, 11]);
        assert_eq!([area.left, area.bottom], [899., 399.]);
    }
}
