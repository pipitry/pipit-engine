//! GPU-agnostic [`DisplayList`] and transform-aware spatial [`HitTestTree`] builder.

use crate::dom::{CustomSlotId, LayoutBox, Node, NodeId};
use pipit_css::{
    Affine2D, ComputedBorder, ComputedBoxShadow, ComputedTextShadow, CssColor, Display, ImageRect,
    LinearGradient, NineSlice, Overflow, PointerEvents, StyleContext, TextAlign, Visibility,
    WhiteSpace, WordBreak,
};
use slotmap::SlotMap;

mod emit;
pub(in crate::dom) use emit::PaintScratch;

/// Stops are straight sRGBA in both modes; alpha always interpolates linearly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GradientColorSpace {
    #[default]
    Srgb,
    Linear,
}

/// Circular gradient ending at the closest side of the untransformed box.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RadialGradient {
    /// Center-relative anchor: (0, 0) is center, (1, 1) is top right.
    pub anchor: [f32; 2],
    /// Additional logical pixels, positive right and down.
    pub offset: [f32; 2],
    pub color_space: GradientColorSpace,
    pub stops: Vec<pipit_css::value::GradientStop>,
}

impl RadialGradient {
    pub fn closest_side(stops: Vec<pipit_css::value::GradientStop>) -> Self {
        Self {
            stops,
            ..Self::default()
        }
    }
}

/// A single GPU-independent paint instruction emitted by [`paint_tree`].
#[derive(Clone, Debug, PartialEq)]
pub enum DisplayCommand {
    PushClip {
        rect: LayoutBox,
    },
    PopClip,
    PushTransform {
        /// Local 2D affine matrix `[a, b, c, d, tx, ty]` in logical viewport coordinates.
        matrix: [f32; 6],
    },
    PopTransform,
    PushOpacity(f32),
    PopOpacity,
    BoxShadow {
        rect: LayoutBox,
        radius: [f32; 4],
        shadow: ComputedBoxShadow,
    },
    Rect {
        rect: LayoutBox,
        color: CssColor,
        radius: [f32; 4],
    },
    LinearGradient {
        rect: LayoutBox,
        gradient: LinearGradient,
        radius: [f32; 4],
    },
    RadialGradient {
        rect: LayoutBox,
        gradient: RadialGradient,
        radius: [f32; 4],
    },
    Border {
        rect: LayoutBox,
        border: ComputedBorder,
    },
    Outline {
        rect: LayoutBox,
        width: f32,
        offset: f32,
        color: CssColor,
        radius: [f32; 4],
    },
    Image {
        rect: LayoutBox,
        src: String,
        image_rect: Option<ImageRect>,
        tint: CssColor,
        radius: [f32; 4],
    },
    NineSlice {
        rect: LayoutBox,
        src: String,
        image_rect: Option<ImageRect>,
        slice: NineSlice,
        tint: CssColor,
    },
    TextRun {
        node: NodeId,
        rect: LayoutBox,
        text: String,
        font_family: String,
        font_size: f32,
        font_weight: u16,
        line_height: Option<f32>,
        letter_spacing: f32,
        color: CssColor,
        text_align: TextAlign,
        white_space: WhiteSpace,
        word_break: WordBreak,
        shadow: Option<ComputedTextShadow>,
    },
    CustomSlot {
        node: NodeId,
        slot_id: CustomSlotId,
        /// Already transformed into the same viewport space as CanvasSlotInfo.
        rect: LayoutBox,
    },
}

/// Final layout geometry and clip bounds of a mounted `<canvas slot-id="..."/>` element.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasSlotInfo {
    pub node: NodeId,
    pub slot_id: CustomSlotId,
    /// Transformed viewport-space bounding box in logical pixels.
    pub rect: LayoutBox,
    /// Intersected ancestor overflow clip rectangle in logical viewport coordinates, if any.
    pub clip_rect: Option<LayoutBox>,
    pub visible: bool,
    pub paint_order: usize,
}

/// Ordered paint list ready for consumption by `pipit-2d` or any renderer backend.
#[derive(Clone, Debug, Default)]
pub struct DisplayList {
    pub version: u64,
    pub commands: Vec<DisplayCommand>,
    pub canvas_slots: Vec<CanvasSlotInfo>,
    /// Non-axis-aligned overflow uses the renderer's bounding scissor, not a polygon mask.
    pub scissor_fallbacks: Vec<NodeId>,
}

