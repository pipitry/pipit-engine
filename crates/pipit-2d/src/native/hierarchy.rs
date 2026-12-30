//! Ordered forest with iterative, parent-first propagation.
use super::{
    arena::{Arena, Key},
    transform::{GlobalTransform2d, InheritedVisibility, Transform2d, Visibility},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(Key);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HierarchyError {
    InvalidNode,
    CycleDetected,
}

#[derive(Default)]
struct Node {
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    local: Transform2d,
    visibility: Visibility,
    global: GlobalTransform2d,
    inherited: InheritedVisibility,
}

/// Global values are snapshots of the last `propagate` call. Mutations mark
/// the forest dirty; no public access can mutate a link or bypass invalidation.
#[derive(Default)]
pub struct SceneGraph {
    nodes: Arena<Node>,
    work: Vec<NodeId>,
    dirty: bool,
}

impl SceneGraph {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            nodes: Arena::with_capacity(capacity),
            work: Vec::with_capacity(capacity),
            dirty: false,
        }
    }
    pub fn len(&self) -> usize {
        self.nodes.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes.get(id.0).is_some()
    }

    pub fn spawn(&mut self) -> NodeId {
        self.spawn_with(Transform2d::IDENTITY, Visibility::Inherited)
    }
    pub fn spawn_with(&mut self, local: Transform2d, visibility: Visibility) -> NodeId {
        self.dirty = true;
        NodeId(self.nodes.insert(Node {
            local,
            visibility,
            ..Default::default()
        }))
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.nodes.get(id.0)?.parent
    }
    pub fn children(&self, id: NodeId) -> Option<&[NodeId]> {
        Some(&self.nodes.get(id.0)?.children)
    }
    pub fn transform(&self, id: NodeId) -> Option<Transform2d> {
        Some(self.nodes.get(id.0)?.local)
    }
    pub fn visibility(&self, id: NodeId) -> Option<Visibility> {
        Some(self.nodes.get(id.0)?.visibility)
    }
    pub fn global_transform(&self, id: NodeId) -> Option<GlobalTransform2d> {
        Some(self.nodes.get(id.0)?.global)
    }
    pub fn inherited_visibility(&self, id: NodeId) -> Option<InheritedVisibility> {
        Some(self.nodes.get(id.0)?.inherited)
    }

    fn node_mut(&mut self, id: NodeId) -> Result<&mut Node, HierarchyError> {
        self.nodes.get_mut(id.0).ok_or(HierarchyError::InvalidNode)
    }

    pub fn set_transform(
        &mut self,
        id: NodeId,
        transform: Transform2d,
    ) -> Result<(), HierarchyError> {
        let node = self.node_mut(id)?;
        if node.local != transform {
            node.local = transform;
            self.dirty = true;
        }
        Ok(())
    }

    pub fn set_visibility(
        &mut self,
        id: NodeId,
        visibility: Visibility,
    ) -> Result<(), HierarchyError> {
        let node = self.node_mut(id)?;
        if node.visibility != visibility {
            node.visibility = visibility;
            self.dirty = true;
        }
        Ok(())
    }

    /// Preserve local transform and sibling order. Check the entire path before
    /// changing either side of the old relationship.
    pub fn set_parent(&mut self, child: NodeId, parent: NodeId) -> Result<(), HierarchyError> {
        if !self.contains(child) || !self.contains(parent) {
            return Err(HierarchyError::InvalidNode);
        }
        if self.parent(child) == Some(parent) {
            return Ok(());
        }
        let mut cursor = Some(parent);
        while let Some(id) = cursor {
            if id == child {
                return Err(HierarchyError::CycleDetected);
            }
            cursor = self.parent(id);
        }
        self.detach(child)?;
        self.node_mut(parent)?.children.push(child);
        self.node_mut(child)?.parent = Some(parent);
        self.dirty = true;
        Ok(())
    }

    pub fn detach(&mut self, child: NodeId) -> Result<(), HierarchyError> {
        if let Some(parent) = self.node_mut(child)?.parent.take() {
            self.node_mut(parent)?.children.retain(|id| *id != child);
            self.dirty = true;
        }
        Ok(())
    }

    /// Depth-first pre-order, siblings in insertion order. Invalid roots remove nothing.
    pub fn despawn_recursive(&mut self, root: NodeId) -> Vec<NodeId> {
        let mut removed = Vec::new();
        if self.detach(root).is_err() {
            return removed;
        }
        self.work.push(root);
        while let Some(id) = self.work.pop() {
            let node = self.nodes.remove(id.0).expect("live child");
            self.work.extend(node.children.into_iter().rev());
            removed.push(id);
        }
        removed
    }

    /// Returns the number of nodes recomputed (zero on clean frames). The
    /// work stack contains only unvisited nodes and never exceeds `len()`.
    pub fn propagate(&mut self) -> usize {
        if !self.dirty {
            return 0;
        }
        self.work.extend(
            self.nodes
                .iter()
                .filter_map(|(key, n)| n.parent.is_none().then_some(NodeId(key))),
        );
        let mut count = 0;
        while let Some(id) = self.work.pop() {
            let (global, visible) = match self.parent(id) {
                None => (GlobalTransform2d::IDENTITY, true),
                Some(parent) => {
                    let p = self.nodes.get(parent.0).expect("live parent");
                    (p.global, p.inherited.0)
                }
            };
            let node = self.nodes.get_mut(id.0).expect("live node");
            node.global = global.mul_transform(node.local);
            node.inherited = InheritedVisibility(match node.visibility {
                Visibility::Hidden => false,
                Visibility::Visible => true,
                Visibility::Inherited => visible,
            });
            self.work.extend(node.children.iter().rev().copied());
            count += 1;
        }
        self.dirty = false;
        count
    }
}
