//! Pending writes are visible to later passes but not committed until submit.
use super::{BufferKind, Error, IndexFormat, LoadOp, Rect, TextureKind};
use std::{cell::Cell, rc::Rc};

// None = undefined. For an initialized index buffer the value is the largest
// referenced index. An Rc is only a state cell, never a second resource handle.
type StateCell = Rc<Cell<Option<u32>>>;

#[derive(Default)]
pub(crate) struct Contents(StateCell);

impl Contents {
    pub fn value(&self) -> Result<u32, Error> {
        self.0
            .get()
            .ok_or(Error::Graphics("resource not initialized"))
    }
}

#[derive(Default)]
pub(crate) struct Journal(Vec<(StateCell, Option<u32>)>);

impl Journal {
    pub fn write(&mut self, resource: &mut Contents, value: u32) {
        self.record(resource, value);
    }

    // Table entries are pinned by the frame borrow. The transaction is the
    // only writer, even when several operations resolve the same ID.
    pub fn record(&mut self, resource: &Contents, value: u32) {
        self.0.push((resource.0.clone(), resource.0.get()));
        resource.0.set(Some(value));
    }

    pub fn rollback(&mut self, uncertain: bool) {
        for (resource, before) in self.0.drain(..).rev() {
            resource.set(if uncertain { None } else { before });
        }
    }

    pub fn commit(&mut self) {
        self.0.clear();
    }
}

pub(crate) struct Image {
    pub size: [u32; 2],
    pub kind: TextureKind,
    pub contents: Contents,
}

impl Image {
    pub fn new(size: [u32; 2], kind: TextureKind) -> Result<Self, Error> {
        Rect::full(size).validate(size)?;
        Ok(Self {
            size,
            kind,
            contents: Contents::default(),
        })
    }

    pub fn upload(&self, rect: Rect, len: usize) -> Result<(), Error> {
        if rect.bytes(self.size, self.kind)? as usize != len {
            return Err(Error::Graphics("wrong tightly packed upload size"));
        }
        if rect != Rect::full(self.size) {
            self.contents.value()?;
        }
        Ok(())
    }

    pub fn blend_ready(&self) -> bool {
        self.kind == TextureKind::Color && self.contents.value().is_ok()
    }

    pub fn sample_ready(&self) -> bool {
        self.kind != TextureKind::Storage && self.contents.value().is_ok()
    }

    pub fn target(&self, load: LoadOp) -> Result<(), Error> {
        match load {
            LoadOp::Load if self.blend_ready() => Ok(()),
            LoadOp::Clear(c)
                if self.kind == TextureKind::Color && c.into_iter().all(f32::is_finite) =>
            {
                Ok(())
            }
            _ => Err(Error::Graphics(
                "invalid color attachment or load operation",
            )),
        }
    }

    pub fn read_from(&self, input: &Self, sampled: bool) -> Result<(), Error> {
        if Rc::ptr_eq(&self.contents.0, &input.contents.0) {
            return Err(Error::Graphics("render pass feedback loop"));
        }
        let ready = if sampled {
            input.sample_ready()
        } else {
            input.kind == TextureKind::Storage && input.contents.value().is_ok()
        };
        if ready {
            Ok(())
        } else {
            Err(Error::Graphics("texture not ready for this binding"))
        }
    }
}

pub(crate) struct Stream {
    pub kind: BufferKind,
    pub bytes: u32,
    alignment: u32,
    pub contents: Contents,
}

impl BufferKind {
    pub(crate) fn index_format(self) -> Option<IndexFormat> {
        match self {
            Self::Index16 => Some(IndexFormat::U16),
            Self::Index32 => Some(IndexFormat::U32),
            _ => None,
        }
    }
}

impl Stream {
    pub fn new(kind: BufferKind, bytes: u32) -> Result<Self, Error> {
        Self::aligned(kind, bytes, 16)
    }

    pub fn aligned(kind: BufferKind, bytes: u32, storage_alignment: u32) -> Result<Self, Error> {
        let alignment = match kind {
            BufferKind::Storage => storage_alignment,
            BufferKind::Index16 => 2,
            _ => 4,
        };
        if bytes == 0 || !bytes.is_multiple_of(alignment) {
            return Err(Error::Graphics("invalid buffer size"));
        }
        Ok(Self {
            kind,
            bytes,
            alignment,
            contents: Contents::default(),
        })
    }

    pub fn upload(&self, offset: u32, data: &[u8]) -> Result<u32, Error> {
        let alignment = self.alignment;
        if data.is_empty()
            || !offset.is_multiple_of(alignment)
            || !data.len().is_multiple_of(alignment as usize)
            || data.len() > self.bytes.saturating_sub(offset) as usize
        {
            return Err(Error::Graphics("unaligned or out-of-range buffer upload"));
        }
        if data.len() != self.bytes as usize {
            self.contents.value()?;
            if self.kind.index_format().is_some() {
                return Err(Error::Graphics("replace the whole index buffer"));
            }
        }
        if let Some(format) = self.kind.index_format() {
            return format.maximum(data);
        }
        Ok(0)
    }

    pub fn check(&self, kind: BufferKind, stride: u32) -> Result<u32, Error> {
        if self.kind != kind || stride == 0 || !self.bytes.is_multiple_of(stride) {
            return Err(Error::Graphics("buffer usage or stride mismatch"));
        }
        self.contents.value()
    }
}

pub(crate) fn draw_range(
    count: u32,
    instances: u32,
    first: u32,
    index: Option<&Stream>,
) -> Result<u32, Error> {
    let invalid = Error::Graphics("invalid draw range");
    let Some(end) = first.checked_add(count) else {
        return Err(invalid);
    };
    if count == 0 || instances == 0 {
        return Err(invalid);
    }
    if let Some(index) = index {
        let width = index
            .kind
            .index_format()
            .ok_or(Error::Graphics("expected index buffer"))?
            .width();
        let highest = index.contents.value()?;
        if end > index.bytes / width {
            return Err(invalid);
        }
        highest.checked_add(1).ok_or(invalid)
    } else {
        Ok(end)
    }
}
