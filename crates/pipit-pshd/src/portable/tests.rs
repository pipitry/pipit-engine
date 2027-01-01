use super::*;
use crate::{Binding, Stage};
use std::collections::BTreeSet;

#[test]
fn dense_mappings_never_collide() {
    use Kind::*;
    for (stage, read, uniform) in [
        (Stage::Vertex, 0, 1),
        (Stage::Fragment, 2, 3),
        (Stage::Compute, 0, 2),
    ] {
        let compute = stage == Stage::Compute;
        let mut bindings = Vec::new();
        for (kind, count, bytes) in [
            (Sampler, 16, 0),
            (ReadTexture, 8, 0),
            (ReadBuffer, 8, 4),
            (WriteTexture, 8, 0),
            (WriteBuffer, 8, 16),
            (Uniform, 4, 16),
        ] {
            if !compute && matches!(kind, WriteTexture | WriteBuffer) {
                continue;
            }
            bindings.extend((0..count).map(|slot| Binding { kind, slot, bytes }));
        }
        let layout = Layout::new(stage, [u32::from(compute); 3], bindings).unwrap();
        let mut seen = BTreeSet::new();
        for (b, slot, extra) in locations(&layout) {
            let (group, start) = match b.kind {
                Sampler => (read, 0),
                ReadTexture => (read, 16),
                ReadBuffer => (read, 24),
                WriteTexture => (1, 0),
                WriteBuffer => (1, 8),
                Uniform => (uniform, 0),
            };
            assert_eq!((slot.group, slot.binding), (group, start + b.slot));
            assert!(seen.insert(slot));
            if b.kind == Sampler {
                assert_eq!(
                    extra,
                    Some(Slot {
                        group: read,
                        binding: 32 + b.slot
                    })
                );
                assert!(seen.insert(extra.unwrap()));
            } else {
                assert!(extra.is_none());
            }
        }
    }
}

// Small structural fixtures for the def-use pass, independent of slangc.
fn fixture(kind: Kind, format: u32, body: &[(u16, &[u32])]) -> (Vec<u32>, Layout) {
    let storage = kind == Kind::WriteTexture;
    let layout = Layout::new(
        Stage::Compute,
        [1; 3],
        (0..2)
            .map(|slot| Binding {
                kind,
                slot,
                bytes: 0,
            })
            .collect(),
    )
    .unwrap();
    let mut w = vec![0x07230203, 0x10300, 0, 40, 0];
    emit(&mut w, 17, &[1]);
    emit(&mut w, 14, &[0, 1]);
    emit(&mut w, 15, &[5, 2, 0x6e69616d, 0]);
    emit(&mut w, 16, &[2, 17, 1, 1, 1]);
    for id in [10, 11] {
        emit(&mut w, 71, &[id, 34, storage as u32]);
        emit(&mut w, 71, &[id, 33, id - 10]);
    }
    emit(&mut w, 19, &[1]);
    emit(&mut w, 33, &[3, 1]);
    emit(&mut w, 22, &[4, 32]);
    emit(&mut w, 25, &[5, 4, 1, 2, 0, 0, 1 + storage as u32, format]);
    if !storage {
        emit(&mut w, 27, &[6, 5]);
    }
    emit(&mut w, 32, &[7, 0, if storage { 5 } else { 6 }]);
    emit(&mut w, 59, &[7, 10, 0]);
    emit(&mut w, 59, &[7, 11, 0]);
    emit(&mut w, 54, &[1, 2, 0, 3]);
    emit(&mut w, 248, &[8]);
    for (result, id) in [(12, 10), (13, 11), (14, 10)] {
        emit(&mut w, 61, &[if storage { 5 } else { 6 }, result, id]);
    }
    for &(op, args) in body {
        emit(&mut w, op, args);
    }
    emit(&mut w, 253, &[]);
    emit(&mut w, 56, &[]);
    (w, layout)
}

fn bytes(w: &[u32]) -> Vec<u8> {
    w.iter().flat_map(|n| n.to_le_bytes()).collect()
}
fn words(p: &Portable) -> Vec<u32> {
    p.spirv
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
        .collect()
}

#[test]
fn shared_types_multiple_loads_and_image_only() {
    let (w, layout) = fixture(
        Kind::Sampler,
        0,
        &[
            (100, &[5, 15, 12]),
            (100, &[5, 16, 13]),
            (100, &[5, 17, 14]),
        ],
    );
    let out = words(&normalize(&bytes(&w), &layout).unwrap());
    let module = Module::parse(&out).unwrap();
    for (op, count) in [(26, 1), (59, 4), (61, 6), (86, 3), (100, 3)] {
        assert_eq!(module.ops.iter().filter(|i| i.op == op).count(), count);
    }
    let slots = descriptors(&module).unwrap();
    assert_eq!(
        slots.keys().map(|s| s.binding).collect::<Vec<_>>(),
        [0, 1, 32, 33]
    );
}

