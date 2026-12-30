//! 4-stage dirty pipeline (`update`, `run_restyle`) and headless observability on [`Document`].

use crate::dom::{
    CanvasSlotInfo, Dirty, Document, DomSnapshot, FrameState, LayoutBox, NodeId, REAP_NODES, Sheet,
    SheetId, TextMeasurer, Viewport, anim::AnimFrameCtx, display::paint_tree,
    inspect::build_snapshot, node::DomElementView, sheet::LiveSheet,
};
use pipit_css::{ComputedStyle, CssError, StyleTrace, Stylesheet, selector::parse_selector_list};
#[cfg(feature = "hot-reload")]
use std::path::Path;

impl Document {
    /// 4-stage incremental update pipeline (`STYLE -> ANIM -> LAYOUT -> PAINT`).
    ///
    /// When `dirty` is empty, viewport is unchanged, and no animations or reap tasks
    /// are pending, skips Taffy and restyle completely and returns `needs_redraw: false`.
    pub fn update<M: TextMeasurer>(
        &mut self,
        now_ms: u64,
        viewport: Viewport,
        text_measurer: &mut M,
    ) -> FrameState {
        self.last_now_ms = now_ms;
        let viewport_changed = self.last_viewport != Some(viewport);
        if viewport_changed {
            self.last_viewport = Some(viewport);
            self.mark_all_style_dirty();
        }

        self.reap_batch(REAP_NODES.max(self.reap_queue.len().saturating_sub(REAP_NODES)));

        let has_anim = self.anim.has_active();
        if self.dirty.is_empty() && !has_anim {
            return FrameState {
                needs_redraw: false,
                next_wake_ms: (!self.reap_queue.is_empty()).then_some(now_ms + 16),
            };
        }

        let ctx = viewport.layout(self.safe_layout).style_context();
        let mut needs_redraw = false;

        // Stage 2: Style (runs before anim tick when dirty so new transitions can start).
        if self.dirty.contains(Dirty::STYLE) {
            self.dirty.remove(Dirty::STYLE);
            let (mut layout_changed, mut paint_changed) = self.run_restyle(now_ms, &ctx);
            if let Some(modal) = self.modal_root()
                && self.focused_node().is_none_or(|f| {
                    !self.is_descendant_or_self(f, modal) || !self.is_node_interactable(f)
                })
                && let Some(first) = self.first_focusable()
            {
                self.set_focus_node(Some(first), false);
                if self.dirty.contains(Dirty::STYLE) {
                    self.dirty.remove(Dirty::STYLE);
                    let (layout, paint) = self.run_restyle(now_ms, &ctx);
                    layout_changed |= layout;
                    paint_changed |= paint;
                }
            }
            if layout_changed {
                self.dirty.insert(Dirty::LAYOUT);
            }
            if paint_changed || layout_changed {
                self.dirty.insert(Dirty::PAINT);
            }
        }

        // Stage 1: Animations & Transitions tick (deduplicated per node).
        let mut anim_running = false;
        if self.anim.has_active() {
            self.anim.active_node_ids(&mut self.traversal);
            for nid in self.traversal.drain(..) {
                if let Some(node) = self.nodes.get_mut(nid)
                    && !node.dead
                {
                    let frame = AnimFrameCtx {
                        now_ms,
                        box_size: (node.layout.width, node.layout.height),
                        sheets: &self.sheets,
                        ctx: &ctx,
                    };
                    let (changed, running) =
                        self.anim
                            .tick_node(nid, frame, &node.base_computed, &mut node.computed);
                    if changed {
                        self.dirty.insert(Dirty::PAINT);
                    }
                    anim_running |= running;
                }
            }
        }
        self.dirty.remove(Dirty::ANIM);

        self.layout_frame(viewport, text_measurer);

        // Stage 4: DisplayList & HitTestTree build.
        if self.dirty.contains(Dirty::PAINT) {
            paint_tree(
                self.root,
                &mut self.nodes,
                &ctx,
                &mut self.display,
                &mut self.hit_tree,
                &mut self.paint_scratch,
            );
            self.dirty.remove(Dirty::PAINT);
            needs_redraw = true;
        }

        let next_wake_ms = if anim_running || !self.reap_queue.is_empty() {
            Some(now_ms.saturating_add(16))
        } else {
            None
        };

        FrameState {
            needs_redraw,
            next_wake_ms,
        }
    }

