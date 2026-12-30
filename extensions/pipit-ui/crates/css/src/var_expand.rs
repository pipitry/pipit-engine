//! Bounded CSS `var(--name, fallback)` custom-property expansion with cycle, byte, and step budgets.

use crate::{
    SourceLoc,
    value::{find_var_call, split_commas},
};
use std::collections::{BTreeMap, HashSet};

/// Maximum expanded byte length for a single `var(...)` value expansion.
pub const MAX_VAR_EXPANDED_BYTES: usize = 4096;
/// Maximum cumulative expanded byte budget across a single element cascade.
pub const MAX_CASCADE_VAR_BYTES: usize = 16 * 1024;
/// Maximum expansion work steps for a single `var(...)` value expansion.
pub const MAX_VAR_EXPANSION_STEPS: usize = 256;
/// Maximum cumulative expansion work steps across a single element cascade.
pub const MAX_CASCADE_VAR_STEPS: usize = 1024;

/// Resolution failure classification so transient budget or depth exhaustion never poisons shared caches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VarExpandErr {
    /// Deterministic resolution failure (missing variable, cycle, or invalid syntax).
    Invalid,
    /// Local or cascade step/byte budget exhausted.
    BudgetExhausted,
    /// Recursion depth limit reached along a caller's chain (must not poison callee cache).
    DepthExhausted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VarSourceKind {
    Raw,
    Computed,
}

/// Shared byte and step work budget guarding against both memory and zero-byte CPU blowup.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VarBudget {
    pub(crate) bytes: usize,
    pub(crate) steps: usize,
}

impl VarBudget {
    pub(crate) const fn single() -> Self {
        Self {
            bytes: MAX_VAR_EXPANDED_BYTES,
            steps: MAX_VAR_EXPANSION_STEPS,
        }
    }

    pub(crate) const fn cascade() -> Self {
        Self {
            bytes: MAX_CASCADE_VAR_BYTES,
            steps: MAX_CASCADE_VAR_STEPS,
        }
    }

    pub(crate) fn consume_step(&mut self) -> Result<(), VarExpandErr> {
        self.steps = self
            .steps
            .checked_sub(1)
            .ok_or(VarExpandErr::BudgetExhausted)?;
        Ok(())
    }

    pub(crate) fn consume_bytes(&mut self, n: usize) -> Result<(), VarExpandErr> {
        if n > MAX_VAR_EXPANDED_BYTES || n > self.bytes {
            return Err(VarExpandErr::BudgetExhausted);
        }
        self.bytes -= n;
        Ok(())
    }

    /// Cap a single value expansion at `MAX_VAR_EXPANSION_STEPS` while charging consumed
    /// bytes and steps back to this cumulative budget.
    pub(crate) fn run_single<T>(&mut self, f: impl FnOnce(&mut VarBudget) -> T) -> T {
        let start_steps = self.steps.min(MAX_VAR_EXPANSION_STEPS);
        let start_bytes = self.bytes;
        let mut local = VarBudget {
            bytes: start_bytes,
            steps: start_steps,
        };
        let result = f(&mut local);
        self.steps = self.steps.saturating_sub(start_steps - local.steps);
        self.bytes = self.bytes.saturating_sub(start_bytes - local.bytes);
        result
    }
}

fn push_within_budget(
    out: &mut String,
    segment: &str,
    budget: &mut VarBudget,
) -> Result<(), VarExpandErr> {
    let next_len = out
        .len()
        .checked_add(segment.len())
        .ok_or(VarExpandErr::BudgetExhausted)?;
    if next_len > MAX_VAR_EXPANDED_BYTES {
        return Err(VarExpandErr::BudgetExhausted);
    }
    budget.consume_bytes(segment.len())?;
    out.push_str(segment);
    Ok(())
}

fn clone_within_budget(val: &str, budget: &VarBudget) -> Result<String, VarExpandErr> {
    if val.len() > MAX_VAR_EXPANDED_BYTES || val.len() > budget.bytes {
        return Err(VarExpandErr::BudgetExhausted);
    }
    Ok(val.to_owned())
}

fn resolve_cached_var<'a>(
    name: &str,
    resolved: &mut BTreeMap<String, Option<String>>,
    visiting: &mut HashSet<String>,
    depth: u8,
    budget: &mut VarBudget,
    get_raw: &dyn Fn(&str) -> Option<(&'a str, VarSourceKind)>,
) -> Result<String, VarExpandErr> {
    budget.consume_step()?;
    if let Some(cached) = resolved.get(name) {
        return match cached.as_deref() {
            Some(val) => clone_within_budget(val, budget),
            None => Err(VarExpandErr::Invalid),
        };
    }
    if depth >= 16 {
        return Err(VarExpandErr::DepthExhausted);
    }
    if visiting.contains(name) {
        return Err(VarExpandErr::Invalid);
    }
    let (raw, kind) = get_raw(name).ok_or(VarExpandErr::Invalid)?;
    if matches!(kind, VarSourceKind::Computed) {
        return clone_within_budget(raw, budget);
    }
    visiting.insert(name.to_owned());
    let result = expand_with_lookup(raw, depth, budget, &mut |ref_name, d, b| {
        resolve_cached_var(ref_name, resolved, visiting, d, b, get_raw)
    });
    visiting.remove(name);
    match result {
        Ok(val) => {
            resolved.insert(name.to_owned(), Some(val.clone()));
            Ok(val)
        }
        Err(VarExpandErr::Invalid) => {
            resolved.insert(name.to_owned(), None);
            Err(VarExpandErr::Invalid)
        }
        Err(err @ (VarExpandErr::BudgetExhausted | VarExpandErr::DepthExhausted)) => Err(err),
    }
}

