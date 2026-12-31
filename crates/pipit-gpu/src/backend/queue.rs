//! Bounded FIFO for frame transactions. A fence owns every staging segment
//! used by its command. A consumed command is never cancelled again.
use super::state::Journal;
use crate::PresentOutcome;
use crate::{Error, Receipt};
use std::collections::VecDeque;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphicsStats {
    /// Baseline sets only. Transient allocations never consume pool slots.
    pub allocated_sets: usize,
    pub reused_sets: u64,
    /// Cumulative, including transfers in cancelled or quarantined frames.
    pub transient_sets: u64,
    /// Returned to the driver, never to the baseline free list.
    pub released_transient_sets: u64,
    pub uploads: u64,
    pub downloads: u64,
    pub download_maps: u64,
    pub submitted: u64,
    pub recovery_required: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Upload,
    Download,
}

pub trait Backend {
    type Command;
    type Set;
    type Fence;
    fn allocate(&self, bytes: u32, direction: Direction) -> Result<Self::Set, Error>;
    fn command(&self) -> Result<Self::Command, Error>;
    fn cancel(&self, cmd: Self::Command) -> bool;
    fn submit(&self, cmd: Self::Command) -> Result<Self::Fence, Error>;
    fn wait(&self, fence: &Self::Fence) -> Result<(), Error>;
    fn idle(&self) -> Result<(), Error>;
}

struct Flight<D: Backend> {
    fence: D::Fence,
    staging: Staging<D::Set>,
}

struct Segment<S> {
    // Logical range in the frame; the underlying copy starts at offset zero.
    start: u32,
    end: u32,
    set: S,
}

struct Staging<S> {
    pooled: Option<S>,
    transient: Vec<Segment<S>>,
}

impl<S> Default for Staging<S> {
    fn default() -> Self {
        Self {
            pooled: None,
            transient: Vec::new(),
        }
    }
}

impl<S> Staging<S> {
    fn current(&mut self) -> Result<&mut S, Error> {
        self.transient
            .last_mut()
            .map(|segment| &mut segment.set)
            .or(self.pooled.as_mut())
            .ok_or(Error::Graphics("missing transfer set"))
    }
}

const DEPTH: usize = 2;
const ALIGN: u32 = 512;
// Amortize small writes after a spill without reserving the rest of the frame.
const CHUNK: u32 = 1 << 20;

pub struct Queue<D: Backend> {
    flights: VecDeque<Flight<D>>,
    pool: TransferPool<D::Set>,
    baseline: u32,
    max_bytes: u32,
    reserved: Staging<D::Set>,
    journal: Journal,
    stats: GraphicsStats,
    pub backend: D,
}

impl<D: Backend> Queue<D> {
    pub fn new(backend: D, baseline: u32, max_bytes: u32) -> Result<Self, Error> {
        if baseline == 0 || baseline > max_bytes || max_bytes > 1 << 30 {
            return Err(Error::Graphics("invalid transfer capacity"));
        }
        Ok(Self {
            backend,
            flights: VecDeque::with_capacity(DEPTH),
            pool: TransferPool::new(DEPTH),
            baseline,
            max_bytes,
            reserved: Staging::default(),
            journal: Journal::default(),
            stats: GraphicsStats::default(),
        })
    }

    // Do not consume another transfer slice, even when the last slice is short.
    pub fn padded_upload(&self, bytes: u32) -> Result<u32, Error> {
        let spare = self
            .max_bytes
            .checked_sub(bytes)
            .ok_or(Error::Graphics("frame transfer capacity exceeded"))?;
        // Both tiers may end in a short slice. Padding must not turn a
        // baseline write into a spill, even after other aligned writes.
        let mut padded = bytes.next_multiple_of(ALIGN).min(bytes + spare % ALIGN);
        if let Some(spare) = self.baseline.checked_sub(bytes) {
            padded = padded.min(bytes + spare % ALIGN);
        }
        Ok(padded)
    }

    pub fn stats(&self) -> GraphicsStats {
        GraphicsStats {
            allocated_sets: self.pool.allocated,
            reused_sets: self.pool.reused,
            ..self.stats
        }
    }

    fn retire(&mut self) -> Result<(), Error> {
        let Some(front) = self.flights.front() else {
            return Ok(());
        };
        self.backend.wait(&front.fence)?;
        self.pop();
        Ok(())
    }

    fn pop(&mut self) {
        if let Some(flight) = self.flights.pop_front() {
            self.release(flight.staging);
        }
    }

    pub fn poll(
        &mut self,
        wait: bool,
        ready: impl Fn(&D, &D::Fence) -> bool,
    ) -> Result<u64, Error> {
        while let Some(front) = self.flights.front() {
            if wait {
                self.retire()?;
            } else if ready(&self.backend, &front.fence) {
                self.pop();
            } else {
                break;
            }
        }
        Ok(self.stats.submitted - self.flights.len() as u64)
    }

