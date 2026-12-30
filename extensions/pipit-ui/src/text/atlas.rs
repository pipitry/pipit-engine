use crate::text::{Error, GlyphKey};
use std::collections::{HashMap, HashSet};

/// Tightly packed, row-major coverage, one byte per pixel.
#[derive(Debug, Clone, Copy)]
pub struct Bitmap<'a> {
    pub width: u32,
    pub height: u32,
    pub pixels: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self {
            x,
            y,
            width: (self.x + self.width).max(other.x + other.width) - x,
            height: (self.y + self.height).max(other.y + other.height) - y,
        }
    }
}

/// Borrowed, pitched upload. Only `rect.width` bytes per row are payload.
pub struct Upload<'a> {
    rect: Rect,
    pitch: usize,
    pixels: &'a [u8],
}

impl<'a> Upload<'a> {
    pub fn rect(&self) -> Rect {
        self.rect
    }

    pub fn rows(&self) -> impl ExactSizeIterator<Item = &'a [u8]> {
        let r = self.rect;
        let x = r.x as usize;
        self.pixels
            .chunks_exact(self.pitch)
            .skip(r.y as usize)
            .take(r.height as usize)
            .map(move |row| &row[x..x + r.width as usize])
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Resident {
    pub rect: Rect,
    pub bearing: [i32; 2],
}

struct Entry {
    glyph: Resident,
    used: u64,
}

/// A bounded R8 texture mirror. Membership and shelf ordering are separate so
/// hits require no shelf walk. Evictions never relocate surviving glyphs.
pub struct GlyphAtlas {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    dirty: Option<Rect>,
    entries: HashMap<GlyphKey, Entry>,
    order: Vec<GlyphKey>, // sorted by (shelf y, x)
    visible: HashSet<GlyphKey>,
    clock: u64,
}

impl GlyphAtlas {
    /// Limit the mirror to 64 MiB and each dimension to 16384 pixels.
    pub fn new(width: u32, height: u32) -> Result<Self, Error> {
        let len = pixel_count(width, height)?;
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(len)
            .map_err(|_| Error::OutOfMemory)?;
        pixels.resize(len, 0);
        Ok(Self {
            width,
            height,
            pixels,
            dirty: None,
            entries: HashMap::new(),
            order: Vec::new(),
            visible: HashSet::new(),
            clock: 0,
        })
    }

    /// Register the entire visible set before the first cache miss can write.
    ///
    /// ```compile_fail,E0599
    /// use pipit_ui::text::GlyphAtlas;
    /// let mut atlas = GlyphAtlas::new(8, 8).unwrap();
    /// let mut pins = atlas.begin_frame();
    /// pins.ensure_glyph('x', || unreachable!());
    /// ```
    pub fn begin_frame(&mut self) -> Pins<'_> {
        self.visible.clear();
        Pins(self)
    }

    /// Peek without affecting recency. Rectangles are stable until eviction.
    pub fn get(&self, ch: char) -> Option<Rect> {
        self.get_key(ch.into())
    }

    pub fn get_key(&self, key: GlyphKey) -> Option<Rect> {
        self.entries.get(&key).map(|entry| entry.glyph.rect)
    }

    // Old pixels are unreachable; each new resident dirties its entire region.
    pub(crate) fn invalidate(&mut self) {
        self.entries.clear();
        self.visible.clear();
        self.order.clear();
        self.clock = 0;
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Consume the minimal bounding box of writes since the last take, even
    /// across frame boundaries. Dropping a frame does not discard uploads.
    ///
    /// ```compile_fail,E0499
    /// use pipit_ui::text::GlyphAtlas;
    /// let mut atlas = GlyphAtlas::new(8, 8).unwrap();
    /// let upload = atlas.take_dirty_uploads().unwrap();
    /// let pins = atlas.begin_frame();
    /// println!("{:?}", upload.rect());
    /// ```
    pub fn take_dirty_uploads(&mut self) -> Option<Upload<'_>> {
        self.snapshot().1
    }

