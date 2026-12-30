//! CSS `transition` and `@keyframes` animation engine with settled sleep convergence.

use crate::dom::{NodeId, sheet::LiveSheet};
use pipit_css::{
    AnimationDirection, AnimationFillMode, AnimationIterationCount, AnimationSpec, ComputedStyle,
    ComputedTransform, CssColor, KeyframesRule, PropertyId, StyleContext, TimingFunction,
    TransformOp,
    affine::{interpolate_resolved_transform_ops, resolve_transform_ops_px},
    computed::{interpolate_color, interpolate_f32, interpolate_transform},
    resolve::resolve_keyframe_decl,
};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnimProperty {
    Opacity,
    BackgroundColor,
    Color,
    BorderTopColor,
    BorderRightColor,
    BorderBottomColor,
    BorderLeftColor,
    Transform,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnimTransform {
    pub fallback: ComputedTransform,
    pub ops: Option<Vec<TransformOp>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AnimValue {
    Scalar(f32),
    Color(CssColor),
    Transform(AnimTransform),
}

impl AnimValue {
    fn lerp(&self, other: &Self, t: f32) -> Self {
        match (self, other) {
            (Self::Scalar(a), Self::Scalar(b)) => Self::Scalar(interpolate_f32(*a, *b, t)),
            (Self::Color(a), Self::Color(b)) => Self::Color(interpolate_color(*a, *b, t)),
            (Self::Transform(a), Self::Transform(b)) => {
                let fallback = interpolate_transform(a.fallback, b.fallback, t);
                let ops = match (&a.ops, &b.ops) {
                    (Some(oa), Some(ob)) => interpolate_resolved_transform_ops(oa, ob, t),
                    _ => None,
                };
                Self::Transform(AnimTransform { fallback, ops })
            }
            (_, b) => b.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ActiveTransition {
    pub property: AnimProperty,
    pub from: AnimValue,
    pub to: AnimValue,
    pub start_ms: u64,
    pub delay_ms: f32,
    pub duration_ms: f32,
    pub timing: TimingFunction,
}

#[derive(Clone, Debug)]
pub struct ActiveAnimation {
    pub spec: AnimationSpec,
    pub start_ms: u64,
    /// `true` once a finite animation has completed and settled (for both `forwards` and `none`).
    pub settled: bool,
}

#[derive(Clone, Copy)]
pub(in crate::dom) struct AnimFrameCtx<'a> {
    pub now_ms: u64,
    pub box_size: (f32, f32),
    pub sheets: &'a [LiveSheet],
    pub ctx: &'a StyleContext,
}

impl<'a> AnimFrameCtx<'a> {
    fn keyframes(self, name: &str) -> Option<&'a KeyframesRule> {
        self.sheets
            .iter()
            .rev()
            .find_map(|s| s.stylesheet.keyframes(name))
    }
}

/// Only these fields may be changed by sampling or by paint (radius and
/// inherited color). Restore them without cloning the entire cascade.
pub(in crate::dom) fn reset_sample(base: &ComputedStyle, style: &mut ComputedStyle) {
    style.opacity = base.opacity;
    style.background_color = base.background_color;
    style.color = base.color;
    style.inherits_color = base.inherits_color;
    style.border = base.border;
    style.transform = base.transform;
    style.transform_animated = base.transform_animated;
    if style.transform_ops != base.transform_ops {
        style.transform_ops.clone_from(&base.transform_ops);
    }
}

#[derive(Default)]
pub(in crate::dom) struct AnimationStore {
    pub transitions: HashMap<NodeId, smallvec::SmallVec<[ActiveTransition; 2]>>,
    pub animations: HashMap<NodeId, Vec<ActiveAnimation>>,
}

impl AnimationStore {
    /// Returns `true` only when at least one transition or non-settled animation requires ticking.
    pub fn has_active(&self) -> bool {
        !self.transitions.is_empty()
            || self
                .animations
                .values()
                .any(|list| list.iter().any(|a| !a.settled))
    }

    /// Returns `true` if `id` has any active transition, running animation, or settled fill.
    pub fn has_any_for(&self, id: NodeId) -> bool {
        self.transitions.contains_key(&id) || self.animations.contains_key(&id)
    }

    pub fn active_node_ids(&self, out: &mut Vec<NodeId>) {
        out.clear();
        out.extend(self.transitions.keys().copied());
        for (&id, list) in &self.animations {
            if list.iter().any(|a| !a.settled) && !self.transitions.contains_key(&id) {
                out.push(id);
            }
        }
    }

    pub fn remove_node(&mut self, id: NodeId) {
        self.transitions.remove(&id);
        self.animations.remove(&id);
    }

    /// Compare previous and next `base_computed` styles, starting transitions only for properties
    /// whose cascade target changed. In-flight transitions whose target did not change are never reset.
    pub fn trigger_transitions(
        &mut self,
        id: NodeId,
        frame: AnimFrameCtx<'_>,
        prev_base: &ComputedStyle,
        current_effective: &ComputedStyle,
        next_base: &ComputedStyle,
    ) {
        if next_base.transitions.is_empty() {
            self.transitions.remove(&id);
            return;
        }
        for (prop, css_name) in AnimProperty::ALL {
            if prop == AnimProperty::Transform
                && prev_base.transform_ops == next_base.transform_ops
                && prev_base.transform_origin == next_base.transform_origin
            {
                continue;
            }
            let next_val = prop.value(next_base, frame);
            if prop.value(prev_base, frame) == next_val {
                continue;
            }
            let matching = next_base.transitions.iter().rfind(|t| {
                t.duration_ms > 0.0
                    && (t.property == "all"
                        || t.property == css_name
                        || (t.property == "border-color" && css_name.starts_with("border-")))
            });
            let Some(spec) = matching else {
                if let Some(list) = self.transitions.get_mut(&id) {
                    list.retain(|t| t.property != prop);
                    if list.is_empty() {
                        self.transitions.remove(&id);
                    }
                }
                continue;
            };
            let list = self.transitions.entry(id).or_default();
            let from = list
                .iter()
                .find(|t| t.property == prop)
                .map(|t| sample_transition(t, frame.now_ms))
                .unwrap_or_else(|| prop.value(current_effective, frame));
            list.retain(|t| t.property != prop);
            list.push(ActiveTransition {
                property: prop,
                from,
                to: next_val,
                start_ms: frame.now_ms,
                delay_ms: spec.delay_ms,
                duration_ms: spec.duration_ms,
                timing: spec.timing,
            });
        }
    }

    pub fn sync_animations(&mut self, id: NodeId, now_ms: u64, base: &ComputedStyle) {
        if base.animations.is_empty() {
            self.animations.remove(&id);
            return;
        }
        if self
            .animations
            .get(&id)
            .is_some_and(|anims| anims.iter().map(|a| &a.spec).eq(&base.animations))
        {
            return;
        }
        let mut prev = self.animations.remove(&id).unwrap_or_default();
        let mut next = Vec::with_capacity(base.animations.len());
        for spec in &base.animations {
            if let Some(pos) = prev.iter().position(|a| a.spec == *spec) {
                next.push(prev.swap_remove(pos));
            } else {
                next.push(ActiveAnimation {
                    spec: spec.clone(),
                    start_ms: now_ms,
                    settled: false,
                });
            }
        }
        self.animations.insert(id, next);
    }

    /// Re-apply active transitions and settled/running keyframes onto `computed` starting from `base`,
    /// without advancing settlement flags (used immediately after restyle to prevent 1-frame snaps).
    pub fn apply_snapshot(
        &self,
        id: NodeId,
        frame: AnimFrameCtx<'_>,
        base: &ComputedStyle,
        computed: &mut ComputedStyle,
    ) {
        let AnimFrameCtx {
            now_ms,
            box_size,
            ctx,
            ..
        } = frame;
        computed.transform = base.resolve_computed_transform(box_size.0, box_size.1, ctx);
        computed.transform_animated = false;

        if let Some(list) = self.transitions.get(&id) {
            for tr in list {
                let val = sample_transition(tr, now_ms);
                apply_anim_value(computed, tr.property, val);
            }
        }

        if let Some(list) = self.animations.get(&id) {
            for anim in list {
                let Some(kf) = frame.keyframes(&anim.spec.name) else {
                    continue;
                };
                let (progress, _) = compute_anim_progress(anim, now_ms);
                if let Some(p) = progress {
                    apply_keyframes(computed, kf, p, box_size, ctx);
                }
            }
        }
    }

    /// Advance active transitions and keyframes at `now_ms`, marking all finished finite animations
    /// settled (retaining them until CSS stops declaring them so subsequent restyles never replay).
    /// Returns `(changed, still_running)`.
    pub fn tick_node(
        &mut self,
        id: NodeId,
        frame: AnimFrameCtx<'_>,
        base: &ComputedStyle,
        computed: &mut ComputedStyle,
    ) -> (bool, bool) {
        let AnimFrameCtx {
            now_ms,
            box_size,
            ctx,
            ..
        } = frame;
        let sample = |s: &ComputedStyle| {
            (
                s.opacity,
                s.background_color,
                s.color,
                s.inherits_color,
                s.border,
                s.transform,
                s.transform_animated,
            )
        };
        let prev = sample(computed);
        let ops =
            (computed.transform_ops != base.transform_ops).then(|| computed.transform_ops.clone());
        reset_sample(base, computed);
        computed.transform = base.resolve_computed_transform(box_size.0, box_size.1, ctx);
        computed.transform_animated = false;
        let mut running = false;

        if let Some(list) = self.transitions.get_mut(&id) {
            list.retain(|tr| {
                let val = sample_transition(tr, now_ms);
                apply_anim_value(computed, tr.property, val);
                let end_ms = tr.start_ms as f64 + f64::from(tr.delay_ms + tr.duration_ms);
                let active = (now_ms as f64) < end_ms;
                running |= active;
                active
            });
            if list.is_empty() {
                self.transitions.remove(&id);
            }
        }

        if let Some(list) = self.animations.get_mut(&id) {
            list.retain_mut(|anim| {
                let Some(kf) = frame.keyframes(&anim.spec.name) else {
                    return false;
                };
                if anim.settled {
                    if let (Some(p), _) = compute_anim_progress(anim, now_ms) {
                        apply_keyframes(computed, kf, p, box_size, ctx);
                    }
                    return true;
                }
                let (progress, alive) = compute_anim_progress(anim, now_ms);
                if let Some(p) = progress {
                    apply_keyframes(computed, kf, p, box_size, ctx);
                }
                if alive {
                    running = true;
                } else {
                    anim.settled = true;
                }
                true
            });
            if list.is_empty() {
                self.animations.remove(&id);
            }
        }

        (
            sample(computed) != prev
                || computed.transform_ops != *ops.as_ref().unwrap_or(&base.transform_ops),
            running,
        )
    }
}

impl AnimProperty {
    const ALL: [(Self, &'static str); 8] = [
        (Self::Opacity, "opacity"),
        (Self::BackgroundColor, "background-color"),
        (Self::Color, "color"),
        (Self::BorderTopColor, "border-top-color"),
        (Self::BorderRightColor, "border-right-color"),
        (Self::BorderBottomColor, "border-bottom-color"),
        (Self::BorderLeftColor, "border-left-color"),
        (Self::Transform, "transform"),
    ];

    fn value(self, style: &ComputedStyle, frame: AnimFrameCtx<'_>) -> AnimValue {
        match self {
            Self::Opacity => AnimValue::Scalar(style.opacity),
            Self::BackgroundColor => AnimValue::Color(style.background_color),
            Self::Color => AnimValue::Color(style.color),
            Self::BorderTopColor => AnimValue::Color(style.border.top_color),
            Self::BorderRightColor => AnimValue::Color(style.border.right_color),
            Self::BorderBottomColor => AnimValue::Color(style.border.bottom_color),
            Self::BorderLeftColor => AnimValue::Color(style.border.left_color),
            Self::Transform => {
                let (w, h) = frame.box_size;
                let fallback = if style.transform_animated {
                    style.transform
                } else {
                    style.resolve_computed_transform(w, h, frame.ctx)
                };
                let ops = (!style.transform_animated)
                    .then(|| resolve_transform_ops_px(&style.transform_ops, w, h, frame.ctx));
                AnimValue::Transform(AnimTransform { fallback, ops })
            }
        }
    }
}

fn sample_transition(tr: &ActiveTransition, now_ms: u64) -> AnimValue {
    let elapsed = (now_ms as f64 - tr.start_ms as f64 - f64::from(tr.delay_ms)) as f32;
    if elapsed <= 0.0 {
        return tr.from.clone();
    }
    if tr.duration_ms <= 0.0 || elapsed >= tr.duration_ms {
        return tr.to.clone();
    }
    let t = tr.timing.sample(elapsed / tr.duration_ms);
    tr.from.lerp(&tr.to, t)
}

fn compute_anim_progress(anim: &ActiveAnimation, now_ms: u64) -> (Option<f32>, bool) {
    let elapsed = (now_ms as f64 - anim.start_ms as f64 - f64::from(anim.spec.delay_ms)) as f32;
    if elapsed < 0.0 {
        let p = matches!(
            anim.spec.fill_mode,
            AnimationFillMode::Backwards | AnimationFillMode::Both
        )
        .then_some(orient(anim.spec.direction, 0, 0.0));
        return (p, true);
    }
    let cycle = elapsed / anim.spec.duration_ms.max(1.0);
    let (iter_idx, raw_t, alive) = match anim.spec.iterations {
        AnimationIterationCount::Infinite => (cycle.floor() as u32, cycle.fract(), true),
        AnimationIterationCount::Finite(n) => {
            if n == 0 {
                return (None, false);
            }
            if cycle >= n as f32 {
                let last_idx = n - 1;
                let final_p = matches!(
                    anim.spec.fill_mode,
                    AnimationFillMode::Forwards | AnimationFillMode::Both
                )
                .then_some(1.0);
                return (
                    final_p.map(|p| orient(anim.spec.direction, last_idx, p)),
                    false,
                );
            }
            (cycle.floor() as u32, cycle.fract(), true)
        }
    };
    let oriented = orient(anim.spec.direction, iter_idx, raw_t);
    (Some(anim.spec.timing.sample(oriented)), alive)
}

fn orient(direction: AnimationDirection, iter_idx: u32, t: f32) -> f32 {
    match direction {
        AnimationDirection::Normal => t,
        AnimationDirection::Reverse => 1.0 - t,
        AnimationDirection::Alternate => {
            if iter_idx % 2 == 1 {
                1.0 - t
            } else {
                t
            }
        }
        AnimationDirection::AlternateReverse => {
            if iter_idx.is_multiple_of(2) {
                1.0 - t
            } else {
                t
            }
        }
    }
}

fn apply_keyframes(
    style: &mut ComputedStyle,
    kf: &KeyframesRule,
    progress: f32,
    box_size: (f32, f32),
    ctx: &StyleContext,
) {
    if kf.stops.is_empty() {
        return;
    }
    let mut prev_stop = &kf.stops[0];
    let mut next_stop = kf.stops.last().unwrap();
    for stop in &kf.stops {
        if stop.offset <= progress {
            prev_stop = stop;
        }
        if stop.offset >= progress {
            next_stop = stop;
            break;
        }
    }
    let span = (next_stop.offset - prev_stop.offset).max(1e-5);
    let local_t = ((progress - prev_stop.offset) / span).clamp(0.0, 1.0);
    let mut from_style = style.clone();
    let mut to_style = style.clone();
    for decl in &prev_stop.declarations {
        if let Some(v) = resolve_keyframe_decl(decl, &style.custom_vars) {
            pipit_css::resolve::apply_value(&mut from_style, &decl.property, &v, ctx);
        }
    }
    for decl in &next_stop.declarations {
        if let Some(v) = resolve_keyframe_decl(decl, &style.custom_vars) {
            pipit_css::resolve::apply_value(&mut to_style, &decl.property, &v, ctx);
        }
    }
    from_style.transform = from_style.resolve_computed_transform(box_size.0, box_size.1, ctx);
    to_style.transform = to_style.resolve_computed_transform(box_size.0, box_size.1, ctx);

    for decl in prev_stop.declarations.iter().chain(&next_stop.declarations) {
        match decl.property {
            PropertyId::Opacity => {
                style.opacity = interpolate_f32(from_style.opacity, to_style.opacity, local_t);
            }
            PropertyId::BackgroundColor => {
                style.background_color = interpolate_color(
                    from_style.background_color,
                    to_style.background_color,
                    local_t,
                );
            }
            PropertyId::Color => {
                style.color = interpolate_color(from_style.color, to_style.color, local_t);
                style.inherits_color = false;
            }
            PropertyId::Transform => {
                let from_ops = resolve_transform_ops_px(
                    &from_style.transform_ops,
                    box_size.0,
                    box_size.1,
                    ctx,
                );
                let to_ops =
                    resolve_transform_ops_px(&to_style.transform_ops, box_size.0, box_size.1, ctx);
                style.transform =
                    interpolate_transform(from_style.transform, to_style.transform, local_t);
                if let Some(ops) = interpolate_resolved_transform_ops(&from_ops, &to_ops, local_t) {
                    style.transform_ops = ops;
                    style.transform_animated = false;
                } else {
                    style.transform_animated = true;
                }
            }
            _ => {}
        }
    }
}

fn apply_anim_value(style: &mut ComputedStyle, prop: AnimProperty, val: AnimValue) {
    match (prop, val) {
        (AnimProperty::Opacity, AnimValue::Scalar(v)) => style.opacity = v.clamp(0.0, 1.0),
        (AnimProperty::BackgroundColor, AnimValue::Color(c)) => style.background_color = c,
        (AnimProperty::Color, AnimValue::Color(c)) => {
            style.inherits_color = false;
            style.color = c;
        }
        (AnimProperty::BorderTopColor, AnimValue::Color(c)) => style.border.top_color = c,
        (AnimProperty::BorderRightColor, AnimValue::Color(c)) => style.border.right_color = c,
        (AnimProperty::BorderBottomColor, AnimValue::Color(c)) => style.border.bottom_color = c,
        (AnimProperty::BorderLeftColor, AnimValue::Color(c)) => style.border.left_color = c,
        (AnimProperty::Transform, AnimValue::Transform(tf)) => {
            style.transform = tf.fallback;
            if let Some(ops) = tf.ops {
                style.transform_ops = ops;
                style.transform_animated = false;
            } else {
                style.transform_animated = true;
            }
        }
        _ => {}
    }
}
