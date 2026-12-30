//! Persistent incremental Taffy layout engine with full percentage-aware `calc()` support.

use crate::dom::layout_style::{decode_calc_index, to_taffy_style};
use crate::dom::{
    Dirty, LayoutBox, Node, NodeId, TextMeasureRequest, TextMeasureResult, TextMeasurer, Viewport,
};
use pipit_css::{CalcExpr, StyleContext};
use slotmap::SlotMap;
use std::{cell::Cell, collections::HashMap};
use taffy::{
    AvailableSpace, Cache, CacheTree, Dimension as TD, Layout, LayoutFlexboxContainer,
    LayoutGridContainer, LayoutInput, LayoutOutput, LayoutPartialTree, NodeId as TaffyId,
    RoundTree, RunMode, Size as TSize, Style as TStyle, TraversePartialTree, TraverseTree,
    compute_cached_layout, compute_flexbox_layout, compute_grid_layout, compute_hidden_layout,
    compute_leaf_layout, compute_root_layout, round_layout,
};

// Taffy's tagged lengths make Style !Send. Cache only empty storage on the
// calling thread. Taking it out also permits re-entrant layout of another DOM
// from inside a host measurer without aliasing or a RefCell borrow panic.
thread_local! {
    static STYLES: Cell<Vec<TStyle>> = const { Cell::new(Vec::new()) };
}

// Record *all* width constraints consulted since invalidating this leaf's
// layout cache. Never infer glyph widths from digit count, CSS sizes or the
// final rounded box: intrinsic measurements can affect flex and overflow too.
#[derive(Default)]
struct TextSamples {
    values: smallvec::SmallVec<[(Option<f32>, TextMeasureResult); 4]>,
    incomplete: bool,
}

impl TextSamples {
    fn record(&mut self, width: Option<f32>, result: TextMeasureResult) {
        if self.incomplete || self.values.contains(&(width, result)) {
            return;
        }
        if self.values.len() == self.values.inline_size() {
            self.incomplete = true;
        } else {
            self.values.push((width, result));
        }
    }
}

impl Node {
    fn measure_request(
        &self,
        id: NodeId,
        scale: f32,
        max_width: Option<f32>,
    ) -> TextMeasureRequest<'_> {
        TextMeasureRequest {
            node: id,
            text: &self.text,
            font_family: &self.computed.font_family,
            font_size: self.computed.font_size,
            font_weight: self.computed.font_weight,
            line_height: self.computed.line_height,
            letter_spacing: self.computed.letter_spacing,
            white_space: self.computed.white_space,
            word_break: self.computed.word_break,
            max_width,
            scale_factor: scale,
        }
    }
}

struct LayoutEntry {
    dom_id: Option<NodeId>,
    children: Vec<TaffyId>,
    cache: Cache,
    unrounded_layout: Layout,
    final_layout: Layout,
    text: TextSamples,
}

impl LayoutEntry {
    fn new(dom_id: Option<NodeId>) -> Self {
        Self {
            dom_id,
            children: Vec::new(),
            cache: Cache::new(),
            unrounded_layout: Layout::new(),
            final_layout: Layout::new(),
            text: TextSamples::default(),
        }
    }
}

/// Persistent `Send + Sync` Taffy layout storage owned by [`Document`](crate::dom::Document),
/// reusing node slots/caches across frames and evaluating percentage `calc()` against
/// Taffy's exact containing-block basis without storing `!Send` raw pointers on `Document`.
#[derive(Default)]
pub(in crate::dom) struct LayoutEngine {
    entries: Vec<LayoutEntry>,
    free_slots: Vec<usize>,
    map: HashMap<NodeId, TaffyId>,
    wrapper_root: Option<TaffyId>,
    origin: [f32; 2],
    bleed: Option<[f32; 2]>,
    calc_arena: Vec<CalcExpr>,
}

impl LayoutEngine {
    pub(in crate::dom) fn text_metrics_unchanged<M: TextMeasurer>(
        &self,
        id: NodeId,
        node: &Node,
        scale: f32,
        measurer: &mut M,
    ) -> bool {
        if !node.is_text() && node.text.is_empty() {
            return false;
        }
        let Some(&tid) = self.map.get(&id) else {
            return false;
        };
        let samples = &self.entries[usize::from(tid)].text;
        !samples.incomplete
            && !samples.values.is_empty()
            && samples.values.iter().all(|&(width, result)| {
                measurer.measure(&node.measure_request(id, scale, width)) == result
            })
    }