    pub fn mapped(&mut self) {
        self.stats.download_maps += 1;
    }

    pub fn begin(&mut self) -> Result<Transaction<'_, D>, Error> {
        if self.stats.recovery_required {
            return Err(Error::RecoveryRequired);
        }
        // A download's fence serial must never wrap or be reused.
        if self.stats.submitted == u64::MAX {
            return Err(Error::Graphics("submission serial exhausted"));
        }
        Ok(Transaction {
            queue: self,
            cmd: None,
            offset: 0,
            uploads: 0,
            downloads: 0,
            failed: false,
        })
    }

    fn release(&mut self, staging: Staging<D::Set>) {
        if let Some(set) = staging.pooled {
            self.pool.recycle(set);
        }
        self.stats.released_transient_sets = self
            .stats
            .released_transient_sets
            .saturating_add(staging.transient.len() as u64);
        // Dropping staging releases all transient segments as a unit.
    }

    fn recycle(&mut self) {
        let staging = std::mem::take(&mut self.reserved);
        self.release(staging);
    }

    // A command may already reference the old segment: never replace or
    // remap it. Start the next unsplittable copy in a fresh transfer buffer.
    #[cold]
    fn spill(
        &mut self,
        start: u32,
        end: u32,
        direction: Direction,
    ) -> Result<(&mut D::Set, u32), Error> {
        let segments = &mut self.reserved.transient;
        if segments.last().is_none_or(|s| s.end < end) {
            let bytes = (end - start)
                .next_multiple_of(CHUNK)
                .min(self.max_bytes - start);
            let set = self.backend.allocate(bytes, direction)?;
            segments.push(Segment {
                start,
                end: start + bytes,
                set,
            });
            self.stats.transient_sets = self.stats.transient_sets.saturating_add(1);
        }
        let segment = segments
            .last_mut()
            .ok_or(Error::Graphics("missing transient set"))?;
        Ok((&mut segment.set, start - segment.start))
    }

    pub fn recover(&mut self) -> Result<(), Error> {
        if self.stats.recovery_required {
            self.backend.idle()?;
            while !self.flights.is_empty() {
                self.pop();
            }
            self.recycle();
            self.stats.recovery_required = false;
        }
        Ok(())
    }

    /// Append a dedicated download, wait for its fence and borrow just its set.
    pub fn download(
        &mut self,
        bytes: u32,
        encode: impl FnOnce(&mut D::Command, &mut D::Set) -> Result<(), Error>,
        read: impl FnOnce(&mut D::Set) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut tx = self.begin()?;
        tx.transfer(bytes, Direction::Download, |cmd, set, _| encode(cmd, set))?;
        tx.downloads += 1;
        let _ = tx.submit()?;
        while self.flights.len() > 1 {
            self.retire()?;
        }
        let last = self
            .flights
            .front_mut()
            .ok_or(Error::Graphics("missing download fence"))?;
        self.backend.wait(&last.fence)?;
        let result = read(last.staging.current()?);
        self.stats.download_maps += u64::from(result.is_ok());
        self.pop();
        result
    }

    pub fn present(
        &mut self,
        dirty: bool,
        visible: bool,
        blit: impl FnOnce(&mut D::Command) -> Result<bool, Error>,
    ) -> Result<PresentOutcome, Error> {
        if !dirty {
            return Ok(PresentOutcome::Idle);
        }
        if !visible {
            return Ok(PresentOutcome::SwapchainUnavailable);
        }
        Ok(if self.begin()?.finish_present(visible, blit)?? {
            PresentOutcome::Presented
        } else {
            PresentOutcome::SwapchainUnavailable
        })
    }
}

impl<D: Backend> Drop for Queue<D> {
    fn drop(&mut self) {
        if self.stats.recovery_required || !self.flights.is_empty() {
            let _ = self.backend.idle();
        }
    }
}

pub struct Transaction<'a, D: Backend> {
    queue: &'a mut Queue<D>,
    cmd: Option<D::Command>,
    offset: u32,
    uploads: u64,
    downloads: u64,
    failed: bool,
}

