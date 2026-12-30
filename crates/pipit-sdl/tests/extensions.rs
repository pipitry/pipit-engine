use pipit_pshd::{Binding, Format, Kind, Layout, Shader, Stage};
use pipit_sdl::graphics::{
    Attribute, Blend, CustomDrawPass, DrawStream, IndexFormat, IndexStream, Program, Rect,
    SampleCount, StageSpec, TextureDesc, TextureFormat, TextureUsage,
};
use pipit_sdl::{BufferRange, ComputeBinding, ComputeDispatch, ComputeKernel, Resource};
#[path = "support/allocations.rs"]
mod allocations;

fn abi(kind: Kind, slot: u32, bytes: u32) -> Binding {
    Binding { kind, slot, bytes }
}
fn bind(slot: u32, resource: Resource<'_>) -> ComputeBinding<'_> {
    ComputeBinding { slot, resource }
}
fn range(buffer: u32, offset: u32, bytes: u32) -> BufferRange {
    BufferRange {
        buffer,
        capacity: 128,
        offset,
        bytes,
    }
}

#[test]
fn portable_workgroups_and_dispatch_grid_are_distinct() {
    let mut dispatch = ComputeDispatch {
        groups: [65535, 1, 2],
        bindings: &[],
    };
    let compute = |group| Layout::new(Stage::Compute, group, vec![]).unwrap();
    for local in [[1, 1, 64], [256, 1, 1], [1, 256, 1], [8, 4, 8]] {
        dispatch.validate(&compute(local)).unwrap();
    }
    for bad in [[1, 1, 65], [257, 1, 1], [8, 4, 9]] {
        assert!(dispatch.validate(&compute(bad)).is_err());
    }
    let vertex = Layout::new(Stage::Vertex, [0; 3], vec![]).unwrap();
    assert!(dispatch.validate(&vertex).is_err());
    for groups in [[0, 1, 1], [1, 65536, 1], [1, 1, u32::MAX]] {
        dispatch.groups = groups;
        assert!(dispatch.validate(&compute([1; 3])).is_err());
    }
}

#[test]
fn bind_all_kinds_once_and_reject_overlaps_and_overflow() {
    use Resource::*;
    let layout = Layout::new(
        Stage::Compute,
        [4, 4, 1],
        vec![
            abi(Kind::Sampler, 0, 0),
            abi(Kind::ReadTexture, 0, 0),
            abi(Kind::ReadBuffer, 0, 4),
            abi(Kind::ReadBuffer, 1, 12),
            abi(Kind::WriteTexture, 0, 0),
            abi(Kind::WriteBuffer, 0, 4),
            abi(Kind::Uniform, 0, 16),
        ],
    )
    .unwrap();
    let bindings = [
        bind(
            0,
            Sampled {
                texture: 1,
                sampler: 0,
            },
        ),
        bind(0, ReadTexture(2)),
        bind(0, ReadBuffer(range(1, 4, 60))),
        bind(1, ReadBuffer(range(2, 12, 12))),
        bind(0, WriteTexture(3)),
        bind(0, WriteBuffer(range(1, 64, 64))),
        bind(0, Uniform(&[0; 16])),
    ];
    let validate = |bindings: &[ComputeBinding<'_>]| {
        ComputeDispatch {
            groups: [2; 3],
            bindings,
        }
        .validate(&layout)
    };
    validate(&bindings).unwrap();
    assert!(validate(&bindings[..6]).is_err());
    for (slot, bad) in [
        (1, bind(0, WriteTexture(2))),
        (3, bindings[2]),
        (4, bind(0, WriteTexture(1))),
        (2, bind(0, ReadBuffer(range(1, 1, 4)))),
        (3, bind(1, ReadBuffer(range(2, 12, 16)))),
        (5, bind(0, WriteBuffer(range(1, 60, 8)))),
        (5, bind(0, WriteBuffer(range(1, 68, 64)))),
        (5, bind(0, WriteBuffer(range(1, u32::MAX - 3, 8)))),
        (5, bind(0, WriteBuffer(range(1, 64, 0)))),
        (6, bind(0, Uniform(&[0; 32]))),
    ] {
        let mut changed = bindings;
        changed[slot] = bad;
        assert!(validate(&changed).is_err(), "{bad:?}");
    }
}

fn stream() -> DrawStream<'static> {
    DrawStream {
        vertices: range(0, 16, 48),
        vertex_stride: 16,
        instances: Some(range(1, 8, 16)),
        instance_stride: 8,
        instance_count: 2,
        indices: None,
        scissor: Rect::full([8, 6]),
    }
}

