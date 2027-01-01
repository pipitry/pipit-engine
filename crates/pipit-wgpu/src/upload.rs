//! Two submission-owned baseline staging buffers. Re-map only after the
//! owning flight has completed. Oversized segments are submission-owned.
use super::*;
use std::sync::mpsc;

/// Every placement is reserved before cloning payloads, never inferred again
/// during encoding. Reserve the reusable baseline even when it is idle.
pub(crate) struct Plan {
    baseline: u64,
    offset: u64,
    remaining: u64,
}
#[derive(Clone, Copy)]
pub(crate) enum Placement {
    Baseline(u64),
    Transient(u64),
}
impl Plan {
    pub fn new(config: DeviceConfig) -> Self {
        let baseline = u64::from(config.transfer.baseline);
        Self {
            baseline,
            offset: 0,
            remaining: config.staging.upload_bytes - baseline.next_multiple_of(8),
        }
    }
    pub fn reserve(&mut self, bytes: u64) -> Result<Placement, Error> {
        let start = self
            .offset
            .checked_next_multiple_of(512)
            .ok_or(Error::InvalidLimits)?;
        let end = start.checked_add(bytes).ok_or(Error::InvalidLimits)?;
        if end <= self.baseline {
            self.offset = end;
            Ok(Placement::Baseline(start))
        } else {
            self.remaining = self
                .remaining
                .checked_sub(bytes)
                .ok_or(Error::Graphics("physical upload staging capacity exceeded"))?;
            Ok(Placement::Transient(bytes))
        }
    }
}

// Pack anonymous streams into one grow-only target per retired flight. The
// 512-byte logical transfer alignment already covers each 4-byte copy tail.
#[derive(Default)]
pub(crate) struct Indices(Option<w::Buffer>);
impl Indices {
    pub fn prepare(
        &mut self,
        gpu: &Native,
        bytes: u64,
        max: u32,
    ) -> Result<Option<&w::Buffer>, Error> {
        if bytes == 0 {
            return Ok(None);
        }
        if self.0.as_ref().is_none_or(|buf| buf.size() < bytes) {
            let limit = u64::from(max)
                .next_multiple_of(4)
                .min(gpu.limits.max_buffer_size);
            let capacity = bytes.next_power_of_two().min(limit);
            self.0 = Some(gpu.buffer(
                capacity,
                w::BufferUsages::INDEX | w::BufferUsages::COPY_DST,
                false,
            )?);
        }
        Ok(self.0.as_ref())
    }
}

pub(crate) struct Uploads<'a> {
    gpu: &'a Native,
    baseline: u64,
    buffer: Option<w::Buffer>,
    mapped: bool,
    pub transient: Vec<w::Buffer>,
    pub allocated: usize,
    pub reused: u64,
}
impl<'a> Uploads<'a> {
    pub fn new(gpu: &'a Native, baseline: u32, buffer: Option<w::Buffer>) -> Self {
        Self {
            gpu,
            baseline: baseline.into(),
            buffer,
            mapped: false,
            transient: Vec::new(),
            allocated: 0,
            reused: 0,
        }
    }
    pub fn put(
        &mut self,
        location: Placement,
        data: &[u8],
        image: Option<(u32, u32)>,
    ) -> Result<(w::Buffer, u64), Error> {
        let offset = match location {
            Placement::Baseline(offset) => offset,
            Placement::Transient(size) => {
                // Without MAP_WRITE wgpu-core creates another full-sized
                // initialization buffer outside the physical staging plan.
                let stage = self.gpu.buffer(
                    size,
                    w::BufferUsages::MAP_WRITE | w::BufferUsages::COPY_SRC,
                    true,
                )?;
                write(&stage, 0, data, image)?;
                stage.unmap();
                self.transient.push(stage.clone());
                return Ok((stage, 0));
            }
        };
        if !self.mapped {
            if let Some(buffer) = &self.buffer {
                let (tx, rx) = mpsc::channel();
                buffer.map_async(w::MapMode::Write, .., move |r| {
                    let _ = tx.send(r);
                });
                // The owner flight has already retired. Deliver its map callback
                // without waiting on a newer, unrelated queue submission.
                let started = std::time::Instant::now();
                loop {
                    self.gpu.poll(w::PollType::Poll)?;
                    match rx.try_recv() {
                        Ok(result) => break result.map_err(|e| driver("remap staging", e))?,
                        Err(mpsc::TryRecvError::Empty) if started.elapsed().as_secs() < 1 => {
                            std::thread::yield_now();
                        }
                        Err(e) => return Err(driver("remap staging", e)),
                    }
                }
                self.reused += 1;
            } else {
                self.buffer = Some(self.gpu.buffer(
                    self.baseline.next_multiple_of(8),
                    w::BufferUsages::MAP_WRITE | w::BufferUsages::COPY_SRC,
                    true,
                )?);
                self.allocated += 1;
            }
            self.mapped = true;
        }
        let buffer = self
            .buffer
            .as_ref()
            .ok_or(Error::Graphics("missing upload buffer"))?;
        write(buffer, offset as usize, data, image)?;
        Ok((buffer.clone(), offset))
    }
    pub fn finish(&mut self) -> (Option<w::Buffer>, Vec<w::Buffer>) {
        if self.mapped {
            if let Some(buffer) = &self.buffer {
                buffer.unmap();
            }
            self.mapped = false;
        }
        (self.buffer.take(), std::mem::take(&mut self.transient))
    }
}
fn write(
    buffer: &w::Buffer,
    offset: usize,
    data: &[u8],
    image: Option<(u32, u32)>,
) -> Result<(), Error> {
    let mut map = buffer
        .get_mapped_range_mut(..)
        .map_err(|e| driver("write staging", e))?;
    if let Some((pitch, rows)) = image {
        let row = data.len() / rows as usize;
        for (i, src) in data.chunks_exact(row).enumerate() {
            let start = offset + i * pitch as usize;
            map.slice(start..start + row).copy_from_slice(src);
        }
    } else {
        map.slice(offset..offset + data.len()).copy_from_slice(data);
    }
    Ok(())
}

impl Drop for Uploads<'_> {
    fn drop(&mut self) {
        if self.mapped
            && let Some(buffer) = &self.buffer
        {
            buffer.unmap();
        }
    }
}
