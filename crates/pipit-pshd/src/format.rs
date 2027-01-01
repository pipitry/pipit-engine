use crate::{Binding, CROSS_ENTRY, Format, Kind, Layout, MAX_BINDINGS, Payload, Stage, payload};

pub const MAGIC: &[u8; 8] = b"PIPSHD01";
pub const MAGIC_V2: &[u8; 8] = b"PIPSHD02";
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_ENTRY: usize = 255;
const RECORD: usize = 12;

#[derive(Debug)]
pub struct Shader<'a> {
    entry: &'a str,
    layout: Layout,
    payloads: Vec<Payload<'a>>,
}

// FNV-1a for accidental corruption only, not authentication.
fn checksum(data: &[u8]) -> u32 {
    data.iter().fold(0x811c9dc5, |sum, &byte| {
        (sum ^ u32::from(byte)).wrapping_mul(0x01000193)
    })
}

fn word(data: &mut &[u8]) -> Result<u32, &'static str> {
    let (n, rest) = data.split_first_chunk().ok_or("truncated word")?;
    *data = rest;
    Ok(u32::from_le_bytes(*n))
}

fn padded<'a>(data: &mut &'a [u8], len: usize) -> Result<&'a [u8], &'static str> {
    let bytes = data.split_off(..len).ok_or("section out of bounds")?;
    let padding = data
        .split_off(..(4 - len % 4) % 4)
        .ok_or("truncated padding")?;
    if padding.iter().any(|&b| b != 0) {
        return Err("nonzero padding");
    }
    Ok(bytes)
}

