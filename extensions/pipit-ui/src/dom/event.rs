//! Pointer, wheel, keyboard, focus navigation, and typed [`ActionBus`] dispatch.

use crate::dom::NodeId;
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Key {
    Tab,
    Enter,
    Space,
    Escape,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Home,
    End,
    PageUp,
    PageDown,
}

/// Platform-independent UI input events fed into [`Document::dispatch_input`](crate::dom::Document::dispatch_input).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum UiInputEvent {
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerDown {
        x: f32,
        y: f32,
        button: PointerButton,
    },
    PointerUp {
        x: f32,
        y: f32,
        button: PointerButton,
    },
    PointerLeave,
    TouchStart {
        x: f32,
        y: f32,
    },
    TouchMove {
        x: f32,
        y: f32,
    },
    TouchEnd {
        x: f32,
        y: f32,
    },
    TouchCancel,
    Wheel {
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
    },
    KeyDown {
        key: Key,
        shift: bool,
    },
    KeyUp {
        key: Key,
    },
}

/// Click / activation notification produced when a node is clicked or activated via keyboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeActivated {
    pub node: NodeId,
    pub click_tag: Option<String>,
}

/// Type-erased, thread-safe action queue attached to a [`Document`](crate::dom::Document).
#[derive(Default)]
pub struct ActionBus {
    queue: VecDeque<Box<dyn Any + Send + Sync>>,
}

impl ActionBus {
    pub fn emit<A: Send + Sync + 'static>(&mut self, action: A) {
        self.queue.push_back(Box::new(action));
    }

    pub fn pop<A: Send + Sync + 'static>(&mut self) -> Option<A> {
        let idx = self.queue.iter().position(|item| item.is::<A>())?;
        let boxed = self.queue.remove(idx)?;
        boxed.downcast::<A>().ok().map(|b| *b)
    }

    pub fn drain<A: Send + Sync + 'static>(&mut self) -> Vec<A> {
        let mut out = Vec::new();
        let mut remaining = VecDeque::with_capacity(self.queue.len());
        while let Some(item) = self.queue.pop_front() {
            match item.downcast::<A>() {
                Ok(a) => out.push(*a),
                Err(other) => remaining.push_back(other),
            }
        }
        self.queue = remaining;
        out
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub fn clear(&mut self) {
        self.queue.clear();
    }
}
