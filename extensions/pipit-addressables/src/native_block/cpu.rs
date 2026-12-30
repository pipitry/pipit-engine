//! CPU-only inspection of desktop packs. Never used to negotiate GPU formats.
#![forbid(unsafe_code)]
use super::{Format, Header, MAX_ASSET_SIZE, invalid, io};

/// Expand straight, encoded pixels for desktop inspectors. Mobile GPU blocks
/// are deliberately not a portable CPU format; use rgba8 for CPU-only packs.
pub fn rgba(mut bytes: Vec<u8>) -> io::Result<(u32, u32, Vec<u8>)> {
    let Header {
        width,
        height,
        format,
        ..
    } = Header::take(&mut bytes)?;
    match format {
        Format::Rgba8Unorm | Format::Rgba8Srgb => return Ok((width, height, bytes)),
        Format::Astc4x4Srgb | Format::Astc4x4Unorm => {
            return Err(invalid("CPU inspection requires a desktop or rgba8 pack"));
        }
        _ => (),
    }
    let len = Format::Rgba8Unorm
        .byte_size(width, height)
        .filter(|&n| n as u64 <= MAX_ASSET_SIZE)
        .ok_or_else(|| invalid("PTEX readback too large"))?;
    let mut out = vec![0; len];
    let stride = width.div_ceil(4) as usize;
    for (i, &block) in bytes.as_chunks::<16>().0.iter().enumerate() {
        let texels = bc7(u128::from_le_bytes(block))?;
        let (x, y) = (i % stride * 4, i / stride * 4);
        for (j, pixel) in texels.iter().enumerate() {
            let (x, y) = (x + j % 4, y + j / 4);
            if x < width as usize && y < height as usize {
                let start = 4 * (y * width as usize + x);
                out[start..start + 4].copy_from_slice(pixel);
            }
        }
    }
    Ok((width, height, out))
}

fn weights(bits: usize) -> &'static [u16] {
    match bits {
        2 => &[0, 21, 43, 64],
        3 => &[0, 9, 18, 27, 37, 46, 55, 64],
        _ => &[0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64],
    }
}

fn bc7(mut bits: u128) -> io::Result<[[u8; 4]; 16]> {
    let mode = bits.trailing_zeros() as usize;
    if mode >= 8 {
        return Err(invalid("reserved BC7 mode"));
    }
    bits >>= mode + 1;
    let mut read = |n: usize| {
        let v = bits & ((1 << n) - 1);
        bits >>= n;
        v as usize
    };
    let subsets = [3, 2, 3, 2, 1, 1, 1, 2][mode];
    let part = read([4, 6, 6, 6, 0, 0, 0, 6][mode]);
    let (mask, anchors) = match subsets {
        2 => (TWO[part], [0, SECOND[part], 16]),
        3 => (THREE[part], [0, FIRST_THREE[part], LAST_THREE[part]]),
        _ => (0, [0, 16, 16]),
    };
    let rotation = if matches!(mode, 4 | 5) { read(2) } else { 0 };
    let swap = mode == 4 && read(1) != 0;
    let rgb = [4, 6, 5, 7, 5, 7, 7, 5][mode];
    let alpha = [0, 0, 0, 0, 6, 8, 7, 5][mode];
    let widths = [rgb, rgb, rgb, alpha];
    let mut ends = [[0usize; 4]; 6];
    for (channel, n) in widths.into_iter().enumerate() {
        for e in &mut ends[..2 * subsets] {
            e[channel] = read(n);
        }
    }
    let pbits = usize::from(matches!(mode, 0 | 1 | 3 | 6 | 7));
    let mut p = 0;
    for (i, e) in ends[..2 * subsets].iter_mut().enumerate() {
        if mode != 1 || i % 2 == 0 {
            p = read(pbits);
        }
        for (v, n) in e.iter_mut().zip(widths) {
            if n == 0 {
                *v = 255;
                continue;
            }
            let count = n + pbits;
            let aligned = ((*v << pbits) | p) << (8 - count);
            *v = aligned | (aligned >> count);
        }
    }
    let mut indices = [[0; 16]; 2];
    for (stream, count) in [
        [3, 3, 2, 2, 2, 2, 4, 2][mode],
        [0, 0, 0, 0, 3, 2, 0, 0][mode],
    ]
    .into_iter()
    .enumerate()
    {
        if count == 0 {
            indices[1] = indices[0];
            break;
        }
        for (j, w) in indices[stream].iter_mut().enumerate() {
            *w = weights(count)[read(count - usize::from(anchors.contains(&j)))] as usize;
        }
    }
    let mut result = [[0; 4]; 16];
    for (j, pixel) in result.iter_mut().enumerate() {
        let pair = ((mask >> (2 * j)) & 3) as usize * 2;
        for (ch, value) in pixel.iter_mut().enumerate() {
            let w = indices[usize::from((ch == 3) ^ swap)][j];
            *value = ((ends[pair][ch] * (64 - w) + ends[pair + 1][ch] * w + 32) >> 6) as u8;
        }
        if rotation != 0 {
            pixel.swap(rotation - 1, 3);
        }
    }
    Ok(result)
}

