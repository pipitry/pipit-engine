//! 运行时渲染预算规则：按需相机激活门控、渐隐材质分桶与单调缓冲容量增长。

/// 静态离屏相机的按需休眠门控：首绘 `remaining` 帧后自动停用，仅在截图捕获时临时唤醒。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StaticCameraGate {
    remaining: u8,
}

impl StaticCameraGate {
    pub const fn new(initial_frames: u8) -> Self {
        Self {
            remaining: initial_frames,
        }
    }

    pub const fn remaining(self) -> u8 {
        self.remaining
    }

    /// 推进一帧并返回本帧相机是否应保持激活。
    /// 截图期间强制唤醒且不消耗初始首绘计数。
    pub fn step(&mut self, capturing_screenshot: bool) -> bool {
        if capturing_screenshot {
            true
        } else if self.remaining > 0 {
            self.remaining -= 1;
            true
        } else {
            false
        }
    }
}

/// 覆盖层相机仅在主场景相机激活且存在至少一个可见覆盖物时开启。
pub const fn overlay_camera_active(map_active: bool, has_visible_overlay: bool) -> bool {
    map_active && has_visible_overlay
}

/// 黑边清理相机仅在内容视口未铺满整个窗口时开启。
pub const fn letterbox_camera_active(
    viewport_position: [u32; 2],
    viewport_size: [u32; 2],
    window_size: [u32; 2],
) -> bool {
    viewport_position[0] != 0
        || viewport_position[1] != 0
        || viewport_size[0] != window_size[0]
        || viewport_size[1] != window_size[1]
}

/// 渐隐效果的 8-bit 透明度桶：
/// - 渐隐窗口开始前（`age <= lifetime - fade`）恒返回 `255`，保证同帧生成的实例共享单一材质；
/// - 到达生命周期终点（`age >= lifetime`）恒返回 `0`；
/// - 随 `age` 单调非增，保证池内材质总数按每张图集严格有界（≤ 256）。
pub fn fade_alpha_bucket(age: f32, lifetime: f32, fade: f32) -> u8 {
    if !(age.is_finite() && lifetime.is_finite() && fade.is_finite())
        || lifetime <= 0.0
        || fade <= 0.0
        || age >= lifetime
    {
        return 0;
    }
    if age <= lifetime - fade {
        return u8::MAX;
    }
    let alpha = ((lifetime - age) / fade).clamp(0.0, 1.0);
    (alpha * 255.0 + 0.5) as u8
}

/// A suspended swapchain may still have a readable window image.
pub const fn screen_enabled(acquired: bool, image: bool, capture: bool) -> bool {
    image && (acquired || capture)
}

/// Views, compute and validated readbacks open the encoder lazily. Queue
/// uploads still need a submission even when no command buffer was encoded.
pub const fn submit_needed(encoded: bool, uploaded: bool) -> bool {
    encoded || uploaded
}

/// Half-open axis shared by camera viewports and nested GPU scissor rectangles.
pub fn clip_axis(start: u32, end: u32, lower: u32, upper: u32) -> Option<(u32, u32)> {
    let lo = start.max(lower);
    let hi = end.min(upper);
    (lo < hi).then_some((lo, hi))
}

/// Allocation is capped even when rounding the next power of two crosses
/// the device limit. A capped allocation must remain reusable next frame.
pub fn stream_capacity(current: u64, needed: u64, limit: u64) -> u64 {
    if current >= needed && current != 0 {
        return current;
    }
    needed
        .max(4096)
        .checked_next_power_of_two()
        .unwrap_or(u64::MAX)
        .min(limit)
}

/// Interleaved vertex stream shared by the world and UI passes.
pub const INSTANCE_BYTES: u64 = 160;

/// Byte range for the current view within a frame. Earlier views may still
/// reference the prefix when the queue flushes writes before submission.
pub fn instance_upload(first: u64, end: u64, limit: u64) -> Option<core::ops::Range<u64>> {
    if first > end || end > u64::from(u32::MAX) {
        return None;
    }
    let bytes = end * INSTANCE_BYTES;
    (bytes <= limit).then_some(first * INSTANCE_BYTES..bytes)
}

#[cfg(kani)]
#[kani::proof]
fn views_do_not_overwrite_prior_instances() {
    let first: u64 = kani::any();
    let end: u64 = kani::any();
    let limit: u64 = kani::any();
    let upload = instance_upload(first, end, limit);
    if let Some(range) = upload {
        assert!(end <= u64::from(u32::MAX));
        assert!(range.start <= range.end && range.end <= limit);
        assert_eq!(range.end - range.start, (end - first) * INSTANCE_BYTES);
        assert_eq!(range.start % 4, 0);
        let prefix = instance_upload(0, first, limit).unwrap();
        assert_eq!(prefix.end, range.start);
        kani::cover!(first == end, "empty view");
        kani::cover!(
            first > 0 && first < end && range.end == limit,
            "full multi-view stream"
        );
    } else {
        assert!(first > end || end > u64::from(u32::MAX) || end * INSTANCE_BYTES > limit);
        kani::cover!(end == u64::MAX, "index overflow");
        kani::cover!(first == 0 && end == 1 && limit == 159, "partial instance");
    }
}

