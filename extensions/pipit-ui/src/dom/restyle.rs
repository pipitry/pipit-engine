//! Bounded per-node cascade variants. Only a miss invokes the CSS resolver;
//! hits move owned styles (including variables, fonts and shadows) into place.

use crate::dom::{
    Dirty, Document, PseudoState,
    anim::{AnimFrameCtx, reset_sample},
    node::DomElementView,
};
use pipit_css::{ComputedStyle, StyleContext, Stylesheet};
use smallvec::SmallVec;

// A node is visited once per restyle and has exactly one parent for its lifetime.
// The pass that resolved a variant thus names it uniquely *within this node*.
// Restoring that revision also restores the children's exact ancestor context,
// even for selectors that leave the parent's own computed values unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Key {
    parent: u64,
    pseudo: PseudoState,
}

#[derive(Clone, Copy, Debug, Default)]
struct Variant {
    key: Key,
    revision: u64,
}

#[derive(Clone, Debug)]
struct Saved {
    variant: Variant,
    base: ComputedStyle,
    effective: ComputedStyle,
}

#[derive(Clone, Debug, Default)]
pub(in crate::dom) struct Cascade {
    mask: PseudoState,
    current: Variant,
    saved: Vec<Saved>,
}

impl Cascade {
    pub(in crate::dom) fn observes(&self, flag: PseudoState) -> bool {
        self.current.revision == 0 || self.mask.contains(flag)
    }

    // Non-pseudo mutations (including sheet/viewport changes) invalidate the
    // affected subtree. Never reuse a revision across those changes.
    pub(in crate::dom) fn invalidate(&mut self) {
        self.current = Variant::default();
        self.saved.clear();
    }

    fn take(&mut self, key: Key) -> Option<Saved> {
        let index = self.saved.iter().position(|s| s.variant.key == key)?;
        Some(self.saved.remove(index))
    }

    fn store(&mut self, previous: Saved) {
        // Keep the active variant plus at most three recently used alternatives.
        // Ordinary static nodes never allocate an alternate style.
        if previous.variant.revision != 0 {
            if self.saved.len() == 3 {
                self.saved.remove(0);
            }
            self.saved.reserve_exact(1);
            self.saved.push(previous);
        }
    }
}

