use super::{Bitmap, Error};

/// Metrics are in ems. Measuring a scalar must not rasterize it. Fixed-size
/// implementations need only the first three methods.
pub trait Rasterizer {
    fn advance_em(&self, ch: char) -> f32;
    fn height_em(&self) -> f32;
    fn rasterize(&mut self, ch: char) -> Result<Bitmap<'_>, Error>;

    /// Opt into physical-size keys and tight, baseline-relative coverage.
    fn supports_sizes(&self) -> bool {
        false
    }
    /// Return ink and [left bearing, top above baseline] in raster pixels.
    /// The default preserves the full-cell contract for fixed faces.
    fn rasterize_at(&mut self, ch: char, _px: u16) -> Result<(Bitmap<'_>, [i32; 2]), Error> {
        self.rasterize(ch).map(|image| (image, [0; 2]))
    }

    fn has_glyph(&self, _: char) -> bool {
        true
    }
    fn kerning_em(&self, _: char, _: char) -> f32 {
        0.
    }
    fn ascent_em(&self) -> f32 {
        self.height_em()
    }
    /// Return true if previously cached coverage is no longer valid.
    fn set_scale(&mut self, _: f32) -> Result<bool, Error> {
        Ok(false)
    }
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub struct FaceId(usize);

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct GlyphKey {
    pub face: FaceId,
    pub ch: char,
    /// Physical em size. Zero for logical cells and fixed rasterizers.
    pub px: u16,
}

impl From<char> for GlyphKey {
    fn from(ch: char) -> Self {
        Self {
            face: FaceId::default(),
            ch,
            px: 0,
        }
    }
}

/// A chain is resolved once per run. A digit face, when configured, gets
/// first refusal on ASCII digits only. An empty chain uses face zero.
#[derive(Default)]
pub(crate) struct Chain {
    family: String,
    weight: u16,
    digits: Option<FaceId>,
    faces: Vec<FaceId>,
}

/// Build once, then move into `UiEmitter::with_fonts` or `UiRuntime::with_fonts`.
/// No trait objects, byte copies or font resources owned by individual labels.
pub struct FontBook<R> {
    faces: Vec<R>,
    chains: Vec<Chain>,
    fallback: Chain,
}

impl<R: Rasterizer> FontBook<R> {
    pub fn new(primary: R) -> Self {
        Self {
            faces: vec![primary],
            chains: Vec::new(),
            fallback: Chain::default(),
        }
    }

    pub fn add(&mut self, font: R) -> FaceId {
        let id = FaceId(self.faces.len());
        self.faces.push(font);
        id
    }

    /// Empty family selects the default chain. Face IDs are local to this book.
    pub fn chain(
        &mut self,
        family: &str,
        weight: u16,
        faces: &[FaceId],
        digits: Option<FaceId>,
    ) -> Result<(), Error> {
        if faces
            .iter()
            .chain(digits.iter())
            .any(|id| id.0 >= self.faces.len())
        {
            return Err(Error::UnknownFace);
        }
        let chain = Chain {
            family: family.into(),
            weight,
            faces: faces.to_vec(),
            digits,
        };
        if family.is_empty() {
            self.fallback = chain;
        } else if let Some(old) = self
            .chains
            .iter_mut()
            .find(|c| c.family.eq_ignore_ascii_case(family) && c.weight == weight)
        {
            *old = chain;
        } else {
            self.chains.push(chain);
        }
        Ok(())
    }

    pub(crate) fn select(&self, family: &str, weight: u16) -> &Chain {
        self.chains
            .iter()
            .filter(|c| c.family.eq_ignore_ascii_case(family))
            .min_by_key(|c| c.weight.abs_diff(weight))
            .unwrap_or(&self.fallback)
    }

