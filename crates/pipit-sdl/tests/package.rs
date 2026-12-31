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