#[test]
fn indexed_and_instanced_ranges_are_checked_before_recording() {
    let draw = stream();
    let check = |d: DrawStream<'_>| d.validate([8, 6]);
    check(draw).unwrap();
    for bad in [
        DrawStream {
            vertex_stride: 0,
            ..draw
        },
        DrawStream {
            instance_stride: 2,
            ..draw
        },
        DrawStream {
            vertices: range(0, 12, 48),
            ..draw
        },
        DrawStream {
            instances: None,
            ..draw
        },
        DrawStream {
            instance_count: 0,
            ..draw
        },
        DrawStream {
            instance_count: 3,
            ..draw
        },
        DrawStream {
            scissor: Rect::full([9, 6]),
            ..draw
        },
    ] {
        assert!(check(bad).is_err());
    }
    let small = [3u16, 0, 1, 2].map(u16::to_ne_bytes);
    let large = [3u32, 0, 1, 2].map(u32::to_ne_bytes);
    for (data, width, format) in [
        (small.as_flattened(), 2, IndexFormat::U16),
        (large.as_flattened(), 4, IndexFormat::U32),
    ] {
        let indexed = |offset| DrawStream {
            indices: Some(IndexStream::new(data, offset, 3, format).unwrap()),
            ..draw
        };
        check(indexed(width)).unwrap();
        assert!(check(indexed(0)).is_err());
        for (offset, count) in [(1, 1), (width, 4), (0, 0), (0, u32::MAX)] {
            assert!(IndexStream::new(data, offset, count, format).is_err());
        }
    }
}

#[test]
fn procedural_counts_need_no_device_range() {
    let draw = DrawStream::procedural(6, 2, Rect::full([8, 4]));
    assert_eq!(draw.vertex_count(), Ok(6));
    draw.validate([8, 4]).unwrap();
    for (vertices, instances) in [(0, 2), (3, 0)] {
        assert!(
            DrawStream::procedural(vertices, instances, draw.scissor)
                .validate([8, 4])
                .is_err()
        );
    }
    let mut invalid = draw;
    invalid.vertices.offset = 4;
    assert!(invalid.validate([8, 4]).is_err());
    use Attribute::*;
    assert_eq!(
        Attribute::stride(&[Float2, Float3, Float4, Unorm8x4, Uint32]),
        Ok(44)
    );
    assert!(Attribute::stride(&[Uint32; 17]).is_err());
}

#[test]
fn texture_transfers_preserve_block_sizes_and_attachment_roles() {
    use TextureFormat::*;
    let image = TextureDesc {
        size: [7, 9],
        format: R8Unorm,
        samples: SampleCount::One,
        usage: TextureUsage::Sampled,
    };
    for (format, bytes) in [
        (R8Unorm, 63),
        (Rgba8Unorm, 252),
        (Rgba8UnormSrgb, 252),
        (Bc7Unorm, 96),
        (Bc7UnormSrgb, 96),
        (Astc4x4Unorm, 96),
        (Astc4x4UnormSrgb, 96),
    ] {
        assert_eq!(TextureDesc { format, ..image }.transfer_bytes(), Ok(bytes));
    }
    let ms = TextureDesc {
        samples: SampleCount::Four,
        ..image
    };
    assert!(ms.validate().is_err());
    let depth = TextureDesc {
        usage: TextureUsage::Depth,
        format: Depth32Float,
        ..ms
    };
    let color = TextureDesc {
        usage: TextureUsage::Color,
        ..ms
    };
    for legal in [color, depth] {
        legal.validate().unwrap();
        assert!(legal.transfer_bytes().is_err());
    }
    for invalid in [
        TextureDesc {
            format: Bc7Unorm,
            ..color
        },
        TextureDesc {
            format: Depth32Float,
            ..color
        },
        TextureDesc {
            usage: TextureUsage::Storage,
            ..ms
        },
        TextureDesc {
            size: [16385, 1],
            ..image
        },
    ] {
        assert!(invalid.validate().is_err());
    }
}

