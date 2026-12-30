//! Headless DOM snapshot serialization and automated layout warning detector.

use crate::dom::{LayoutBox, Node, NodeId, Viewport};
use pipit_css::{Display, Overflow, Visibility};
use serde::{Deserialize, Serialize};
use slotmap::SlotMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutWarningKind {
    ZeroSizeVisible,
    ChildOverflow,
    OverlappingButtons,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayoutWarning {
    pub kind: LayoutWarningKind,
    pub node: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DomNodeSnapshot {
    pub tag: String,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub text: Option<String>,
    pub visible: bool,
    pub clipped: bool,
    pub layout: LayoutBox,
    pub children: Vec<DomNodeSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DomSnapshot {
    pub viewport: Viewport,
    pub root: DomNodeSnapshot,
    pub warnings: Vec<LayoutWarning>,
}

pub(in crate::dom) fn build_snapshot(
    root: NodeId,
    nodes: &SlotMap<NodeId, Node>,
    viewport: Viewport,
) -> DomSnapshot {
    let mut warnings = Vec::new();
    let mut buttons: Vec<(String, LayoutBox)> = Vec::new();
    let root_snap = snap_node(root, nodes, false, false, &mut warnings, &mut buttons);

    // Pairwise button overlap check.
    for i in 0..buttons.len() {
        for j in (i + 1)..buttons.len() {
            let (ref name_a, box_a) = buttons[i];
            let (ref name_b, box_b) = buttons[j];
            if overlaps_strictly(box_a, box_b) {
                warnings.push(LayoutWarning {
                    kind: LayoutWarningKind::OverlappingButtons,
                    node: name_a.clone(),
                    detail: format!("overlaps interactive button '{name_b}'"),
                });
            }
        }
    }

    DomSnapshot {
        viewport,
        root: root_snap,
        warnings,
    }
}

fn snap_node(
    id: NodeId,
    nodes: &SlotMap<NodeId, Node>,
    parent_clipped: bool,
    ancestor_hidden: bool,
    warnings: &mut Vec<LayoutWarning>,
    buttons: &mut Vec<(String, LayoutBox)>,
) -> DomNodeSnapshot {
    let Some(node) = nodes.get(id) else {
        return DomNodeSnapshot {
            tag: "<missing>".into(),
            id: None,
            classes: Vec::new(),
            text: None,
            visible: false,
            clipped: true,
            layout: LayoutBox::default(),
            children: Vec::new(),
        };
    };
    let subtree_hidden =
        ancestor_hidden || node.computed.display == Display::None || node.computed.opacity <= 0.0;
    let visible = !subtree_hidden && node.computed.visibility == Visibility::Visible;
    let clips = !matches!(node.computed.overflow.x, Overflow::Visible)
        || !matches!(node.computed.overflow.y, Overflow::Visible);
    let label = format_node_label(node);

    if visible && (node.layout.width <= 0.0 || node.layout.height <= 0.0) && !node.is_text() {
        warnings.push(LayoutWarning {
            kind: LayoutWarningKind::ZeroSizeVisible,
            node: label.clone(),
            detail: format!(
                "visible element has zero size ({:.1}x{:.1})",
                node.layout.width, node.layout.height
            ),
        });
    }

    if visible && node.tag() == "button" && node.layout.width > 0.0 && node.layout.height > 0.0 {
        buttons.push((label.clone(), node.layout));
    }

    let mut children = Vec::new();
    for &cid in &node.children {
        if let Some(child) = nodes.get(cid)
            && !child.dead
            && !child.is_anchor()
        {
            if visible
                && !clips
                && child.computed.display != Display::None
                && (child.layout.right() > node.layout.right() + 1.0
                    || child.layout.bottom() > node.layout.bottom() + 1.0)
                && node.layout.width > 0.0
                && node.layout.height > 0.0
            {
                warnings.push(LayoutWarning {
                    kind: LayoutWarningKind::ChildOverflow,
                    node: format_node_label(child),
                    detail: format!("overflows parent '{label}' bounds"),
                });
            }
            children.push(snap_node(
                cid,
                nodes,
                parent_clipped || clips,
                subtree_hidden,
                warnings,
                buttons,
            ));
        }
    }

    DomNodeSnapshot {
        tag: node.tag().to_owned(),
        id: node.id_attr.clone(),
        classes: node.classes.clone(),
        text: (!node.text.is_empty()).then(|| node.text.clone()),
        visible,
        clipped: parent_clipped,
        layout: node.layout,
        children,
    }
}

fn format_node_label(node: &Node) -> String {
    if let Some(id) = &node.id_attr {
        format!("{}#{id}", node.tag())
    } else if !node.classes.is_empty() {
        format!("{}.{}", node.tag(), node.classes.join("."))
    } else {
        node.tag().to_owned()
    }
}

fn overlaps_strictly(a: LayoutBox, b: LayoutBox) -> bool {
    let x_overlap = a.right().min(b.right()) - a.x.max(b.x);
    let y_overlap = a.bottom().min(b.bottom()) - a.y.max(b.y);
    x_overlap > 1.0 && y_overlap > 1.0
}