    fn layout_frame<M: TextMeasurer>(&mut self, viewport: Viewport, text_measurer: &mut M) {
        // Stage 3: Incremental Taffy Layout (persistent LayoutEngine).
        if !self.dirty.contains(Dirty::LAYOUT) {
            for &id in &self.pending_text {
                if !self.layout_engine.text_metrics_unchanged(
                    id,
                    &self.nodes[id],
                    viewport.scale_factor,
                    text_measurer,
                ) {
                    self.dirty.insert(Dirty::LAYOUT);
                    break;
                }
                self.nodes[id].dirty.remove(Dirty::LAYOUT);
            }
        }
        self.pending_text.clear();
        if self.dirty.contains(Dirty::LAYOUT) {
            self.layout_runs += 1;
            self.layout_engine.solve(
                self.root,
                &mut self.nodes,
                viewport,
                self.safe_layout,
                text_measurer,
            );
            self.dirty.remove(Dirty::LAYOUT);
            self.dirty.insert(Dirty::PAINT);
        }

        // A superseded focus request must not move the viewport. Only offsets
        // changed here, so reuse the solved boxes without a second Taffy pass.
        if let Some(id) = self.pending_focus_scroll.take()
            && self.focused_node() == Some(id)
            && self.scroll_into_view(id)
        {
            self.layout_engine.apply_scroll(self.root, &mut self.nodes);
            self.dirty.remove(Dirty::LAYOUT);
        }
    }

    fn reap_batch(&mut self, budget: usize) {
        let count = budget.min(self.reap_queue.len());
        for _ in 0..count {
            if let Some(id) = self.reap_queue.pop_front() {
                self.nodes.remove(id);
            }
        }
    }

    /// Capture a JSON-serializable snapshot of the DOM tree, layout boxes, and layout warnings.
    pub fn dom_snapshot(&self) -> DomSnapshot {
        build_snapshot(
            self.root,
            &self.nodes,
            self.last_viewport.unwrap_or_default(),
        )
    }

    /// Produce a DevTools-style computed style trace for `id`, including ancestor rule provenance
    /// for inherited properties.
    pub fn style_trace(&self, id: NodeId) -> Option<StyleTrace> {
        let _ = self.node(id)?;
        let mut chain = Vec::new();
        let mut cur = Some(id);
        while let Some(nid) = cur {
            chain.push(nid);
            cur = self.node(nid).and_then(|n| n.parent);
        }
        chain.reverse();

        let sheets: Vec<&Stylesheet> = self.sheets.iter().map(|s| s.stylesheet.as_ref()).collect();
        let ctx = self
            .last_viewport
            .unwrap_or_default()
            .layout(self.safe_layout)
            .style_context();

        let mut parent_style: Option<ComputedStyle> = None;
        let mut parent_trace: Option<StyleTrace> = None;
        for nid in chain {
            let node = self.node(nid)?;
            if node.is_text() {
                let next_style = parent_style
                    .as_ref()
                    .map(ComputedStyle::inherit_from)
                    .unwrap_or_default();
                parent_style = Some(next_style);
                continue;
            }
            let view = DomElementView {
                nodes: &self.nodes,
                root: self.root,
                id: nid,
            };
            let (style, trace) = self.resolver.resolve_with_parent_trace(
                &view,
                &sheets,
                &node.inline_style,
                parent_style.as_ref().map(|s| (s, parent_trace.as_ref())),
                &ctx,
                true,
            );
            parent_style = Some(style);
            parent_trace = trace;
        }
        let mut trace = parent_trace?;
        if let Some(node) = self.node(id)
            && node.styled_once
            && self.anim.has_any_for(id)
        {
            sync_animated_trace(&mut trace, &node.base_computed, &node.computed);
        }
        Some(trace)
    }