    pub(crate) fn snapshot(&mut self) -> (&[u8], Option<Upload<'_>>) {
        let upload = self.dirty.take().map(|rect| Upload {
            rect,
            pitch: self.width as usize,
            pixels: &self.pixels,
        });
        (&self.pixels, upload)
    }

    fn fit(&self, w: u32, h: u32, cutoff: u64) -> Option<Rect> {
        let kept = self.order.iter().filter_map(|ch| {
            let entry = &self.entries[ch];
            (entry.used > cutoff || self.visible.contains(ch)).then_some(entry.glyph.rect)
        });
        shelf_fit(self.width, self.height, w, h, kept)
    }

    // Plan before mutating. Dropping a longer LRU prefix only grows gaps,
    // so even a full shelf rebuild takes logarithmically many fit probes.
    fn allocate(&mut self, w: u32, h: u32) -> Result<Rect, Error> {
        if let Some(rect) = self.fit(w, h, 0) {
            return Ok(rect);
        }
        let mut hi = self.clock;
        let mut rect = self.fit(w, h, hi).ok_or(Error::Full)?;
        let mut lo = self
            .entries
            .iter()
            .filter(|(ch, _)| !self.visible.contains(ch))
            .map(|(_, entry)| entry.used)
            .min()
            .ok_or(Error::Full)?;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if let Some(fit) = self.fit(w, h, mid) {
                rect = fit;
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        self.entries
            .retain(|ch, entry| entry.used > hi || self.visible.contains(ch));
        self.order.retain(|ch| self.entries.contains_key(ch));
        Ok(rect)
    }

    fn insert(
        &mut self,
        ch: GlyphKey,
        bitmap: Bitmap<'_>,
        bearing: [i32; 2],
    ) -> Result<Option<Resident>, Error> {
        let Bitmap {
            width,
            height,
            pixels,
        } = bitmap;
        if width == 0 || height == 0 {
            return if pixels.is_empty() {
                Ok(None)
            } else {
                Err(Error::InvalidBitmap)
            };
        }
        let pad = u32::from(ch.px != 0);
        if width.saturating_add(2 * pad) > self.width
            || height.saturating_add(2 * pad) > self.height
        {
            return Err(Error::InvalidSize);
        }
        if pixels.len() != (width * height) as usize {
            return Err(Error::InvalidBitmap);
        }
        if pixels.iter().all(|p| *p == 0) {
            return Ok(None);
        }
        let rect = self.allocate(width + 2 * pad, height + 2 * pad)?;
        // Include the transparent texels in both UV and dirty bounds. Clear
        // reused edges too: a previous resident may have filled this slot.
        let stride = self.width as usize;
        let offset = rect.y as usize * stride + rect.x as usize;
        let pad = pad as usize;
        for i in 0..rect.height as usize {
            let start = offset + i * stride;
            let row = &mut self.pixels[start..start + rect.width as usize];
            if i < pad || i >= height as usize + pad {
                row.fill(0);
            } else {
                let src = (i - pad) * width as usize;
                row[..pad].fill(0);
                row[pad..pad + width as usize].copy_from_slice(&pixels[src..src + width as usize]);
                row[pad + width as usize..].fill(0);
            }
        }
        self.dirty = Some(self.dirty.map_or(rect, |old| old.union(rect)));
        let index = self.order.partition_point(|key| {
            let r = self.entries[key].glyph.rect;
            (r.y, r.x) < (rect.y, rect.x)
        });
        self.order.insert(index, ch);
        self.clock = self.clock.saturating_add(1);
        let glyph = Resident { rect, bearing };
        self.entries.insert(
            ch,
            Entry {
                glyph,
                used: self.clock,
            },
        );
        Ok(Some(glyph))
    }
}

pub(in crate::text) fn pixel_count(width: u32, height: u32) -> Result<usize, Error> {
    if !(1..=16384).contains(&width) || !(1..=16384).contains(&height) || width * height > 1 << 26 {
        return Err(Error::InvalidSize);
    }
    Ok((width * height) as usize)
}

// Derive shelves from survivors. Use gaps within a row or start a shelf
// below its tallest glyph. Empty shelves coalesce without moving live UVs.
fn shelf_fit(
    width: u32,
    height: u32,
    w: u32,
    h: u32,
    occupied: impl Iterator<Item = Rect>,
) -> Option<Rect> {
    let mut slots = occupied.peekable();
    let mut bottom = 0;
    let at = |x, y| Rect {
        x,
        y,
        width: w,
        height: h,
    };
    while let Some(first) = slots.peek() {
        let y = first.y;
        if bottom + h <= y {
            return Some(at(0, bottom));
        }
        let mut x = 0;
        let mut gap = None;
        while let Some(slot) = slots.next_if(|slot| slot.y == y) {
            if gap.is_none() && x + w <= slot.x {
                gap = Some(x);
            }
            x = slot.x + slot.width;
            bottom = bottom.max(y + slot.height);
        }
        let next = slots.peek().map_or(height, |slot| slot.y);
        let left = gap.unwrap_or(x);
        if left + w <= width && y + h <= next {
            return Some(at(left, y));
        }
    }
    (bottom + h <= height).then_some(at(0, bottom))
}

/// Collection phase. No insertion API is available until this phase ends.
pub struct Pins<'a>(&'a mut GlyphAtlas);