impl<D: Backend> Transaction<'_, D> {
    pub fn finish_present(
        mut self,
        visible: bool,
        blit: impl FnOnce(&mut D::Command) -> Result<bool, Error>,
    ) -> Result<Result<bool, Error>, Error> {
        let mut presented = Ok(false);
        if visible {
            // Commands are lazy. Preserve an encoded frame even on acquisition
            // failure, but never fence a command created solely for a failed blit.
            let recorded = self.cmd.is_some();
            self.step(|tx| {
                presented = blit(tx.command()?);
                Ok(())
            })?;
            if !recorded && presented != Ok(true) {
                self.cancel()?;
                return Ok(presented);
            }
        }
        let _ = self.submit()?;
        Ok(presented)
    }

    // Even if a client catches a panic or ignores an operation's error,
    // the outer frame cannot submit a partially recorded pass.
    pub fn step(
        &mut self,
        encode: impl FnOnce(&mut Self) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Graphics("aborted frame"));
        }
        self.failed = true;
        encode(self)?;
        self.failed = false;
        Ok(())
    }

    pub fn record_download(&mut self) -> u64 {
        self.downloads += 1;
        self.queue.stats.submitted + 1
    }

    pub fn journal(&mut self) -> &mut Journal {
        &mut self.queue.journal
    }

    pub fn command(&mut self) -> Result<&mut D::Command, Error> {
        self.command_with_journal().map(|(cmd, _)| cmd)
    }

    // A render pass borrows the command until drop, but its write must not
    // enter the journal until the driver has actually begun the pass.
    pub fn command_with_journal(&mut self) -> Result<(&mut D::Command, &mut Journal), Error> {
        if self.cmd.is_none() {
            if self.queue.flights.len() == DEPTH {
                self.queue.retire()?;
            }
            self.cmd = Some(self.queue.backend.command()?);
        }
        Ok((
            self.cmd
                .as_mut()
                .ok_or(Error::Graphics("missing command"))?,
            &mut self.queue.journal,
        ))
    }

    fn transfer(
        &mut self,
        bytes: u32,
        direction: Direction,
        encode: impl FnOnce(&mut D::Command, &mut D::Set, u32) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let start = self.offset.next_multiple_of(ALIGN);
        // Charge alignment once, across all segments, before touching the driver.
        let end = start
            .checked_add(bytes)
            .filter(|&end| bytes != 0 && end <= self.queue.max_bytes)
            .ok_or(Error::Graphics("frame transfer capacity exceeded"))?;
        self.command()?;
        let q = &mut self.queue;
        let (set, local) = if end <= q.baseline {
            let set = match &mut q.reserved.pooled {
                Some(set) => set,
                slot @ None => slot.insert(
                    q.pool
                        .checkout(|| q.backend.allocate(q.baseline, direction))?,
                ),
            };
            (set, start)
        } else {
            q.spill(start, end, direction)?
        };
        encode(
            self.cmd
                .as_mut()
                .ok_or(Error::Graphics("missing command"))?,
            set,
            local,
        )?;
        self.offset = end;
        Ok(())
    }

    pub fn upload(
        &mut self,
        bytes: u32,
        encode: impl FnOnce(&mut D::Command, &mut D::Set, u32) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.transfer(bytes, Direction::Upload, encode)?;
        self.uploads += 1;
        Ok(())
    }

    // Consume the command even on failure. Drop still owns journal and pool cleanup.
    fn cancel(&mut self) -> Result<(), Error> {
        if let Some(cmd) = self.cmd.take()
            && !self.queue.backend.cancel(cmd)
        {
            self.queue.stats.recovery_required = true;
            return Err(Error::RecoveryRequired);
        }
        Ok(())
    }

    pub fn submit(mut self) -> Result<Receipt, Error> {
        if self.failed {
            return Err(Error::Graphics("aborted frame"));
        }
        let Some(cmd) = self.cmd.take() else {
            return Ok(Receipt::Idle);
        };
        let q = &mut self.queue;
        q.stats.recovery_required = true;
        let fence = q.backend.submit(cmd)?;
        q.flights.push_back(Flight {
            fence,
            staging: std::mem::take(&mut q.reserved),
        });
        q.stats.recovery_required = false;
        q.stats.downloads = q.stats.downloads.saturating_add(self.downloads);
        q.stats.uploads = q.stats.uploads.saturating_add(self.uploads);
        q.stats.submitted = q.stats.submitted.saturating_add(1);
        q.journal.commit();
        Ok(Receipt::OffscreenSubmitted)
    }
}

impl<D: Backend> Drop for Transaction<'_, D> {
    fn drop(&mut self) {
        let _ = self.cancel();
        let q = &mut self.queue;
        q.journal.rollback(q.stats.recovery_required);
        if !q.stats.recovery_required {
            q.recycle();
        }
    }
}

pub struct TransferPool<B> {
    free: Vec<B>,
    pub allocated: usize,
    pub reused: u64,
    depth: usize,
}

impl<B> TransferPool<B> {
    pub fn new(depth: usize) -> Self {
        Self {
            free: Vec::with_capacity(depth),
            allocated: 0,
            reused: 0,
            depth,
        }
    }

    pub fn recycle(&mut self, set: B) {
        debug_assert!(self.free.len() < self.allocated);
        self.free.push(set);
    }

    pub fn checkout(&mut self, allocate: impl FnOnce() -> Result<B, Error>) -> Result<B, Error> {
        if let Some(set) = self.free.pop() {
            self.reused = self.reused.saturating_add(1);
            return Ok(set);
        }
        if self.allocated == self.depth {
            return Err(Error::Full);
        }
        let set = allocate()?;
        self.allocated += 1;
        Ok(set)
    }
}