    fn alloc_entry(&mut self, dom_id: Option<NodeId>) -> TaffyId {
        let entry = LayoutEntry::new(dom_id);
        let idx = if let Some(slot) = self.free_slots.pop() {
            self.entries[slot] = entry;
            slot
        } else {
            let idx = self.entries.len();
            self.entries.push(entry);
            idx
        };
        TaffyId::from(idx)
    }

    pub fn remove_node(&mut self, id: NodeId) {
        if let Some(tid) = self.map.remove(&id) {
            let idx: usize = tid.into();
            if let Some(slot) = self.entries.get_mut(idx) {
                slot.dom_id = None;
                slot.children.clear();
                slot.cache.clear();
                self.free_slots.push(idx);
            }
        }
    }

    pub fn solve<M: TextMeasurer>(
        &mut self,
        root: NodeId,
        nodes: &mut SlotMap<NodeId, Node>,
        surface: Viewport,
        safe: bool,
        measurer: &mut M,
    ) {
        let viewport = surface.layout(safe);
        self.bleed = (surface != viewport).then_some([surface.width, surface.height]);
        self.origin = self
            .bleed
            .map_or([0.; 2], |_| [surface.safe_area.left, surface.safe_area.top]);
        let ctx = viewport.style_context();
        let mut calc_arena = std::mem::take(&mut self.calc_arena);
        let mut styles = STYLES.take();
        let (root_tid, _) = self.sync_subtree(root, nodes, &ctx, &mut styles, &mut calc_arena);

        let wrapper = match self.wrapper_root {
            Some(w) => w,
            None => {
                let w = self.alloc_entry(None);
                self.wrapper_root = Some(w);
                w
            }
        };
        let w_idx: usize = wrapper.into();
        if styles.len() <= w_idx {
            styles.resize_with(w_idx + 1, TStyle::default);
        }
        styles[w_idx] = TStyle {
            size: TSize {
                width: TD::length(viewport.width),
                height: TD::length(viewport.height),
            },
            ..TStyle::default()
        };
        self.entries[w_idx].children.clear();
        self.entries[w_idx].children.push(root_tid);
        self.entries[w_idx].cache.clear();

        let mut session = DomLayoutSession {
            engine: self,
            styles: &styles,
            calc_arena: &calc_arena,
            nodes,
            ctx,
            scale: viewport.scale_factor,
            measurer,
        };
        compute_root_layout(
            &mut session,
            wrapper,
            TSize {
                width: AvailableSpace::Definite(viewport.width),
                height: AvailableSpace::Definite(viewport.height),
            },
        );
        round_layout(&mut session, wrapper);

        styles.clear();
        STYLES.set(styles);
        calc_arena.clear();
        self.calc_arena = calc_arena;
        self.apply_scroll(root, nodes);
    }

    pub(in crate::dom) fn apply_scroll(&self, root: NodeId, nodes: &mut SlotMap<NodeId, Node>) {
        self.write_back(root, self.origin[0], self.origin[1], nodes);
    }

    fn sync_subtree(
        &mut self,
        id: NodeId,
        nodes: &mut SlotMap<NodeId, Node>,
        ctx: &StyleContext,
        styles: &mut Vec<TStyle>,
        calc_arena: &mut Vec<CalcExpr>,
    ) -> (TaffyId, bool) {
        let (tid, is_new) = if let Some(&existing) = self.map.get(&id) {
            (existing, false)
        } else {
            let created = self.alloc_entry(Some(id));
            self.map.insert(id, created);
            (created, true)
        };
        let idx: usize = tid.into();
        if styles.len() <= idx {
            styles.resize_with(idx + 1, TStyle::default);
        }
        let calc_before = calc_arena.len();
        styles[idx] = to_taffy_style(&nodes[id].computed, ctx, calc_arena);
        let node_has_calc = calc_arena.len() > calc_before;

        let node_dirty = nodes[id].dirty.contains(Dirty::LAYOUT);
        nodes[id].dirty.remove(Dirty::LAYOUT);

        let mut subtree_dirty = is_new || node_dirty || node_has_calc;
        let mut count = 0;
        for i in 0..nodes[id].children.len() {
            let cid = nodes[id].children[i];
            if !nodes.get(cid).is_some_and(|c| !c.dead && !c.is_anchor()) {
                continue;
            }
            let (child_tid, child_dirty) = self.sync_subtree(cid, nodes, ctx, styles, calc_arena);
            let children = &mut self.entries[idx].children;
            subtree_dirty |= child_dirty || children.get(count) != Some(&child_tid);
            if count == children.len() {
                children.push(child_tid);
            } else {
                children[count] = child_tid;
            }
            count += 1;
        }

        let entry = &mut self.entries[idx];
        subtree_dirty |= entry.children.len() != count;
        entry.children.truncate(count);
        if subtree_dirty {
            entry.cache.clear();
            entry.text = TextSamples::default();
        }
        (tid, subtree_dirty)
    }