#[cfg(kani)]
#[kani::proof]
fn camera_gates_and_fade_buckets_are_bounded_and_monotonic() {
    // 1. 静态离屏相机：首绘后必休眠，截图必唤醒且不下溢。
    let initial: u8 = kani::any();
    // 任意剩余帧数的一步归纳，包括休眠态和 u8 上限。
    let mut gate = StaticCameraGate::new(initial);
    assert!(gate.step(true));
    assert_eq!(gate.remaining(), initial);
    assert_eq!(gate.step(false), initial != 0);
    assert_eq!(gate.remaining(), initial.saturating_sub(1));
    if gate.remaining() == 0 {
        assert!(!gate.step(false));
        assert!(gate.step(true));
        assert!(!gate.step(false));
    }

    // 2. 覆盖相机与黑边相机：严格按需激活。
    let map_active: bool = kani::any();
    let has_overlay: bool = kani::any();
    assert_eq!(
        overlay_camera_active(map_active, has_overlay),
        map_active && has_overlay
    );
    let vp_pos: [u32; 2] = kani::any();
    let vp_size: [u32; 2] = kani::any();
    let win_size: [u32; 2] = kani::any();
    let full =
        vp_pos[0] == 0 && vp_pos[1] == 0 && vp_size[0] == win_size[0] && vp_size[1] == win_size[1];
    assert_eq!(letterbox_camera_active(vp_pos, vp_size, win_size), !full);

    // 3. 渐隐桶：渐隐前恒为 255（单材质共享），渐隐期内单调非增，终态为 0。
    let lifetime: f32 = 2.2;
    let fade: f32 = 0.45;
    let a1 = kani::any::<f32>().max(0.0).min(f32::MAX);
    let a2 = kani::any::<f32>().max(a1).min(f32::MAX);
    let b1 = fade_alpha_bucket(a1, lifetime, fade);
    let b2 = fade_alpha_bucket(a2, lifetime, fade);
    assert!(b1 >= b2);
    if a1 <= lifetime - fade {
        assert_eq!(b1, u8::MAX);
    }
    if a2 >= lifetime {
        assert_eq!(b2, 0);
    }

    kani::cover!(
        initial == 1 && gate.remaining() == 0,
        "last frame before sleep"
    );
    kani::cover!(initial == u8::MAX, "maximum initial frame count");
    kani::cover!(full, "16:9 full viewport disables letterbox camera");
    kani::cover!(
        b1 == u8::MAX && b2 > 0 && b2 < u8::MAX,
        "pre-fade shares 255 then fades"
    );
    kani::cover!(b2 == 0 && a1 < lifetime, "reaches zero at lifetime");
}

#[cfg(kani)]
#[kani::proof]
fn scissor_intersection_is_exact() {
    let [a, b, c, d, point]: [u32; 5] = kani::any();
    let clipped = clip_axis(a, b, c, d);
    let inside = a <= point && point < b && c <= point && point < d;
    assert_eq!(
        clipped.is_some_and(|(x, y)| x <= point && point < y),
        inside
    );
    if let Some((x, y)) = clipped {
        assert!(x >= a && x >= c && y <= b && y <= d && x < y);
        assert_eq!(x + (y - x), y);
        assert_eq!(clip_axis(x, y, c, d), clipped);
        kani::cover!(x > a && y < b, "both edges clipped");
        kani::cover!(y == u32::MAX, "largest exclusive end");
    } else {
        assert!(a >= b || c >= d || a >= d || c >= b);
        kani::cover!(b == c && a < b && c < d, "touching edges");
    }
}

#[cfg(kani)]
#[kani::proof]
fn multi_view_stream_fits_after_growth() {
    let first = u64::from(kani::any::<u32>());
    let end = u64::from(kani::any::<u32>());
    let limit: u64 = kani::any();
    if let Some(next) = instance_upload(first, end, limit) {
        let prefix = instance_upload(0, first, limit).unwrap();
        let old = stream_capacity(0, prefix.end, limit);
        let capacity = stream_capacity(old, next.end, limit);
        assert!(prefix.end <= old && old <= capacity && capacity <= limit);
        assert_eq!(next.start, prefix.end);
        assert!(next.end <= capacity && next.start <= next.end);
        assert_eq!(capacity > old, next.end > old);
        assert_eq!(stream_capacity(capacity, next.end, limit), capacity);
        kani::cover!(
            first > 0 && capacity > old && capacity == limit,
            "capped growth"
        );
        kani::cover!(first > 0 && first < end && old == capacity, "reuse prefix");
        kani::cover!(capacity > old && capacity < limit, "geometric growth");
    }
}

