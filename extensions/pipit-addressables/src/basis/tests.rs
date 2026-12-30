use super::{TranscodedFormat::*, *};

#[test]
fn transfer_function_and_block_geometry() {
    let caps = SupportedFormats {
        bc7_srgb: true,
        astc4x4_unorm: true,
        ..Default::default()
    };
    assert_eq!(caps.select(true), Bc7Srgb);
    assert_eq!(caps.select(false), Astc4x4Unorm);
    assert_eq!(
        SupportedFormats {
            bc7_unorm: true,
            ..caps
        }
        .select(false),
        Bc7Unorm
    );
    assert_eq!(SupportedFormats::default().select(false), Rgba8Unorm);
    for format in [Bc7Unorm, Astc4x4Srgb] {
        assert_eq!(format.block_dimensions(), (4, 4));
        assert_eq!(format.row_stride(37), Some(160));
        assert_eq!(format.byte_size(37, 29), Some(1280));
        assert_eq!(format.byte_size(u32::MAX, u32::MAX), None);
    }
    assert_eq!(Rgba8Unorm.byte_size(u32::MAX, u32::MAX), None);
}

#[test]
fn key_keeps_all_cache_dimensions() {
    let key = TranscodeKey {
        asset: "page",
        revision: 3,
        format: Bc7Srgb,
        mip: 0,
    };
    assert_ne!(
        key,
        TranscodeKey {
            asset: "other",
            ..key
        }
    );
    assert_ne!(key, TranscodeKey { revision: 4, ..key });
    assert_ne!(
        key,
        TranscodeKey {
            format: Bc7Unorm,
            ..key
        }
    );
    assert_ne!(key, TranscodeKey { mip: 1, ..key });
}

#[cfg(feature = "build")]
mod roundtrip {
    use super::*;
    use crate::{
        decoder::DecoderRegistry,
        images::{ImageEncoding, ImageRule},
        store::AssetStore,
    };

    fn encode(w: u32, h: u32) -> (Vec<u8>, Vec<u8>) {
        let source = image::RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([210, (70 + y) as u8, 118, (16 + 224 * x / w) as u8])
        });
        let mut png = io::Cursor::new(Vec::new());
        source.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let rule = ImageRule {
            format: Some(ImageEncoding::Basis),
            ..Default::default()
        };
        (
            rule.encode(png.get_ref()).unwrap().unwrap(),
            source.into_raw(),
        )
    }

    #[test]
    fn gradient_pages_keep_straight_alpha_and_logical_extents() {
        for (w, h) in [(37, 29), (64, 48), (1, 3), (130, 66)] {
            let (data, pixels) = encode(w, h);
            let blocks = (w.div_ceil(4) * h.div_ceil(4) * 16) as usize;
            assert_eq!(data.len(), HEADER + SLICE + blocks);
            for (bc7_srgb, astc4x4_srgb, expected) in [
                (true, true, Bc7Srgb),
                (false, true, Astc4x4Srgb),
                (false, false, Rgba8Srgb),
            ] {
                let supported = SupportedFormats {
                    bc7_srgb,
                    astc4x4_srgb,
                    ..Default::default()
                };
                let page = BasisDecoder { supported, mip: 0 }.transcode(&data).unwrap();
                assert_eq!(
                    (page.width, page.height, page.mip, page.levels),
                    (w, h, 0, 1)
                );
                assert_eq!(page.format, expected);
                if expected == Rgba8Srgb {
                    assert_eq!(page.bytes.len(), pixels.len());
                    let max = page
                        .bytes
                        .iter()
                        .zip(&pixels)
                        .map(|(a, b)| a.abs_diff(*b))
                        .max();
                    assert!(max.unwrap() <= 12, "{w}x{h}: {max:?}");
                } else {
                    assert_eq!(page.bytes.len(), blocks);
                    assert!(page.bytes.iter().any(|&byte| byte != 0));
                }
            }
        }
    }

    #[test]
    fn bad_input_never_enters_store() {
        let (data, _) = encode(37, 29);
        let decoder = BasisDecoder::default();
        assert!(BasisDecoder { mip: 1, ..decoder }.transcode(&data).is_err());
        for n in [0, 2, HEADER, HEADER + SLICE, data.len() - 1] {
            assert!(decoder.transcode(&data[..n]).is_err());
        }
        let mut registry = DecoderRegistry::new();
        registry.register("basis", decoder);
        let mut store = AssetStore::new();
        for (at, byte) in [
            (0, 0),
            (4, 0),
            (14, 255),
            (20, 0),
            (65, 255),
            (HEADER + 5, 0),
            (HEADER + 8, 255),
            (HEADER + 9, 0),
            (HEADER + 13, 255),
            (HEADER + 17, 1),
        ] {
            let mut bad = data.clone();
            bad[at] = byte;
            assert!(
                registry
                    .decode_into(&mut store, "page", "basis", &bad)
                    .is_err()
            );
        }
        let mut bad = data.clone();
        bad[8..12].fill(255);
        assert!(decoder.transcode(&bad).is_err());
        let mut corrupt = data.clone();
        *corrupt.last_mut().unwrap() ^= 1;
        assert!(decoder.transcode(&corrupt).is_err());
        assert!(store.by_address("page").is_none());
        let id = registry
            .decode_into(&mut store, "page", "basis", &data)
            .unwrap();
        assert_eq!(store.get(id).unwrap().width, 37);
    }
}