    fn write_back(
        &self,
        id: NodeId,
        parent_x: f32,
        parent_y: f32,
        nodes: &mut SlotMap<NodeId, Node>,
    ) {
        let Some(&tid) = self.map.get(&id) else {
            return;
        };
        let layout = self.entries[usize::from(tid)].final_layout;
        let x = parent_x + layout.location.x;
        let y = parent_y + layout.location.y;
        let box_val = LayoutBox {
            x,
            y,
            width: layout.size.width,
            height: layout.size.height,
            padding: [
                layout.padding.top,
                layout.padding.right,
                layout.padding.bottom,
                layout.padding.left,
            ],
            border: [
                layout.border.top,
                layout.border.right,
                layout.border.bottom,
                layout.border.left,
            ],
            content_width: layout.scrollable_overflow_rect.right.max(layout.size.width),
            content_height: layout
                .scrollable_overflow_rect
                .bottom
                .max(layout.size.height),
        };
        let (child_count, scroll) = {
            let Some(node) = nodes.get_mut(id) else {
                return;
            };
            node.layout = box_val;
            // Expand the paint/clip box only. Child origins stay in the solved
            // coordinate system, including on scroll-only writebacks.
            if let Some([width, height]) = self.bleed
                && node.classes.iter().any(|class| class == "pipit-bleed")
            {
                node.layout = LayoutBox {
                    width,
                    height,
                    content_width: width,
                    content_height: height,
                    ..Default::default()
                };
            }
            node.has_layout = true;
            let max_x = (box_val.content_width - box_val.width).max(0.0);
            let max_y = (box_val.content_height - box_val.height).max(0.0);
            node.scroll_offset[0] = node.scroll_offset[0].clamp(0.0, max_x);
            node.scroll_offset[1] = node.scroll_offset[1].clamp(0.0, max_y);
            (node.children.len(), node.scroll_offset)
        };
        for i in 0..child_count {
            let cid = nodes[id].children[i];
            if nodes.get(cid).is_some_and(|c| !c.dead && !c.is_anchor()) {
                self.write_back(cid, x - scroll[0], y - scroll[1], nodes);
            }
        }
    }
}

struct DomLayoutSession<'a, M: TextMeasurer> {
    engine: &'a mut LayoutEngine,
    styles: &'a [TStyle],
    calc_arena: &'a [CalcExpr],
    nodes: &'a SlotMap<NodeId, Node>,
    ctx: StyleContext,
    scale: f32,
    measurer: &'a mut M,
}

impl<M: TextMeasurer> TraversePartialTree for DomLayoutSession<'_, M> {
    type ChildIter<'a>
        = std::iter::Copied<std::slice::Iter<'a, TaffyId>>
    where
        Self: 'a;

    fn child_ids(&self, parent_node_id: TaffyId) -> Self::ChildIter<'_> {
        self.engine.entries[usize::from(parent_node_id)]
            .children
            .iter()
            .copied()
    }

    fn child_count(&self, parent_node_id: TaffyId) -> usize {
        self.engine.entries[usize::from(parent_node_id)]
            .children
            .len()
    }

    fn get_child_id(&self, parent_node_id: TaffyId, child_index: usize) -> TaffyId {
        self.engine.entries[usize::from(parent_node_id)].children[child_index]
    }
}

impl<M: TextMeasurer> TraverseTree for DomLayoutSession<'_, M> {}

impl<M: TextMeasurer> CacheTree for DomLayoutSession<'_, M> {
    fn cache_get(&mut self, node_id: TaffyId, input: &LayoutInput) -> Option<LayoutOutput> {
        self.engine.entries[usize::from(node_id)].cache.get(input)
    }

    fn cache_store(&mut self, node_id: TaffyId, input: &LayoutInput, layout_output: LayoutOutput) {
        self.engine.entries[usize::from(node_id)]
            .cache
            .store(input, layout_output);
    }

    fn cache_clear(&mut self, node_id: TaffyId) {
        self.engine.entries[usize::from(node_id)].cache.clear();
    }
}

