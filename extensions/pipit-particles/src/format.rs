//! Validated, self-contained particle data. No file access or engine runtime.

use crate::{ColorLut, schema::*};
use image::{ImageDecoder, codecs::png::PngDecoder};
use std::{collections::HashSet, io::Cursor, sync::OnceLock};

const MAGIC: &[u8; 8] = b"PIPPFX01";
const MAX_BYTES: usize = 512 * 1024 * 1024;
pub(crate) const MAX_PARTICLES: u32 = 1_000_000;

#[derive(Debug)]
pub struct ParticleTexture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    png: Vec<u8>,
}

#[derive(Debug)]
pub struct ParticleEffect {
    description: EffectDescription,
    textures: Vec<ParticleTexture>,
    color_luts: OnceLock<Box<[ColorLut]>>,
    pub(crate) curves: OnceLock<crate::ballistic::Curves>,
}

impl ParticleEffect {
    pub fn new(description: EffectDescription, pngs: Vec<Vec<u8>>) -> Result<Self, String> {
        validate(&description, pngs.len())?;
        let mut total = 0usize;
        let mut textures = Vec::with_capacity(pngs.len());
        for (index, png) in pngs.into_iter().enumerate() {
            total = total
                .checked_add(png.len())
                .ok_or("texture size overflow")?;
            if total > MAX_BYTES {
                return Err("particle textures exceed 512 MiB".into());
            }
            validate_png(&png).map_err(|e| format!("texture {index}: {e}"))?;
            let decoder =
                PngDecoder::new(Cursor::new(&png)).map_err(|e| format!("texture {index}: {e}"))?;
            let (width, height) = decoder.dimensions();
            if width == 0 || height == 0 || width > 8192 || height > 8192 {
                return Err(format!("texture {index}: dimensions must be 1..8192"));
            }
            if decoder.color_type().bits_per_pixel() / decoder.color_type().channel_count() as u16
                > 8
            {
                return Err(format!(
                    "texture {index}: unsupported 16-bit PNG; use an 8-bit texture"
                ));
            }
            total = total
                .checked_add(width as usize * height as usize * 4)
                .ok_or("decoded texture size overflow")?;
            if total > MAX_BYTES {
                return Err("decoded particle textures exceed 512 MiB".into());
            }
            let image = image::DynamicImage::from_decoder(decoder)
                .map_err(|e| format!("texture {index}: {e}"))?
                .into_rgba8();
            textures.push(ParticleTexture {
                width,
                height,
                rgba: image.into_raw(),
                png,
            });
        }
        Ok(Self {
            description,
            textures,
            color_luts: OnceLock::new(),
            curves: OnceLock::new(),
        })
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_BYTES {
            return Err("particle container exceeds 512 MiB".into());
        }
        let mut cursor = bytes;
        if take(&mut cursor, 8)? != MAGIC {
            return Err("invalid particle container magic".into());
        }
        let metadata_len = integer(&mut cursor)? as usize;
        let description = serde_json::from_slice(take(&mut cursor, metadata_len)?)
            .map_err(|e| format!("particle metadata: {e}"))?;
        let count = integer(&mut cursor)? as usize;
        if count == 0 || count > 256 {
            return Err("texture count must be 1..256".into());
        }
        let mut textures = Vec::with_capacity(count);
        for _ in 0..count {
            let length = integer(&mut cursor)? as usize;
            textures.push(take(&mut cursor, length)?.to_vec());
        }
        if !cursor.is_empty() {
            return Err("trailing bytes after particle container".into());
        }
        Self::new(description, textures)
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let json = serde_json::to_vec(&self.description).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        bytes.extend(MAGIC);
        bytes.extend((json.len() as u32).to_le_bytes());
        bytes.extend(json);
        bytes.extend((self.textures.len() as u32).to_le_bytes());
        for texture in &self.textures {
            bytes.extend((texture.png.len() as u32).to_le_bytes());
            bytes.extend(&texture.png);
        }
        if bytes.len() > MAX_BYTES {
            return Err("particle container exceeds 512 MiB".into());
        }
        Ok(bytes)
    }

    pub fn description(&self) -> &EffectDescription {
        &self.description
    }

    pub fn textures(&self) -> &[ParticleTexture] {
        &self.textures
    }

    /// Baked on first use, shared by every stream using this effect. The
    /// original metadata stays lossless for serialization and mesh rendering.
    pub fn color_luts(&self) -> &[ColorLut] {
        self.color_luts.get_or_init(|| {
            self.description
                .emitters
                .iter()
                .map(|e| ColorLut::bake(&e.color_curve))
                .collect()
        })
    }
}

