//! Two submission-owned baseline staging buffers. Re-map only after the
//! owning flight has completed. Oversized segments are submission-owned.
use super::*;
use std::sync::mpsc;

pub(crate) struct Uploads<'a> {
    gpu: &'a Native,
    baseline: u64,
    buffer: Option<w::Buffer>,
    offset: u64,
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
            offset: 0,
            mapped: false,
            transient: Vec::new(),
            allocated: 0,
            reused: 0,
        }
    }
    pub fn put(&mut self, data: &[u8]) -> Result<(w::Buffer, u64), Error> {
        let offset = self.offset.next_multiple_of(512);
        if offset + data.len() as u64 > self.baseline {
            let stage = transfer::staging(self.gpu, data)?;
            self.transient.push(stage.clone());
            return Ok((stage, 0));
        }
        if !self.mapped {
            if let Some(buffer) = &self.buffer {
                let (tx, rx) = mpsc::channel();
                buffer.map_async(w::MapMode::Write, .., move |r| {
                    let _ = tx.send(r);
                });
                self.gpu.poll(w::PollType::wait_indefinitely())?;
                rx.recv()
                    .map_err(|e| driver("remap staging", e))?
                    .map_err(|e| driver("remap staging", e))?;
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
        {
            let mut map = buffer
                .get_mapped_range_mut(..)
                .map_err(|e| driver("write staging", e))?;
            map.slice(offset as usize..offset as usize + data.len())
                .copy_from_slice(data);
        }
        self.offset = offset + data.len() as u64;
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
impl Drop for Uploads<'_> {
    fn drop(&mut self) {
        if self.mapped
            && let Some(buffer) = &self.buffer
        {
            buffer.unmap();
        }
    }
}
