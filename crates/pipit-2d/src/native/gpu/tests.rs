use super::{FrameCommand::*, *};

#[test]
fn sampling_query_preserves_compression_and_color_space() {
    use TextureFormat::*;
    #[cfg(feature = "sdl")]
    let _query: fn(
        &crate::native::sdl::Submitter<'static, 'static, 'static>,
        TextureFormat,
    ) -> bool = Submitter::supports;
    for (source, native) in [
        (Bc7Unorm, g::TextureFormat::Bc7Unorm),
        (Bc7UnormSrgb, g::TextureFormat::Bc7UnormSrgb),
        (Astc4x4Unorm, g::TextureFormat::Astc4x4Unorm),
        (Astc4x4UnormSrgb, g::TextureFormat::Astc4x4UnormSrgb),
    ] {
        assert_eq!(assets::format(source), native);
    }
}

fn view(size: [u32; 2]) -> View {
    let rect = Rect::full(size);
    View {
        camera_id: 1,
        generation: 1,
        camera: Camera2d::new(size, rect, rect.into(), [0.; 2], 1., LoadOp::Clear([0.; 4]))
            .unwrap(),
        key: CameraKey::WINDOW,
    }
}

#[test]
fn redirect_preserves_logical_view_and_requires_a_clear() {
    let v = view([64; 2]);
    let mut plan = Plan {
        view: Some(v),
        ..Default::default()
    };
    assert!(plan.redirect((1, 2), &[]).is_err());
    assert!(plan.redirect((2, 3), &[Present(2)]).is_err());
    plan.redirect((2, 3), &[Begin(v), Resolve]).unwrap();
    assert_eq!(plan.view, Some(v));
    assert_eq!(
        plan.attachment(v),
        View {
            camera_id: 2,
            generation: 3,
            ..v
        }
    );
    let rect = Rect::full([64; 2]);
    plan.view = Some(View {
        camera: Camera2d::new([64; 2], rect, rect.into(), [0.; 2], 1., LoadOp::Load).unwrap(),
        ..v
    });
    assert!(plan.redirect((2, 3), &[]).is_err());
}

#[test]
fn custom_and_mesh_cannot_use_the_builtin_program() {
    let view = view([4; 2]);
    for shader in [0, 1] {
        let material = Material {
            shader,
            blend: BlendMode::Opaque,
            vertex: &[],
            fragment: &[],
        };
        for draw in [
            Custom {
                material,
                vertices: 3,
                instances: 1,
            },
            Mesh(MeshDraw {
                instance_buffer: None,
                material,
                vertices: BufferId(1),
                indices: BufferId(2),
                mirror: Indices::U16(&[0, 1, 2]),
                instances: 1,
            }),
        ] {
            let commands = [Begin(view), draw, Resolve];
            assert_eq!(
                Plan::parse(&commands, &CaptureQueue::new(), false, None).is_ok(),
                shader != 0
            );
        }
    }
}
#[test]
fn r2_interleaved_quad_segments() {
    let view = view([4; 2]);
    let camera = view.camera;
    let mut a = Scene2dBatcher::default();
    let mut b = Scene2dBatcher::default();
    let sa = a.prepare(&camera, &[Sprite2d::default()]).unwrap();
    let sb = b
        .prepare(
            &camera,
            &[Sprite2d {
                instance: QuadInstance {
                    position: [1., 0.],
                    ..Default::default()
                },
                ..Default::default()
            }],
        )
        .unwrap();
    let textures = [ImageSource::Target {
        camera: 3,
        generation: 1,
    }];
    let commands = [
        Begin(view),
        Quads {
            scene: &sa,
            textures: &textures,
        },
        Custom {
            material: Material {
                shader: 1,
                blend: BlendMode::Opaque,
                vertex: &[],
                fragment: &[],
            },
            vertices: 3,
            instances: 1,
        },
        Quads {
            scene: &sb,
            textures: &textures,
        },
        Resolve,
    ];
    let plan = Plan::parse(&commands, &CaptureQueue::new(), false, None).unwrap();
    let mut stream = Vec::new();
    plan.gather(&commands, &mut stream);
    assert_eq!(stream.len(), 2);
    assert_eq!(stream[0], sa.instances[0]);
    assert_eq!(stream[1], sb.instances[0]);
}

#[test]
fn clips_must_cover_custom_draws_exactly_inside_viewport() {
    let view = view([24; 2]);
    let rect = view.camera.viewport();
    let draw = Custom {
        material: Material {
            shader: 1,
            blend: BlendMode::Straight,
            vertex: &[],
            fragment: &[],
        },
        vertices: 6,
        instances: 1,
    };
    let commands = [Begin(view), draw, draw, Resolve];
    let parse = |clips: &[Rect]| Plan::parse(&commands, &CaptureQueue::new(), false, Some(clips));
    assert!(parse(&[rect, Rect::full([10; 2])]).is_ok());
    assert!(parse(&[rect]).is_err());
    assert!(parse(&[rect; 3]).is_err());
    assert!(parse(&[rect, Rect::full([25; 2])]).is_err());
}