impl<'a> Pins<'a> {
    /// `visible` is the caller's clip result. Multiple occurrences combine by OR.
    pub fn pin(&mut self, ch: char, visible: bool, alpha: u8) {
        self.pin_key(ch.into(), visible, alpha);
    }

    pub fn pin_key(&mut self, ch: GlyphKey, visible: bool, alpha: u8) {
        if visible
            && alpha != 0
            && self.0.visible.insert(ch)
            && let Some(entry) = self.0.entries.get_mut(&ch)
        {
            self.0.clock = self.0.clock.saturating_add(1);
            entry.used = self.0.clock;
        }
    }

    pub fn finish_pinning(self) -> Frame<'a> {
        Frame(self.0)
    }
}

/// Fill phase. Only pinned keys can materialize; new glyphs are pinned too.
pub struct Frame<'a>(&'a mut GlyphAtlas);

impl<'a> Frame<'a> {
    /// Never calls `rasterize` for hits or unpinned keys. Empty coverage has
    /// no cache entry; advances belong to the layout, not the bitmap.
    pub fn ensure_glyph<'p>(
        &mut self,
        ch: char,
        rasterize: impl FnOnce() -> Result<Bitmap<'p>, Error>,
    ) -> Result<Option<Rect>, Error> {
        self.ensure_key(ch.into(), rasterize)
    }

    pub fn ensure_key<'p>(
        &mut self,
        ch: GlyphKey,
        rasterize: impl FnOnce() -> Result<Bitmap<'p>, Error>,
    ) -> Result<Option<Rect>, Error> {
        self.resolve(ch, || rasterize().map(|image| (image, [0; 2])))
            .map(|glyph| glyph.map(|g| g.rect))
    }

    pub(crate) fn resolve<'p>(
        &mut self,
        ch: GlyphKey,
        rasterize: impl FnOnce() -> Result<(Bitmap<'p>, [i32; 2]), Error>,
    ) -> Result<Option<Resident>, Error> {
        if !self.0.visible.contains(&ch) {
            return Ok(None);
        }
        if let Some(entry) = self.0.entries.get(&ch) {
            return Ok(Some(entry.glyph));
        }
        let (image, bearing) = rasterize()?;
        self.0.insert(ch, image, bearing)
    }

    pub fn end_frame(self) -> &'a GlyphAtlas {
        self.0
    }
}