#[test]
fn combined_argument_to_an_actual_helper_is_rejected() {
    // A void helper taking OpTypeSampledImage. The third load (not the
    // first) of a pair escapes via OpFunctionCall. No external tools needed.
    let (mut w, layout) = fixture(Kind::Sampler, 0, &[(57, &[1, 19, 20, 14])]);
    emit(&mut w, 54, &[1, 20, 0, 21]);
    emit(&mut w, 55, &[6, 22]);
    emit(&mut w, 248, &[23]);
    emit(&mut w, 253, &[]);
    emit(&mut w, 56, &[]);
    let at = w.iter().position(|&word| word == (4 << 16) | 32).unwrap();
    w.splice(at..at, [(4 << 16) | 33, 21, 1, 6]);
    let error = normalize(&bytes(&w), &layout).unwrap_err().to_string();
    assert!(
        error.contains("OpFunctionCall") && error.contains("%14"),
        "{error}"
    );
}

#[test]
fn rejects_resource_escapes_on_any_load_or_pointer() {
    for (op, args) in [
        (57, &[1, 19, 2, 14][..]),
        (57, &[1, 19, 2, 11]),
        (245, &[6, 19, 12, 8, 14, 8]),
        (169, &[6, 19, 4, 13, 12]),
        (83, &[6, 19, 13]),
        (83, &[7, 19, 10]),
        (65, &[7, 19, 11, 4]),
    ] {
        let (w, layout) = fixture(Kind::Sampler, 0, &[(op, args)]);
        let error = normalize(&bytes(&w), &layout).unwrap_err().to_string();
        assert!(error.contains(&format!("opcode {op}:")), "{error}");
    }
}

#[test]
fn access_is_per_variable_not_per_type() {
    for (format, expected) in [(4, ImageFormat::Rgba8), (15, ImageFormat::R8)] {
        let (w, layout) = fixture(
            Kind::WriteTexture,
            format,
            &[(99, &[12, 4, 4]), (99, &[13, 4, 4]), (98, &[4, 16, 14, 4])],
        );
        let out = normalize(&bytes(&w), &layout).unwrap();
        let images: Vec<_> = out
            .storage
            .values()
            .map(|s| (s.format, s.write_only))
            .collect();
        assert_eq!(images, [(expected, false), (expected, true)]);
        let code = words(&out);
        let module = Module::parse(&code).unwrap();
        let marked: Vec<_> = module
            .ops
            .iter()
            .filter(|i| i.op == 71 && i.a[1] == 25)
            .map(|i| i.a[0])
            .collect();
        assert_eq!(marked, [11]);
    }
    for (format, extra) in [
        (0, (99, &[14, 4, 4][..])),
        (4, (83, &[5, 16, 14])),
        (4, (57, &[1, 16, 2, 10])),
    ] {
        let (w, layout) = fixture(
            Kind::WriteTexture,
            format,
            &[(99, &[12, 4, 4]), (99, &[13, 4, 4]), extra],
        );
        assert!(normalize(&bytes(&w), &layout).is_err());
    }
}

#[test]
fn a_read_without_a_store_still_preserves_read_write_access() {
    let (w, layout) = fixture(
        Kind::WriteTexture,
        4,
        &[(98, &[4, 16, 12, 4]), (99, &[13, 4, 4])],
    );
    let out = normalize(&bytes(&w), &layout).unwrap();
    assert!(
        !out.storage[&Slot {
            group: 1,
            binding: 0
        }]
            .write_only
    );
}

#[test]
fn rejects_framing_bad_ids_section_regression_and_descriptor_array() {
    let (w, layout) = fixture(Kind::Sampler, 0, &[]);
    let mut bad = bytes(&w);
    bad.pop();
    assert!(normalize(&bad, &layout).is_err());
    for (index, word) in [(3, 14), (3, 0x3f_ffff), (5, 0), (5, u32::MAX)] {
        let mut invalid = w.clone();
        invalid[index] = word;
        assert!(normalize(&bytes(&invalid), &layout).is_err());
    }
    let mut invalid = w.clone();
    emit(&mut invalid, 71, &[10, 33, 0]);
    assert!(normalize(&bytes(&invalid), &layout).is_err());
    let mut array = w.clone();
    let at = Module::parse(&w).unwrap().defs[&7].at;
    array[at + 3] = 18;
    array.splice(at..at, [(4 << 16) | 28, 18, 6, 4]);
    assert!(
        normalize(&bytes(&array), &layout)
            .unwrap_err()
            .to_string()
            .contains("array")
    );
}
