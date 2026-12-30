//! The same ownership transitions run with native handles and in fault tests.
#![forbid(unsafe_code)]

use super::{Element, Error};
use std::collections::VecDeque;

#[cfg(test)]
mod tests;

/// Submission is not completion, a camera pass or presentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Receipt {
    Idle,
    OffscreenSubmitted,
}

/// Counts complete sets (one upload, one download and two storage buffers).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub allocated_sets: usize,
    pub reused_sets: u64,
    pub submitted: u64,
    /// Includes signalled frames with unread data.
    pub outstanding: usize,
    pub recovery_required: bool,
}

pub(super) trait Driver {
    type Buffers;
    type Command;
    type Fence;

    fn allocate(&self, bytes: u32) -> Result<Self::Buffers, Error>;
    fn upload(&self, buffers: &mut Self::Buffers, input: &[Element]) -> Result<(), Error>;
    fn acquire(&self) -> Result<Self::Command, Error>;
    fn encode(
        &self,
        cmd: &mut Self::Command,
        buffers: &mut Self::Buffers,
        bytes: u32,
        groups: u32,
    ) -> Result<(), Error>;
    // Both calls consume the command even when they report failure.
    fn cancel(&self, cmd: Self::Command) -> bool;
    fn submit(&self, cmd: Self::Command) -> Result<Self::Fence, Error>;
    fn ready(&self, fence: &Self::Fence) -> bool;
    fn wait(&self, fence: &Self::Fence) -> Result<(), Error>;
    fn read(&self, buffers: &mut Self::Buffers, output: &mut [Element]) -> Result<(), Error>;
    fn idle(&self) -> Result<(), Error>;
}

pub(super) struct Limits {
    depth: usize,
    elements: usize,
    threads: usize,
}

impl Limits {
    pub(super) fn new(depth: usize, elements: usize, threads: usize) -> Result<Self, Error> {
        if !(1..=8).contains(&depth)
            || !(1..=65536).contains(&elements)
            || !(1..=128).contains(&threads)
            || !elements.is_multiple_of(threads)
            || elements / threads > 65535
        {
            return Err(Error::InvalidLimits);
        }
        Ok(Self {
            depth,
            elements,
            threads,
        })
    }
}

pub(crate) struct TransferPool<B> {
    free: Vec<B>,
    pub(crate) allocated: usize,
    pub(crate) reused: u64,
    depth: usize,
}

impl<B> TransferPool<B> {
    pub(crate) fn new(depth: usize) -> Self {
        Self {
            free: Vec::with_capacity(depth),
            allocated: 0,
            reused: 0,
            depth,
        }
    }

    pub(crate) fn recycle(&mut self, set: B) {
        debug_assert!(self.free.len() < self.allocated);
        self.free.push(set);
    }