impl Document {
    pub(in crate::dom) fn run_restyle(&mut self, now_ms: u64, ctx: &StyleContext) -> (bool, bool) {
        self.restyle_runs += 1;
        let mut sheets: Option<SmallVec<[&Stylesheet; 8]>> = None;
        let mut layout_changed = false;
        let mut paint_changed = false;
        self.traversal.push(self.root);
        while let Some(id) = self.traversal.pop() {
            let node = &self.nodes[id];
            if node.dead || node.is_anchor() {
                continue;
            }
            self.traversal.extend(node.children.iter().rev().copied());
            let parent = node
                .parent
                .map(|p| self.nodes[p].cascade.current.revision)
                .unwrap_or(0);
            let current = node.cascade.current;
            if !node.dirty.contains(Dirty::STYLE) && current.key.parent == parent {
                continue;
            }
            let view = DomElementView {
                nodes: &self.nodes,
                root: self.root,
                id,
            };
            if current.revision == 0 {
                let mut mask = PseudoState::NONE;
                for sheet in &self.sheets {
                    sheet.add_dependencies(&view, &mut mask);
                }
                self.nodes[id].cascade.mask = mask;
            }
            let node = &mut self.nodes[id];
            node.dirty.remove(Dirty::STYLE);
            let key = Key {
                parent,
                pseudo: node.pseudo.masked(node.cascade.mask),
            };
            if current.revision != 0 && current.key == key {
                continue;
            }
            let mut next = if let Some(mut hit) = node.cascade.take(key) {
                reset_sample(&hit.base, &mut hit.effective);
                hit
            } else {
                let node = &self.nodes[id];
                let inherited = node.parent.map(|p| &self.nodes[p].base_computed);
                let base = if node.is_text() {
                    inherited
                        .map(ComputedStyle::inherit_from)
                        .unwrap_or_default()
                } else {
                    let sheets = sheets.get_or_insert_with(|| {
                        self.sheets.iter().map(|s| s.stylesheet.as_ref()).collect()
                    });
                    let view = DomElementView {
                        nodes: &self.nodes,
                        root: self.root,
                        id,
                    };
                    self.resolver
                        .resolve(&view, sheets, &node.inline_style, inherited, ctx, false)
                        .0
                };
                Saved {
                    variant: Variant {
                        key,
                        revision: self.restyle_runs,
                    },
                    effective: base.clone(),
                    base,
                }
            };
            let node = &mut self.nodes[id];
            let frame = AnimFrameCtx {
                now_ms,
                box_size: (node.layout.width, node.layout.height),
                sheets: &self.sheets,
                ctx,
            };
            if node.base_computed != next.base {
                if layout_differs(&node.base_computed, &next.base) {
                    layout_changed = true;
                    node.dirty.insert(Dirty::LAYOUT);
                }
                paint_changed = true;
                if node.styled_once {
                    self.anim.trigger_transitions(
                        id,
                        frame,
                        &node.base_computed,
                        &node.computed,
                        &next.base,
                    );
                }
            }
            self.anim.sync_animations(id, now_ms, &next.base);
            if self.anim.has_any_for(id) {
                self.anim
                    .apply_snapshot(id, frame, &next.base, &mut next.effective);
            }
            paint_changed |= node.computed != next.effective;
            std::mem::swap(&mut node.base_computed, &mut next.base);
            std::mem::swap(&mut node.computed, &mut next.effective);
            std::mem::swap(&mut node.cascade.current, &mut next.variant);
            node.cascade.store(next);
            node.styled_once = true;
        }
        (layout_changed, paint_changed)
    }
}

fn layout_differs(a: &ComputedStyle, b: &ComputedStyle) -> bool {
    a.display != b.display
        || a.position != b.position
        || a.box_sizing != b.box_sizing
        || a.top != b.top
        || a.right != b.right
        || a.bottom != b.bottom
        || a.left != b.left
        || a.width != b.width
        || a.height != b.height
        || a.min_width != b.min_width
        || a.min_height != b.min_height
        || a.max_width != b.max_width
        || a.max_height != b.max_height
        || a.aspect_ratio != b.aspect_ratio
        || a.margin != b.margin
        || a.padding != b.padding
        || a.row_gap != b.row_gap
        || a.column_gap != b.column_gap
        || a.flex_direction != b.flex_direction
        || a.flex_wrap != b.flex_wrap
        || a.flex_grow != b.flex_grow
        || a.flex_shrink != b.flex_shrink
        || a.flex_basis != b.flex_basis
        || a.align_items != b.align_items
        || a.align_self != b.align_self
        || a.align_content != b.align_content
        || a.justify_content != b.justify_content
        || a.justify_items != b.justify_items
        || a.justify_self != b.justify_self
        || a.grid_template_columns != b.grid_template_columns
        || a.grid_template_rows != b.grid_template_rows
        || a.grid_auto_flow != b.grid_auto_flow
        || a.grid_auto_columns != b.grid_auto_columns
        || a.grid_auto_rows != b.grid_auto_rows
        || a.grid_column != b.grid_column
        || a.grid_row != b.grid_row
        || a.overflow != b.overflow
        || a.border.top_width != b.border.top_width
        || a.border.right_width != b.border.right_width
        || a.border.bottom_width != b.border.bottom_width
        || a.border.left_width != b.border.left_width
        || a.font_size != b.font_size
        || a.font_family != b.font_family
        || a.font_weight != b.font_weight
        || a.line_height != b.line_height
        || a.letter_spacing != b.letter_spacing
        || a.white_space != b.white_space
        || a.word_break != b.word_break
}
