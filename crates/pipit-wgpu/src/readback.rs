use super::*;
use std::{
    cell::{Cell, RefCell},
    sync::mpsc::{self, Receiver, TryRecvError},
};

// Both the public handle and the owning flight retain the allocation. Early
// cancellation cannot reclaim the physical budget while a copy is in flight.
pub(crate) type Shared = Rc<RefCell<Download>>;
pub(crate) enum State {
    Reserved,
    Recorded,
    Submitted(u64),
    Mapping(Receiver<Result<(), w::BufferAsyncError>>),
    Ready,
    Failed,
    Cancelled,
}
pub(crate) struct Download {
    pub state: State,
    usage: Rc<Cell<u64>>,
    pub bytes: u32,
    reserved: u64,
    buffer: Option<w::Buffer>,
    row: u32,
    pitch: u32,
    rows: u32,
    skip: u32,
}
impl Download {
    pub fn new(bytes: u32, usage: Rc<Cell<u64>>) -> Result<Self, Error> {
        if !(1..=1 << 30).contains(&bytes) {
            return Err(Error::InvalidLimits);
        }
        Ok(Self {
            state: State::Reserved,
            usage,
            bytes,
            reserved: 0,
            buffer: None,
            row: 0,
            pitch: 0,
            rows: 0,
            skip: 0,
        })
    }
    pub fn cancel(&mut self) {
        if matches!(self.state, State::Mapping(_) | State::Ready)
            && let Some(buffer) = &self.buffer
        {
            buffer.unmap();
        }
        self.state = State::Cancelled;
    }
    fn discard(&mut self) {
        self.buffer = None;
        self.usage.set(self.usage.get() - self.reserved);
        self.reserved = 0;
    }
    pub fn allocate(&mut self, gpu: &Native) -> Result<w::Buffer, Error> {
        let buffer = gpu.buffer(
            self.reserved,
            w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
            false,
        )?;
        self.buffer = Some(buffer.clone());
        Ok(buffer)
    }
    fn record(
        &mut self,
        gpu: &Native,
        limit: u64,
        bytes: u32,
        (row, pitch, rows): (u32, u32, u32),
        skip: u32,
    ) -> Result<(), Error> {
        if bytes != self.bytes || !matches!(self.state, State::Reserved) {
            return Err(Error::Graphics("wrong or busy readback slot"));
        }
        let size = u64::from(pitch)
            .checked_mul(u64::from(rows))
            .and_then(|n| n.checked_next_multiple_of(8))
            .filter(|&n| n <= gpu.limits.max_buffer_size && usize::try_from(n).is_ok())
            .ok_or(Error::InvalidLimits)?;
        let total = self
            .usage
            .get()
            .checked_add(size)
            .filter(|&n| n <= limit)
            .ok_or(Error::Graphics("physical readback capacity exceeded"))?;
        self.usage.set(total);
        self.reserved = size;
        self.row = row;
        self.pitch = pitch;
        self.rows = rows;
        self.skip = skip;
        self.state = State::Recorded;
        Ok(())
    }
    fn map(&mut self, done: u64, dst: &mut [u8]) -> Result<(bool, bool), Error> {
        if dst.len() != self.bytes as usize {
            return Err(Error::Graphics("wrong download length"));
        }
        let state = &mut self.state;
        let mut requested = false;
        let buffer = self
            .buffer
            .as_ref()
            .ok_or(Error::Graphics("readback not recorded"))?;
        if let State::Submitted(serial) = *state {
            if serial > done {
                return Ok((false, false));
            }
            let (tx, rx) = mpsc::channel();
            buffer.map_async(w::MapMode::Read, .., move |r| {
                let _ = tx.send(r);
            });
            *state = State::Mapping(rx);
            requested = true;
        }
        if let State::Mapping(rx) = &*state {
            match rx.try_recv() {
                Ok(Ok(())) => *state = State::Ready,
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => *state = State::Failed,
                Err(TryRecvError::Empty) => return Ok((false, requested)),
            }
        }
        match *state {
            State::Ready => {
                let view = buffer
                    .get_mapped_range(..)
                    .map_err(|e| driver("read mapped range", e))?;
                if self.skip != 0 || self.rows == 1 {
                    let start = self.skip as usize;
                    dst.copy_from_slice(&view[start..start + dst.len()]);
                } else {
                    for (source, dest) in view
                        .chunks(self.pitch as usize)
                        .take(self.rows as usize)
                        .zip(dst.chunks_mut(self.row as usize))
                    {
                        dest.copy_from_slice(&source[..dest.len()]);
                    }
                }
                Ok((true, requested))
            }
            State::Mapping(_) => Ok((false, requested)),
            State::Failed => Err(driver("map readback", "asynchronous mapping failed")),
            _ => Err(Error::Graphics("readback is not submitted or has failed")),
        }
    }
}
impl Drop for Download {
    fn drop(&mut self) {
        self.discard();
    }
}
pub(crate) fn submitted(slot: &Shared, serial: u64) -> Result<(), Error> {
    let mut slot = slot.borrow_mut();
    if !matches!(slot.state, State::Recorded) {
        return Err(Error::Graphics("readback state changed"));
    }
    slot.state = State::Submitted(serial);
    Ok(())
}
pub(crate) fn abort(slot: &Shared, uncertain: bool) {
    let mut slot = slot.borrow_mut();
    slot.state = if uncertain {
        State::Failed
    } else {
        slot.discard();
        State::Reserved
    };
}
impl GraphicsDevice {
    pub(crate) fn map(
        &mut self,
        id: ReadbackId,
        dst: &mut [u8],
        wait: bool,
    ) -> Result<bool, Error> {
        let slot = self.resources.downloads.get(id.key())?.clone();
        for blocking in [false, true] {
            let done = self.completed(blocking)?;
            let (ready, requested) = slot.borrow_mut().map(done, dst)?;
            self.stats.download_maps += u64::from(requested);
            if ready || !wait {
                return Ok(ready);
            }
        }
        let done = self.completed(true)?;
        slot.borrow_mut().map(done, dst).map(|r| r.0)
    }
    pub(crate) fn read_sync(
        &mut self,
        bytes: u32,
        dst: &mut [u8],
        record: impl FnOnce(&mut Frame<'_, '_>, ReadbackId) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if dst.len() != bytes as usize {
            return Err(Error::Graphics("wrong synchronous read length"));
        }
        if bytes > self.config.transfer.max_bytes {
            return Err(Error::Graphics("synchronous transfer capacity exceeded"));
        }
        let slot = self.reserve_readback(bytes)?;
        let result = self
            .frame(|f| record(f, slot))
            .and_then(|_| self.map_readback_wait(slot, dst));
        let released = self.release_readback(slot);
        result.and(released)
    }
}
impl Frame<'_, '_> {
    pub(crate) fn download_bytes(
        &mut self,
        range: BufferRange,
        dst: ReadbackId,
    ) -> Result<(), Error> {
        let buf = self.dev.resources.buffer(range)?;
        buf.stream.contents.value()?;
        let src = buf.raw.clone();
        let skip = range.offset % 4;
        let offset = range.offset - skip;
        let bytes = skip
            .checked_add(range.bytes)
            .and_then(|n| n.checked_next_multiple_of(4))
            .ok_or(Error::InvalidLimits)?;
        let slot = self.dev.resources.downloads.get(dst.key())?;
        slot.borrow_mut().record(
            &self.dev.gpu,
            self.dev.config.staging.readback_bytes,
            range.bytes,
            (bytes, bytes, 1),
            skip,
        )?;
        self.readbacks.push(slot.clone());
        self.ops.push(Op::Copy(Copy::ReadBuffer {
            src,
            offset: offset.into(),
            dst: slot.clone(),
            bytes: bytes.into(),
        }));
        Ok(())
    }
    pub(crate) fn download_image(
        &mut self,
        id: GpuTextureId,
        rect: Rect,
        dst: ReadbackId,
    ) -> Result<(), Error> {
        let image = self.dev.resources.images.get(id.key())?;
        image.contents.value()?;
        let bytes = backend::region_bytes(image.desc, rect)?;
        let layout @ (_, pitch, rows) = transfer::rows(image.desc.format, rect)?;
        let src = image.handle.texture.clone();
        let slot = self.dev.resources.downloads.get(dst.key())?;
        slot.borrow_mut().record(
            &self.dev.gpu,
            self.dev.config.staging.readback_bytes,
            bytes,
            layout,
            0,
        )?;
        self.readbacks.push(slot.clone());
        self.ops.push(Op::Copy(Copy::ReadTexture {
            src,
            rect,
            dst: slot.clone(),
            pitch,
            rows,
        }));
        Ok(())
    }
}
