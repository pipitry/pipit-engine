use super::*;

const MSL: &[u8] = b"#include <metal_stdlib>\nusing namespace metal;\nfragment float4 pipit_main(constant float4& tint [[buffer(0)]]) { return tint; }\n\0";
const UNIFORM: Binding = Binding {
    kind: Kind::Uniform,
    slot: 0,
    bytes: 16,
};

fn fragment() -> Layout {
    Layout::new(Stage::Fragment, [0; 3], vec![UNIFORM]).unwrap()
}

fn package() -> Vec<u8> {
    encode("shade", &fragment(), &[(Format::Msl, MSL)]).unwrap()
}

#[test]
fn borrowed_round_trip_and_negotiation() {
    let bytes = package();
    let shader = Shader::from_bytes(&bytes).unwrap();
    let layout = fragment();
    assert_eq!(shader.layout(), &layout);
    assert_eq!(shader.entry(), "shade");
    let selected = shader
        .select("shade", &layout, &[Format::Dxil, Format::Msl])
        .unwrap();
    assert_eq!(selected.entry, "pipit_main");
    assert_eq!(selected.code, MSL);
    assert!(bytes.as_ptr_range().contains(&selected.code.as_ptr()));
    assert_eq!(
        encode(
            shader.entry(),
            shader.layout(),
            &[(selected.format, selected.code)]
        )
        .unwrap(),
        bytes
    );
    assert!(shader.select("shade", &layout, &[Format::SpirV]).is_err());
    assert!(shader.select("other", &layout, &[Format::Msl]).is_err());
    let larger = Layout::new(
        Stage::Fragment,
        [0; 3],
        vec![Binding {
            bytes: 32,
            ..UNIFORM
        }],
    )
    .unwrap();
    let vertex = Layout::new(Stage::Vertex, [0; 3], vec![UNIFORM]).unwrap();
    for wrong in [larger, vertex] {
        assert!(shader.select("shade", &wrong, &[Format::Msl]).is_err());
    }
}

#[test]
fn rejects_every_truncation_version_and_corruption() {
    let mut bytes = package();
    for end in 0..bytes.len() {
        assert!(Shader::from_bytes(&bytes[..end]).is_err(), "{end}");
    }
    bytes[7] = b'2';
    assert_eq!(
        Shader::from_bytes(&bytes).unwrap_err(),
        "unknown shader magic/version"
    );
    bytes[7] = b'1';
    bytes[36] ^= 1;
    assert_eq!(
        Shader::from_bytes(&bytes).unwrap_err(),
        "trailing bytes or checksum mismatch"
    );
    bytes.push(0);
    assert!(Shader::from_bytes(&bytes).is_err());
}

#[test]
fn refuses_invalid_directory_before_checksum() {
    // 36-byte header, padded entry, one resource, one payload descriptor.
    for (at, value, reason) in [
        (28, u32::MAX, "invalid entry length or table count"),
        (32, 0, "invalid entry length or table count"),
        (48, 1, "duplicate or non-contiguous resource slot"),
        (56, 7, "unknown payload format"),
        (60, 64, "non-contiguous payload offset"),
        (60, u32::MAX, "non-contiguous payload offset"),
        (64, u32::MAX, "section out of bounds"),
    ] {
        let mut bytes = package();
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert_eq!(Shader::from_bytes(&bytes).unwrap_err(), reason);
    }
}

#[test]
fn rejects_duplicate_variants_wrong_tags_and_bad_names() {
    let layout = fragment();
    let msl = (Format::Msl, MSL);
    assert_eq!(
        encode("shade", &layout, &[msl, msl]).unwrap_err(),
        "duplicate or unordered payload"
    );
    for format in [Format::SpirV, Format::Dxil] {
        assert!(encode("shade", &layout, &[(format, MSL)]).is_err());
    }
    for entry in ["", "a\0b", "8bad", "a.b"] {
        assert!(encode(entry, &layout, &[msl]).is_err());
    }
    assert!(encode("shade", &layout, &[(Format::Msl, &MSL[..MSL.len() - 1])]).is_err());
}