/// Spatial hit-testing entry in paint order (back-to-front) with inverse transform & clip stack.
#[derive(Clone, Debug)]
pub struct HitEntry {
    pub node: NodeId,
    pub rect: LayoutBox,
    pub clip: Option<LayoutBox>,
    pub inv_transform: Option<Affine2D>,
    pub radius: [f32; 4],
    pub pointer_events: PointerEvents,
}

/// Spatial index built alongside [`DisplayList`] for pointer hit-testing.
#[derive(Clone, Debug, Default)]
pub struct HitTestTree {
    pub entries: Vec<HitEntry>,
}

impl HitTestTree {
    /// Return the topmost interactive node covering `(x, y)` in logical coordinates,
    /// applying inverse accumulated transforms and clip rects identically to rendering.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<NodeId> {
        for entry in self.entries.iter().rev() {
            if entry.pointer_events == PointerEvents::None {
                continue;
            }
            if entry.clip.is_some_and(|clip| !covers(clip, x, y)) {
                continue;
            }
            let Some(inv) = entry.inv_transform else {
                continue;
            };
            let (lx, ly) = inv.transform_point(x, y);
            if point_in_rounded_rect(entry.rect, entry.radius, lx, ly) {
                return Some(entry.node);
            }
        }
        None
    }
}

impl HitEntry {
    pub fn world_rect(&self) -> Option<LayoutBox> {
        Some(transform_aabb(
            self.rect,
            self.inv_transform?.try_inverse()?,
        ))
    }

    pub fn visible_rect(&self) -> Option<LayoutBox> {
        let bounds = self.world_rect()?;
        let rect = self.clip.map_or(bounds, |clip| intersect_box(bounds, clip));
        (rect.width > 0.0 && rect.height > 0.0).then_some(rect)
    }
}

impl crate::dom::Document {
    /// Add a presentation-only rotation around transform-origin and multiply CSS opacity.
    /// Animation drivers can update these without reparsing CSS or invalidating layout.
    pub fn set_paint_motion(&mut self, id: NodeId, rotation_deg: f32, alpha: f32) {
        let Some(node) = self.nodes.get_mut(id).filter(|n| !n.dead) else {
            return;
        };
        if !rotation_deg.is_finite() || !alpha.is_finite() {
            return;
        }
        let alpha = alpha.clamp(0., 1.);
        if node.paint_rotation != rotation_deg || node.paint_alpha != alpha {
            node.paint_rotation = rotation_deg;
            node.paint_alpha = alpha;
            self.dirty.insert(crate::dom::Dirty::PAINT);
        }
    }

    pub fn geometry(&self, id: NodeId) -> Option<&HitEntry> {
        self.node(id)?;
        self.hit_tree.entries.iter().find(|e| e.node == id)
    }

    /// Local coordinates relative to the border box; remains defined outside it during a drag.
    pub fn local_point(&self, id: NodeId, x: f32, y: f32) -> Option<(f32, f32)> {
        let e = self.geometry(id)?;
        let (x, y) = e.inv_transform?.transform_point(x, y);
        Some((x - e.rect.x, y - e.rect.y))
    }

    pub fn hit_subtree(&self, id: NodeId, x: f32, y: f32) -> bool {
        self.hit_tree
            .hit_test(x, y)
            .is_some_and(|hit| self.is_descendant_or_self(hit, id))
    }

    /// Prefer the visible center. Only return coordinates that route to the requested subtree.
    pub fn hit_point(&self, id: NodeId) -> Option<(f32, f32)> {
        let vp = self.last_viewport?;
        let rect = intersect_box(
            self.geometry(id)?.visible_rect()?,
            LayoutBox {
                width: vp.width,
                height: vp.height,
                ..Default::default()
            },
        );
        if rect.width <= 0.0 || rect.height <= 0.0 {
            return None;
        }
        for fy in [0.5, 0.25, 0.75, 0.05, 0.95] {
            for fx in [0.5, 0.25, 0.75, 0.05, 0.95] {
                let (x, y) = (rect.x + rect.width * fx, rect.y + rect.height * fy);
                if self
                    .interactive_target(self.hit_tree.hit_test(x, y))
                    .is_some_and(|target| self.is_descendant_or_self(target, id))
                {
                    return Some((x, y));
                }
            }
        }
        None
    }
}

// Match positive-area paint intersections. In particular the zero-width or
// zero-height result of disjoint nested clips must not hit even at its origin.
fn covers(rect: LayoutBox, x: f32, y: f32) -> bool {
    (rect.x..rect.right()).contains(&x) && (rect.y..rect.bottom()).contains(&y)
}