    /// Find the first node matching a CSS selector (e.g. `#MainMenu-Play`, `.primary-btn`, `button`).
    pub fn query_selector(&self, selector: &str) -> Option<NodeId> {
        let tokens = pipit_css::lexer::tokenize(selector, "<query>").ok()?;
        let loc = pipit_css::SourceLoc::new("<query>", 1, 1);
        let list = parse_selector_list(&tokens, "<query>", &loc).ok()?;
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            let Some(node) = self.node(id) else {
                continue;
            };
            if !node.is_text() && !node.is_anchor() {
                let view = DomElementView {
                    nodes: &self.nodes,
                    root: self.root,
                    id,
                };
                if list.0.iter().any(|sel| sel.matches(&view)) {
                    return Some(id);
                }
            }
            for &cid in node.children.iter().rev() {
                stack.push(cid);
            }
        }
        None
    }

    pub fn set_inline_style(&mut self, id: NodeId, css_prop: &str, value: &str) {
        let Some(node) = self.node(id) else { return };
        // Template reconciliation replays longhands, even for a single changing
        // scalar. Never shortcut shorthand expansion or an !important reset.
        if node
            .inline_style
            .iter()
            .find(|d| d.property.as_css_name() == css_prop)
            .is_some_and(|d| !d.important && d.raw_value == value)
        {
            return;
        }
        let snippet = format!("{css_prop}: {value};");
        let Ok(decls) = pipit_css::parse_inline_declarations(&snippet, "<inline>", &self.registry)
        else {
            return;
        };
        let Some(node) = self.nodes.get_mut(id) else {
            return;
        };
        let mut changed = false;
        for decl in decls {
            if let Some(existing) = node
                .inline_style
                .iter_mut()
                .find(|d| d.property == decl.property)
            {
                if existing.raw_value != decl.raw_value || existing.important != decl.important {
                    *existing = decl;
                    changed = true;
                }
            } else {
                node.inline_style.push(decl);
                changed = true;
            }
        }
        if changed {
            self.mark_subtree_style_dirty(id);
        }
    }

    pub fn canvas_slots(&self) -> &[CanvasSlotInfo] {
        &self.display.canvas_slots
    }

    pub fn canvas_slot(&self, slot_id: &str) -> Option<&CanvasSlotInfo> {
        self.display
            .canvas_slots
            .iter()
            .find(|slot| slot.slot_id.0 == slot_id)
    }

    pub fn canvas_slot_rect(&self, slot_id: &str) -> Option<LayoutBox> {
        self.canvas_slot(slot_id)
            .filter(|slot| slot.visible)
            .map(|slot| slot.rect)
    }

    pub fn hot_reload_errors(&self) -> &[CssError] {
        &self.hot_reload_errors
    }

    /// Resolve a standalone sheet against the actual default root, without layout or mutation.
    pub fn default_root_style(sheet: &Stylesheet) -> ComputedStyle {
        let doc = Self::new();
        let root = DomElementView {
            nodes: &doc.nodes,
            root: doc.root,
            id: doc.root,
        };
        doc.resolver
            .resolve(
                &root,
                &[sheet],
                &[],
                None,
                &Viewport::default().style_context(),
                false,
            )
            .0
    }

    pub fn attach_static_sheet(&mut self, sheet: &'static Sheet) -> SheetId {
        if let Some(idx) = self.sheets.iter().position(|s| {
            s.source_name == sheet.source_name() && s.static_css == Some(sheet.source_css())
        }) {
            return SheetId(idx);
        }
        let id = SheetId(self.sheets.len());
        self.sheets.push(LiveSheet::from_static_sheet(sheet));
        self.mark_all_style_dirty();
        id
    }

    pub fn add_css(
        &mut self,
        source_name: impl Into<String>,
        css: &str,
    ) -> Result<SheetId, CssError> {
        let live = LiveSheet::from_css(source_name, css)?;
        let id = SheetId(self.sheets.len());
        self.sheets.push(live);
        self.mark_all_style_dirty();
        Ok(id)
    }

    #[cfg(feature = "hot-reload")]
    pub fn add_css_from_file(
        &mut self,
        source_name: impl Into<String>,
        path: impl AsRef<Path>,
    ) -> Result<SheetId, CssError> {
        let name = source_name.into();
        let css = std::fs::read_to_string(path.as_ref()).map_err(|e| {
            CssError::new(name.clone(), 1, 1, format!("failed reading css file: {e}"))
        })?;
        let live = LiveSheet::from_css(name, &css)?.with_source_path(path);
        let id = SheetId(self.sheets.len());
        self.sheets.push(live);
        self.mark_all_style_dirty();
        Ok(id)
    }

    /// Hot-reload a sheet from new CSS text, marking ONLY `Dirty::STYLE` (no Rust rebuild).
    pub fn reload_sheet_from_source(&mut self, sheet: SheetId, css: &str) -> Result<(), CssError> {
        let Some(live) = self.sheets.get_mut(sheet.0) else {
            return Ok(());
        };
        live.reload_css(css)?;
        self.mark_style_only();
        Ok(())
    }

    /// Check disk `mtime`/contents for all sheets with source paths and reload any modified sheets.
    /// Persists unresolved errors across unchanged polls; returns `Err` only on new parse failures.
    pub fn poll_hot_reload(&mut self) -> Result<usize, CssError> {
        #[cfg(feature = "hot-reload")]
        {
            let (mut reloaded, mut first_new_err) = (0, None);
            for live in &mut self.sheets {
                match live.poll_disk() {
                    Ok(true) => reloaded += 1,
                    Ok(false) => {}
                    Err(err) if first_new_err.is_none() => first_new_err = Some(err),
                    Err(_) => {}
                }
            }
            self.hot_reload_errors = self
                .sheets
                .iter()
                .filter_map(|live| live.last_error.clone())
                .collect();
            if reloaded > 0 {
                self.mark_style_only();
            }
            first_new_err.map_or(Ok(reloaded), Err)
        }
        #[cfg(not(feature = "hot-reload"))]
        {
            Ok(0)
        }
    }
}

