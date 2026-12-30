use crate::{Budget, State};
use serde::{Deserialize, Serialize};

/// Static data. The host chooses the action, event and condition types.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Node<A, E, C> {
    Sequence(Vec<Self>),
    Parallel(Vec<Self>),
    Wait(u32),
    WaitEvent(E),
    Branch {
        when: C,
        yes: Box<Self>,
        no: Box<Self>,
    },
    Repeat {
        times: u32,
        body: Box<Self>,
    },
    Action(A),
    Transition(u32),
    /// Stop the entire flow, including any sibling lanes.
    Finish,
}

/// Callbacks run synchronously, in declaration order for simultaneous work.
pub trait Host<A, C> {
    type Error: From<&'static str>;

    fn test(&mut self, when: &C, state: &State) -> Result<bool, Self::Error>;
    fn action(&mut self, action: &A, state: &State, budget: &mut Budget)
    -> Result<(), Self::Error>;
}

/// Validated and shareable; assign a new revision whenever the definition changes.
#[derive(Debug)]
pub struct Flow<A, E, C> {
    revision: u64,
    root: Node<A, E, C>,
}

impl<A, E, C> Flow<A, E, C> {
    pub fn new(revision: u64, root: Node<A, E, C>) -> Result<Self, &'static str> {
        root.validate(32, &mut Budget::new(4096))?;
        Ok(Self { revision, root })
    }

    pub fn start(&self) -> Runner<'_, A, E, C> {
        Runner {
            flow: self,
            snapshot: Snapshot {
                revision: self.revision,
                state: State::default(),
                cursor: Cursor::Ready,
            },
        }
    }

    /// Check all saved paths and counters before any host callback can run.
    pub fn restore(&self, snapshot: Snapshot) -> Result<Runner<'_, A, E, C>, &'static str> {
        if snapshot.revision != self.revision {
            return Err("flow revision mismatch");
        }
        if !matches!(snapshot.cursor, Cursor::Ready | Cursor::Done)
            && !self.root.suspended(&snapshot.cursor)
        {
            return Err("invalid flow cursor");
        }
        Ok(Runner {
            flow: self,
            snapshot,
        })
    }
}

/// Only suspended paths are stored; host world data and update budgets are external.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    revision: u64,
    state: State,
    cursor: Cursor,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Cursor {
    Ready,
    Delay(u32),
    Listening,
    // Child index, selected branch (0 = no, 1 = yes), or zero-based iteration.
    At(u32, Box<Self>),
    Lanes(Vec<Self>),
    Done,
    #[serde(skip)]
    Failed,
}

impl<A, E, C> Node<A, E, C> {
    fn validate(&self, depth: u32, nodes: &mut Budget) -> Result<(), &'static str> {
        let next = depth.checked_sub(1).ok_or("flow exceeds 32 levels")?;
        nodes.spend().map_err(|_| "flow exceeds 4096 nodes")?;
        match self {
            Self::Sequence(children) | Self::Parallel(children) => {
                if children.is_empty() {
                    return Err("empty flow group");
                }
                for child in children {
                    child.validate(next, nodes)?;
                }
            }
            Self::Repeat { times: 0, .. } => return Err("repeat count must be positive"),
            Self::Repeat { body, .. } => body.validate(next, nodes)?,
            Self::Branch { yes, no, .. } => {
                yes.validate(next, nodes)?;
                no.validate(next, nodes)?;
            }
            Self::Wait(0) => return Err("wait must be positive"),
            _ => {}
        }
        Ok(())
    }

    // Only waits can suspend. Ready and Done are legal at the root, and a
    // parallel group may also contain completed lanes while another is waiting.
    fn suspended(&self, cursor: &Cursor) -> bool {
        match (self, cursor) {
            (Self::Wait(total), Cursor::Delay(left)) => *left > 0 && left <= total,
            (Self::WaitEvent(_), Cursor::Listening) => true,
            (Self::Sequence(nodes), Cursor::At(index, child)) => nodes
                .get(*index as usize)
                .is_some_and(|node| node.suspended(child)),
            (Self::Branch { yes, no, .. }, Cursor::At(index, child)) => match index {
                0 => no.suspended(child),
                1 => yes.suspended(child),
                _ => false,
            },
            (Self::Repeat { times, body }, Cursor::At(index, child)) => {
                index < times && body.suspended(child)
            }
            (Self::Parallel(nodes), Cursor::Lanes(lanes)) => {
                nodes.len() == lanes.len()
                    && lanes.iter().any(|lane| !matches!(lane, Cursor::Done))
                    && nodes
                        .iter()
                        .zip(lanes)
                        .all(|(node, lane)| matches!(lane, Cursor::Done) || node.suspended(lane))
            }
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Waiting,
    Finished,
}

#[derive(Debug)]
pub struct Runner<'a, A, E, C> {
    flow: &'a Flow<A, E, C>,
    snapshot: Snapshot,
}

