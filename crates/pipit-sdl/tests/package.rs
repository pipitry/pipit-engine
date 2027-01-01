//! These tests never send a synthetic shader to a compiler or driver.
use pipit_pshd::{Binding, CROSS_ENTRY, Format, Kind, Layout, Stage};
use pipit_sdl::{Error, Kernel};

fn layout(threads: u32, stride: u32) -> Layout {
    let bindings = [Kind::ReadBuffer, Kind::WriteBuffer]
        .into_iter()
        .map(|kind| Binding {
            kind,
            slot: 0,
            bytes: stride,
        })
        .collect();
    Layout::new(Stage::Compute, [threads, 1, 1], bindings).unwrap()
}

#[test]
fn sdl_excludes_present_wgsl_payload_even_when_preferred() {
    // Frame a mixed package locally without enabling the offline writer in SDL.
    let wgsl = b"@group(0) @binding(0) var<storage,read> src: array<vec4f>;
        @group(1) @binding(0) var<storage,read_write> dst: array<vec4f>;
        @compute @workgroup_size(8) fn pipit_main(@builtin(global_invocation_id) id: vec3u) {
            dst[id.x] = src[id.x];
        }";
    let msl = b"kernel void pipit_main(device const float4* src [[buffer(0)]], device float4* dst [[buffer(1)]], uint i [[thread_position_in_grid]]) { dst[i] = src[i]; }\0";
    let mut bytes = pipit_pshd::MAGIC_V2.to_vec();
    for n in [Stage::Compute as u32, 8, 1, 1, 10, 2, 2] {
        bytes.extend(n.to_le_bytes());
    }
    bytes.extend(b"copyValues\0\0");
    for kind in [Kind::ReadBuffer, Kind::WriteBuffer] {
        for n in [kind as u32, 0, 16] {
            bytes.extend(n.to_le_bytes());
        }
    }
    let mut offset = bytes.len() + 24;
    let variants = [
        (Format::Msl, msl.as_slice()),
        (Format::Wgsl, wgsl.as_slice()),
    ];
    for (format, code) in variants {
        for n in [format as u32, offset as u32, code.len() as u32] {
            bytes.extend(n.to_le_bytes());
        }
        offset += code.len().next_multiple_of(4);
    }
    for (_, code) in variants {
        bytes.extend(code);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
    }
    let checksum = bytes.iter().fold(0x811c9dc5u32, |s, &b| {
        (s ^ u32::from(b)).wrapping_mul(0x01000193)
    });
    bytes.extend(checksum.to_le_bytes());
    let expected = layout(8, 16);
    let generic = pipit_sdl::ComputeKernel::parse(&bytes, "copyValues", &expected).unwrap();
    assert_eq!(generic.select(&[Format::Wgsl]).unwrap().code, wgsl);
    let kernel = Kernel::parse(&bytes, "copyValues", &expected).unwrap();
    assert!(matches!(
        kernel.select(&[Format::Wgsl]),
        Err(Error::Shader(_))
    ));
    assert_eq!(
        kernel.select(&[Format::Wgsl, Format::Msl]).unwrap().format,
        Format::Msl
    );
}

#[test]
fn missing_package_is_not_a_kernel() {
    assert!(matches!(
        Kernel::parse(&[], "copyValues", &layout(8, 16)),
        Err(Error::Shader(_))
    ));
}

#[test]
#[ignore = "set PIPIT_COPY_PSHD to the offline SPIR-V + MSL copyValues fixture"]
fn real_package_requires_independent_entry_workgroup_stride_and_format() {
    let path = std::env::var_os("PIPIT_COPY_PSHD").expect("missing fixture path");
    let mut storage = vec![0];
    storage.extend(std::fs::read(path).unwrap());
    let bytes = &storage[1..];
    let expected = layout(8, 16);
    let kernel = Kernel::parse(bytes, "copyValues", &expected).unwrap();
    for (format, name) in [(Format::SpirV, "copyValues"), (Format::Msl, CROSS_ENTRY)] {
        let payload = kernel.select(&[format]).unwrap();
        assert_eq!((payload.format, payload.entry), (format, name));
    }
    assert!(kernel.select(&[Format::Wgsl]).is_err());
    assert_eq!(
        kernel.select(&[Format::Wgsl, Format::Msl]).unwrap().format,
        Format::Msl
    );
    assert!(kernel.select(&[Format::Dxil]).is_err());
    assert!(kernel.select(&[]).is_err());
    assert!(Kernel::parse(bytes, CROSS_ENTRY, &expected).is_err());
    for mismatch in [
        layout(16, 16),
        layout(8, 32),
        Layout::new(Stage::Compute, [8, 1, 1], vec![]).unwrap(),
        Layout::new(Stage::Vertex, [0; 3], vec![]).unwrap(),
    ] {
        assert!(Kernel::parse(bytes, "copyValues", &mismatch).is_err());
    }
}
