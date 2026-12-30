use super::{Arena, Key, Rect, ResourceError, TextureFormat, check_length, validate_size};
use crate::native::BufferId;
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CaptureId(Key);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureRequest {
    pub camera: u64,
    pub size: [u32; 2],
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureSource {
    /// A main or offscreen target; size describes the *whole* attachment.
    Image(CaptureRequest, Rect),
    Buffer {
        id: BufferId,
        offset: u32,
        bytes: u32,
    },
}

/// Top-down RGBA8, no row padding. Strip any backend padding before completion.
#[derive(Debug, PartialEq, Eq)]
pub struct CapturedFrame {
    pub size: [u32; 2],
    pub generation: u64,
    pub rgba8: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CaptureState {
    Queued,
    Submitted,
    Ready(CapturedFrame),
    BufferReady(Vec<u8>),
    Cancelled,
    Stale,
    Failed(String),
}

#[derive(Default)]
pub struct CaptureQueue {
    entries: Arena<(CaptureSource, CaptureState)>,
    queued: VecDeque<CaptureId>,
}

impl CaptureQueue {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn enqueue(&mut self, request: CaptureRequest) -> Result<CaptureId, ResourceError> {
        self.region(request, Rect::full(request.size))
    }
    pub fn region(
        &mut self,
        request: CaptureRequest,
        rect: Rect,
    ) -> Result<CaptureId, ResourceError> {
        validate_size(request.size)?;
        if !rect.fits(request.size) {
            return Err(ResourceError::InvalidRegion);
        }
        Ok(self.push(CaptureSource::Image(request, rect)))
    }
    pub fn buffer(
        &mut self,
        id: BufferId,
        offset: u32,
        bytes: u32,
    ) -> Result<CaptureId, ResourceError> {
        if bytes == 0 || offset.checked_add(bytes).is_none() {
            return Err(ResourceError::InvalidRegion);
        }
        Ok(self.push(CaptureSource::Buffer { id, offset, bytes }))
    }
    fn push(&mut self, source: CaptureSource) -> CaptureId {
        let id = CaptureId(self.entries.insert((source, CaptureState::Queued)));
        self.queued.push_back(id);
        id
    }
    pub fn source(&self, id: CaptureId) -> Option<CaptureSource> {
        Some(self.entries.get(id.0)?.0)
    }
    pub fn request(&self, id: CaptureId) -> Option<CaptureRequest> {
        match self.source(id)? {
            CaptureSource::Image(req, _) => Some(req),
            _ => None,
        }
    }
    pub fn state(&self, id: CaptureId) -> Option<&CaptureState> {
        Some(&self.entries.get(id.0)?.1)
    }
    pub fn front(&self) -> Option<CaptureId> {
        self.queued.front().copied()
    }
    pub fn queued(&self) -> impl Iterator<Item = CaptureId> + '_ {
        self.queued.iter().copied()
    }

    /// Submit in FIFO order. Completions may arrive out of order.
    pub fn submit(&mut self, id: CaptureId) -> Result<(), ResourceError> {
        let entry = self.entries.get_mut(id.0).ok_or(ResourceError::InvalidId)?;
        if self.queued.front() != Some(&id) {
            return Err(ResourceError::InvalidTransition);
        }
        self.queued.pop_front();
        entry.1 = CaptureState::Submitted;
        Ok(())
    }
    pub fn complete(&mut self, id: CaptureId, frame: CapturedFrame) -> Result<(), ResourceError> {
        let (source, state) = self.entries.get_mut(id.0).ok_or(ResourceError::InvalidId)?;
        let CaptureSource::Image(request, rect) = source else {
            return Err(ResourceError::MismatchedFrame);
        };
        if *state != CaptureState::Submitted {
            return Err(ResourceError::InvalidTransition);
        }
        if frame.generation != request.generation || frame.size != [rect.width, rect.height] {
            return Err(ResourceError::MismatchedFrame);
        }
        check_length(frame.size, TextureFormat::Rgba8Unorm, &frame.rgba8)?;
        *state = CaptureState::Ready(frame);
        Ok(())
    }
    pub fn complete_buffer(&mut self, id: CaptureId, data: Vec<u8>) -> Result<(), ResourceError> {
        let (source, state) = self.entries.get_mut(id.0).ok_or(ResourceError::InvalidId)?;
        if *state != CaptureState::Submitted {
            return Err(ResourceError::InvalidTransition);
        }
        if !matches!(source,CaptureSource::Buffer{bytes,..} if *bytes as usize==data.len()) {
            return Err(ResourceError::InvalidLength);
        }
        *state = CaptureState::BufferReady(data);
        Ok(())
    }
    pub fn cancel(&mut self, id: CaptureId) -> Result<(), ResourceError> {
        self.terminate(id, CaptureState::Cancelled)
    }
    pub fn stale(&mut self, id: CaptureId) -> Result<(), ResourceError> {
        self.terminate(id, CaptureState::Stale)
    }
    pub fn fail(&mut self, id: CaptureId, reason: String) -> Result<(), ResourceError> {
        self.terminate(id, CaptureState::Failed(reason))
    }
    fn terminate(&mut self, id: CaptureId, result: CaptureState) -> Result<(), ResourceError> {
        let (_, state) = self.entries.get_mut(id.0).ok_or(ResourceError::InvalidId)?;
        match state {
            CaptureState::Queued => self.queued.retain(|other| *other != id),
            CaptureState::Submitted => (),
            _ => return Err(ResourceError::InvalidTransition),
        }
        *state = result;
        Ok(())
    }
    /// Take a terminal result or cancel pending work. Late callbacks are invalid.
    pub fn remove(&mut self, id: CaptureId) -> Option<CaptureState> {
        let (_, state) = self.entries.remove(id.0)?;
        if state == CaptureState::Queued {
            self.queued.retain(|other| *other != id);
        }
        Some(state)
    }
}
