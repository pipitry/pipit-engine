//! Typed, host-driven flows and ordered event dispatch without an engine runtime.
#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod runner;

pub use runner::{Flow, Host, Node, Runner, Snapshot, Status};
use serde::{Deserialize, Serialize};

/// Shared state register. Zero is the initial state; `None` matches every state.
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct State(u32);

impl State {
    pub fn current(&self) -> u32 {
        self.0
    }

    pub fn transition(&mut self, to: u32) {
        self.0 = to;
    }

    pub fn matches(&self, from: Option<u32>) -> bool {
        from.is_none_or(|id| self.0 == id)
    }
}

/// A host-supplied work limit, shared by nested calls within one update.
#[derive(Debug)]
pub struct Budget {
    remaining: u32,
}

impl Budget {
    pub fn new(steps: u32) -> Self {
        Self { remaining: steps }
    }

    pub fn spend(&mut self) -> Result<(), &'static str> {
        self.remaining = self
            .remaining
            .checked_sub(1)
            .ok_or("flow budget exhausted")?;
        Ok(())
    }
}

/// `from: None` means any state; `to: None` leaves it unchanged.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    pub from: Option<u32>,
    pub to: Option<u32>,
}

/// Dispatch one event against a borrowed table in declaration order, without allocation.
/// `select` returns `None` for unrelated events. Each matching event/state costs one step
/// before calling `apply`. A false guard skips the transition; a successful transition
/// is visible to subsequent rows. Errors stop dispatch without undoing earlier rows.
/// Hosts needing atomicity should dispatch into their pending transaction.
pub fn dispatch<R, E: From<&'static str>>(
    rules: &[R],
    state: &mut State,
    budget: &mut Budget,
    mut select: impl FnMut(&R) -> Option<Route>,
    mut apply: impl FnMut(&R, &mut Budget) -> Result<bool, E>,
) -> Result<(), E> {
    for rule in rules {
        let Some(route) = select(rule) else { continue };
        if state.matches(route.from) {
            budget.spend()?;
            if apply(rule, budget)?
                && let Some(to) = route.to
            {
                state.transition(to);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
