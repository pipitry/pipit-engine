use pipit_2d::native::{FrameCommand::*, resources::*, sdl::Submitter, *};
use pipit_sdl::{
    Error,
    graphics::{
        self as g,
        pshd::{self, Kind, Layout, Shader, Stage},
    },
};

mod transfers;
mod views;
type Session<'a, 'b, 'c> = Submitter<'a, 'b, 'c>;

fn main() -> Result<(), Error> {
    let entries = [
        "quad_vertex",
        "quad_fragment",
        "fullscreen",
        "storeEncoded",
        "present",
    ];
    let bytes = entries.map(|e| std::fs::read(format!("{e}.pshd")).unwrap());
    let shaders = bytes.each_ref().map(|b| Shader::from_bytes(b).unwrap());
    let slot = |kind, bytes| pshd::Binding {
        kind,
        slot: 0,
        bytes,
    };
    let sampled = || Layout::new(Stage::Fragment, [0; 3], vec![slot(Kind::Sampler, 0)]).unwrap();
    let layouts = [
        Layout::new(
            Stage::Vertex,
            [0; 3],
            vec![slot(Kind::ReadBuffer, 80), slot(Kind::Uniform, 80)],
        )
        .unwrap(),
        sampled(),
        Layout::new(Stage::Vertex, [0; 3], vec![]).unwrap(),
        sampled(),
        Layout::new(
            Stage::Fragment,
            [0; 3],
            vec![slot(Kind::Sampler, 0), slot(Kind::Uniform, 16)],
        )
        .unwrap(),
    ];
    let stage = |i: usize| g::StageSpec {
        shader: &shaders[i],
        layout: &layouts[i],
        entry: entries[i],
    };
    let [quad, store] = [0, 2].map(|i| g::Program {
        vertex: stage(i),
        fragment: stage(i + 1),
    });
    let grade = g::Program {
        vertex: stage(2),
        fragment: stage(4),
    };
    transfers::png();
    g::GraphicsDevice::with(&quad, 1 << 18, |gpu| {
        assert_eq!(gpu.driver(), "metal");
        transfers::r8(gpu)?;
        let mut s = Submitter::new(gpu, &quad, &store)?;
        s.register(1, &grade, &[])?;
        views::redirect_and_poll(&mut s)?;
        transfers::ordered(&mut s)?;
        views::history(&mut s)?;
        views::growth_and_sampling(&mut s)?;
        views::grades(&mut s)?;
        check(&mut s)
    })
}

fn view(camera_id: u64, size: [u32; 2], key: CameraKey) -> View {
    let r = Rect::full(size);
    let clear = LoadOp::Clear([0., 0., 0., 1.]);
    View {
        camera_id,
        generation: 1,
        camera: Camera2d::new(size, r, r.into(), [0.; 2], 1., clear).unwrap(),
        key,
    }
}

fn capture(s: &mut Submitter<'_, '_, '_>, v: View) -> CaptureId {
    s.captures
        .enqueue(CaptureRequest {
            camera: v.camera_id,
            generation: v.generation,
            size: v.camera.target(),
        })
        .unwrap()
}

fn pixels(s: &mut Submitter<'_, '_, '_>, id: CaptureId) -> Vec<u8> {
    let Some(CaptureState::Ready(image)) = s.captures.remove(id) else {
        panic!("missing capture")
    };
    image.rgba8
}

fn check(s: &mut Submitter<'_, '_, '_>) -> Result<(), Error> {
    let src = view(
        1,
        [32, 16],
        CameraKey {
            samples: SampleCount::X4,
            depth: Some(DepthFormat::Depth32Float),
            ..CameraKey::OFFSCREEN
        },
    );
    assert!(s.set_target_sampler(1, SamplerFilter::Nearest).is_err());
    let tex = s
        .textures
        .create(
            TextureDescriptor {
                size: [1, 1],
                format: TextureFormat::Rgba8Unorm,
                filter: SamplerFilter::Nearest,
                address_mode: AddressMode::ClampToEdge,
                retention: PixelRetention::KeepCpuReadable,
            },
            vec![255, 0, 0, 255],
        )
        .unwrap();
    let mut batch = Scene2dBatcher::default();
    let scene = batch
        .prepare(
            &src.camera,
            &[Sprite2d {
                instance: QuadInstance {
                    position: [-8., 0.],
                    size: [16., 16.],
                    ..Default::default()
                },
                ..Default::default()
            }],
        )
        .unwrap();
    let first = capture(s, src);
    let mut r = s.submit(
        &[
            Begin(src),
            Quads {
                scene: &scene,
                textures: &[ImageSource::Texture(tex)],
            },
            Resolve,
            Capture(first),
        ],
        None,
    )?;
    s.poll(&mut r, true)?;
    let before = pixels(s, first);
    assert_eq!(before.len(), 512 * 4);
    for (i, &rgba) in before.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(
            rgba,
            if i % 32 < 16 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 0, 255]
            }
        );
    }

    // Magnify the red channel as coverage (hardware Sample, not texel Load).
    let dst = view(2, [64, 16], CameraKey::WINDOW);
    let mask = batch
        .prepare(
            &dst.camera,
            &[Sprite2d {
                instance: QuadInstance {
                    size: [64., 16.],
                    flags: QuadInstance::MASK_RED,
                    ..Default::default()
                },
                ..Default::default()
            }],
        )
        .unwrap();
    let draw = Quads {
        scene: &mask,
        textures: &[ImageSource::Target {
            camera: 1,
            generation: 1,
        }],
    };
    let linear = capture(s, dst);
    let mut old = s.submit(&[Begin(dst), draw, Resolve, Capture(linear)], None)?;
    let stats = s.stats();
    s.set_target_sampler(1, SamplerFilter::Nearest)?;
    assert_eq!(s.stats(), stats);
    let second = capture(s, src);
    let mut read = s.submit(&[Capture(second)], None)?;
    assert!(!read.view_submitted);
    s.poll(&mut old, true)?;
    s.poll(&mut read, true)?;
    assert_eq!(before, pixels(s, second));
    let nearest = capture(s, dst);
    let mut new = s.submit(&[Begin(dst), draw, Resolve, Capture(nearest)], None)?;
    s.poll(&mut new, true)?;
    let edge = |data: Vec<u8>| [data[31 * 4], data[32 * 4]];
    let a = edge(pixels(s, linear));
    let b = edge(pixels(s, nearest));
    assert!(255 > a[0] && a[0] > a[1] && a[1] > 0);
    assert_eq!(b, [255, 0]);
    println!("Metal 4x MSAA + depth: 512/512 unchanged; sampled edge {a:?} -> {b:?}");
    s.release_target(1);
    assert!(s.set_target_sampler(1, SamplerFilter::Linear).is_err());
    Ok(())
}