#[test]
fn dxil_program_must_cover_exactly_the_declared_words() {
    // One fragment part: 6 header words and the bitcode magic. The outer
    // lengths include any extra bytes, but SizeInUint32 stays at seven.
    let check = |extra: u32, bitcode_size: u32| {
        let mut code = b"DXBC".to_vec();
        code.resize(24, 0);
        code.extend([72 + extra, 1, 36].map(u32::to_le_bytes).as_flattened());
        code.extend(b"DXIL");
        code.extend([28 + extra, 0x60, 7].map(u32::to_le_bytes).as_flattened());
        code.extend(b"DXIL");
        code.extend(
            [0x100, 16, bitcode_size]
                .map(u32::to_le_bytes)
                .as_flattened(),
        );
        code.extend(b"BC\xc0\xde");
        code.resize(code.len() + extra as usize, 0);
        encode("shade", &fragment(), &[(Format::Dxil, &code)])
    };
    check(0, 4).unwrap();
    for extra in 1..=3 {
        for len in [4, 4 + extra] {
            assert_eq!(check(extra, len).unwrap_err(), "unaligned DXIL program");
        }
    }
    assert_eq!(check(4, 4).unwrap_err(), "invalid DXIL program size");
    assert_eq!(
        check(0, 5).unwrap_err(),
        "invalid DXIL bitcode range or magic"
    );
}

#[test]
fn stage_slot_and_workgroup_constraints() {
    let write = Binding {
        kind: Kind::WriteBuffer,
        ..UNIFORM
    };
    assert!(Layout::new(Stage::Vertex, [0; 3], vec![write]).is_err());
    assert!(Layout::new(Stage::Fragment, [0; 3], vec![UNIFORM, UNIFORM]).is_err());
    assert!(Layout::new(Stage::Compute, [1; 3], vec![UNIFORM, write]).is_err());
    for group in [[0, 1, 1], [u32::MAX, 2, 3], [32, 32, 2]] {
        assert!(Layout::new(Stage::Compute, group, vec![write]).is_err());
    }
    assert!(Layout::new(Stage::Vertex, [1; 3], vec![]).is_err());
}

#[test]
fn storage_words_do_not_relax_uniform_or_texture_sizes() {
    for bytes in [0, 1, 2, 4, 6, 8, 12, 16, 20, 32] {
        let valid = |kind| {
            Layout::new(
                Stage::Compute,
                [1; 3],
                vec![Binding {
                    kind,
                    slot: 0,
                    bytes,
                }],
            )
            .is_ok()
        };
        for storage in [Kind::ReadBuffer, Kind::WriteBuffer] {
            assert_eq!(valid(storage), bytes > 0 && bytes % 4 == 0);
        }
        assert_eq!(valid(Kind::Uniform), matches!(bytes, 16 | 32));
        assert_eq!(valid(Kind::ReadTexture), bytes == 0);
    }
}

#[test]
fn physical_indices_are_not_slot_numbers() {
    use Kind::*;
    let bindings = [
        Sampler,
        ReadTexture,
        ReadBuffer,
        WriteTexture,
        WriteBuffer,
        Uniform,
    ]
    .map(|kind| Binding {
        kind,
        slot: 0,
        bytes: if matches!(kind, Sampler | ReadTexture | WriteTexture) {
            0
        } else {
            16
        },
    });
    let layout = Layout::new(Stage::Compute, [8, 1, 1], bindings.to_vec()).unwrap();
    let indices: Vec<_> = layout
        .locations()
        .map(|p| (p.set, p.binding, p.metal))
        .collect();
    assert_eq!(
        indices,
        [
            (0, 0, 0),
            (0, 1, 1),
            (0, 2, 1),
            (1, 0, 2),
            (1, 1, 2),
            (2, 0, 0)
        ]
    );
}
