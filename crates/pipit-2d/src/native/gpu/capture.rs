use super::*;
use g::BufferRange;

#[derive(Clone, Copy)]
enum Source {
    Image(g::GpuTextureId, Rect),
    Buffer(BufferRange),
}
impl Source {
    fn resolve(pool: &Pool, assets: &Assets, source: CaptureSource) -> Option<Self> {
        match source {
            CaptureSource::Image(request, region) => {
                let t = pool.get(request.camera)?;
                (t.view.generation == request.generation && t.view.camera.target() == request.size)
                    .then(|| Self::Image(t.output(), region))
            }
            CaptureSource::Buffer { id, offset, bytes } => {
                let range = assets.buffer(id).ok()?.range();
                Some(Self::Buffer(BufferRange {
                    offset,
                    bytes,
                    ..range
                }))
            }
        }
    }
    fn bytes(self) -> u32 {
        match self {
            Self::Image(_, r) => r.width * r.height * 4,
            Self::Buffer(b) => b.bytes,
        }
    }
}
struct Copy {
    id: CaptureId,
    slot: g::ReadbackId,
    source: Source,
    serial: u64,
    bytes: Vec<u8>,
}
enum PendingCapture {
    Copy(Copy),
    Stale(CaptureId),
    Failed(CaptureId, &'static str),
}
#[derive(Default)]
pub(super) struct Readbacks {
    staged: Vec<PendingCapture>,
    pending: Vec<Copy>,
}
impl Readbacks {
    pub fn prepare(
        &mut self,
        gpu: &mut impl GpuDevice,
        queue: &CaptureQueue,
        pool: &Pool,
        assets: &Assets,
        id: CaptureId,
    ) -> Result<(), Error> {
        let req = queue.source(id).ok_or(UNKNOWN)?;
        let Some(source) = Source::resolve(pool, assets, req) else {
            self.staged.push(PendingCapture::Stale(id));
            return Ok(());
        };
        if let Source::Buffer(b) = source
            && b.bytes > b.capacity.saturating_sub(b.offset)
        {
            self.staged
                .push(PendingCapture::Failed(id, "buffer copy out of bounds"));
            return Ok(());
        }
        // Metal requires a transfer buffer of at least four bytes. Copy the
        // enclosing words when possible and expose only the requested slice.
        let source = match source {
            Source::Buffer(b) if b.capacity.is_multiple_of(4) => {
                let offset = b.offset & !3;
                let end = (b.offset + b.bytes).next_multiple_of(4);
                Source::Buffer(BufferRange {
                    offset,
                    bytes: end - offset,
                    ..b
                })
            }
            _ => source,
        };
        let slot = gpu.reserve_readback(source.bytes())?;
        self.staged.push(PendingCapture::Copy(Copy {
            id,
            slot,
            source,
            serial: 0,
            bytes: Vec::new(),
        }));
        Ok(())
    }
    pub fn encode(&self, frame: &mut dyn GpuFrame) -> Result<(), Error> {
        for pending in &self.staged {
            let PendingCapture::Copy(c) = pending else {
                continue;
            };
            match c.source {
                Source::Image(image, r) => frame.download_region(image, rect(r), c.slot)?,
                Source::Buffer(b) => frame.download_buffer(b, c.slot)?,
            }
        }
        Ok(())
    }
    pub fn commit(&mut self, queue: &mut CaptureQueue, serial: u64) -> Result<(), Error> {
        let mut status = Ok(());
        for pending in self.staged.drain(..) {
            let result = match pending {
                PendingCapture::Stale(id) => queue.stale(id),
                PendingCapture::Failed(id, reason) => queue.fail(id, reason.into()),
                PendingCapture::Copy(mut copy) => {
                    copy.serial = serial;
                    let result = queue.submit(copy.id);
                    self.pending.push(copy);
                    result
                }
            };
            status = status.and(result.map_err(|_| INVALID));
        }
        status
    }
    pub fn rollback(&mut self, gpu: &mut impl GpuDevice) {
        for pending in self.staged.drain(..) {
            if let PendingCapture::Copy(c) = pending {
                let _ = gpu.release_readback(c.slot);
            }
        }
    }
    pub fn release(&mut self, gpu: &mut impl GpuDevice) {
        self.rollback(gpu);
        for c in self.pending.drain(..) {
            let _ = gpu.release_readback(c.slot);
        }
    }
    pub fn pending(&self) -> bool {
        !self.pending.is_empty()
    }
    pub fn finish(
        &mut self,
        gpu: &mut impl GpuDevice,
        queue: &mut CaptureQueue,
        pool: &Pool,
        assets: &Assets,
        r: &mut RenderReceipt,
        wait: bool,
    ) -> Result<(), Error> {
        let mut i = 0;
        while i < self.pending.len() {
            if self.pending[i].serial != r.submission {
                i += 1;
                continue;
            }
            let c = &mut self.pending[i];
            if queue.state(c.id) == Some(&CaptureState::Submitted) {
                let request = queue.source(c.id).ok_or(UNKNOWN)?;
                if Source::resolve(pool, assets, request).is_none() {
                    queue.stale(c.id).map_err(|_| INVALID)?;
                } else {
                    c.bytes.resize(c.source.bytes() as usize, 0);
                    let mapped = if wait {
                        gpu.map_readback_wait(c.slot, &mut c.bytes).map(|()| true)
                    } else {
                        gpu.map_readback(c.slot, &mut c.bytes)
                    };
                    match mapped {
                        Ok(true) => {
                            let mut bytes = std::mem::take(&mut c.bytes);
                            match request {
                                CaptureSource::Image(req, region) => queue.complete(
                                    c.id,
                                    CapturedFrame {
                                        size: [region.width, region.height],
                                        generation: req.generation,
                                        rgba8: bytes,
                                    },
                                ),
                                CaptureSource::Buffer {
                                    offset, bytes: len, ..
                                } => {
                                    let Source::Buffer(copied) = c.source else {
                                        return Err(INVALID);
                                    };
                                    let first = (offset - copied.offset) as usize;
                                    bytes.copy_within(first..first + len as usize, 0);
                                    bytes.truncate(len as usize);
                                    queue.complete_buffer(c.id, bytes)
                                }
                            }
                            .map_err(|_| INVALID)?;
                            r.completed_captures += 1;
                        }
                        Ok(false) => {
                            i += 1;
                            continue;
                        }
                        Err(e) => queue.fail(c.id, e.to_string()).map_err(|_| INVALID)?,
                    }
                }
            }
            let c = self.pending.swap_remove(i);
            gpu.release_readback(c.slot)?;
        }
        Ok(())
    }
}