#[test]
#[ignore = "PIPIT_SHADER_DIR containing indexed, triangle and tint PSHD packages"]
fn real_compute_and_graphics_contracts() {
    let dir = std::path::PathBuf::from(std::env::var_os("PIPIT_SHADER_DIR").unwrap());
    let load = |name| std::fs::read(dir.join(name)).unwrap();
    let bytes = load("indexed.pshd");
    let expected = Layout::new(
        Stage::Compute,
        [8, 4, 1],
        vec![
            abi(Kind::ReadBuffer, 0, 4),
            abi(Kind::ReadBuffer, 1, 32),
            abi(Kind::WriteBuffer, 0, 16),
            abi(Kind::Uniform, 0, 16),
        ],
    )
    .unwrap();
    let kernel = ComputeKernel::parse(&bytes, "gatherValues", &expected).unwrap();
    assert!(ComputeKernel::parse(&bytes, "wrong", &expected).is_err());
    assert!(kernel.select(&[Format::Dxil]).is_err());
    let dispatch = ComputeDispatch {
        groups: [1; 3],
        bindings: &[
            bind(0, Resource::ReadBuffer(range(0, 0, 16))),
            bind(1, Resource::ReadBuffer(range(1, 0, 128))),
            bind(0, Resource::WriteBuffer(range(2, 0, 64))),
            bind(0, Resource::Uniform(&[0; 16])),
        ],
    };
    kernel.validate(&dispatch).unwrap();
    let vs = load("triangle.pshd");
    let fs = load("tint.pshd");
    let program = Program {
        vertex: StageSpec {
            shader: &Shader::from_bytes(&vs).unwrap(),
            entry: "position",
            layout: &Layout::new(Stage::Vertex, [0; 3], vec![]).unwrap(),
        },
        fragment: StageSpec {
            shader: &Shader::from_bytes(&fs).unwrap(),
            entry: "shade",
            layout: &Layout::new(
                Stage::Fragment,
                [0; 3],
                vec![abi(Kind::Sampler, 0, 0), abi(Kind::Uniform, 0, 16)],
            )
            .unwrap(),
        },
    };
    let mut pass = CustomDrawPass {
        program: &program,
        vertex: &[],
        fragment: &[
            bind(
                0,
                Resource::Sampled {
                    texture: 5,
                    sampler: 1,
                },
            ),
            bind(0, Resource::Uniform(&[0; 16])),
        ],
        blend: Blend::Straight,
        size: [8, 6],
        draws: &[stream()],
    };
    pass.validate(&[Format::Msl]).unwrap();
    assert!(pass.validate(&[Format::Dxil]).is_err());
    allocations::check("1000 dispatch + draw validations", || {
        for _ in 0..1000 {
            kernel.validate(std::hint::black_box(&dispatch)).unwrap();
            std::hint::black_box(&pass)
                .validate(&[Format::SpirV])
                .unwrap();
        }
    });
    let draws = [DrawStream::procedural(3, 2, Rect::full(pass.size))];
    let procedural = CustomDrawPass {
        draws: &draws,
        ..pass
    };
    let mut commands = Vec::with_capacity(1000);
    allocations::check("1000 validated borrowed command pairs recorded", || {
        for _ in 0..1000 {
            let pair = std::hint::black_box((dispatch, procedural));
            kernel.validate(&pair.0).unwrap();
            pair.1.validate(&[Format::Msl]).unwrap();
            commands.push(pair);
        }
    });
    assert_eq!(std::hint::black_box(&commands).len(), 1000);
    pass.fragment = &[];
    assert!(pass.validate(&[Format::Msl]).is_err());
}

