//! Main-thread downstream host. No window, audio or external assets.
use pipit_gpu::pshd::{Binding, Kind, Layout, Shader, Stage};
use pipit_gpu::*;
use pipit_ui::UiRuntime;
use pipit_ui::{
    Frame as UiFrame, Image, Rasterizer, Surface, UiEmitter,
    css::{
        ComputedBorder, ComputedBoxShadow, ComputedTextShadow, CssColor, ImageRect, LinearGradient,
        NineSlice, value::GradientStop,
    },
    dom::{
        CanvasSlotInfo, CustomSlotId, DisplayCommand as Cmd, DisplayList, Document, LayoutBox,
        Viewport,
    },
    gpu::{Submitter, Transfers},
    text::{Bitmap, Error as TextError},
};

include!("../../extensions/pipit-ui/tests/metal/common.rs");
#[path = "../../extensions/pipit-ui/tests/metal/pixels.rs"]
mod pixels;
#[path = "../../extensions/pipit-ui/tests/metal/slices.rs"]
mod slices;
fn compare(
    gpu: &mut impl GpuDevice,
    target: GpuTextureId,
    label: &str,
    tolerance: u8,
    expected: impl Fn(u32, u32) -> [u8; 4],
) -> Result<(), Error> {
    let mut buf = [[0; 4]; 96 * 64];
    gpu.read_texture(target, buf.as_flattened_mut())?;
    let mut max = 0;
    for (i, actual) in buf.iter().enumerate() {
        let (x, y) = (i as u32 % SIZE[0], i as u32 / SIZE[0]);
        let reference = expected(x, y);
        assert_eq!(actual.len(), reference.len());
        for (v, r) in actual.iter().zip(reference) {
            max = max.max(v.abs_diff(r));
        }
        assert!(
            max <= tolerance,
            "{label} ({x},{y}) read {actual:?}, expected {reference:?}"
        );
    }
    super::sample(label, buf.as_flattened(), tolerance);
    println!("{label}: 6144/6144 RGBA, max delta {max}");
    Ok(())
}

fn slot(kind: Kind, slot: u32, bytes: u32) -> Binding {
    Binding { kind, slot, bytes }
}

pub fn run(gpu: &mut impl GpuDevice) -> Result<(), Error> {
    let entries = ["uiVertex", "uiFragment", "patchVertex", "patchFragment"];
    let bytes = [
        "Engine-ui-uiVertex",
        "Engine-ui-uiFragment",
        "Engine-patch-patchVertex",
        "Engine-patch-patchFragment",
    ]
    .map(super::code);
    let shaders = bytes
        .each_ref()
        .map(|b| Shader::from_bytes(b).expect("PSHD"));
    let storage = |stride| {
        vec![
            slot(Kind::ReadBuffer, 0, stride),
            slot(Kind::Uniform, 0, 16),
        ]
    };
    let layouts = [
        (Stage::Vertex, storage(160)),
        (
            Stage::Fragment,
            vec![slot(Kind::Sampler, 0, 0), slot(Kind::Sampler, 1, 0)],
        ),
        (Stage::Vertex, vec![]),
        (Stage::Fragment, storage(4)),
    ]
    .map(|(s, b)| Layout::new(s, [0; 3], b).expect("independent ABI"));
    let stage = |i: usize| StageSpec {
        shader: &shaders[i],
        entry: entries[i],
        layout: &layouts[i],
    };
    let ui = Program {
        vertex: stage(0),
        fragment: stage(1),
    };
    let patch = Program {
        vertex: stage(2),
        fragment: stage(3),
    };
    for p in [&ui, &patch] {
        assert!(
            p.select(gpu.formats())?
                .iter()
                .all(|b| b.format == gpu.format())
        );
    }
    let target = gpu.gpu_texture(TARGET)?;
    let mut submit = Submitter::new(gpu, &ui, &patch, [16, 16], 64)?;
    let mut foreign = pipit_wgpu::GraphicsDevice::new(Default::default())?;
    let mut emitter = UiEmitter::new(Stamp::default(), [16, 16]).unwrap();
    let list = list(vec![panel(rect(0., 0., 8., 8.), RED)]);
    let frame = emitter.emit(&list, surface()).unwrap();
    assert_eq!(
        send(&mut foreign, target, &mut submit, &frame),
        Err(Error::Graphics("foreign graphics device"))
    );
    assert_eq!(foreign.stats().submitted, 0);
    pixels::run(gpu, target, &mut submit, &ui)?;
    submit.release(gpu)?;
    patches(gpu, target, &ui, &patch)?;
    gpu.release_texture(target)
}
fn send(
    gpu: &mut impl GpuDevice,
    target: GpuTextureId,
    submit: &mut Submitter<'_>,
    f: &UiFrame<'_>,
) -> Result<Transfers, Error> {
    Ok(submit
        .submit(
            gpu,
            f,
            target,
            CLEAR,
            |_| unreachable!(),
            |_, _| unreachable!(),
        )?
        .1)
}

fn counter() -> (UiRuntime<Stamp>, pipit_ui::dom::NodeId) {
    let mut doc = Document::new();
    doc.add_css(
        "counter",
        "span {font-size:4px; width:20px; height:8px; color:white;}",
    )
    .expect("CSS");
    let id = doc.create_element(doc.root(), "span");
    doc.set_text(id, "01");
    // Exactly two 3x3 residents. The first stays pinned; changing the second
    // forces one eviction per update, with an unaligned nine-byte R8 patch.
    let ui = UiRuntime::new(doc, Stamp::default(), [6, 3]).expect("counter");
    (ui, id)
}

fn patches(
    gpu: &mut impl GpuDevice,
    target: GpuTextureId,
    program: &Program<'_>,
    patch: &Program<'_>,
) -> Result<(), Error> {
    let (mut ui, id) = counter();
    let mut submit = Submitter::new(gpu, program, patch, [6, 3], 4)?;
    for (i, (digits, bytes)) in [("01", 18), ("02", 9), ("34", 18)].into_iter().enumerate() {
        ui.set_fixed_text(id, Some(digits));
        ui.advance(i as u64, surface(), &[]);
        let frame = ui.prepare_frame().unwrap();
        let t = send(gpu, target, &mut submit, &frame)?;
        assert_eq!((t.instance_bytes, t.atlas_bytes), (320, bytes));
        let r = t.atlas_rect.unwrap();
        assert_eq!((r.width, r.height), (bytes as u32 / 3, 3));
        if i > 0 {
            assert_eq!(frame.uploads().len(), 1);
            assert_eq!(t.packed_atlas_bytes(), if bytes == 9 { 12 } else { 20 });
            println!("incremental R8 {bytes}B packed {}B", t.packed_atlas_bytes());
        }
        assert_eq!(
            send(gpu, target, &mut submit, &frame)?,
            Transfers::default()
        );
        compare(
            gpu,
            target,
            &format!("HUD {digits} R8 {bytes}B"),
            1,
            |x, y| {
                if x >= 16 || y >= 8 {
                    return BLACK;
                }
                let k = (digits.as_bytes()[(x / 8) as usize] - b'0' + 1) * 24;
                [k, k, k, 255]
            },
        )?;
    }
    submit.release(gpu)
}
