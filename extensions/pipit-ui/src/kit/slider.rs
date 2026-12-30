//! Retained [`Slider`] component with pointer dragging, keyboard fine-tuning, and finite `[min, max]` clamping.

use crate::dom::{Document, Key, NodeId};

/// Declarative properties for [`Slider`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliderProps<'a> {
    pub id: Option<&'a str>,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub value: f32,
    pub disabled: bool,
}

impl Default for SliderProps<'_> {
    fn default() -> Self {
        Self {
            id: None,
            min: 0.0,
            max: 1.0,
            step: 0.01,
            value: 0.0,
            disabled: false,
        }
    }
}

/// Retained DOM handles and interactive drag state for [`Slider`].
#[derive(Clone, Debug)]
pub struct SliderState {
    pub root: NodeId,
    pub track: NodeId,
    pub fill: NodeId,
    pub thumb: NodeId,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub value: f32,
    pub disabled: bool,
    pub dragging: bool,
}

impl SliderState {
    pub fn fraction(&self) -> f32 {
        Slider::fraction_from_value(self.value, self.min, self.max)
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging
    }
}

/// Sanitize bounds so `(min, max)` are finite with `min <= max`, and `step` is finite and non-negative.
pub fn sanitize_bounds(min: f32, max: f32, step: f32) -> (f32, f32, f32) {
    let min = if min.is_finite() { min } else { 0.0 };
    let max = if max.is_finite() { max } else { min.max(1.0) };
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    let step = if step.is_finite() && step > 0.0 {
        step
    } else {
        ((hi - lo) * 0.05).max(0.01)
    };
    (lo, hi, step)
}

/// Clamp any float to finite `[min, max]`, falling back to `min` for non-finite values.
pub fn clamp_finite(value: f32, min: f32, max: f32) -> f32 {
    let (lo, hi, _) = sanitize_bounds(min, max, 0.01);
    if !value.is_finite() {
        return lo;
    }
    value.clamp(lo, hi)
}

/// Retained horizontal slider supporting pointer drag and keyboard arrow / Home / End adjustment.
pub struct Slider;

impl Slider {
    /// Convert a value within `[min, max]` to a clamped `[0.0, 1.0]` fraction.
    pub fn fraction_from_value(value: f32, min: f32, max: f32) -> f32 {
        let (lo, hi, _) = sanitize_bounds(min, max, 0.01);
        let span = hi - lo;
        if span <= 1e-6 {
            return 0.0;
        }
        ((clamp_finite(value, lo, hi) - lo) / span).clamp(0.0, 1.0)
    }

    /// Map a horizontal pointer position across a track `[track_x, track_x + track_width]`
    /// to a finite value clamped in `[min, max]`.
    pub fn value_from_x(track_x: f32, track_width: f32, pointer_x: f32, min: f32, max: f32) -> f32 {
        let (lo, hi, _) = sanitize_bounds(min, max, 0.01);
        if !(track_x.is_finite() && track_width.is_finite() && pointer_x.is_finite())
            || track_width <= 1e-5
        {
            return lo;
        }
        let frac = ((pointer_x - track_x) / track_width).clamp(0.0, 1.0);
        (lo + (hi - lo) * frac).clamp(lo, hi)
    }

    pub fn mount(doc: &mut Document, parent: NodeId, props: &SliderProps<'_>) -> SliderState {
        let (min, max, step) = sanitize_bounds(props.min, props.max, props.step);
        let value = clamp_finite(props.value, min, max);

        let root = crate::kit::create_kit_element(doc, parent, "div", "kit-slider", props.id);
        doc.set_focusable(root, true);
        doc.set_disabled(root, props.disabled);

        let track = crate::kit::create_kit_element(doc, root, "div", "kit-slider-track", None);
        let fill = crate::kit::create_kit_element(doc, track, "div", "kit-slider-fill", None);
        let thumb = crate::kit::create_kit_element(doc, track, "div", "kit-slider-thumb", None);

        let state = SliderState {
            root,
            track,
            fill,
            thumb,
            min,
            max,
            step,
            value,
            disabled: props.disabled,
            dragging: false,
        };
        Self::sync_visuals(doc, &state);
        state
    }

