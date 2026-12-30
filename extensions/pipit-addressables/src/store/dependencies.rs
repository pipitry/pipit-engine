use super::AssetKey;
use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum LoadState {
    #[default]
    NotLoaded,
    Loading,
    Loaded,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CycleDetected;

/// Keys can be logical addresses before insertion or `AssetId::key()` after it.
/// Unknown keys are not loaded. The host owns the graph's lifetime and states.
pub struct DependencyGraph<K = AssetKey> {
    states: HashMap<K, LoadState>,
    edges: HashMap<K, Vec<K>>,
}

impl<K> Default for DependencyGraph<K> {
    fn default() -> Self {
        Self {
            states: HashMap::new(),
            edges: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash> DependencyGraph<K> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set_state(&mut self, id: K, state: LoadState) {
        self.states.insert(id, state);
    }
    pub fn dependencies(&self, id: &K) -> &[K] {
        self.edges.get(id).map_or(&[], Vec::as_slice)
    }

    pub fn add_dependency(&mut self, id: K, dependency: K) -> Result<(), CycleDetected> {
        if self.walk(&dependency).any(|key| key == &id) {
            return Err(CycleDetected);
        }
        let direct = self.edges.entry(id).or_default();
        if !direct.contains(&dependency) {
            direct.push(dependency);
        }
        Ok(())
    }

    /// Iterative DFS also visits shared descendants only once in a diamond.
    fn walk<'a>(&'a self, root: &'a K) -> impl Iterator<Item = &'a K> {
        let mut pending = vec![root];
        let mut seen = HashSet::new();
        std::iter::from_fn(move || {
            while let Some(key) = pending.pop() {
                if seen.insert(key) {
                    pending.extend(self.dependencies(key).iter().rev());
                    return Some(key);
                }
            }
            None
        })
    }

    /// Failure dominates missing data, which dominates in-progress work.
    pub fn recursive_load_state(&self, id: K) -> LoadState {
        let mut result = LoadState::Loaded;
        for key in self.walk(&id) {
            match self.states.get(key) {
                Some(LoadState::Failed(reason)) => return LoadState::Failed(reason.clone()),
                None | Some(LoadState::NotLoaded) => result = LoadState::NotLoaded,
                Some(LoadState::Loading) if result == LoadState::Loaded => {
                    result = LoadState::Loading
                }
                _ => (),
            }
        }
        result
    }
}
