//! Main-thread downstream host. No window, audio or external assets.
use pipit_gpu::{GpuDevice, GpuFrame};
use pipit_pshd::{Binding, Format, Kind, Layout, Shader, Stage};
use pipit_sdl::{Error, Resource, graphics::*};
use pipit_ui::{
    Frame as UiFrame, Image, Rasterizer, Surface, SurfaceId, UiEmitter, UiStack,
    css::{
        ComputedBorder, ComputedBoxShadow, ComputedTextShadow, CssColor, ImageRect, LinearGradient,
        NineSlice, value::GradientStop,
    },
    dom::{
        CanvasSlotInfo, CustomSlotId, DisplayCommand as Cmd, DisplayList, Document, LayoutBox,
        Viewport,
    },
    sdl::{Submitter, Transfers},
    text::{Bitmap, Error as TextError},
};
use std::{fs, path::PathBuf};
mod gradients;
mod pixels;
mod recovery;
mod slices;
mod steady;
mod world;

include!("common.rs");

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
    println!("{label}: 6144/6144 RGBA, max delta {max}");
    Ok(())
}

fn slot(kind: Kind, slot: u32, bytes: u32) -> Binding {
    Binding { kind, slot, bytes }
}

fn stack_layers(stack: &mut UiStack<Stamp>) -> [(SurfaceId, pipit_ui::dom::NodeId); 2] {
    use pipit_ui::{CameraTargetId, UiRuntime, UiSurface};
    // Reverse insertion. Both layers use the same keys and UVs but different R8 coverage.
    let mut layer = |z, color: &str, width, left, pair| {
        let mut doc = Document::new();
        doc.add_css(
            "stack",
            &format!(
                ":root {{width:{width}px; height:32px; background-color:{color}; overflow:hidden;}}
             canvas {{position:absolute; left:10px; top:4px; width:30px; height:10px;}}
             span {{position:absolute; left:{left}px; top:20px; width:8px; height:8px; font-size:4px; color:white;}}"
            ),
        )
        .expect("CSS");
        let node = doc.create_element(doc.root(), "canvas");
        doc.set_custom_slot(node, Some(CustomSlotId("stage".into())));
        let text = doc.create_element(doc.root(), "span");
        doc.set_text(text, "A");
        let font = Stamp {
            pair: Some(pair),
            ..Default::default()
        };
        let runtime = UiRuntime::new(doc, font, [16, 16]).expect("runtime");
        let mut s = UiSurface::new(CameraTargetId(1), runtime).with_z_layer(z);
        s.set_viewport([0; 2], SIZE, 2., 1.).expect("viewport");
        (stack.insert(s), text)
    };
    let top = layer(1, "#00f", 24, 4, [96, 64]);
    let bottom = layer(0, "#f00", 48, 32, [192, 160]);
    [bottom, top]
}

