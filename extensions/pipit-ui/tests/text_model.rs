use pipit_ui::text::{Bitmap, Error, GlyphAtlas, Metrics, Rect, layout};

fn put(
    atlas: &mut GlyphAtlas,
    ch: char,
    w: u32,
    h: u32,
    data: &[u8],
) -> Result<Option<Rect>, Error> {
    let mut pins = atlas.begin_frame();
    pins.pin(ch, true, 255);
    pins.finish_pinning().ensure_glyph(ch, || {
        Ok(Bitmap {
            width: w,
            height: h,
            pixels: data,
        })
    })
}

fn sync_mirror(atlas: &mut GlyphAtlas, width: usize, mirror: &mut [u8]) -> usize {
    let mut bytes = 0;
    if let Some(upload) = atlas.take_dirty_uploads() {
        let r = upload.rect();
        for (i, row) in upload.rows().enumerate() {
            let start = (i + r.y as usize) * width + r.x as usize;
            mirror[start..start + row.len()].copy_from_slice(row);
            bytes += row.len();
        }
        assert_eq!(bytes, (r.width * r.height) as usize);
    }
    assert_eq!(mirror, atlas.pixels());
    assert!(atlas.take_dirty_uploads().is_none());
    bytes
}

#[test]
fn clipped_transparent_and_inkless_glyphs_take_no_space() {
    let mut atlas = GlyphAtlas::new(4, 4).unwrap();
    let mut pins = atlas.begin_frame();
    pins.pin('a', false, 255);
    pins.pin('b', true, 0);
    let mut frame = pins.finish_pinning();
    for ch in ['a', 'b', 'c'] {
        assert_eq!(frame.ensure_glyph(ch, || unreachable!()), Ok(None));
    }
    frame.end_frame();
    for (w, h) in [(0, 0), (0, 1), (1, 0)] {
        assert_eq!(put(&mut atlas, ' ', w, h, &[]), Ok(None));
    }
    assert_eq!(put(&mut atlas, ' ', 2, 2, &[0; 4]), Ok(None));
    assert!(atlas.is_empty());
    assert!(atlas.take_dirty_uploads().is_none());
}

#[test]
fn mixed_size_lru_keeps_later_pins_and_clears_reused_gutters() {
    use pipit_ui::text::GlyphKey;
    let [small, large, next] = [12, 90, 16].map(|px| GlyphKey { px, ..'A'.into() });
    let mut a = GlyphAtlas::new(8, 4).unwrap();
    put(&mut a, 'X', 8, 4, &[255; 32]).unwrap();
    a.take_dirty_uploads();
    let stamp = || {
        Ok(Bitmap {
            width: 2,
            height: 2,
            pixels: &[64; 4],
        })
    };
    let mut pins = a.begin_frame();
    pins.pin_key(small, true, 255);
    pins.pin_key(large, true, 255);
    let mut f = pins.finish_pinning();
    let kept = f.ensure_key(small, stamp).unwrap();
    let slot = f.ensure_key(large, stamp).unwrap();
    for (i, row) in a.take_dirty_uploads().unwrap().rows().enumerate() {
        if i == 0 || i == 3 {
            assert_eq!(row, [0; 8]);
        } else {
            assert_eq!(row, [0, 64, 64, 0, 0, 64, 64, 0]);
        }
    }
    let mut pins = a.begin_frame();
    pins.pin_key(next, true, 255);
    pins.pin_key(small, true, 255);
    let mut f = pins.finish_pinning();
    assert_eq!(f.ensure_key(next, stamp).unwrap(), slot);
    assert_eq!(f.ensure_key(small, || unreachable!()).unwrap(), kept);
    assert_eq!(a.get_key(large), None);
    assert_eq!(Some(a.take_dirty_uploads().unwrap().rect()), slot);
    assert!(a.take_dirty_uploads().is_none());
}

#[test]
fn invalid_inputs_are_atomic() {
    for (w, h) in [
        (0, 1),
        (1, 0),
        (16384, 4097),
        (16385, 1),
        (u32::MAX, u32::MAX),
    ] {
        assert!(matches!(GlyphAtlas::new(w, h), Err(Error::InvalidSize)));
    }
    let mut a = GlyphAtlas::new(2, 2).unwrap();
    let valid = put(&mut a, 'A', 2, 2, &[1; 4]).unwrap();
    a.take_dirty_uploads();
    assert_eq!(put(&mut a, 'B', u32::MAX, 2, &[]), Err(Error::InvalidSize));
    for (w, h) in [(2, 2), (1, 1), (0, 0)] {
        assert_eq!(put(&mut a, 'B', w, h, &[2; 3]), Err(Error::InvalidBitmap));
    }
    assert_eq!(a.get('A'), valid);
    assert_eq!(a.pixels(), &[1; 4]);
    assert!(a.take_dirty_uploads().is_none());
}