#[test]
fn conflicting_stream_capacities_are_rejected() {
    let mut draw = stream();
    draw.vertices = BufferRange {
        capacity: 64,
        ..range(7, 0, 48)
    };
    draw.instances = Some(range(7, 48, 16));
    assert!(matches!(
        draw.validate([8, 6]),
        Err(pipit_sdl::Error::Graphics(_))
    ));
    draw.vertices.capacity = 128;
    draw.validate([8, 6]).unwrap();
    let indices = range(7, 64, 6);
    assert!(IndexStream::from_buffer(&[0; 64], indices, IndexFormat::U16).is_err());
    let stream = IndexStream::from_buffer(&[0; 128], indices, IndexFormat::U16).unwrap();
    assert_eq!(stream.buffer_range(), Some(indices));
    draw.indices = Some(stream);
    draw.validate([8, 6]).unwrap();
    draw.instances = Some(range(8, 0, 16));
    draw.vertices.capacity = 64;
    assert!(matches!(
        draw.validate([8, 6]),
        Err(pipit_sdl::Error::Graphics(_))
    ));
}

// Minimal PSHD envelope with one read-only buffer. Contract test only: the
// synthetic payload is never sent to a compiler or a driver.
fn reader_package(stage: Stage) -> Vec<u8> {
    let source = match stage {
        Stage::Vertex => "vertex void pipit_main(){}\0",
        Stage::Fragment => "fragment void pipit_main(){}\0",
        Stage::Compute => unreachable!(),
    };
    let mut bytes = pipit_pshd::MAGIC.to_vec();
    let words = [
        stage as u32,
        0,
        0,
        0,
        4,
        1,
        1,
        u32::from_le_bytes(*b"read"),
        Kind::ReadBuffer as u32,
        0,
        4,
        Format::Msl as u32,
        64,
        source.len() as u32,
    ];
    bytes.extend(words.into_iter().flat_map(u32::to_le_bytes));
    bytes.extend(source.as_bytes());
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    let sum = bytes.iter().fold(0x811c9dc5_u32, |hash, b| {
        (hash ^ u32::from(*b)).wrapping_mul(0x01000193)
    });
    bytes.extend(sum.to_le_bytes());
    bytes
}

#[test]
fn conflicting_capacities_across_stages_and_draws_are_rejected() {
    let vs = reader_package(Stage::Vertex);
    let fs = reader_package(Stage::Fragment);
    let layout = |stage| Layout::new(stage, [0; 3], vec![abi(Kind::ReadBuffer, 0, 4)]).unwrap();
    let program = Program {
        vertex: StageSpec {
            shader: &Shader::from_bytes(&vs).unwrap(),
            entry: "read",
            layout: &layout(Stage::Vertex),
        },
        fragment: StageSpec {
            shader: &Shader::from_bytes(&fs).unwrap(),
            entry: "read",
            layout: &layout(Stage::Fragment),
        },
    };
    let large = range(7, 0, 48);
    let small = BufferRange {
        capacity: 64,
        ..large
    };
    let check = |vertex, fragment, draws: &[DrawStream<'_>]| {
        CustomDrawPass {
            program: &program,
            vertex: &[bind(0, Resource::ReadBuffer(vertex))],
            fragment: &[bind(0, Resource::ReadBuffer(fragment))],
            blend: Blend::Opaque,
            size: [8, 6],
            draws,
        }
        .validate(&[Format::Msl])
        .map(|_| ())
    };
    let a = DrawStream {
        vertices: large,
        ..stream()
    };
    let b = DrawStream {
        instances: Some(small),
        ..stream()
    };
    let indexed = DrawStream {
        indices: Some(IndexStream::from_buffer(&[0; 128], large, IndexFormat::U32).unwrap()),
        ..stream()
    };
    let other = range(3, 0, 16);
    check(large, large, &[a, a]).unwrap();
    check(other, small, &[b]).unwrap();
    check(large, other, &[a, indexed]).unwrap();
    let failures = [
        check(large, small, &[]),
        check(other, small, &[a]),
        check(large, other, &[b]),
        check(other, other, &[a, b]),
        check(other, other, &[indexed, b]),
        check(small, other, &[indexed]),
    ];
    assert!(
        failures
            .iter()
            .all(|v| matches!(v, Err(pipit_sdl::Error::Graphics(_)))),
        "{failures:?}"
    );
}
