use super::{Frame, ServiceError, generation};
use crate::RATE;
use std::sync::Arc;

/// A nonempty half-open region measured in stereo input frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopRegion {
    pub start_frame: usize,
    pub end_frame: usize,
}

#[derive(Clone, Debug)]
pub struct AudioClip {
    frames: Arc<[Frame]>,
    region: Option<LoopRegion>,
}

impl AudioClip {
    /// Validate samples once at load time; no decoder or resampler is implied.
    pub fn new(
        frames: Arc<[Frame]>,
        sample_rate: i32,
        region: Option<LoopRegion>,
    ) -> Result<Self, ServiceError> {
        if sample_rate != RATE {
            return Err(ServiceError::InvalidRate);
        }
        if frames.is_empty() || frames.as_flattened().iter().any(|v| !v.is_finite()) {
            return Err(ServiceError::InvalidPcm);
        }
        if region.is_some_and(|r| r.start_frame >= r.end_frame || r.end_frame > frames.len()) {
            return Err(ServiceError::InvalidLoop);
        }
        Ok(Self { frames, region })
    }
    pub fn frames(&self) -> &[Frame] {
        &self.frames
    }
    pub fn loop_region(&self) -> Option<LoopRegion> {
        self.region
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClipId {
    slot: usize,
    generation: u64,
}

/// Only loading new clips can grow the bank. Reuse vacant slots without
/// ever allowing a stale or foreign ID to resolve to a new clip.
#[derive(Default)]
pub struct ClipBank {
    slots: Vec<Option<(u64, AudioClip)>>,
}

impl ClipBank {
    pub fn insert(&mut self, clip: AudioClip) -> Result<ClipId, ServiceError> {
        let generation = generation()?;
        let entry = Some((generation, clip));
        let slot = self
            .slots
            .iter()
            .position(Option::is_none)
            .unwrap_or(self.slots.len());
        if slot == self.slots.len() {
            self.slots.push(entry);
        } else {
            self.slots[slot] = entry;
        }
        Ok(ClipId { slot, generation })
    }
    pub fn get(&self, id: ClipId) -> Option<&AudioClip> {
        let (generation, clip) = self.slots.get(id.slot)?.as_ref()?;
        (*generation == id.generation).then_some(clip)
    }
    pub fn remove(&mut self, id: ClipId) -> Option<AudioClip> {
        self.get(id)?;
        self.slots[id.slot].take().map(|(_, clip)| clip)
    }
}