fn sync_animated_trace(trace: &mut StyleTrace, base: &ComputedStyle, computed: &ComputedStyle) {
    let anim_winner = trace
        .properties
        .get("animation")
        .and_then(|entry| entry.winner.clone());
    let checks: [(&str, bool); 8] = [
        ("opacity", computed.opacity != base.opacity),
        (
            "background-color",
            computed.background_color != base.background_color,
        ),
        ("color", computed.color != base.color),
        (
            "border-top-color",
            computed.border.top_color != base.border.top_color,
        ),
        (
            "border-right-color",
            computed.border.right_color != base.border.right_color,
        ),
        (
            "border-bottom-color",
            computed.border.bottom_color != base.border.bottom_color,
        ),
        (
            "border-left-color",
            computed.border.left_color != base.border.left_color,
        ),
        (
            "transform",
            computed.transform_animated
                || computed.transform_ops != base.transform_ops
                || computed.transform != base.transform,
        ),
    ];
    for (prop, changed) in checks {
        if !changed {
            continue;
        }
        let Some(live_val) = pipit_css::format_computed_property(computed, prop) else {
            continue;
        };
        if let Some(entry) = trace.properties.get_mut(prop) {
            entry.final_value = live_val;
        } else {
            trace.properties.insert(
                prop.to_owned(),
                pipit_css::PropertyTrace {
                    property: prop.to_owned(),
                    final_value: live_val,
                    inherited: false,
                    winner: anim_winner.clone(),
                    overridden: Vec::new(),
                },
            );
        }
    }
}