fn stacked(
    gpu: &mut GraphicsDevice<'_>,
    target: GpuTextureId,
    ui: &Program<'_>,
    patch: &Program<'_>,
) -> Result<(), Error> {
    let mut stack = UiStack::new();
    let layers = stack_layers(&mut stack);
    let mut submit = [
        Submitter::new(gpu, ui, patch, [16, 16], 4)?,
        Submitter::new(gpu, ui, patch, [16, 16], 4)?,
    ];
    let full = rect(0., 0., 48., 32.);
    let canvas = [
        CanvasQuad::new(gpu, ui, full, WHITE)?,
        CanvasQuad::new(gpu, ui, full, GREEN)?,
    ];
    for (tick, label) in ["warm", "lose fence", "recovered", "static"]
        .into_iter()
        .enumerate()
    {
        if tick == 1 {
            for (id, text) in layers {
                stack
                    .get_mut(id)
                    .expect("layer")
                    .document_mut()
                    .set_text(text, "B");
            }
        }
        let state = stack.advance(tick as u64, &[]).expect("tick");
        assert_eq!(state.needs_redraw, tick != 3);
        let prepared = stack.prepare_frame().expect("stack");
        assert_eq!(
            prepared.slots().get("stage").expect("top").surface,
            layers[1].0
        );
        let before = gpu.stats().uploads;
        let mut transfers = [Transfers::default(); 2];
        let mut seen = 0;
        let result = prepared.draw::<Error>(|draw| {
            let i = seen;
            assert_eq!(draw.surface, layers[i].0);
            assert_eq!(draw.frame.bytes().len(), 320);
            if tick == 1 {
                let patch = draw.frame.uploads()[0].rect();
                assert_eq!((patch.width, patch.height), (3, 3));
            } else if tick >= 2 {
                assert!(!draw.frame.dirty && draw.frame.uploads().is_empty());
            }
            if tick == 1 && i == 1 {
                recovery::lose_next_fence();
            }
            let load = if i == 0 { CLEAR } else { LoadOp::Load };
            transfers[i] = submit[i]
                .submit(
                    gpu,
                    &draw.frame,
                    target,
                    load,
                    |_| unreachable!(),
                    |cmd, physical| {
                        let slot = draw.geometry(physical).expect("matching surface geometry");
                        assert_eq!(slot.z_layer, i as i32);
                        assert_eq!(physical.scissor, [20, 8, if i == 0 { 60 } else { 28 }, 20]);
                        seen += 1;
                        canvas[i].draw(cmd, target, physical.scissor)
                    },
                )?
                .1;
            Ok(())
        });
        assert_eq!(seen, 2);
        if tick == 1 {
            assert!(matches!(
                result,
                Err(Error::Driver {
                    operation: "submit and acquire fence",
                    ..
                })
            ));
            assert_eq!(transfers[0].atlas_bytes, 9);
            assert!(gpu.stats().recovery_required);
            println!("stack layer 2 lost fence after layer 1 patch: recovery_required");
            gpu.recover()?;
            assert!(!gpu.stats().recovery_required);
            continue;
        }
        result?;
        let uploads = gpu.stats().uploads - before;
        let full_upload = |instance_bytes| Transfers {
            instance_bytes,
            atlas_bytes: 256,
            atlas_rect: Some(Rect::full([16, 16])),
        };
        let clean = Transfers::default();
        let expected = match tick {
            0 => ([full_upload(320); 2], 4),
            2 => ([clean, full_upload(640)], 3), // also the full rows buffer
            _ => ([clean; 2], 0),
        };
        assert_eq!((transfers, uploads), expected);
        println!("stack {label} Clear/Load: {transfers:?}, uploads={uploads}");
        let [lo, hi] = if tick == 0 { [192, 96] } else { [160, 64] };
        compare(gpu, target, "stack glyphs + canvas", 0, |x, y| {
            match (x, y) {
                (8..16, 40..48) => [hi, hi, 255, 255],
                (64..72, 40..48) => [255, lo, lo, 255],
                (20..48, 8..28) => [0, 255, 0, 255],
                (48..80, 8..28) => [255; 4],
                (0..48, _) => [0, 0, 255, 255],
                _ => [255, 0, 0, 255],
            }
        })?;
    }
    for s in submit {
        s.release(gpu)?;
    }
    for quad in canvas {
        quad.release(gpu)?;
    }
    Ok(())
}

fn main() -> Result<(), Error> {
    assert_eq!(std::env::var("SDL_AUDIO_DRIVER").as_deref(), Ok("dummy"));
    let dir = PathBuf::from(std::env::args_os().nth(1).expect("PSHD directory"));
    let entries = ["uiVertex", "uiFragment", "patchVertex", "patchFragment"];
    let bytes = entries.map(|e| fs::read(dir.join(format!("{e}.pshd"))).expect("read package"));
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
    for format in [Format::SpirV, Format::Msl, Format::Dxil] {
        ui.select(&[format])?;
        patch.select(&[format])?;
    }
    GraphicsDevice::with(&ui, 1 << 20, |gpu| {
        println!(
            "{} {:?}, debug={:?}",
            gpu.driver(),
            gpu.format(),
            std::env::var_os("MTL_DEBUG_LAYER")
        );
        assert_eq!(gpu.format(), Format::Msl);
        assert_eq!(gpu.driver(), "metal");
        let target = gpu.gpu_texture(TARGET)?;
        recovery::run(gpu, target, &ui, &patch)?;
        let mut submit = pipit_ui::gpu::Submitter::new(gpu, &ui, &patch, [16, 16], 64)?;
        gradients::run(gpu, &mut submit)?;
        pixels::run(gpu, target, &mut submit, &ui)?;
        submit.release(gpu)?;
        stacked(gpu, target, &ui, &patch)?;
        world::run(gpu, target, &ui, &patch)?;
        steady::run(gpu, target, &ui, &patch)?;
        gpu.release_texture(target)
    })
}
