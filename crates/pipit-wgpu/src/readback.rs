use super::*;
use std::{
    cell::RefCell,
    sync::mpsc::{self, Receiver, TryRecvError},
};

pub(crate) type Shared = Rc<RefCell<State>>;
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
    pub state: Shared,
    pub bytes: u32,
    buffer: Option<w::Buffer>,
    row: u32,
    pitch: u32,
    rows: u32,
    skip: u32,
}
impl Download {
    pub fn new(bytes: u32) -> Result<Self, Error> {
        if !(1..=1 << 30).contains(&bytes) {
            return Err(Error::InvalidLimits);
        }
        Ok(Self {
            state: Rc::new(RefCell::new(State::Reserved)),
            bytes,
            buffer: None,
            row: 0,
            pitch: 0,
            rows: 0,
            skip: 0,
        })
    }
    pub fn cancel(&mut self) {
        *self.state.borrow_mut() = State::Cancelled;
        if let Some(buffer) = &self.buffer {
            buffer.unmap();
        }
    }
    fn record(
        &mut self,
        gpu: &Native,
        bytes: u32,
        row: u32,
        pitch: u32,
        rows: u32,
        skip: u32,
    ) -> Result<w::Buffer, Error> {
        if bytes != self.bytes || !matches!(*self.state.borrow(), State::Reserved) {
            return Err(Error::Graphics("wrong or busy readback slot"));
        }
        let size = (u64::from(pitch) * u64::from(rows)).next_multiple_of(8);
        let buffer = gpu.buffer(
            size,
            w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
            false,
        )?;
        self.buffer = Some(buffer.clone());
        self.row = row;
        self.pitch = pitch;
        self.rows = rows;
        self.skip = skip;
        *self.state.borrow_mut() = State::Recorded;
        Ok(buffer)
    }
    fn map(&mut self, done: u64, dst: &mut [u8]) -> Result<(bool, bool), Error> {
        if dst.len() != self.bytes as usize {
            return Err(Error::Graphics("wrong download length"));
        }
        let mut state = self.state.borrow_mut();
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
            _ => Err(Error::Graphics("readback is not submitted or has failed")),
        }
    }
}
pub(crate) fn submitted(slot: &Shared, serial: u64) -> Result<(), Error> {
    let mut state = slot.borrow_mut();
    if !matches!(*state, State::Recorded) {
        return Err(Error::Graphics("readback state changed"));
    }
    *state = State::Submitted(serial);
    Ok(())
}
pub(crate) fn abort(slot: &Shared, uncertain: bool) {
    *slot.borrow_mut() = if uncertain {
        State::Failed
    } else {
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
        let done = self.completed(false)?;
        let (ready, requested) = self.resources.downloads.get_mut(id.key())?.map(done, dst)?;
        self.stats.download_maps += u64::from(requested);
        if ready || !wait {
            return Ok(ready);
        }
        let done = self.completed(true)?;
        let (ready, requested) = self.resources.downloads.get_mut(id.key())?.map(done, dst)?;
        self.stats.download_maps += u64::from(requested);
        if ready {
            return Ok(true);
        }
        self.gpu.poll(w::PollType::wait_indefinitely())?;
        self.resources
            .downloads
            .get_mut(id.key())?
            .map(done, dst)
            .map(|r| r.0)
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
        let bytes = (skip + range.bytes).next_multiple_of(4);
        self.charge(range.bytes, false)?;
        let slot = self.dev.resources.downloads.get_mut(dst.key())?;
        let buffer = slot.record(&self.dev.gpu, range.bytes, bytes, bytes, 1, skip)?;
        self.readbacks.push(slot.state.clone());
        self.ops.push(Op::Copy(Copy::ReadBuffer {
            src,
            offset: offset.into(),
            dst: buffer,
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
        let (row, pitch, rows) = transfer::rows(image.desc.format, rect);
        let src = image.handle.texture.clone();
        self.charge(bytes, false)?;
        let slot = self.dev.resources.downloads.get_mut(dst.key())?;
        let buffer = slot.record(&self.dev.gpu, bytes, row, pitch, rows, 0)?;
        self.readbacks.push(slot.state.clone());
        self.ops.push(Op::Copy(Copy::ReadTexture {
            src,
            rect,
            dst: buffer,
            pitch,
            rows,
        }));
        Ok(())
    }
}