impl<'a> Shader<'a> {
    /// Fully validate the envelope before exposing any borrowed code. This
    /// is not a substitute for offline reflection or a driver validator.
    pub fn from_bytes(bytes: &'a [u8]) -> Result<Self, &'static str> {
        if bytes.len() > MAX_BYTES {
            return Err("shader package too large");
        }
        let (body, sum) = bytes.split_last_chunk::<4>().ok_or("truncated package")?;
        let (mut data, max_formats) = if let Some(data) = body.strip_prefix(MAGIC) {
            (data, 3)
        } else if let Some(data) = body.strip_prefix(MAGIC_V2) {
            (data, 4)
        } else {
            return Err("unknown shader magic/version");
        };
        let stage = match word(&mut data)? {
            1 => Stage::Vertex,
            2 => Stage::Fragment,
            3 => Stage::Compute,
            _ => return Err("unknown shader stage"),
        };
        let workgroup = [word(&mut data)?, word(&mut data)?, word(&mut data)?];
        let name_len = word(&mut data)? as usize;
        let count = word(&mut data)? as usize;
        let variants = word(&mut data)? as usize;
        if !(1..=MAX_ENTRY).contains(&name_len)
            || count > MAX_BINDINGS
            || !(1..=max_formats).contains(&variants)
        {
            return Err("invalid entry length or table count");
        }
        let name = padded(&mut data, name_len)?;
        if name[0].is_ascii_digit() || !name.iter().all(|&c| c == b'_' || c.is_ascii_alphanumeric())
        {
            return Err("invalid shader entry");
        }
        let entry = str::from_utf8(name).map_err(|_| "invalid entry encoding")?;
        let mut bindings = Vec::with_capacity(count);
        for _ in 0..count {
            let kind = match word(&mut data)? {
                1 => Kind::Sampler,
                2 => Kind::ReadTexture,
                3 => Kind::ReadBuffer,
                4 => Kind::WriteTexture,
                5 => Kind::WriteBuffer,
                6 => Kind::Uniform,
                _ => return Err("unknown resource kind"),
            };
            bindings.push(Binding {
                kind,
                slot: word(&mut data)?,
                bytes: word(&mut data)?,
            });
        }
        let layout = Layout::new(stage, workgroup, bindings)?;
        let mut table = data
            .split_off(..RECORD * variants)
            .ok_or("truncated payload table")?;
        let mut payloads: Vec<Payload> = Vec::with_capacity(variants);
        while !table.is_empty() {
            let format = match word(&mut table)? {
                1 => Format::SpirV,
                2 => Format::Msl,
                3 => Format::Dxil,
                4 if max_formats == 4 => Format::Wgsl,
                _ => return Err("unknown payload format"),
            };
            if payloads.last().is_some_and(|p| p.format >= format) {
                return Err("duplicate or unordered payload");
            }
            // Require exact adjacency. No attacker-controlled offset + size
            // arithmetic, alias of metadata, overlap, hole or hidden suffix.
            if word(&mut table)? as usize != body.len() - data.len() {
                return Err("non-contiguous payload offset");
            }
            let code = padded(&mut data, word(&mut table)? as usize)?;
            let native = if format == Format::SpirV {
                entry
            } else {
                CROSS_ENTRY
            };
            payload::validate(format, stage, native, code)?;
            payloads.push(Payload {
                format,
                entry: native,
                code,
            });
        }
        if max_formats == 4 && !payloads.iter().any(|p| p.format == Format::Wgsl) {
            return Err("missing WGSL in PIPSHD02");
        }
        if !data.is_empty() || checksum(body) != u32::from_le_bytes(*sum) {
            return Err("trailing bytes or checksum mismatch");
        }
        Ok(Self {
            entry,
            layout,
            payloads,
        })
    }

    pub fn entry(&self) -> &'a str {
        self.entry
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn payloads(&self) -> &[Payload<'a>] {
        &self.payloads
    }

    /// Check the pipeline's independent ABI before negotiating in caller order.
    pub fn select(
        &self,
        entry: &str,
        layout: &Layout,
        preferred: &[Format],
    ) -> Result<Payload<'a>, &'static str> {
        if entry != self.entry || layout != &self.layout {
            return Err("shader entry, stage or resource ABI mismatch");
        }
        preferred
            .iter()
            .find_map(|&f| self.payloads.iter().find(|p| p.format == f).copied())
            .ok_or("no compatible shader format")
    }
}

/// The offline writer shares the reader's invariants. No compiler is linked.
#[cfg(any(test, feature = "encode"))]
pub fn encode(
    entry: &str,
    layout: &Layout,
    variants: &[(Format, &[u8])],
) -> Result<Vec<u8>, &'static str> {
    if entry.len() > MAX_ENTRY || !(1..=4).contains(&variants.len()) {
        return Err("invalid entry or payload count");
    }
    let magic = if variants.iter().any(|v| v.0 == Format::Wgsl) {
        MAGIC_V2
    } else {
        MAGIC
    };
    let mut out = magic.to_vec();
    out.extend((layout.stage as u32).to_le_bytes());
    for n in layout.workgroup {
        out.extend(n.to_le_bytes());
    }
    for n in [entry.len(), layout.bindings.len(), variants.len()] {
        out.extend((n as u32).to_le_bytes());
    }
    out.extend(entry.as_bytes());
    out.resize(out.len().next_multiple_of(4), 0);
    for b in &layout.bindings {
        for n in [b.kind as u32, b.slot, b.bytes] {
            out.extend(n.to_le_bytes());
        }
    }
    let mut sorted = variants.to_vec();
    sorted.sort_unstable_by_key(|v| v.0);
    let mut offset = out.len() + RECORD * sorted.len();
    for &(format, code) in &sorted {
        if code.len() > MAX_BYTES - offset {
            return Err("payload too large");
        }
        for n in [format as u32, offset as u32, code.len() as u32] {
            out.extend(n.to_le_bytes());
        }
        offset += code.len().next_multiple_of(4);
    }
    for (_, code) in sorted {
        out.extend(code);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out.extend(checksum(&out).to_le_bytes());
    Shader::from_bytes(&out)?;
    Ok(out)
}
