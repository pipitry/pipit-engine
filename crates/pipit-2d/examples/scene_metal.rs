//! Run on the SDL main thread with the PSHD folder from the README.
use pipit_2d::native::{FrameCommand::*, resources::*, sdl::Submitter, *};
use pipit_sdl::{
    ComputeKernel, Error,
    graphics::{
        self as g,
        pshd::{self, Kind::*, Layout, Shader, Stage},
    },
};
use std::path::PathBuf;
#[path = "probe/images.rs"]
mod images;
#[path = "probe/mesh.rs"]
mod mesh;
#[path = "probe/steady.rs"]
mod steady;
#[path = "probe/transactions.rs"]
mod transactions;

const SIZE: [u32; 2] = [32, 16];
const CLEAR: LoadOp = LoadOp::Clear([0., 0., 0., 1.]);
type Rgba8 = [u8; 4];
const RED: Rgba8 = [255, 0, 0, 255];
const GREEN: Rgba8 = [0, 255, 0, 255];
const BLUE: Rgba8 = [0, 0, 255, 255];
const WHITE: Rgba8 = [255; 4];
const BLACK: Rgba8 = [0, 0, 0, 255];
type Session<'a, 'b, 'c> = Submitter<'a, 'b, 'c>;
fn view(camera_id: u64, key: CameraKey, load: LoadOp) -> View {
    let rect = Rect::full(SIZE);
    View {
        camera_id,
        generation: 1,
        camera: Camera2d::new(SIZE, rect, rect.into(), [0.; 2], 1., load).expect("view"),
        key,
    }
}
fn request(v: View) -> CaptureRequest {
    CaptureRequest {
        camera: v.camera_id,
        generation: v.generation,
        size: v.camera.target(),
    }
}
fn full(s: &mut Session<'_, '_, '_>, v: View) -> CaptureId {
    s.captures.enqueue(request(v)).expect("capture")
}
fn pixels(
    s: &mut Session<'_, '_, '_>,
    id: CaptureId,
    size: [u32; 2],
    expected: impl Fn(u32, u32) -> Rgba8,
) {
    let Some(CaptureState::Ready(frame)) = s.captures.remove(id) else {
        panic!("no image");
    };
    assert_eq!(frame.size, size);
    assert_eq!(frame.rgba8.len(), (size[0] * size[1] * 4) as usize);
    for (i, &pixel) in frame.rgba8.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (i as u32 % size[0], i as u32 / size[0]);
        assert_eq!(pixel, expected(x, y), "pixel {x},{y}");
    }
}
fn finish(
    s: &mut Session<'_, '_, '_>,
    mut r: RenderReceipt,
    count: usize,
) -> Result<RenderReceipt, Error> {
    assert!(r.submitted && !r.gpu_completed() && !r.presentation_failed);
    assert_eq!(r.completed_captures, 0);
    for _ in 0..100_000 {
        s.poll(&mut r, false)?;
        if r.gpu_completed() && !s.captures_pending() {
            break;
        }
        std::thread::yield_now();
    }
    if !r.gpu_completed() || s.captures_pending() {
        s.poll(&mut r, true)?;
    }
    assert!(r.gpu_completed());
    assert_eq!(r.completed_captures, count);
    s.poll(&mut r, false)?;
    assert_eq!(r.completed_captures, count);
    Ok(r)
}
fn upload(id: BufferId, data: &[u8]) -> FrameCommand<'_> {
    UploadBuffer {
        id,
        offset: 0,
        data,
    }
}
fn sprite() -> Sprite2d {
    Sprite2d {
        instance: QuadInstance {
            size: SIZE.map(|n| n as f32),
            ..Default::default()
        },
        ..Default::default()
    }
}
fn desc(size: [u32; 2], format: TextureFormat) -> TextureDescriptor {
    TextureDescriptor {
        size,
        format,
        filter: SamplerFilter::Nearest,
        address_mode: AddressMode::ClampToEdge,
        retention: PixelRetention::KeepCpuReadable,
    }
}
fn slot(kind: pshd::Kind, slot: u32, bytes: u32) -> pshd::Binding {
    pshd::Binding { kind, slot, bytes }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("expected PSHD directory")?,
    );
    let entries = [
        "quad_vertex",
        "quad_fragment",
        "projectMesh",
        "painted",
        "shadeVertex",
        "shadePixel",
        "fullscreen",
        "storeEncoded",
        "sequence",
    ];
    let code = entries.map(|name| {
        std::fs::read(dir.join(format!("{name}.pshd"))).expect("build the PSHD fixtures per README")
    });
    let shaders = code
        .each_ref()
        .map(|bytes| Shader::from_bytes(bytes).expect("PSHD"));
    let layouts = [
        Layout::new(
            Stage::Vertex,
            [0; 3],
            vec![slot(ReadBuffer, 0, 80), slot(Uniform, 0, 80)],
        )?,
        Layout::new(Stage::Fragment, [0; 3], vec![slot(Sampler, 0, 0)])?,
        Layout::new(Stage::Vertex, [0; 3], vec![slot(Uniform, 0, 64)])?,
        Layout::new(Stage::Fragment, [0; 3], vec![slot(Uniform, 0, 112)])?,
        Layout::new(Stage::Vertex, [0; 3], vec![slot(ReadBuffer, 0, 80)])?,
        Layout::new(
            Stage::Fragment,
            [0; 3],
            vec![
                slot(Sampler, 0, 0),
                slot(Sampler, 1, 0),
                slot(ReadBuffer, 0, 16),
                slot(Uniform, 0, 32),
            ],
        )?,
        Layout::new(Stage::Vertex, [0; 3], vec![])?,
        Layout::new(Stage::Fragment, [0; 3], vec![slot(Sampler, 0, 0)])?,
    ];
    let stage = |i: usize| g::StageSpec {
        shader: &shaders[i],
        layout: &layouts[i],
        entry: entries[i],
    };
    let [quad, mesh, storage, store] = [0, 2, 4, 6].map(|i| g::Program {
        vertex: stage(i),
        fragment: stage(i + 1),
    });
    let kernel = ComputeKernel::parse(
        &code[8],
        entries[8],
        &Layout::new(Stage::Compute, [1; 3], vec![slot(WriteBuffer, 0, 4)])?,
    )?;
    if let Ok(fault) = std::env::var("PIPIT_PROBE_FAULT") {
        return Ok(transactions::tight(&quad, &store, &fault)?);
    }
    transactions::aliases(
        &quad,
        &store,
        &g::Program {
            vertex: stage(6),
            fragment: stage(3),
        },
    )?;
    transactions::receipts(&quad, &store)?;
    transactions::tight(&quad, &store, "")?;
    let mut window = pipit_sdl::window::Window::new("Scene probe", [256, 128], false)?;
    g::GraphicsDevice::with(&quad, 1 << 20, |gpu| {
        println!("driver={} format={:?}", gpu.driver(), gpu.format());
        assert_eq!(gpu.format(), pshd::Format::Msl);
        gpu.claim_window(&mut window, |gpu, w| {
            let mut s = Submitter::new(gpu, &quad, &store)?;
            s.register(1, &mesh, &[g::Attribute::Float3])?;
            s.register(2, &storage, &[])?;
            s.kernel(0, &kernel)?;
            let white = s
                .textures
                .create(desc([1, 1], TextureFormat::Rgba8Unorm), WHITE.to_vec())
                .expect("white");
            let r = s.submit(&[UploadTexture(white)], None)?;
            assert_eq!(
                (r.uploaded_textures, r.uploaded_texture_bytes, r.camera_id),
                (1, 4, None)
            );
            assert!(!r.view_submitted && !r.presented);
            println!("upload: {:?}", finish(&mut s, r, 0)?);
            transactions::captures(&mut s)?;
            images::transparent(&mut s, white)?;
            images::cameras(&mut s, w, white)?;
            mesh::depth(&mut s)?;
            images::filtered(&mut s)?;
            mesh::storage(&mut s, white)?;
            images::patch(&mut s)?;
            images::compressed(&mut s)?;
            images::late(&mut s)?;
            images::retry(&mut s)?;
            mesh::interleaved(&mut s, white)?;
            steady::run(&mut s, white)?;
            Ok(())
        })
    })?;
    Ok(())
}