#[test]
fn minimal_union_across_shelves_and_unconsumed_frames() {
    let mut a = GlyphAtlas::new(6, 4).unwrap();
    put(&mut a, 'a', 3, 2, &[1; 6]).unwrap();
    a.take_dirty_uploads();
    put(&mut a, 'b', 2, 1, &[2; 2]).unwrap();
    put(&mut a, 'c', 1, 2, &[3; 2]).unwrap();
    let upload = a.take_dirty_uploads().unwrap();
    assert_eq!(
        upload.rect(),
        Rect {
            x: 3,
            y: 0,
            width: 3,
            height: 2
        }
    );
    assert_eq!(upload.rows().collect::<Vec<_>>(), [[2, 2, 3], [0, 0, 3]]);
    put(&mut a, 'd', 6, 2, &[4; 12]).unwrap();
    assert_eq!(a.take_dirty_uploads().unwrap().rect().y, 2);
    let full = put(&mut a, 'e', 6, 4, &[5; 24]).unwrap().unwrap();
    assert_eq!(a.len(), 1);
    assert_eq!(a.take_dirty_uploads().unwrap().rect(), full);
    assert_eq!(a.pixels(), &[5; 24]);
}

// All four-frame traces of three keys in two slots. Reference: oldest first,
// no shelf logic. Fill in reverse order, including overcommitted frames.
#[test]
fn exhaustive_two_slot_lru() {
    const KEYS: [char; 3] = ['a', 'b', 'c'];
    for mut trace in 0..8usize.pow(4) {
        let mut a = GlyphAtlas::new(2, 1).unwrap();
        let mut lru = Vec::new();
        let mut mirror = [0; 2];
        for _ in 0..4 {
            let mask = trace % 8;
            trace /= 8;
            let visible = |ch: char| mask & (1 << (ch as usize - 'a' as usize)) != 0;
            let mut pins = a.begin_frame();
            for ch in KEYS {
                pins.pin(ch, visible(ch), 1);
                if visible(ch) && lru.contains(&ch) {
                    lru.retain(|&c| c != ch);
                    lru.push(ch);
                }
            }
            let mut frame = pins.finish_pinning();
            let mut writes = 0;
            for ch in KEYS.into_iter().rev() {
                let data = [ch as u8];
                let result = frame.ensure_glyph(ch, || {
                    Ok(Bitmap {
                        width: 1,
                        height: 1,
                        pixels: &data,
                    })
                });
                if !visible(ch) {
                    assert_eq!(result, Ok(None));
                    continue;
                }
                if !lru.contains(&ch) {
                    if lru.len() == 2 {
                        let Some(i) = lru.iter().position(|&key| !visible(key)) else {
                            assert_eq!(result, Err(Error::Full));
                            continue;
                        };
                        lru.remove(i);
                    }
                    lru.push(ch);
                    writes += 1;
                }
                assert!(result.unwrap().is_some());
            }
            frame.end_frame();
            assert_eq!(a.len(), lru.len());
            for &ch in &lru {
                assert_eq!(a.pixels()[a.get(ch).unwrap().x as usize], ch as u8);
            }
            assert_eq!(sync_mirror(&mut a, 2, &mut mirror), writes);
        }
    }
}

#[test]
fn variable_shelf_pressure_and_partial_upload_replay() {
    let mut a = GlyphAtlas::new(13, 11).unwrap();
    let mut mirror = [0; 143];
    let mut state = 17u32;
    for _ in 0..4096 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let start = (state >> 16) as u8 % 61 + 1;
        let mut pins = a.begin_frame();
        for key in start..start + 5 {
            pins.pin(char::from(key), true, 255);
        }
        let mut f = pins.finish_pinning();
        let mut locked = Vec::new();
        for key in start..start + 5 {
            let width = u32::from(key % 9 + 1);
            let height = u32::from(key % 7 + 1);
            let data = [key; 63];
            match f.ensure_glyph(key.into(), || {
                Ok(Bitmap {
                    width,
                    height,
                    pixels: &data[..(width * height) as usize],
                })
            }) {
                Ok(Some(r)) => locked.push((char::from(key), r)),
                Err(Error::Full) => (),
                other => panic!("unexpected {other:?}"),
            }
        }
        f.end_frame();
        for (ch, r) in locked {
            assert_eq!(a.get(ch), Some(r));
        }
        for key in 1..=65u8 {
            if let Some(r) = a.get(key.into()) {
                assert!(r.x + r.width <= 13 && r.y + r.height <= 11);
                for y in r.y..r.y + r.height {
                    for x in r.x..r.x + r.width {
                        assert_eq!(a.pixels()[(13 * y + x) as usize], key);
                    }
                }
            }
        }
        sync_mirror(&mut a, 13, &mut mirror);
    }
}