pub(crate) fn resolve_custom_var(
    name: &str,
    local_raw: &BTreeMap<String, (&str, &SourceLoc)>,
    inherited: &BTreeMap<String, String>,
    resolved: &mut BTreeMap<String, Option<String>>,
    visiting: &mut HashSet<String>,
    depth: u8,
    budget: &mut VarBudget,
) -> Option<String> {
    resolve_cached_var(name, resolved, visiting, depth, budget, &|key| {
        local_raw
            .get(key)
            .map(|&(raw, _)| (raw, VarSourceKind::Raw))
            .or_else(|| {
                inherited
                    .get(key)
                    .map(|v| (v.as_str(), VarSourceKind::Computed))
            })
    })
    .ok()
}

fn expand_with_lookup(
    input: &str,
    depth: u8,
    budget: &mut VarBudget,
    lookup: &mut dyn FnMut(&str, u8, &mut VarBudget) -> Result<String, VarExpandErr>,
) -> Result<String, VarExpandErr> {
    budget.consume_step()?;
    if depth >= 16 {
        return Err(VarExpandErr::DepthExhausted);
    }
    if find_var_call(input).is_none() {
        budget.consume_bytes(input.len())?;
        return Ok(input.to_owned());
    }
    let mut out = String::with_capacity(input.len().min(MAX_VAR_EXPANDED_BYTES));
    let mut cursor = input;
    while let Some(pos) = find_var_call(cursor) {
        budget.consume_step()?;
        push_within_budget(&mut out, &cursor[..pos], budget)?;
        let after = &cursor[pos + 4..];
        let end = find_matching_paren(after).ok_or(VarExpandErr::Invalid)?;
        let (var_name, fallback) = split_var_args(&after[..end]);
        let expanded = match lookup(var_name.trim(), depth + 1, budget) {
            Ok(val) => val,
            Err(err @ (VarExpandErr::BudgetExhausted | VarExpandErr::DepthExhausted)) => {
                return Err(err);
            }
            Err(VarExpandErr::Invalid) => {
                budget.consume_step()?;
                let fb = fallback.ok_or(VarExpandErr::Invalid)?;
                expand_with_lookup(fb.trim(), depth + 1, budget, lookup)?
            }
        };
        push_within_budget(&mut out, &expanded, budget)?;
        cursor = &after[end + 1..];
    }
    push_within_budget(&mut out, cursor, budget)?;
    Ok(out)
}

fn expand_vars_with_kind(
    input: &str,
    vars: &BTreeMap<String, String>,
    kind: VarSourceKind,
    depth: u8,
    budget: &mut VarBudget,
) -> Option<String> {
    budget.run_single(|local_budget| {
        let mut resolved: BTreeMap<String, Option<String>> = BTreeMap::new();
        let mut visiting: HashSet<String> = HashSet::new();
        expand_with_lookup(input, depth, local_budget, &mut |name, d, b| {
            resolve_cached_var(name, &mut resolved, &mut visiting, d, b, &|key| {
                vars.get(key).map(|v| (v.as_str(), kind))
            })
        })
        .ok()
    })
}

pub(crate) fn expand_vars_checked(
    input: &str,
    vars: &BTreeMap<String, String>,
    depth: u8,
    budget: &mut VarBudget,
) -> Option<String> {
    expand_vars_with_kind(input, vars, VarSourceKind::Raw, depth, budget)
}

pub(crate) fn expand_vars_computed(
    input: &str,
    vars: &BTreeMap<String, String>,
    depth: u8,
    budget: &mut VarBudget,
) -> Option<String> {
    expand_vars_with_kind(input, vars, VarSourceKind::Computed, depth, budget)
}

/// Recursively substitute `var(--name)` and `var(--name, fallback)` with cycle, byte, and step guards.
pub fn expand_vars(input: &str, vars: &BTreeMap<String, String>, depth: u8) -> String {
    let mut budget = VarBudget {
        bytes: MAX_CASCADE_VAR_BYTES,
        steps: MAX_VAR_EXPANSION_STEPS,
    };
    expand_vars_checked(input, vars, depth, &mut budget).unwrap_or_default()
}

fn find_matching_paren(s: &str) -> Option<usize> {
    let mut depth = 1u32;
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn split_var_args(inner: &str) -> (&str, Option<&str>) {
    let parts = split_commas(inner);
    if parts.len() <= 1 {
        (inner.trim(), None)
    } else if let Some(comma) = inner.find(',') {
        (&inner[..comma], Some(&inner[comma + 1..]))
    } else {
        (inner.trim(), None)
    }
}
