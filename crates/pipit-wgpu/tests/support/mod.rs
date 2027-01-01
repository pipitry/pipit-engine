#![allow(dead_code, reason = "shared conformance fixture helpers")]
use pipit_wgpu::*;
use pshd::{Binding, Format, Kind, Layout, Shader, Stage};
pub type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
pub const SIZE: [u32; 2] = [8, 8];
pub fn layout(stage: Stage, group: [u32; 3], kinds: &[(Kind, u32, u32)]) -> Layout {
    Layout::new(
        stage,
        group,
        kinds
            .iter()
            .map(|&(kind, slot, bytes)| Binding { kind, slot, bytes })
            .collect(),
    )
    .unwrap()
}
pub fn package(entry: &str, layout: &Layout, spirv: &str, wgsl: &str) -> Vec<u8> {
    let spirv: Vec<_> = spirv
        .split_whitespace()
        .map(|b| u8::from_str_radix(b, 16).unwrap())
        .collect();
    package_with(
        entry,
        layout,
        &[(Format::SpirV, &spirv), (Format::Wgsl, wgsl.as_bytes())],
    )
}
pub fn package_with(entry: &str, layout: &Layout, payloads: &[(Format, &[u8])]) -> Vec<u8> {
    let mut out = if payloads.iter().any(|p| p.0 == Format::Wgsl) {
        b"PIPSHD02".to_vec()
    } else {
        b"PIPSHD01".to_vec()
    };
    let mut word = |n: u32| out.extend(n.to_le_bytes());
    word(layout.stage() as u32);
    for n in layout.workgroup() {
        word(n);
    }
    word(entry.len() as u32);
    word(layout.bindings().len() as u32);
    word(payloads.len() as u32);
    out.extend(entry.as_bytes());
    out.resize(out.len().next_multiple_of(4), 0);
    for b in layout.bindings() {
        for n in [b.kind as u32, b.slot, b.bytes] {
            out.extend(n.to_le_bytes());
        }
    }
    let mut offset = out.len() + payloads.len() * 12;
    for &(format, code) in payloads {
        for n in [format as u32, offset as u32, code.len() as u32] {
            out.extend(n.to_le_bytes());
        }
        offset += code.len().next_multiple_of(4);
    }
    for &(_, code) in payloads {
        out.extend(code);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let checksum = out.iter().fold(0x811c9dc5u32, |sum, &b| {
        (sum ^ u32::from(b)).wrapping_mul(0x01000193)
    });
    out.extend(checksum.to_le_bytes());
    Shader::from_bytes(&out).unwrap();
    out
}
pub fn load_fixture(name: &str, entry: &str, layout: &Layout) -> Vec<u8> {
    let (spirv, wgsl) = match name {
        "triangle" => (
            include_str!("../fixtures/triangle.spv.txt"),
            include_str!("../fixtures/triangle.wgsl"),
        ),
        "tint" => (
            include_str!("../fixtures/tint.spv.txt"),
            include_str!("../fixtures/tint.wgsl"),
        ),
        "copy" => (
            include_str!("../fixtures/copy.spv.txt"),
            include_str!("../fixtures/copy.wgsl"),
        ),
        "panels" => (
            include_str!("../fixtures/panels.spv.txt"),
            include_str!("../fixtures/panels.wgsl"),
        ),
        "solid" => (
            include_str!("../fixtures/solid.spv.txt"),
            include_str!("../fixtures/solid.wgsl"),
        ),
        "sampleGrid" => (
            include_str!("../fixtures/sampleGrid.spv.txt"),
            include_str!("../fixtures/sampleGrid.wgsl"),
        ),
        "typed" => (
            include_str!("../fixtures/typed.spv.txt"),
            include_str!("../fixtures/typed.wgsl"),
        ),
        "constant" => (
            include_str!("../fixtures/constant.spv.txt"),
            include_str!("../fixtures/constant.wgsl"),
        ),
        "vertices" => (
            include_str!("../fixtures/vertices.spv.txt"),
            include_str!("../fixtures/vertices.wgsl"),
        ),
        "initialize" => (
            include_str!("../fixtures/initialize.spv.txt"),
            include_str!("../fixtures/initialize.wgsl"),
        ),
        "increment" => (
            include_str!("../fixtures/increment.spv.txt"),
            include_str!("../fixtures/increment.wgsl"),
        ),
        "copyValue" => (
            include_str!("../fixtures/copyValue.spv.txt"),
            include_str!("../fixtures/copyValue.wgsl"),
        ),
        "lod" => (
            include_str!("../fixtures/lod.spv.txt"),
            include_str!("../fixtures/lod.wgsl"),
        ),
        _ => panic!("unknown fixture"),
    };
    package(entry, layout, spirv, wgsl)
}
macro_rules! fixture {
    ($name:literal,$entry:expr,$layout:expr) => {
        crate::support::load_fixture($name, $entry, $layout)
    };
}
pub(crate) use fixture;
pub fn config(policy: ShaderPolicy) -> DeviceConfig {
    DeviceConfig {
        shader_policy: policy,
        uniform: UniformLimits {
            page_bytes: 256,
            max_pages: 128,
        },
        ..Default::default()
    }
}
pub fn image(
    d: &mut GraphicsDevice,
    format: TextureFormat,
    usage: TextureUsage,
) -> Result<GpuTextureId> {
    Ok(d.gpu_texture(TextureDesc {
        size: SIZE,
        format,
        usage,
        samples: SampleCount::One,
    })?)
}
pub fn pixels(
    d: &mut GraphicsDevice,
    id: GpuTextureId,
    expected: impl Fn(u32, u32) -> [u8; 4],
) -> Result {
    let mut bytes = vec![0; SIZE[0] as usize * SIZE[1] as usize * 4];
    d.read_texture(id, &mut bytes)?;
    for (i, p) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let e = expected(i as u32 % SIZE[0], i as u32 / SIZE[0]);
        for (a, b) in p.iter().zip(e) {
            assert!(a.abs_diff(b) <= 2, "pixel {i} expected {e:?} got {p:?}");
        }
    }
    Ok(())
}
pub fn bind(slot: u32, resource: Resource<'_>) -> ComputeBinding<'_> {
    ComputeBinding { slot, resource }
}
pub fn bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_ne_bytes()).collect()
}
pub fn with_constant<R>(size: u32, run: impl FnOnce(&Program<'_>) -> Result<R>) -> Result<R> {
    let vl = layout(Stage::Vertex, [0; 3], &[]);
    let fl = layout(Stage::Fragment, [0; 3], &[(Kind::Uniform, 0, size)]);
    let vb = fixture!("triangle", "position", &vl);
    let code = format!(
        "struct Params {{ colors: array<vec4<f32>, {}>, }}
        @group(3) @binding(0) var<uniform> p: Params;
        @fragment fn pipit_main() -> @location(0) vec4<f32> {{ return p.colors[0]; }}",
        size / 16
    );
    let fb = package_with("constant", &fl, &[(Format::Wgsl, code.as_bytes())]);
    run(&Program {
        vertex: StageSpec {
            shader: &Shader::from_bytes(&vb)?,
            entry: "position",
            layout: &vl,
        },
        fragment: StageSpec {
            shader: &Shader::from_bytes(&fb)?,
            entry: "constant",
            layout: &fl,
        },
    })
}
pub fn draw(
    f: &mut Frame<'_, '_>,
    id: CustomPipelineId<'_>,
    program: &Program<'_>,
    target: RenderTargets,
    color: [f32; 4],
    blend: Blend,
    draws: &[DrawStream<'_>],
) -> std::result::Result<(), Error> {
    let data = bytes(&color);
    f.custom_pass(
        id,
        target,
        &CustomDrawPass {
            program,
            vertex: &[],
            fragment: &[bind(0, Resource::Uniform(&data))],
            blend,
            size: SIZE,
            draws,
        },
    )
}
