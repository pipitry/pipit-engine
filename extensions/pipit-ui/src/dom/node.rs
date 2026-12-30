//! Retained DOM node data model, pseudo-class states, and selector view adapter.

use crate::dom::{CustomSlotId, Dirty, NodeId};
use pipit_css::{ComputedStyle, Declaration, ElementView, PseudoClass};
use serde::{Deserialize, Serialize};
use slotmap::SlotMap;
use smallvec::SmallVec;

/// Interactive pseudo-class bitflags on a DOM element.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PseudoState(u8);

impl PseudoState {
    pub const NONE: Self = Self(0);
    pub const HOVER: Self = Self(1 << 0);
    pub const ACTIVE: Self = Self(1 << 1);
    pub const FOCUS: Self = Self(1 << 2);
    pub const FOCUS_VISIBLE: Self = Self(1 << 3);
    pub const DISABLED: Self = Self(1 << 4);
    pub const CHECKED: Self = Self(1 << 5);

    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    pub fn set(&mut self, flag: Self, enabled: bool) -> bool {
        let prev = self.0;
        if enabled {
            self.0 |= flag.0;
        } else {
            self.0 &= !flag.0;
        }
        self.0 != prev
    }

    pub(in crate::dom) fn flag(pseudo: PseudoClass) -> Self {
        match pseudo {
            PseudoClass::Hover => Self::HOVER,
            PseudoClass::Active => Self::ACTIVE,
            PseudoClass::Focus => Self::FOCUS,
            PseudoClass::FocusVisible => Self::FOCUS_VISIBLE,
            PseudoClass::Disabled => Self::DISABLED,
            PseudoClass::Checked => Self::CHECKED,
            PseudoClass::Root | PseudoClass::Host => Self::NONE,
        }
    }

    pub fn matches_pseudo(self, pseudo: PseudoClass) -> bool {
        self.masked(Self::flag(pseudo)) != Self::NONE
    }

    pub(in crate::dom) fn masked(self, mask: Self) -> Self {
        Self(self.0 & mask.0)
    }
}

/// Final computed layout rectangle in logical viewport coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LayoutBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub padding: [f32; 4],
    pub border: [f32; 4],
    pub content_width: f32,
    pub content_height: f32,
}

impl LayoutBox {
    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }
}

/// Discriminator between element, text, and invisible comment/anchor nodes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Element { tag: String },
    Text,
    Anchor,
}

/// A single retained DOM node stored in `SlotMap<NodeId, Node>`.
#[derive(Clone, Debug)]
pub struct Node {
    pub kind: NodeKind,
    pub parent: Option<NodeId>,
    pub children: SmallVec<[NodeId; 8]>,
    pub id_attr: Option<String>,
    pub classes: Vec<String>,
    pub part: Option<String>,
    pub is_host: bool,
    pub text: String,
    pub image_src: Option<String>,
    pub custom_slot: Option<CustomSlotId>,
    pub focusable: bool,
    pub pseudo: PseudoState,
    pub inline_style: Vec<Declaration>,
    /// Pure CSS cascade style prior to transitions / `@keyframes` animations.
    pub base_computed: ComputedStyle,
    /// Effective computed style after active transitions, animations, and settled fills.
    pub computed: ComputedStyle,
    pub(in crate::dom) cascade: crate::dom::restyle::Cascade,
    pub layout: LayoutBox,
    pub scroll_offset: [f32; 2],
    pub(in crate::dom) paint_rotation: f32,
    pub(in crate::dom) paint_alpha: f32,
    /// True once `layout` has been solved at least once; before layout, scroll offsets defer clamping.
    pub has_layout: bool,
    pub dirty: Dirty,
    /// Becomes `true` after the node's first style resolution; transitions only fire on subsequent changes.
    pub styled_once: bool,
    /// Nodes queued for deferred reaping are logically dead immediately.
    pub dead: bool,
    /// Optional click handler tag/closure emitted into the Document action bus.
    pub click_tag: Option<String>,
}

