//! Pure, reusable rendering, timing, fixed-point and lifecycle invariants for Pipit.
#![forbid(unsafe_code)]

// The offline tool compiles this exact module; clients never link it.
#[cfg(kani)]
mod arch_contract;
pub mod clock;
pub mod fixed;
pub mod render_budget;