impl<M: TextMeasurer> LayoutPartialTree for DomLayoutSession<'_, M> {
    type CoreContainerStyle<'a>
        = &'a TStyle
    where
        Self: 'a;

    type CustomIdent = String;

    fn get_core_container_style(&self, node_id: TaffyId) -> Self::CoreContainerStyle<'_> {
        &self.styles[usize::from(node_id)]
    }

    fn set_unrounded_layout(&mut self, node_id: TaffyId, layout: &Layout) {
        self.engine.entries[usize::from(node_id)].unrounded_layout = *layout;
    }

    fn resolve_calc_value(&self, val: *const (), basis: f32) -> f32 {
        decode_calc_index(val)
            .and_then(|idx| self.calc_arena.get(idx))
            .map_or(0.0, |expr| self.ctx.eval_calc(expr, basis))
    }

    fn compute_child_layout(&mut self, node_id: TaffyId, inputs: LayoutInput) -> LayoutOutput {
        if inputs.run_mode == RunMode::PerformHiddenLayout {
            return compute_hidden_layout(self, node_id);
        }
        compute_cached_layout(self, node_id, inputs, |tree, node_id, inputs| {
            let idx = usize::from(node_id);
            let display = tree.styles[idx].display;
            let has_children = !tree.engine.entries[idx].children.is_empty();
            match display {
                taffy::Display::None => compute_hidden_layout(tree, node_id),
                taffy::Display::Flex if has_children => {
                    compute_flexbox_layout(tree, node_id, inputs)
                }
                taffy::Display::Grid if has_children => compute_grid_layout(tree, node_id, inputs),
                _ => {
                    let style = &tree.styles[idx];
                    let dom_id = tree.engine.entries[idx].dom_id;
                    let samples = &mut tree.engine.entries[idx].text;
                    let calc_arena = tree.calc_arena;
                    let ctx = tree.ctx;
                    let scale = tree.scale;
                    let nodes = tree.nodes;
                    let measurer = &mut *tree.measurer;
                    compute_leaf_layout(
                        inputs,
                        style,
                        |val, basis| {
                            decode_calc_index(val)
                                .and_then(|i| calc_arena.get(i))
                                .map_or(0.0, |expr| ctx.eval_calc(expr, basis))
                        },
                        |known_size, avail_size| {
                            let Some(dom_id) = dom_id else {
                                return TSize::ZERO;
                            };
                            let Some(node) = nodes.get(dom_id) else {
                                return TSize::ZERO;
                            };
                            if !node.is_text() && node.text.is_empty() {
                                return TSize {
                                    width: known_size.width.unwrap_or(0.0),
                                    height: known_size.height.unwrap_or(0.0),
                                };
                            }
                            let max_width = known_size.width.or(match avail_size.width {
                                AvailableSpace::Definite(w) => Some(w),
                                AvailableSpace::MinContent => Some(0.0),
                                AvailableSpace::MaxContent => None,
                            });
                            let req = node.measure_request(dom_id, scale, max_width);
                            let res = measurer.measure(&req);
                            samples.record(max_width, res);
                            TSize {
                                width: known_size.width.unwrap_or(res.width),
                                height: known_size.height.unwrap_or(res.height),
                            }
                        },
                    )
                }
            }
        })
    }
}

impl<M: TextMeasurer> LayoutFlexboxContainer for DomLayoutSession<'_, M> {
    type FlexboxContainerStyle<'a>
        = &'a TStyle
    where
        Self: 'a;

    type FlexboxItemStyle<'a>
        = &'a TStyle
    where
        Self: 'a;

    fn get_flexbox_container_style(&self, node_id: TaffyId) -> Self::FlexboxContainerStyle<'_> {
        &self.styles[usize::from(node_id)]
    }

    fn get_flexbox_child_style(&self, child_node_id: TaffyId) -> Self::FlexboxItemStyle<'_> {
        &self.styles[usize::from(child_node_id)]
    }
}

impl<M: TextMeasurer> LayoutGridContainer for DomLayoutSession<'_, M> {
    type GridContainerStyle<'a>
        = &'a TStyle
    where
        Self: 'a;

    type GridItemStyle<'a>
        = &'a TStyle
    where
        Self: 'a;

    fn get_grid_container_style(&self, node_id: TaffyId) -> Self::GridContainerStyle<'_> {
        &self.styles[usize::from(node_id)]
    }

    fn get_grid_child_style(&self, child_node_id: TaffyId) -> Self::GridItemStyle<'_> {
        &self.styles[usize::from(child_node_id)]
    }
}

impl<M: TextMeasurer> RoundTree for DomLayoutSession<'_, M> {
    fn get_unrounded_layout(&self, node_id: TaffyId) -> Layout {
        self.engine.entries[usize::from(node_id)].unrounded_layout
    }

    fn set_final_layout(&mut self, node_id: TaffyId, layout: &Layout) {
        self.engine.entries[usize::from(node_id)].final_layout = *layout;
    }
}
