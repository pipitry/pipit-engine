use super::{Entry, SurfaceId, UiStack, UiSurface, finite};
use crate::{
    Rasterizer,
    dom::{Key, PointerButton, UiInputEvent as Event},
};

/// Line deltas are logical, pixel deltas physical. Positive Y scrolls up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelDelta {
    pub lines: [f32; 2],
    pub pixels: [f32; 2],
}

impl WheelDelta {
    pub fn logical(self, scale: f32, line_height: f32) -> Option<[f32; 2]> {
        if !scale.is_finite() || scale <= 0. {
            return None;
        }
        finite(std::array::from_fn(|i| {
            self.lines[i] * line_height + self.pixels[i] / scale
        }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MouseAction {
    Move,
    Down,
    Up,
    Wheel(WheelDelta),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    Start,
    Move,
    End,
    Cancel,
}

/// Primary buttons only. Positions are physical **window** pixels, not SDL
/// normalized touch coordinates. Forward focus edges even in skipped frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SurfaceInput {
    Focus(bool),
    KeyDown {
        key: Key,
        shift: bool,
    },
    Mouse {
        device: u32,
        position: [f32; 2],
        action: MouseAction,
    },
    PointerLeave,
    Touch {
        device: u64,
        finger: u64,
        position: [f32; 2],
        phase: TouchPhase,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Pointer {
    Mouse(u32),
    Touch(u64, u64),
}

/// One primary gesture, independent of DOM focus, press_seq and active_node.
/// A document rebind retires this before any input can reach the new tree.
#[derive(Clone, Copy)]
pub(super) struct Capture {
    source: Pointer,
    last: [f32; 2],
    modal_epoch: u64,
}

impl<R: Rasterizer> UiSurface<R> {
    fn accepts(&self) -> bool {
        self.active() && self.accepts_input
    }

    fn contains(&self, p: [f32; 2]) -> bool {
        self.viewport.is_some_and(|v| {
            (0..2).all(|i| {
                let d = p[i] - self.origin[i] as f32;
                d >= 0. && d < v.physical[i] as f32
            })
        })
    }

    fn blocks(&self, p: [f32; 2]) -> bool {
        self.accepts()
            && self.contains(p)
            && (self.document().modal_root().is_some()
                || self
                    .physical_to_logical(p)
                    .is_some_and(|[x, y]| self.document().hit_tree().hit_test(x, y).is_some()))
    }
}

impl<R: Rasterizer> Entry<R> {
    fn end_capture(&mut self) {
        self.host.capture = None;
        self.surface.runtime.send(Event::TouchCancel);
    }
}

impl<R: Rasterizer> UiStack<R> {
    pub(super) fn cancel_all(&mut self) {
        self.cursor = None;
        for entry in self.surfaces.values_mut() {
            entry.host.capture = None;
            entry.surface.cancel();
        }
    }

    fn owner(&self) -> Option<(SurfaceId, Capture)> {
        self.order
            .iter()
            .find_map(|&id| Some((id, self.surfaces[id].host.capture?)))
    }

    fn hit(&self, p: [f32; 2]) -> Option<SurfaceId> {
        self.order
            .iter()
            .rev()
            .copied()
            .find(|&id| self.surfaces[id].surface.blocks(p))
    }

    /// Reconcile stationary pointers after layout, layer and gate changes. A
    /// higher hit cancels a lower capture; a lower hit never steals a release.
    pub(super) fn reconcile(&mut self) {
        if !self.focused {
            return;
        }
        if let Some((id, capture)) = self.owner() {
            let outside = matches!(capture.source, Pointer::Mouse(_))
                && !self.surfaces[id].surface.contains(capture.last);
            if outside || self.capture_invalid(id, capture, capture.last) {
                self.surfaces[id].end_capture();
            } else if matches!(capture.source, Pointer::Touch(..)) {
                return;
            }
        }
        let target = self
            .cursor
            .and_then(|p| self.owner().map(|(id, _)| id).or_else(|| self.hit(p)));
        self.leave_others(target);
        if let (Some(id), Some(p)) = (target, self.cursor) {
            let s = &mut self.surfaces[id].surface;
            if let Some([x, y]) = s.physical_to_logical(p) {
                s.runtime.send(Event::PointerMove { x, y });
            }
        }
    }

    fn capture_invalid(&self, id: SurfaceId, capture: Capture, p: [f32; 2]) -> bool {
        self.surfaces[id].surface.document().modal_epoch() != capture.modal_epoch
            || self
                .order
                .iter()
                .rev()
                .take_while(|&&key| key != id)
                .any(|&key| self.surfaces[key].surface.blocks(p))
    }

    fn leave_others(&mut self, target: Option<SurfaceId>) {
        for &id in &self.order {
            let s = &mut self.surfaces[id].surface;
            if Some(id) != target && s.document().hovered_node().is_some() {
                s.runtime.send(Event::PointerLeave);
            }
        }
    }

    /// Observe physical edges even when a resize error prevents DOM dispatch.
    /// Never promote another finger in the middle of a primary sequence.
    pub(super) fn track_window_input(&mut self, event: SurfaceInput) -> bool {
        match event {
            SurfaceInput::Focus(focused) => {
                self.focused = focused;
                if !focused {
                    self.primary_touch = None;
                }
                true
            }
            _ if !self.focused => false,
            SurfaceInput::Touch {
                device,
                finger,
                phase,
                ..
            } => {
                let key = Some((device, finger));
                match phase {
                    TouchPhase::Start if self.primary_touch.is_none() => self.primary_touch = key,
                    TouchPhase::Start => return false,
                    _ if self.primary_touch != key => return false,
                    TouchPhase::End | TouchPhase::Cancel => self.primary_touch = None,
                    TouchPhase::Move => (),
                }
                true
            }
            _ => true,
        }
    }

    pub(super) fn route(&mut self, event: SurfaceInput) {
        match event {
            SurfaceInput::Focus(focused) => {
                if !focused {
                    self.cursor = None;
                    // Reflow :active/:hover changes before a same-tick regain.
                    for entry in self.surfaces.values_mut().filter(|e| e.surface.active()) {
                        entry.end_capture();
                    }
                }
            }
            SurfaceInput::KeyDown { key, shift } => {
                for &id in self.order.iter().rev() {
                    let s = &mut self.surfaces[id].surface;
                    if !s.accepts() {
                        continue;
                    }
                    if s.accepts_keyboard {
                        s.runtime.send(Event::KeyDown { key, shift });
                        break;
                    }
                    if s.document().modal_root().is_some() {
                        break;
                    }
                }
            }
            SurfaceInput::PointerLeave => self.leave_window(),
            // SDL_TOUCH_MOUSEID. Ignore every edge, even delayed events after
            // the finger has gone up. Do not suppress the next real mouse.
            SurfaceInput::Mouse {
                device: u32::MAX, ..
            } => (),
            SurfaceInput::Mouse {
                device,
                position,
                action,
            } => {
                self.mouse(device, position, action);
            }
            SurfaceInput::Touch {
                device,
                finger,
                position,
                phase,
            } => {
                let source = Pointer::Touch(device, finger);
                if phase == TouchPhase::Start {
                    self.press(source, position);
                } else {
                    self.follow(source, position, phase);
                }
            }
        }
    }

    fn leave_window(&mut self) {
        self.cursor = None;
        if let Some((id, capture)) = self.owner() {
            if matches!(capture.source, Pointer::Touch(..)) {
                return;
            }
            self.surfaces[id].end_capture();
        }
        self.leave_others(None);
    }

    fn mouse(&mut self, device: u32, p: [f32; 2], action: MouseAction) {
        let source = Pointer::Mouse(device);
        let owner = self.owner().map(|(_, c)| c.source);
        if matches!(owner, Some(Pointer::Touch(..)))
            || (self.primary_touch.is_some() && matches!(action, MouseAction::Wheel(_)))
        {
            return;
        }
        if owner.is_some_and(|c| c != source) {
            // Another mouse may scroll independently, but its position must
            // not move the captured cursor, retarget hover or end the press.
            if let MouseAction::Wheel(delta) = action {
                self.wheel(p, delta);
            }
            return;
        }
        if finite(p).is_none() {
            self.leave_window();
            return;
        }
        self.cursor = Some(p);
        if let MouseAction::Wheel(delta) = action {
            self.follow(source, p, TouchPhase::Move);
            self.wheel(p, delta);
            self.reconcile();
        } else if action == MouseAction::Down {
            self.press(source, p);
        } else if action == MouseAction::Up {
            self.follow(source, p, TouchPhase::End);
            self.reconcile();
        } else if owner.is_some() {
            self.follow(source, p, TouchPhase::Move);
        } else {
            self.reconcile();
        }
    }

    fn wheel(&mut self, p: [f32; 2], delta: WheelDelta) {
        // Never fall through to a lower surface at a scroll boundary.
        let Some(id) = self.hit(p) else { return };
        let s = &mut self.surfaces[id].surface;
        if let Some([x, y]) = s.physical_to_logical(p)
            && let Some(scale) = s.effective_scale()
            && let Some([delta_x, delta_y]) = delta.logical(scale, 32.)
        {
            s.runtime.send(Event::Wheel {
                x,
                y,
                delta_x,
                delta_y,
            });
        }
    }

    fn press(&mut self, source: Pointer, p: [f32; 2]) {
        if self.owner().is_some() || finite(p).is_none() {
            return;
        }
        if matches!(source, Pointer::Touch(..)) {
            self.cursor = None;
        }
        let hit = self.hit(p);
        self.leave_others(hit);
        let Some(id) = hit else { return };
        let Entry { surface: s, host } = &mut self.surfaces[id];
        let Some([x, y]) = s.physical_to_logical(p) else {
            return;
        };
        host.capture = Some(Capture {
            source,
            last: p,
            modal_epoch: s.document().modal_epoch(),
        });
        s.runtime.send(match source {
            Pointer::Mouse(_) => Event::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            },
            Pointer::Touch(..) => Event::TouchStart { x, y },
        });
    }

    fn follow(&mut self, source: Pointer, p: [f32; 2], phase: TouchPhase) {
        let Some((id, capture)) = self.owner().filter(|(_, c)| c.source == source) else {
            return;
        };
        if phase == TouchPhase::Cancel || self.capture_invalid(id, capture, p) {
            self.surfaces[id].end_capture();
            return;
        }
        let entry = &mut self.surfaces[id];
        let s = &mut entry.surface;
        let Some([x, y]) = s.physical_to_logical(p) else {
            entry.end_capture();
            return;
        };
        let end = phase == TouchPhase::End;
        let touch = matches!(source, Pointer::Touch(..));
        // Include the final drag segment even if an outside release must
        // cancel instead of activating a node extending past the viewport.
        if touch && capture.last != p {
            s.runtime.send(Event::TouchMove { x, y });
        }
        if !s.contains(p) && (!touch || end) {
            entry.end_capture();
            return;
        }
        entry.host.capture = (!end).then_some(Capture { last: p, ..capture });
        if touch {
            if end {
                s.runtime.send(Event::TouchEnd { x, y });
            }
        } else if end {
            s.runtime.send(Event::PointerUp {
                x,
                y,
                button: PointerButton::Primary,
            });
        } else {
            s.runtime.send(Event::PointerMove { x, y });
        }
    }
}