fn validate_png(png: &[u8]) -> Result<(), String> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("invalid PNG signature".into());
    }
    let mut cursor = &png[8..];
    loop {
        let length = u32::from_be_bytes(take(&mut cursor, 4)?.try_into().unwrap()) as usize;
        let kind = take(&mut cursor, 4)?;
        take(&mut cursor, length)?;
        take(&mut cursor, 4)?;
        if kind == b"acTL" {
            return Err("unsupported animated PNG texture".into());
        }
        if kind == b"IEND" {
            if length != 0 || !cursor.is_empty() {
                return Err("trailing bytes or malformed PNG end".into());
            }
            return Ok(());
        }
    }
}

fn take<'a>(cursor: &mut &'a [u8], length: usize) -> Result<&'a [u8], String> {
    if length > cursor.len() {
        return Err("truncated particle container".into());
    }
    let (bytes, rest) = cursor.split_at(length);
    *cursor = rest;
    Ok(bytes)
}

fn integer(cursor: &mut &[u8]) -> Result<u32, String> {
    Ok(u32::from_le_bytes(take(cursor, 4)?.try_into().unwrap()))
}

fn finite(values: &[f32]) -> bool {
    values.iter().all(|v| v.is_finite())
}
fn range(values: [f32; 2]) -> bool {
    finite(&values) && values[0] <= values[1]
}
fn positive(values: [f32; 2]) -> bool {
    range(values) && values[0] > 0.0
}
fn color(values: [f32; 4]) -> bool {
    finite(&values) && values.iter().all(|v| *v >= 0.0) && values[3] <= 1.0
}

pub fn validate(description: &EffectDescription, texture_count: usize) -> Result<(), String> {
    if description.version != 1 {
        return Err(format!(
            "unsupported particle format version {}",
            description.version
        ));
    }
    if description.id.is_empty() || description.id.len() > 256 {
        return Err("particle id must contain 1..256 bytes".into());
    }
    if !finite(&description.bounds) || description.bounds[2] <= 0.0 || description.bounds[3] <= 0.0
    {
        return Err("bounds must be finite with positive width and height".into());
    }
    if !description.pixels_per_unit.is_finite() || description.pixels_per_unit <= 0.0 {
        return Err("pixels_per_unit must be finite and positive".into());
    }
    if !description.duration.is_finite()
        || description.duration < 0.0
        || description.duration > f32::MAX as f64
    {
        return Err("duration must be finite and nonnegative".into());
    }
    if texture_count == 0 || texture_count > 256 {
        return Err("texture count must be 1..256".into());
    }
    if description.emitters.is_empty() || description.emitters.len() > 256 {
        return Err("emitter count must be 1..256".into());
    }
    let mut names = HashSet::new();
    let mut host_end = 0;
    let mut host_ranges = Vec::new();
    let mut capacity = 0u32;
    for emitter in &description.emitters {
        if emitter.name.is_empty() || !names.insert(emitter.name.as_str()) {
            return Err(format!(
                "emitter {}: name must be nonempty and unique",
                emitter.name
            ));
        }
        validate_emitter(
            emitter,
            texture_count,
            &mut capacity,
            &mut host_ranges,
            &mut host_end,
        )?;
    }
    host_ranges.sort_unstable();
    let mut cursor = 0;
    for (start, end) in host_ranges {
        if start != cursor {
            return Err("host sample ranges must be contiguous and nonoverlapping".into());
        }
        cursor = end;
    }
    if host_end > 3_000_000 {
        return Err("host sample count exceeds capacity limit".into());
    }
    Ok(())
}