    pub(crate) fn resolve(&self, chain: &Chain, ch: char) -> GlyphKey {
        let face = chain
            .digits
            .filter(|_| ch.is_ascii_digit())
            .into_iter()
            .chain(chain.faces.iter().copied())
            .find(|f| self.faces[f.0].has_glyph(ch))
            .or_else(|| chain.faces.first().copied())
            .unwrap_or_default();
        GlyphKey { face, ch, px: 0 }
    }

    pub(crate) fn face(&self, id: FaceId) -> &R {
        &self.faces[id.0]
    }
    pub(crate) fn rasterize(&mut self, key: GlyphKey) -> Result<(Bitmap<'_>, [i32; 2]), Error> {
        self.faces[key.face.0].rasterize_at(key.ch, key.px)
    }

    pub(crate) fn set_scale(&mut self, scale: f32) -> Result<bool, Error> {
        let mut changed = false;
        for face in &mut self.faces {
            changed |= face.set_scale(scale)?;
        }
        Ok(changed)
    }
}

impl Chain {
    pub(crate) fn primary(&self) -> FaceId {
        self.faces.first().copied().unwrap_or_default()
    }
}

#[cfg(feature = "ttf")]
pub struct Ttf<'a> {
    font: super::Font<'a>,
    raster: Option<(super::Font<'a>, f32)>,
    points: f32,
    height: f32,
    ascent: f32,
}

#[cfg(feature = "ttf")]
impl<'a> Ttf<'a> {
    /// Fixed raster resolution, independent of the viewport scale.
    pub fn open(host: &'a super::TtfHost, bytes: Vec<u8>, points: f32) -> Result<Self, Error> {
        let font = host.open_font(bytes, points)?;
        let metrics = font.measure("Mg", 0)?;
        Ok(Self {
            font,
            raster: None,
            points,
            height: metrics.height as f32 / points,
            ascent: metrics.baseline as f32 / points,
        })
    }

    /// Use this reference size for logical metrics only. Paint resolves the
    /// actual physical size, independently for each transformed run.
    pub fn scalable(host: &'a super::TtfHost, bytes: Vec<u8>, points: f32) -> Result<Self, Error> {
        let mut face = Self::open(host, bytes, points)?;
        face.raster = Some((face.font.raster_face(points)?, points));
        Ok(face)
    }
}

#[cfg(feature = "ttf")]
impl Rasterizer for Ttf<'_> {
    fn has_glyph(&self, ch: char) -> bool {
        self.font.has_glyph(ch)
    }
    fn advance_em(&self, ch: char) -> f32 {
        self.font.advance(ch).map_or(1., |n| n as f32 / self.points)
    }
    fn height_em(&self) -> f32 {
        self.height
    }
    fn ascent_em(&self) -> f32 {
        self.ascent
    }
    fn kerning_em(&self, left: char, right: char) -> f32 {
        self.font.kerning(left, right) as f32 / self.points
    }
    fn rasterize(&mut self, ch: char) -> Result<Bitmap<'_>, Error> {
        self.font.rasterize(ch)
    }
    fn supports_sizes(&self) -> bool {
        self.raster.is_some()
    }
    fn rasterize_at(&mut self, ch: char, px: u16) -> Result<(Bitmap<'_>, [i32; 2]), Error> {
        let Some((raster, _)) = &mut self.raster else {
            return self.font.rasterize(ch).map(|image| (image, [0; 2]));
        };
        raster.resize(f32::from(px))?;
        let mut bearing = [0; 2];
        let image = raster.render(ch, Some(&mut bearing))?;
        Ok((image, bearing))
    }
    fn set_scale(&mut self, scale: f32) -> Result<bool, Error> {
        let Some((_, base)) = self.raster else {
            return Ok(false);
        };
        let points = base * scale;
        if self.points == points {
            return Ok(false);
        }
        let (height, ascent) = self.font.resize(points)?;
        self.height = height as f32 / points;
        self.ascent = ascent as f32 / points;
        self.points = points;
        // Sized coverage is independent of the layout reference size.
        Ok(false)
    }
}
