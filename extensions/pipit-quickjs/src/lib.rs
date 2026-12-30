//! Engine-independent PJS1 records, optional checked packaging and isolated JavaScript execution.
#![forbid(unsafe_code)]

mod bundle;
mod names;
pub use bundle::{Bundle, BundleManifest, FORMAT, ModuleRecord};

#[cfg(feature = "build")]
mod build;
#[cfg(any(feature = "build", feature = "runtime"))]
mod engine;
#[cfg(feature = "build")]
pub use build::{
    BuildError, BuildOptions, BundleBuilder, build_bundle, build_entries, compile_script_image,
    verify_sources,
};
#[cfg(feature = "runtime")]
mod runtime;
#[cfg(feature = "runtime")]
pub use runtime::*;

/// Limits per realm. Interrupt polls are VM safepoints, not individual instructions.
#[derive(Clone, Debug)]
pub struct SandboxLimits {
    pub memory_bytes: usize,
    pub stack_registers: u32,
    pub native_depth: u32,
    pub interrupt_polls: u32,
    pub timeout: Option<std::time::Duration>,
    pub log_entries: usize,
}

impl Default for SandboxLimits {
    fn default() -> Self {
        Self {
            memory_bytes: 16 << 20,
            stack_registers: 8192,
            native_depth: 16,
            interrupt_polls: 1000,
            timeout: None,
            log_entries: 128,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsError {
    Syntax { module: String, message: String },
    Exception { message: String, stack: String },
    BudgetExceeded,
    Timeout,
    MemoryLimit,
    StackOverflow,
    ForbiddenImport(String),
    MissingModule(String),
    Pending(String),
    InvalidBundle(String),
    Host(String),
}

impl std::fmt::Display for JsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for JsError {}