#[test]
fn thousand_rows_four_visible_round_trip() {
    let rows: Vec<_> = (0..1000)
        .map(|i| char::from_u32(0x4e00 + i).unwrap())
        .collect();
    let mut atlas = GlyphAtlas::new(4, 4).unwrap();
    let mut mirror = [0; 16];
    let mut initial = [0; 16];
    for (step, top) in (0..=996).chain((0..996).rev()).enumerate() {
        let mut pins = atlas.begin_frame();
        for (i, &ch) in rows.iter().enumerate() {
            pins.pin(ch, (top..top + 4).contains(&i), 255);
        }
        let mut frame = pins.finish_pinning();
        let mut misses = 0;
        let mut placed = Vec::new();
        for &ch in rows[top..top + 4].iter().rev() {
            let data = (ch as u32).to_le_bytes();
            let r = frame
                .ensure_glyph(ch, || {
                    misses += 1;
                    Ok(Bitmap {
                        width: 2,
                        height: 2,
                        pixels: &data,
                    })
                })
                .unwrap()
                .unwrap();
            placed.push((ch, r));
        }
        frame.end_frame();
        assert_eq!(atlas.len(), 4);
        assert_eq!(misses, if step == 0 { 4 } else { 1 });
        assert_eq!(sync_mirror(&mut atlas, 4, &mut mirror), misses * 4);
        for (ch, r) in placed {
            assert_eq!(atlas.get(ch), Some(r));
            let i = (r.y * 4 + r.x) as usize;
            assert_eq!(
                [mirror[i], mirror[i + 1], mirror[i + 4], mirror[i + 5]],
                (ch as u32).to_le_bytes()
            );
        }
        if step == 0 {
            initial = mirror;
        }
    }
    assert_eq!(initial, mirror);
}

#[test]
fn every_digit_change_overwrites_the_only_free_slot() {
    let mut a = GlyphAtlas::new(128, 128).unwrap();
    put(&mut a, 'X', 128, 112, &[1; 128 * 112]).unwrap();
    put(&mut a, 'Y', 120, 16, &[2; 120 * 16]).unwrap();
    let mut mirror = [0; 128 * 128];
    sync_mirror(&mut a, 128, &mut mirror);
    let mut bytes = 0;
    for digit in ('0'..='9').cycle().take(1000) {
        let mut pins = a.begin_frame();
        for ch in [digit, 'X', 'Y'] {
            pins.pin(ch, true, 255);
        }
        let data = [digit as u8; 128];
        let mut frame = pins.finish_pinning();
        let r = frame
            .ensure_glyph(digit, || {
                Ok(Bitmap {
                    width: 8,
                    height: 16,
                    pixels: &data,
                })
            })
            .unwrap()
            .unwrap();
        assert_eq!((r.x, r.y), (120, 112));
        assert_eq!(frame.end_frame().len(), 3);
        bytes += sync_mirror(&mut a, 128, &mut mirror);
    }
    assert_eq!(bytes, 1000 * 128);
    eprintln!(
        "1000 forced digit writes: {bytes} R8 bytes vs {}",
        1000 * mirror.len()
    );
}

#[test]
fn mixed_wrap_empty_and_overflow() {
    let mut out = Vec::new();
    let advance = |ch: char| Ok(if ch.is_ascii() { 4 } else { 8 });
    assert_eq!(
        layout("A中B\r\n文\n", 10, 7, 12, advance, &mut out),
        Ok(Metrics {
            width: 12,
            height: 40,
            baseline: 7
        })
    );
    assert_eq!(
        out.iter().map(|p| (p.x, p.baseline)).collect::<Vec<_>>(),
        [(0, 7), (4, 7), (0, 17), (0, 27)]
    );
    assert_eq!(
        layout("", 10, 7, 0, advance, &mut out),
        Ok(Metrics::default())
    );
    assert!(out.is_empty());
    assert_eq!(layout("宽", 10, 7, 1, advance, &mut out).unwrap().width, 8);
    assert_eq!(
        layout("\n", u32::MAX, 1, 0, advance, &mut out),
        Err(Error::InvalidSize)
    );
    assert_eq!(
        layout("ab", 1, 1, 0, |_| Ok(u32::MAX), &mut out),
        Err(Error::InvalidSize)
    );
}