impl<A, E: PartialEq, C> Runner<'_, A, E, C> {
    pub fn state(&mut self) -> &mut State {
        &mut self.snapshot.state
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// Offer one event at the start of the interval, consumed by the first matching
    /// lane only. Advance all lanes together to each next deadline, including the
    /// interval endpoint. Zero ticks can deliver an event or run immediate nodes.
    /// On failure the runner is invalidated; restore a prior snapshot and roll
    /// back host effects before retrying. Completed runners consume no budget.
    pub fn advance<H: Host<A, C>>(
        &mut self,
        mut ticks: u32,
        event: Option<&E>,
        budget: &mut Budget,
        host: &mut H,
    ) -> Result<Status, H::Error> {
        let cursor = &mut self.snapshot.cursor;
        match cursor {
            Cursor::Failed => return Err("failed flow must be restored".into()),
            Cursor::Done => return Ok(Status::Finished),
            _ => {}
        }
        let mut step = Step {
            event,
            budget,
            host,
            state: &mut self.snapshot.state,
        };
        let mut elapsed = 0;
        loop {
            match self.flow.root.resume(cursor, elapsed, &mut step) {
                Err(error) => {
                    *cursor = Cursor::Failed;
                    return Err(error);
                }
                Ok(Yield::Finish | Yield::Done) => {
                    *cursor = Cursor::Done;
                    return Ok(Status::Finished);
                }
                Ok(Yield::Wait(Some(delay))) if ticks > 0 => {
                    step.event = None;
                    elapsed = ticks.min(delay);
                    ticks -= elapsed;
                }
                Ok(Yield::Wait(_)) => return Ok(Status::Waiting),
            }
        }
    }
}

struct Step<'a, E, H> {
    event: Option<&'a E>,
    budget: &'a mut Budget,
    host: &'a mut H,
    state: &'a mut State,
}

enum Yield {
    Done,
    Finish,
    // None means every unfinished path is waiting for an event.
    Wait(Option<u32>),
}

impl<A, E: PartialEq, C> Node<A, E, C> {
    fn resume<H: Host<A, C>>(
        &self,
        cursor: &mut Cursor,
        mut elapsed: u32,
        step: &mut Step<'_, E, H>,
    ) -> Result<Yield, H::Error> {
        step.budget.spend()?;
        match self {
            Self::Action(action) => step.host.action(action, step.state, step.budget)?,
            Self::Transition(to) => step.state.transition(*to),
            Self::Finish => return Ok(Yield::Finish),
            Self::Wait(ticks) => {
                let left = match cursor {
                    Cursor::Delay(left) => *left - elapsed,
                    _ => *ticks,
                };
                if left > 0 {
                    *cursor = Cursor::Delay(left);
                    return Ok(Yield::Wait(Some(left)));
                }
            }
            Self::WaitEvent(expected) => {
                if step.event != Some(expected) {
                    *cursor = Cursor::Listening;
                    return Ok(Yield::Wait(None));
                }
                step.event = None;
            }
            Self::Parallel(nodes) => {
                if matches!(cursor, Cursor::Ready) {
                    *cursor = Cursor::Lanes(vec![Cursor::Ready; nodes.len()]);
                }
                let Cursor::Lanes(lanes) = cursor else {
                    unreachable!()
                };
                let mut pending = false;
                let mut deadline = None;
                for (node, lane) in nodes.iter().zip(lanes) {
                    if matches!(lane, Cursor::Done) {
                        continue;
                    }
                    match node.resume(lane, elapsed, step)? {
                        Yield::Done => *lane = Cursor::Done,
                        Yield::Finish => return Ok(Yield::Finish),
                        Yield::Wait(delay) => {
                            pending = true;
                            if let Some(ticks) = delay {
                                deadline = Some(ticks.min(deadline.unwrap_or(ticks)));
                            }
                        }
                    }
                }
                if pending {
                    return Ok(Yield::Wait(deadline));
                }
            }
            Self::Sequence(_) | Self::Branch { .. } | Self::Repeat { .. } => {
                if matches!(cursor, Cursor::Ready) {
                    let index = match self {
                        Self::Branch { when, .. } => u32::from(step.host.test(when, step.state)?),
                        _ => 0,
                    };
                    *cursor = Cursor::At(index, Box::new(Cursor::Ready));
                }
                let Cursor::At(index, child) = cursor else {
                    unreachable!()
                };
                loop {
                    let node = match self {
                        Self::Sequence(nodes) => &nodes[*index as usize],
                        Self::Branch { yes, no, .. } => {
                            if *index == 1 {
                                yes
                            } else {
                                no
                            }
                        }
                        Self::Repeat { body, .. } => body,
                        _ => unreachable!(),
                    };
                    match node.resume(child, elapsed, step)? {
                        Yield::Done => (),
                        other => return Ok(other),
                    }
                    *index += 1;
                    let more = match self {
                        Self::Sequence(nodes) => (*index as usize) < nodes.len(),
                        Self::Repeat { times, .. } => *index < *times,
                        _ => false,
                    };
                    if !more {
                        break;
                    }
                    **child = Cursor::Ready;
                    elapsed = 0;
                }
            }
        }
        Ok(Yield::Done)
    }
}