fn point_in_rounded_rect(rect: LayoutBox, radius: [f32; 4], px: f32, py: f32) -> bool {
    if !covers(rect, px, py) {
        return false;
    }
    let half_w = rect.width * 0.5;
    let half_h = rect.height * 0.5;
    if half_w <= 0.0 || half_h <= 0.0 {
        return false;
    }
    let lx = px - (rect.x + half_w);
    let ly = py - (rect.y + half_h);
    let r = match (lx > 0.0, ly > 0.0) {
        (false, false) => radius[0],
        (true, false) => radius[1],
        (true, true) => radius[2],
        (false, true) => radius[3],
    }
    .min(half_w.min(half_h));
    if r <= 0.0 {
        return true;
    }
    let qx = lx.abs() - half_w + r;
    let qy = ly.abs() - half_h + r;
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) <= r
}

/// Traverse `nodes` from `root` in CSS stacking order, populating `display` and `hit_tree`.
pub(in crate::dom) fn paint_tree(
    root: NodeId,
    nodes: &mut SlotMap<NodeId, Node>,
    ctx: &StyleContext,
    display: &mut DisplayList,
    hit_tree: &mut HitTestTree,
    scratch: &mut PaintScratch,
) {
    scratch.recycle(display);
    display.scissor_fallbacks.clear();
    hit_tree.entries.clear();
    let mut painter = PaintCtx {
        nodes,
        ctx,
        scratch,
        display,
        hit_tree,
    };
    painter.paint_node(root, Affine2D::IDENTITY, 1.0, None);
    painter.display.version = painter.display.version.wrapping_add(1);
}

fn transform_aabb(rect: LayoutBox, tf: Affine2D) -> LayoutBox {
    if tf.is_identity() || rect.width <= 0.0 || rect.height <= 0.0 {
        return rect;
    }
    let corners = [
        tf.transform_point(rect.x, rect.y),
        tf.transform_point(rect.right(), rect.y),
        tf.transform_point(rect.x, rect.bottom()),
        tf.transform_point(rect.right(), rect.bottom()),
    ];
    let min_x = corners.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let min_y = corners.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let max_x = corners
        .iter()
        .map(|p| p.0)
        .fold(f32::NEG_INFINITY, f32::max);
    let max_y = corners
        .iter()
        .map(|p| p.1)
        .fold(f32::NEG_INFINITY, f32::max);
    LayoutBox {
        x: min_x,
        y: min_y,
        width: (max_x - min_x).max(0.0),
        height: (max_y - min_y).max(0.0),
        ..LayoutBox::default()
    }
}

fn intersect_box(a: LayoutBox, b: LayoutBox) -> LayoutBox {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = a.right().min(b.right()).max(x0);
    let y1 = a.bottom().min(b.bottom()).max(y0);
    LayoutBox {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
        ..LayoutBox::default()
    }
}

struct PaintCtx<'a> {
    nodes: &'a mut SlotMap<NodeId, Node>,
    ctx: &'a StyleContext,
    scratch: &'a mut PaintScratch,
    display: &'a mut DisplayList,
    hit_tree: &'a mut HitTestTree,
}

