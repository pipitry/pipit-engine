use super::{Dirty, Document, NodeId, ReorderError};
use std::collections::HashSet;

impl Document {
    fn apply_children_order(&mut self, parent: NodeId, next: &[NodeId]) {
        let node = &mut self.nodes[parent];
        if node.children.as_slice() != next {
            node.children.copy_from_slice(next);
            node.dirty.insert(Dirty::LAYOUT | Dirty::PAINT);
            self.dirty.insert(Dirty::LAYOUT | Dirty::PAINT);
        }
    }

    /// Replace the order atomically. No reparenting, removal or insertion is allowed.
    pub fn reorder_children(
        &mut self,
        parent: NodeId,
        ordered: &[NodeId],
    ) -> Result<(), ReorderError> {
        let children = &self
            .node(parent)
            .ok_or(ReorderError::InvalidParent)?
            .children;
        if children.as_slice() == ordered {
            return Ok(());
        }
        if children.len() != ordered.len() {
            return Err(ReorderError::NotPermutation);
        }
        let mut seen = HashSet::with_capacity(ordered.len());
        if ordered
            .iter()
            .any(|&id| self.node(id).and_then(|n| n.parent) != Some(parent) || !seen.insert(id))
        {
            return Err(ReorderError::NotPermutation);
        }
        self.apply_children_order(parent, ordered);
        Ok(())
    }

    /// Move a complete set of live children as a block. Newly mounted siblings may be
    /// included in `ordered`; removed children must no longer be in `owned`.
    pub fn reorder_subset(
        &mut self,
        parent: NodeId,
        owned: &HashSet<NodeId>,
        ordered: &[NodeId],
        before_anchor: Option<NodeId>,
    ) -> Result<(), ReorderError> {
        let children = &self
            .node(parent)
            .ok_or(ReorderError::InvalidParent)?
            .children;
        let direct = |id| self.node(id).and_then(|n| n.parent) == Some(parent);
        if before_anchor.is_some_and(|id| !direct(id) || ordered.contains(&id)) {
            return Err(ReorderError::InvalidAnchor);
        }
        let mut moving = HashSet::with_capacity(ordered.len());
        if ordered.iter().any(|&id| !direct(id) || !moving.insert(id)) || !owned.is_subset(&moving)
        {
            return Err(ReorderError::NotPermutation);
        }
        let mut next = Vec::with_capacity(children.len());
        let mut inserted = false;
        for &cid in children {
            if !inserted && before_anchor.map_or_else(|| moving.contains(&cid), |a| a == cid) {
                next.extend_from_slice(ordered);
                inserted = true;
            }
            if !moving.contains(&cid) {
                next.push(cid);
            }
        }
        self.apply_children_order(parent, &next);
        Ok(())
    }
}