#[cfg(kani)]
#[kani::proof]
fn suspended_screen_preserves_readback_and_skips_idle_submit() {
    let [
        acquired,
        image,
        capture,
        view,
        compute,
        offscreen,
        readback,
        uploaded,
    ]: [bool; 8] = kani::any();
    let screen = screen_enabled(acquired, image, capture);
    let drawn = screen && view;
    let screenshot = image && capture;
    let encoded = drawn || compute || offscreen || readback || screenshot;
    let submit = submit_needed(encoded, uploaded);
    assert_eq!(screen, image && (acquired || capture));
    assert_eq!(
        submit,
        (image && acquired && view) || screenshot || compute || offscreen || readback || uploaded
    );
    kani::cover!(!acquired && image && !submit, "occluded and idle");
    kani::cover!(
        !acquired && screenshot && !view && submit,
        "screenshot without draw"
    );
    kani::cover!(!screen && offscreen && submit, "offscreen only");
    kani::cover!(
        !screen && !compute && !offscreen && !uploaded && readback && submit,
        "buffer readback only"
    );
    kani::cover!(!encoded && uploaded && submit, "upload only");
}

#[cfg(test)]
mod model;

/// Native host surface state. A replacement always emits a release before the
/// new handle becomes observable, so wgpu never sees two swapchains for a view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceLifecycle {
    Detached,
    Attached(u32),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceEvent {
    Attach(u32),
    Resize,
    Detach,
}
pub const fn surface_transition(
    state: SurfaceLifecycle,
    event: SurfaceEvent,
) -> (SurfaceLifecycle, bool) {
    match event {
        SurfaceEvent::Attach(id) => match state {
            SurfaceLifecycle::Detached => (SurfaceLifecycle::Attached(id), false),
            SurfaceLifecycle::Attached(old) if old == id => (state, false),
            _ => (SurfaceLifecycle::Attached(id), true),
        },
        // Resize reconfigures the existing surface in `Host::acquire` and
        // therefore does not release the GPU allocation.
        SurfaceEvent::Resize => (state, false),
        SurfaceEvent::Detach => match state {
            SurfaceLifecycle::Detached => (state, false),
            _ => (SurfaceLifecycle::Detached, true),
        },
    }
}
#[cfg(kani)]
#[kani::proof]
fn surface_lifecycle_covers_all_states_and_events() {
    let attached = kani::any::<bool>();
    let id = kani::any::<u32>();
    let next_id = kani::any::<u32>();
    let state = if attached {
        SurfaceLifecycle::Attached(id)
    } else {
        SurfaceLifecycle::Detached
    };
    let event = match kani::any::<u8>() % 3 {
        0 => SurfaceEvent::Attach(next_id),
        1 => SurfaceEvent::Resize,
        _ => SurfaceEvent::Detach,
    };
    let (after, released) = surface_transition(state, event);
    match event {
        SurfaceEvent::Attach(next) => {
            assert_eq!(after, SurfaceLifecycle::Attached(next));
            assert_eq!(released, attached && id != next);
        }
        SurfaceEvent::Resize => {
            assert_eq!(after, state);
            assert!(!released);
        }
        SurfaceEvent::Detach => {
            assert_eq!(after, SurfaceLifecycle::Detached);
            assert_eq!(released, !matches!(state, SurfaceLifecycle::Detached));
        }
    }
    let attach = matches!(event, SurfaceEvent::Attach(_));
    kani::cover!(!attached && attach && !released, "initial attach");
    kani::cover!(attached && attach && released, "replacement attach");
    kani::cover!(attached && attach && !released, "same attach");
    kani::cover!(
        attached && matches!(event, SurfaceEvent::Detach) && released,
        "release on detach"
    );
    kani::cover!(
        attached && matches!(event, SurfaceEvent::Resize) && !released,
        "resize in place"
    );
}
#[cfg(test)]
mod surface_tests {
    use super::*;
    #[test]
    fn replacement_is_release_then_attach() {
        assert_eq!(
            surface_transition(SurfaceLifecycle::Attached(1), SurfaceEvent::Attach(2)),
            (SurfaceLifecycle::Attached(2), true)
        );
        assert_eq!(
            surface_transition(SurfaceLifecycle::Attached(1), SurfaceEvent::Attach(1)),
            (SurfaceLifecycle::Attached(1), false)
        );
        assert_eq!(
            surface_transition(SurfaceLifecycle::Attached(1), SurfaceEvent::Detach),
            (SurfaceLifecycle::Detached, true)
        );
    }
}