impl Node {
    pub fn new_element(tag: impl Into<String>) -> Self {
        let tag = tag.into();
        let focusable = tag == "button";
        Self {
            kind: NodeKind::Element { tag },
            parent: None,
            children: SmallVec::new(),
            id_attr: None,
            classes: Vec::new(),
            part: None,
            is_host: false,
            text: String::new(),
            image_src: None,
            custom_slot: None,
            focusable,
            pseudo: PseudoState::NONE,
            inline_style: Vec::new(),
            base_computed: ComputedStyle::default(),
            computed: ComputedStyle::default(),
            cascade: Default::default(),
            layout: LayoutBox::default(),
            scroll_offset: [0.0, 0.0],
            paint_rotation: 0.,
            paint_alpha: 1.,
            has_layout: false,
            dirty: Dirty::ALL,
            styled_once: false,
            dead: false,
            click_tag: None,
        }
    }

    pub fn new_text(text: impl Into<String>) -> Self {
        Self {
            kind: NodeKind::Text,
            parent: None,
            children: SmallVec::new(),
            id_attr: None,
            classes: Vec::new(),
            part: None,
            is_host: false,
            text: text.into(),
            image_src: None,
            custom_slot: None,
            focusable: false,
            pseudo: PseudoState::NONE,
            inline_style: Vec::new(),
            base_computed: ComputedStyle::default(),
            computed: ComputedStyle::default(),
            cascade: Default::default(),
            layout: LayoutBox::default(),
            scroll_offset: [0.0, 0.0],
            paint_rotation: 0.,
            paint_alpha: 1.,
            has_layout: false,
            dirty: Dirty::ALL,
            styled_once: false,
            dead: false,
            click_tag: None,
        }
    }

    pub fn new_anchor() -> Self {
        Self {
            kind: NodeKind::Anchor,
            ..Self::new_text(String::new())
        }
    }

    pub fn tag(&self) -> &str {
        match &self.kind {
            NodeKind::Element { tag } => tag.as_str(),
            NodeKind::Text => "#text",
            NodeKind::Anchor => "#anchor",
        }
    }

    pub fn is_text(&self) -> bool {
        matches!(self.kind, NodeKind::Text)
    }

    pub fn is_anchor(&self) -> bool {
        matches!(self.kind, NodeKind::Anchor)
    }
}

/// Zero-copy [`ElementView`] over a `SlotMap<NodeId, Node>` for CSS selector matching.
#[derive(Clone, Copy)]
pub(in crate::dom) struct DomElementView<'a> {
    pub nodes: &'a SlotMap<NodeId, Node>,
    pub root: NodeId,
    pub id: NodeId,
}

impl<'a> ElementView for DomElementView<'a> {
    fn tag(&self) -> &str {
        self.nodes.get(self.id).map_or("", Node::tag)
    }

    fn id(&self) -> Option<&str> {
        self.nodes.get(self.id)?.id_attr.as_deref()
    }

    fn has_class(&self, class: &str) -> bool {
        self.nodes
            .get(self.id)
            .is_some_and(|n| n.classes.iter().any(|c| c == class))
    }

    fn classes(&self) -> &[String] {
        self.nodes
            .get(self.id)
            .map_or(&[], |n| n.classes.as_slice())
    }

    fn part(&self) -> Option<&str> {
        self.nodes.get(self.id)?.part.as_deref()
    }

    fn is_root(&self) -> bool {
        self.id == self.root
    }

    fn is_host(&self) -> bool {
        self.nodes.get(self.id).is_some_and(|n| n.is_host)
    }

    fn has_pseudo(&self, pseudo: PseudoClass) -> bool {
        self.nodes
            .get(self.id)
            .is_some_and(|n| n.pseudo.matches_pseudo(pseudo))
    }

    fn parent(&self) -> Option<Self> {
        let parent = self.nodes.get(self.id)?.parent?;
        let node = self.nodes.get(parent)?;
        (!node.dead).then_some(Self {
            nodes: self.nodes,
            root: self.root,
            id: parent,
        })
    }
}