    pub(crate) fn checkout(
        &mut self,
        allocate: impl FnOnce() -> Result<B, Error>,
    ) -> Result<B, Error> {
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

struct Flight<D: Driver> {
    fence: D::Fence,
    buffers: D::Buffers,
    elements: usize,
}

pub(super) struct FrameRing<D: Driver> {
    queue: VecDeque<Flight<D>>,
    pool: TransferPool<D::Buffers>,
    limits: Limits,
    // While borrowed by Recording, this is its reservation. If cancellation
    // fails or submission returns no fence it stays here, NOT on the free list.
    reserved: Option<D::Buffers>,
    submitted: u64,
    gpu: D,
}

impl<D: Driver> FrameRing<D> {
    pub(super) fn new(gpu: D, limits: Limits) -> Self {
        Self {
            queue: VecDeque::with_capacity(limits.depth),
            pool: TransferPool::new(limits.depth),
            limits,
            reserved: None,
            submitted: 0,
            gpu,
        }
    }

    pub(super) fn stats(&self) -> Stats {
        Stats {
            allocated_sets: self.pool.allocated,
            reused_sets: self.pool.reused,
            submitted: self.submitted,
            outstanding: self.queue.len(),
            recovery_required: self.reserved.is_some(),
        }
    }

    pub(super) fn submit(&mut self, input: &[Element]) -> Result<Receipt, Error> {
        if input.is_empty() {
            return Ok(Receipt::Idle);
        }
        self.begin(input)?.submit()
    }

    fn begin(&mut self, input: &[Element]) -> Result<Recording<'_, D>, Error> {
        if self.reserved.is_some() {
            return Err(Error::RecoveryRequired);
        }
        let elements = input.len();
        let limits = &self.limits;
        if elements == 0 || elements > limits.elements || !elements.is_multiple_of(limits.threads) {
            return Err(Error::InvalidDispatch);
        }
        let groups = (elements / limits.threads) as u32;
        let mut buffers = self.pool.checkout(|| {
            self.gpu
                .allocate((limits.elements * size_of::<Element>()) as u32)
        })?;
        let acquired = self
            .gpu
            .upload(&mut buffers, input)
            .and_then(|()| self.gpu.acquire());
        let command = match acquired {
            Ok(cmd) => cmd,
            Err(error) => {
                self.pool.recycle(buffers);
                return Err(error);
            }
        };
        self.reserved = Some(buffers);
        Ok(Recording {
            ring: self,
            command: Some(command),
            elements,
            groups,
        })
    }

    pub(super) fn recover(&mut self) -> Result<(), Error> {
        if self.reserved.is_some() {
            self.gpu.idle()?;
            self.recycle_reservation();
        }
        Ok(())
    }

    fn recycle_reservation(&mut self) {
        self.pool
            .recycle(self.reserved.take().expect("owned reservation"));
    }

    pub(super) fn read(&mut self, wait: bool) -> Result<Option<Vec<Element>>, Error> {
        let Some(front) = self.queue.front_mut() else {
            return Ok(None);
        };
        if wait {
            self.gpu.wait(&front.fence)?;
        } else if !self.gpu.ready(&front.fence) {
            return Ok(None);
        }
        // Neither a wait error nor a failed map loses the frame or its fence.
        let mut output = vec![Element::default(); front.elements];
        self.gpu.read(&mut front.buffers, &mut output)?;
        let completed = self.queue.pop_front().expect("front still owned");
        self.pool.recycle(completed.buffers);
        Ok(Some(output))
    }
}

impl<D: Driver> Drop for FrameRing<D> {
    fn drop(&mut self) {
        if self.reserved.is_some() || !self.queue.is_empty() {
            // Terminal teardown only. Even on device loss SDL's ReleaseGPU*
            // defers destruction until safe. Never map or recycle on this path.
            let _ = self.gpu.idle();
        }
    }
}

struct Recording<'a, D: Driver> {
    ring: &'a mut FrameRing<D>,
    command: Option<D::Command>,
    elements: usize,
    groups: u32,
}

impl<D: Driver> Recording<'_, D> {
    fn submit(mut self) -> Result<Receipt, Error> {
        let ring = &mut *self.ring;
        ring.gpu.encode(
            self.command.as_mut().expect("recording"),
            ring.reserved.as_mut().expect("reserved"),
            (self.elements * size_of::<Element>()) as u32,
            self.groups,
        )?;
        // Disarm Drop *before* calling SDL, not after seeing a valid fence.
        let fence = ring.gpu.submit(self.command.take().expect("recording"))?;
        ring.queue.push_back(Flight {
            fence,
            buffers: ring.reserved.take().expect("reserved"),
            elements: self.elements,
        });
        ring.submitted = ring.submitted.saturating_add(1);
        Ok(Receipt::OffscreenSubmitted)
    }
}

impl<D: Driver> Drop for Recording<'_, D> {
    fn drop(&mut self) {
        if let Some(cmd) = self.command.take()
            && self.ring.gpu.cancel(cmd)
        {
            self.ring.recycle_reservation();
        }
    }
}