fn validate_emitter(
    e: &Emitter,
    texture_count: usize,
    capacity: &mut u32,
    host_ranges: &mut Vec<(u32, u32)>,
    host_end: &mut u32,
) -> Result<(), String> {
    let fail = |message: &str| format!("emitter {}: {message}", e.name);
    if e.texture as usize >= texture_count {
        return Err(fail("texture index out of range"));
    }
    *capacity = capacity
        .checked_add(e.capacity)
        .ok_or_else(|| fail("capacity overflow"))?;
    if e.capacity == 0 || *capacity > MAX_PARTICLES {
        return Err(fail("total capacity must be 1..1000000"));
    }
    if !finite(&e.transform) || !finite(&e.quad_scale) || e.quad_scale.iter().any(|v| *v <= 0.0) {
        return Err(fail("transform and positive quad_scale must be finite"));
    }
    if !e.start_delay.is_finite()
        || e.start_delay < 0.0
        || e.start_delay > f32::MAX as f64
        || !e.cycle.is_finite()
        || e.cycle <= 0.0
        || e.cycle > f32::MAX as f64
    {
        return Err(fail(
            "start_delay must be nonnegative and cycle positive and finite",
        ));
    }
    if !e.explosiveness.is_finite() || !(0.0..=1.0).contains(&e.explosiveness) {
        return Err(fail("explosiveness must be in [0,1]"));
    }
    if !(2..=4096).contains(&e.scale_curve.len())
        || e.scale_curve.iter().any(|v| !v.is_finite() || *v < 0.0)
        || !(2..=4096).contains(&e.color_curve.len())
        || e.color_curve.iter().any(|v| !color(*v))
    {
        return Err(fail(
            "scale/color curves require 2..4096 finite nonnegative samples (alpha <= 1)",
        ));
    }
    if !finite(&e.fade)
        || e.fade[0] < 0.0
        || e.fade[1] > 1.0
        || e.fade[0] > e.fade[1]
        || !finite(&e.stretch)
        || e.stretch[0] < 0.0
        || e.stretch[1] < 0.0
        || e.stretch[2] < 1.0
    {
        return Err(fail("invalid fade or stretch"));
    }
    validate_initializer(e, host_ranges, host_end)
}

fn validate_initializer(
    e: &Emitter,
    host_ranges: &mut Vec<(u32, u32)>,
    host_end: &mut u32,
) -> Result<(), String> {
    let fail = |message: &str| format!("emitter {}: {message}", e.name);
    match &e.initializer {
        Initializer::Standard {
            shape,
            direction,
            spread,
            speed,
            lifetime,
            gravity,
            linear_accel,
            angle,
            angular_velocity,
            scale,
            texture_size,
            color: tint,
        } => {
            if !finite(direction)
                || direction[0].hypot(direction[1]) <= f32::EPSILON
                || !spread.is_finite()
                || *spread < 0.0
                || *spread > std::f32::consts::PI
                || !range(*speed)
                || speed[0] < 0.0
                || !positive(*lifetime)
                || !finite(gravity)
                || !range(*linear_accel)
                || linear_accel[0] < 0.0
                || !range(*angle)
                || !range(*angular_velocity)
                || !range(*scale)
                || scale[0] < 0.0
                || !finite(texture_size)
                || texture_size.iter().any(|v| *v <= 0.0)
                || !color(*tint)
            {
                return Err(fail("invalid standard initializer range/vector/color"));
            }
            if gravity != &[0.0, 0.0] && linear_accel != &[0.0, 0.0] {
                return Err(fail(
                    "unsupported dynamic directional acceleration with gravity",
                ));
            }
            match shape {
                SpawnShape::Point => {}
                SpawnShape::Box { extents }
                    if finite(extents) && extents.iter().all(|v| *v >= 0.0) => {}
                SpawnShape::Sphere { radius, .. } if radius.is_finite() && *radius >= 0.0 => {}
                _ => return Err(fail("invalid spawn shape")),
            }
        }
        Initializer::HostFragments {
            sample_offset,
            center,
            radius,
            speed,
            size,
            lifetime,
            gravity,
            angular_velocity,
        } => {
            if !e.one_shot || e.explosiveness != 1.0 {
                return Err(fail(
                    "host fragments require one-shot simultaneous emission",
                ));
            }
            if !finite(center)
                || !radius.is_finite()
                || *radius < 0.0
                || !range(*speed)
                || speed[0] < 0.0
                || !positive(*size)
                || !lifetime.is_finite()
                || *lifetime <= 0.0
                || !finite(gravity)
                || !range(*angular_velocity)
            {
                return Err(fail("invalid host fragment initializer"));
            }
            let end = sample_offset
                .checked_add(e.capacity * 3)
                .ok_or_else(|| fail("host sample offset overflow"))?;
            host_ranges.push((*sample_offset, end));
            *host_end = (*host_end).max(end);
        }
        Initializer::SeededPreset {
            preset,
            color: tint,
        } => {
            if !color(*tint) {
                return Err(fail("invalid preset color"));
            }
            if matches!(preset, SeededPreset::Spray)
                && (!e.one_shot || e.capacity != 21 || e.explosiveness != 1.0)
            {
                return Err(fail("spray requires 21 simultaneous one-shot slots"));
            }
        }
    }
    Ok(())
}
