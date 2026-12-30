use std::{error::Error, fmt};

/// A serial system. The caller's world owns tables, shared inputs and system state.
pub type System<W, E> = fn(&mut W) -> Result<(), E>;

/// Invalid phase declarations or system registrations.
#[derive(Debug, PartialEq, Eq)]
pub enum ScheduleError<P> {
    /// At least one phase is required.
    Empty,
    /// A phase was declared more than once.
    DuplicatePhase(P),
    /// The target phase is not in the declared order.
    UnknownPhase(P),
    /// The name is already registered in this phase.
    DuplicateSystem(P, &'static str),
}

impl<P: fmt::Debug> fmt::Display for ScheduleError<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("a schedule must declare at least one phase"),
            Self::DuplicatePhase(phase) => write!(f, "duplicate phase {phase:?}"),
            Self::UnknownPhase(phase) => write!(f, "unknown phase {phase:?}"),
            Self::DuplicateSystem(phase, name) => write!(f, "duplicate system {name} in {phase:?}"),
        }
    }
}

impl<P: fmt::Debug> Error for ScheduleError<P> {}

/// The first failing system and its original error.
#[derive(Debug, PartialEq, Eq)]
pub struct SystemError<P, E> {
    /// The declared phase of the system.
    pub phase: P,
    /// The registered name within the phase.
    pub system: &'static str,
    /// The error returned by the system.
    pub source: E,
}

impl<P: fmt::Debug, E: fmt::Display> fmt::Display for SystemError<P, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}/{}: {}", self.phase, self.system, self.source)
    }
}

impl<P: fmt::Debug, E: Error + 'static> Error for SystemError<P, E> {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.source)
    }
}

struct Phase<P, W, E> {
    id: P,
    systems: Vec<(&'static str, System<W, E>)>,
}

/// An explicit sequence of phases with stable registration order inside each.
/// Construction and registration may allocate; executing the plan does not.
pub struct Schedule<P, W, E> {
    phases: Vec<Phase<P, W, E>>,
}

impl<P: Copy + Eq, W, E> Schedule<P, W, E> {
    /// Declare unique phase identifiers in execution order. Empty phases are valid.
    pub fn new(order: impl IntoIterator<Item = P>) -> Result<Self, ScheduleError<P>> {
        let mut phases = Vec::new();
        for id in order {
            if phases.iter().any(|p: &Phase<P, W, E>| p.id == id) {
                return Err(ScheduleError::DuplicatePhase(id));
            }
            phases.push(Phase {
                id,
                systems: Vec::new(),
            });
        }
        if phases.is_empty() {
            return Err(ScheduleError::Empty);
        }
        Ok(Self { phases })
    }

    /// Append a named system to a declared phase. A rejected registration
    /// leaves the plan unchanged. Names need only be unique within a phase.
    pub fn add_system(
        &mut self,
        phase: P,
        name: &'static str,
        system: System<W, E>,
    ) -> Result<(), ScheduleError<P>> {
        let target = self
            .phases
            .iter_mut()
            .find(|p| p.id == phase)
            .ok_or(ScheduleError::UnknownPhase(phase))?;
        if target
            .systems
            .iter()
            .any(|&(registered, _)| registered == name)
        {
            return Err(ScheduleError::DuplicateSystem(phase, name));
        }
        target.systems.push((name, system));
        Ok(())
    }

    /// Run one pass, stopping at the first error without rolling back writes.
    /// Each pass starts at the first phase, including after a failed pass.
    pub fn run(&self, world: &mut W) -> Result<(), SystemError<P, E>> {
        for phase in &self.phases {
            for &(system, run) in &phase.systems {
                run(world).map_err(|source| SystemError {
                    phase: phase.id,
                    system,
                    source,
                })?;
            }
        }
        Ok(())
    }
}