    pub fn patch(doc: &mut Document, state: &mut SliderState, props: &SliderProps<'_>) {
        doc.set_id(state.root, props.id);
        let (min, max, step) = sanitize_bounds(props.min, props.max, props.step);
        state.min = min;
        state.max = max;
        state.step = step;
        state.disabled = props.disabled;
        if state.disabled {
            state.dragging = false;
        }
        doc.set_disabled(state.root, state.disabled);
        state.value = clamp_finite(props.value, min, max);
        Self::sync_visuals(doc, state);
    }

    /// Begin pointer drag if `(x, y)` hits the slider root or track.
    /// Returns `Some(new_value)` when drag begins.
    pub fn on_pointer_down(
        doc: &mut Document,
        state: &mut SliderState,
        x: f32,
        y: f32,
    ) -> Option<f32> {
        if state.disabled || !(x.is_finite() && y.is_finite()) {
            return None;
        }
        if !doc.hit_subtree(state.root, x, y) {
            return None;
        }
        let (x, _) = doc.local_point(state.track, x, y)?;
        state.dragging = true;
        doc.set_focus_node(Some(state.root), false);
        let next = Self::value_from_x(
            0.0,
            doc.layout_box(state.track).width,
            x,
            state.min,
            state.max,
        );
        state.value = next;
        Self::sync_visuals(doc, state);
        Some(next)
    }

    /// Continue an active drag at viewport coordinates, clamping to `[min, max]`.
    pub fn on_pointer_move(
        doc: &mut Document,
        state: &mut SliderState,
        x: f32,
        y: f32,
    ) -> Option<f32> {
        if state.disabled {
            if state.dragging {
                Self::cancel_drag(doc, state);
            }
            return None;
        }
        if !state.dragging || !x.is_finite() || !y.is_finite() {
            return None;
        }
        let (x, _) = doc.local_point(state.track, x, y)?;
        let next = Self::value_from_x(
            0.0,
            doc.layout_box(state.track).width,
            x,
            state.min,
            state.max,
        );
        if (next - state.value).abs() <= 1e-6 {
            return None;
        }
        state.value = next;
        Self::sync_visuals(doc, state);
        Some(next)
    }

    /// End pointer drag on release, cancel, or window focus loss, clearing `.is-dragging` in DOM.
    pub fn on_pointer_up(doc: &mut Document, state: &mut SliderState) {
        if state.dragging {
            state.dragging = false;
            doc.set_class(state.root, "is-dragging", false);
        }
    }

    /// Alias for releasing an active drag on cancel or focus loss, clearing `.is-dragging` in DOM.
    pub fn cancel_drag(doc: &mut Document, state: &mut SliderState) {
        Self::on_pointer_up(doc, state);
    }

    /// Adjust value via keyboard (`ArrowLeft`/`ArrowRight`/`ArrowUp`/`ArrowDown`/`Home`/`End`).
    /// Returns `Some(new_value)` when the value changes.
    pub fn on_key_down(
        doc: &mut Document,
        state: &mut SliderState,
        key: Key,
        shift: bool,
    ) -> Option<f32> {
        if state.disabled {
            return None;
        }
        let mult = if shift { 5.0 } else { 1.0 };
        let candidate = match key {
            Key::ArrowLeft | Key::ArrowDown => state.value - state.step * mult,
            Key::ArrowRight | Key::ArrowUp => state.value + state.step * mult,
            Key::Home => state.min,
            Key::End => state.max,
            _ => return None,
        };
        let next = clamp_finite(candidate, state.min, state.max);
        if (next - state.value).abs() <= 1e-6 {
            return None;
        }
        state.value = next;
        Self::sync_visuals(doc, state);
        Some(next)
    }

    fn sync_visuals(doc: &mut Document, state: &SliderState) {
        let pct = state.fraction() * 100.0;
        let width_str = format!("{pct:.3}%");
        doc.set_inline_style(state.fill, "width", &width_str);
        doc.set_inline_style(state.thumb, "left", &width_str);
        doc.set_class(state.root, "is-dragging", state.dragging);
    }
}
