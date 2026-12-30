//! 2D spatial focus navigation with directional cone weighting, modal trapping, and `scroll_into_view`.

use crate::dom::{Document, LayoutBox, NodeId};

/// Cardinal direction for 2D spatial focus navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FocusDirection {
    Up,
    Down,
    Left,
    Right,
}

/// Scoring parameters for [`spatial_navigate_with_config`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialNavConfig {
    /// Penalty multiplier for orthogonal (cross-axis) distance relative to primary-axis distance.
    pub cone_weight: f32,
    /// Minimum primary-axis center delta (px) required to qualify as strictly in `dir`.
    pub min_primary_delta: f32,
    /// Bonus factor (< 1.0) applied when candidate overlaps the current focus box on the cross-axis.
    pub aligned_bonus: f32,
}

impl Default for SpatialNavConfig {
    fn default() -> Self {
        Self {
            cone_weight: 2.5,
            min_primary_delta: 1.0,
            aligned_bonus: 0.75,
        }
    }
}

/// Move keyboard focus spatially in `dir` across visible focusable nodes in the active scope
/// (respecting any active modal focus trap), set `:focus-visible`, and scroll the target into view.
/// When focus affects layout, [`Document::update`] resolves the scroll before painting.
pub fn spatial_navigate(doc: &mut Document, dir: FocusDirection) -> Option<NodeId> {
    spatial_navigate_with_config(doc, dir, SpatialNavConfig::default())
}

/// Move keyboard focus spatially with custom [`SpatialNavConfig`] scoring weights.
pub fn spatial_navigate_with_config(
    doc: &mut Document,
    dir: FocusDirection,
    config: SpatialNavConfig,
) -> Option<NodeId> {
    let next = spatial_target(doc, dir, config)?;
    doc.set_focus_node(Some(next), true);
    doc.scroll_focus_into_view();
    Some(next)
}

/// Select without scrolling so a runtime can resolve focus-dependent layout first.
pub fn spatial_target(
    doc: &Document,
    dir: FocusDirection,
    config: SpatialNavConfig,
) -> Option<NodeId> {
    let candidates: Vec<(NodeId, LayoutBox)> = doc
        .focusable_nodes_in_scope()
        .into_iter()
        .filter_map(|id| {
            // Keep off-screen scroll targets reachable, but score partially clipped nodes by visible area.
            let entry = doc.geometry(id)?;
            let b = entry.visible_rect().or_else(|| entry.world_rect())?;
            (b.width > 0.0 && b.height > 0.0).then_some((id, b))
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }

    let current = doc
        .focused_node()
        .and_then(|cur| candidates.iter().find(|&&(id, _)| id == cur).copied());

    let Some((cur_id, cur_box)) = current else {
        return match dir {
            FocusDirection::Down | FocusDirection::Right => candidates.first().map(|c| c.0),
            FocusDirection::Up | FocusDirection::Left => candidates.last().map(|c| c.0),
        };
    };

    let (cx, cy) = box_center(cur_box);
    let mut best: Option<(NodeId, f32)> = None;
    for &(cand_id, cand_box) in &candidates {
        if cand_id == cur_id {
            continue;
        }
        let Some(score) = directional_score(cur_box, (cx, cy), cand_box, dir, config) else {
            continue;
        };
        if best.is_none_or(|(_, best_score)| score < best_score) {
            best = Some((cand_id, score));
        }
    }

    best.map(|(id, _)| id)
}

fn box_center(b: LayoutBox) -> (f32, f32) {
    (b.x + b.width * 0.5, b.y + b.height * 0.5)
}

fn directional_score(
    cur: LayoutBox,
    (cx, cy): (f32, f32),
    cand: LayoutBox,
    dir: FocusDirection,
    cfg: SpatialNavConfig,
) -> Option<f32> {
    let (tx, ty) = box_center(cand);
    let dx = tx - cx;
    let dy = ty - cy;
    let (primary, cross, aligned) = match dir {
        FocusDirection::Up => (-dy, dx.abs(), cand.right() > cur.x && cand.x < cur.right()),
        FocusDirection::Down => (dy, dx.abs(), cand.right() > cur.x && cand.x < cur.right()),
        FocusDirection::Left => (
            -dx,
            dy.abs(),
            cand.bottom() > cur.y && cand.y < cur.bottom(),
        ),
        FocusDirection::Right => (dx, dy.abs(), cand.bottom() > cur.y && cand.y < cur.bottom()),
    };
    if primary < cfg.min_primary_delta {
        return None;
    }
    // Enforce directional cone: reject candidates outside ~63 deg cone unless orthogonal overlap exists.
    if !aligned && cross > primary * 2.0 {
        return None;
    }
    let euclidean = (primary * primary + cross * cross).sqrt();
    let mut score = euclidean + cross * cfg.cone_weight;
    if aligned {
        score *= cfg.aligned_bonus;
    }
    Some(score)
}
