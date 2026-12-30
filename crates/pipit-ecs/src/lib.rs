//! Typed tables, sparse worlds and deterministic, caller-driven schedules.
#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod bundle;
mod change;
mod commands;
mod entities;
mod messages;
mod query;
mod registry;
mod resources;
mod schedule;
mod sparse;
mod table;
mod world;

pub use bundle::Bundle;
pub use change::{ChangeTicks, Mut, Tick};
pub use commands::Commands;
pub use entities::{Entities, EntityError, EntityId};
pub use messages::{MessageCursor, Messages};
pub use query::{OverlapError, Query2Mut, Query2OptMut, Query3Mut, Query3OptMut};
pub use resources::ScopeId;
pub use schedule::{Schedule, ScheduleError, System, SystemError};
pub use sparse::{Removed, SparseSet};
pub use table::{Entity, Table};
pub use world::{World, WorldError};