impl PaintCtx<'_> {
    fn paint_node(
        &mut self,
        id: NodeId,
        accum_tf: Affine2D,
        accum_opacity: f32,
        mut clip: Option<LayoutBox>,
    ) {
        if self.nodes[id].dead || self.nodes[id].is_anchor() {
            return;
        }
        let parent_color = self.nodes[id].parent.map(|p| self.nodes[p].computed.color);
        let node = &mut self.nodes[id];
        if node.computed.inherits_color
            && let Some(color) = parent_color
        {
            node.computed.color = color;
        }
        let basis = node.layout.width.min(node.layout.height).max(0.0);
        node.computed.border.radius = std::array::from_fn(|i| {
            self.ctx
                .resolve_dimension_px(&node.computed.border_radius_dims[i], basis)
                .unwrap_or_default()
                .clamp(0.0, basis * 0.5)
        });
        let node = &self.nodes[id];
        if node.computed.display == Display::None {
            return;
        }
        let style = &node.computed;
        let rect = node.layout;
        let opacity = style.opacity * node.paint_alpha;
        let next_opacity = accum_opacity * opacity;
        let visible = style.visibility == Visibility::Visible && next_opacity > 0.0;

        let pushed_opacity = opacity < 0.999;
        if pushed_opacity {
            self.display
                .commands
                .push(DisplayCommand::PushOpacity(opacity));
        }

        let mut local_tf =
            style.resolve_transform_affine(rect.x, rect.y, rect.width, rect.height, self.ctx);
        if node.paint_rotation != 0. {
            let (x, y) = style.resolve_transform_origin(rect.width, rect.height, self.ctx);
            let (x, y) = (x + rect.x, y + rect.y);
            local_tf = local_tf
                .concat(Affine2D::translation(x, y))
                .concat(Affine2D::rotation_deg(node.paint_rotation))
                .concat(Affine2D::translation(-x, -y));
        }
        let pushed_transform = !local_tf.is_identity();
        if pushed_transform {
            self.display.commands.push(DisplayCommand::PushTransform {
                matrix: local_tf.to_array(),
            });
        }
        let next_tf = accum_tf.concat(local_tf);

        if let Some(slot_id) = &node.custom_slot {
            let world_rect = transform_aabb(rect, next_tf);
            let effective_rect = clip.map_or(world_rect, |clip| intersect_box(world_rect, clip));
            let slot_visible = visible && effective_rect.width > 0.0 && effective_rect.height > 0.0;
            let paint_order = self.display.canvas_slots.len();
            self.display.canvas_slots.push(CanvasSlotInfo {
                node: id,
                slot_id: self.scratch.slot(slot_id),
                rect: world_rect,
                clip_rect: clip,
                visible: slot_visible,
                paint_order,
            });
        }

        if visible && !node.is_text() {
            self.hit_tree.entries.push(HitEntry {
                node: id,
                rect,
                clip,
                inv_transform: next_tf.try_inverse(),
                radius: style.border.radius,
                pointer_events: style.pointer_events,
            });
        }

        if visible {
            self.scratch.emit_self_visuals(id, node, self.display);
        }

        let clip_x = style.overflow.x != Overflow::Visible;
        let clip_y = style.overflow.y != Overflow::Visible;
        let clips_children = clip_x || clip_y;
        if clips_children {
            // Express the visible axis in local coordinates too. Both the
            // renderer and hit tree then intersect the same transformed box.
            let mut rect = rect;
            if clip_x != clip_y
                && let Some(inverse) = next_tf.try_inverse()
            {
                let viewport = LayoutBox {
                    width: self.ctx.viewport_width,
                    height: self.ctx.viewport_height,
                    ..Default::default()
                };
                let local = transform_aabb(viewport, inverse);
                if !clip_x {
                    rect.x = local.x;
                    rect.width = local.width;
                } else {
                    rect.y = local.y;
                    rect.height = local.height;
                }
            }
            self.display
                .commands
                .push(DisplayCommand::PushClip { rect });
            if !next_tf.is_axis_aligned() {
                self.display.scissor_fallbacks.push(id);
            }
            let world_clip = transform_aabb(rect, next_tf);
            clip = Some(clip.map_or(world_clip, |prev| intersect_box(prev, world_clip)));
        }

        self.paint_children(id, next_tf, next_opacity, clip);

        if clips_children {
            self.display.commands.push(DisplayCommand::PopClip);
        }
        if pushed_transform {
            self.display.commands.push(DisplayCommand::PopTransform);
        }
        if pushed_opacity {
            self.display.commands.push(DisplayCommand::PopOpacity);
        }
    }

    fn paint_children(&mut self, id: NodeId, tf: Affine2D, opacity: f32, clip: Option<LayoutBox>) {
        let children = &self.nodes[id].children;
        if children.is_sorted_by_key(|&cid| self.nodes[cid].computed.z_index) {
            for i in 0..children.len() {
                let child = self.nodes[id].children[i];
                self.paint_node(child, tf, opacity, clip);
            }
            return;
        }
        // Each level owns a suffix. Explicit DOM index breaks z ties without
        // requiring an allocating stable sort, even for a wide list.
        let order = &mut self.scratch.order;
        let start = order.len();
        order.extend(
            children
                .iter()
                .enumerate()
                .map(|(i, &cid)| (self.nodes[cid].computed.z_index, i, cid)),
        );
        order[start..].sort_unstable_by_key(|&(z, i, _)| (z, i));
        for i in start..order.len() {
            let child = self.scratch.order[i].2;
            self.paint_node(child, tf, opacity, clip);
        }
        self.scratch.order.truncate(start);
    }
}