// BPTC standard partition and fix-up indices (ARB_texture_compression_bptc),
// packed in raster order, two bits per texel. Subset zero always anchors at 0.
const TWO: [u32; 64] = [
    0x50505050, 0x40404040, 0x54545454, 0x54505040, 0x50404000, 0x55545450, 0x55545040, 0x54504000,
    0x50400000, 0x55555450, 0x55544000, 0x54400000, 0x55555440, 0x55550000, 0x55555500, 0x55000000,
    0x55150100, 0x00004054, 0x15010000, 0x00405054, 0x00004050, 0x15050100, 0x05010000, 0x40505054,
    0x00404050, 0x05010100, 0x14141414, 0x05141450, 0x01155440, 0x00555500, 0x15014054, 0x05414150,
    0x44444444, 0x55005500, 0x11441144, 0x05055050, 0x05500550, 0x11114444, 0x41144114, 0x44111144,
    0x15055054, 0x01055040, 0x05041050, 0x05455150, 0x14414114, 0x50050550, 0x41411414, 0x00141400,
    0x00041504, 0x00105410, 0x10541000, 0x04150400, 0x50410514, 0x41051450, 0x05415014, 0x14054150,
    0x41050514, 0x41505014, 0x40011554, 0x54150140, 0x50505500, 0x00555050, 0x15151010, 0x54540404,
];
const THREE: [u32; 64] = [
    0xaa685050, 0x6a5a5040, 0x5a5a4200, 0x5450a0a8, 0xa5a50000, 0xa0a05050, 0x5555a0a0, 0x5a5a5050,
    0xaa550000, 0xaa555500, 0xaaaa5500, 0x90909090, 0x94949494, 0xa4a4a4a4, 0xa9a59450, 0x2a0a4250,
    0xa5945040, 0x0a425054, 0xa5a5a500, 0x55a0a0a0, 0xa8a85454, 0x6a6a4040, 0xa4a45000, 0x1a1a0500,
    0x0050a4a4, 0xaaa59090, 0x14696914, 0x69691400, 0xa08585a0, 0xaa821414, 0x50a4a450, 0x6a5a0200,
    0xa9a58000, 0x5090a0a8, 0xa8a09050, 0x24242424, 0x00aa5500, 0x24924924, 0x24499224, 0x50a50a50,
    0x500aa550, 0xaaaa4444, 0x66660000, 0xa5a0a5a0, 0x50a050a0, 0x69286928, 0x44aaaa44, 0x66666600,
    0xaa444444, 0x54a854a8, 0x95809580, 0x96969600, 0xa85454a8, 0x80959580, 0xaa141414, 0x96960000,
    0xaaaa1414, 0xa05050a0, 0xa0a5a5a0, 0x96000000, 0x40804080, 0xa9a8a9a8, 0xaaaaaa44, 0x2a4a5254,
];
const SECOND: [usize; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8,
    2, 2, 8, 8, 2, 2, 15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2,
    2, 15, 15, 15, 15, 15, 2, 2, 15,
];
const FIRST_THREE: [usize; 64] = [
    3, 3, 15, 15, 8, 3, 15, 15, 8, 8, 6, 6, 6, 5, 3, 3, 3, 3, 8, 15, 3, 3, 6, 10, 5, 8, 8, 6, 8, 5,
    15, 15, 8, 15, 3, 5, 6, 10, 8, 15, 15, 3, 15, 5, 15, 15, 15, 15, 3, 15, 5, 5, 5, 8, 5, 10, 5,
    10, 8, 13, 15, 12, 3, 3,
];
const LAST_THREE: [usize; 64] = [
    15, 8, 8, 3, 15, 15, 3, 8, 15, 15, 15, 15, 15, 15, 15, 8, 15, 8, 15, 3, 15, 8, 15, 8, 3, 15, 6,
    10, 15, 15, 10, 8, 15, 3, 15, 10, 10, 8, 9, 10, 6, 15, 8, 15, 3, 6, 6, 8, 15, 3, 15, 15, 15,
    15, 15, 15, 15, 15, 15, 15, 3, 15, 15, 8,
];
