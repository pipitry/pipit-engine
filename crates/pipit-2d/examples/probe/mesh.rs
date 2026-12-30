use super::*;
const INDICES: [u16; 6] = [0, 1, 2, 0, 2, 3];
fn plane(left: f32, right: f32, z: f32) -> [[f32; 3]; 4] {
    [
        [left, -z, -z],
        [right, -z, -z],
        [right, z, -z],
        [left, z, -z],
    ]
}
fn paint(last: [f32; 4]) -> [[f32; 4]; 7] {
    let mut lanes = [[0.; 4]; 7];
    lanes[0] = [1.; 4];
    lanes[6] = last;
    lanes
}
fn mesh<'a>(
    vertices: BufferId,
    indices: BufferId,
    blend: BlendMode,
    fragment: &'a [Binding<'a>],
) -> FrameCommand<'a> {
    Mesh(MeshDraw {
        instance_buffer: None,
        vertices,
        indices,
        mirror: Indices::U16(&INDICES),
        instances: 1,
        material: Material {
            shader: 1,
            blend,
            vertex: &[Binding::Projection(0)],
            fragment,
        },
    })
}
// Paint the left column (or just its top texel) of a 2x2 encoded target.
pub fn edge(s: &mut Session<'_, '_, '_>, v: View, color: Rgba8, corner: bool) -> Result<(), Error> {
    let indices = s.buffer(g::BufferKind::Index16, 12)?;
    let vertices = s.buffer(g::BufferKind::Vertex, 48)?;
    let mut points = plane(-2., 0., 2.);
    for [_, y, z] in &mut points {
        if v.key.projection == Projection::Ortho {
            *z = 0.;
        }
        if corner && *y < 0. {
            *y = 0.;
        }
    }
    let tint = paint(color.map(|v| f32::from(v) / 255.));
    let bindings = [Binding::Uniform(0, bytemuck::bytes_of(&tint))];
    let _ = s.submit(
        &[
            upload(indices, bytemuck::cast_slice(&INDICES)),
            upload(vertices, bytemuck::cast_slice(&points)),
            Begin(v),
            mesh(vertices, indices, BlendMode::Opaque, &bindings),
            Resolve,
        ],
        None,
    )?;
    s.release_buffer(vertices)?;
    s.release_buffer(indices)
}

pub fn depth(s: &mut Session<'_, '_, '_>) -> Result<(), Error> {
    let key = CameraKey::perspective(std::f32::consts::FRAC_PI_2, 1., 10.);
    let v = view(4, key, CLEAR);
    let load = view(4, key, LoadOp::Load);
    assert!(s.submit(&[Begin(load), Resolve], None).is_err());
    let indices = s.buffer(g::BufferKind::Index16, 12)?;
    let near = s.buffer(g::BufferKind::Vertex, 48)?;
    let far = s.buffer(g::BufferKind::Vertex, 48)?;
    let front = s.buffer(g::BufferKind::Vertex, 48)?;
    let middle = s.buffer(g::BufferKind::Vertex, 48)?;
    let mut arena = UniformArena::with_capacity(4 * 112);
    let ranges = [
        [1., 0., 0., 1.],
        [0., 0., 1., 1.],
        [0., 0.5, 0., 0.5],
        [0., 1., 0., 1.],
    ]
    .map(|c| arena.push(&paint(c)));
    let [red, blue, glass, green] =
        ranges.map(|h| [Binding::Uniform(0, arena.get(h).expect("112B"))]);
    let c = full(s, v);
    let r = s.submit(
        &[
            upload(indices, bytemuck::cast_slice(&INDICES)),
            upload(near, bytemuck::cast_slice(&plane(-4., 0., 2.))),
            upload(far, bytemuck::cast_slice(&plane(-8., 8., 4.))),
            upload(front, bytemuck::cast_slice(&plane(-3., 3., 1.5))),
            upload(middle, bytemuck::cast_slice(&plane(-3.5, 3.5, 1.75))),
            Begin(v),
            mesh(near, indices, BlendMode::Opaque, &red),
            Resolve,
            Capture(c),
        ],
        None,
    )?;
    assert_eq!((r.msaa_attachments, r.uploaded_buffers), (1, 5));
    let _ = finish(s, r, 1)?;
    pixels(s, c, SIZE, |x, _| if x < 16 { RED } else { BLACK });
    let other = view(5, key, LoadOp::Clear([0., 1., 0., 1.]));
    let r = s.submit(
        &[
            Begin(other),
            mesh(front, indices, BlendMode::Opaque, &green),
            Resolve,
        ],
        None,
    )?;
    assert_eq!(r.msaa_attachments, 2);
    let c = full(s, v);
    let other_capture = full(s, other);
    let r = s.submit(
        &[
            Begin(load),
            mesh(far, indices, BlendMode::Opaque, &blue),
            Resolve,
            Capture(c),
            Capture(other_capture),
        ],
        None,
    )?;
    let _ = finish(s, r, 2)?;
    pixels(s, c, SIZE, |x, _| if x < 16 { RED } else { BLUE });
    pixels(s, other_capture, SIZE, |_, _| GREEN);
    let c = full(s, v);
    let r = s.submit(
        &[
            Begin(load),
            mesh(front, indices, BlendMode::Premultiplied, &glass),
            mesh(middle, indices, BlendMode::Opaque, &green),
            Resolve,
            Capture(c),
        ],
        None,
    )?;
    assert_eq!((r.drawn_objects, r.largest_batch), (2, 1));
    let _ = finish(s, r, 1)?;
    pixels(s, c, SIZE, |_, _| GREEN);
    // A half pixel edge must resolve to exactly two covered samples.
    let c = full(s, v);
    let r = s.submit(
        &[
            upload(near, bytemuck::cast_slice(&plane(-4., 0.125, 2.))),
            Begin(v),
            mesh(near, indices, BlendMode::Opaque, &red),
            Resolve,
            Capture(c),
        ],
        None,
    )?;
    let _ = finish(s, r, 1)?;
    pixels(s, c, SIZE, |x, _| match x {
        0..16 => RED,
        16 => [128, 0, 0, 255],
        _ => BLACK,
    });
    s.release_target(4);
    s.release_target(5);
    let mut idle = s.submit(&[], None)?;
    s.poll(&mut idle, true)?;
    assert_eq!((idle.msaa_attachments, idle.msaa_peak_attachments), (0, 2));
    println!(
        "Perspective 4x + D32 reverse-Z: 512/512 each, two independent Load histories, half edge=128, transparent no writes; live=0 peak=2; UBO112"
    );
    Ok(())
}

pub fn storage(s: &mut Session<'_, '_, '_>, white: TextureId) -> Result<(), Error> {
    let v = view(1, CameraKey::WINDOW, CLEAR);
    let records = s.buffer(g::BufferKind::Storage, 160)?;
    let palette = s.buffer(g::BufferKind::Storage, 512)?;
    let mut values = [[0f32; 4]; 10];
    values[9] = [1., 0.5, 1., 1.];
    let mut colors = [[0f32; 4]; 32];
    colors[31] = [1., 1., 0.25, 1.];
    let style = [[0f32; 4], [0.25, 0.5, 1., 1.]];
    let second = s
        .textures
        .create(
            desc([1, 1], TextureFormat::Rgba8Unorm),
            vec![0, 255, 255, 255],
        )
        .expect("second");
    let material = Material {
        shader: 2,
        blend: BlendMode::Opaque,
        vertex: &[Binding::Storage(0, records)],
        fragment: &[
            Binding::Sampled(0, ImageSource::Texture(white)),
            Binding::Sampled(1, ImageSource::Texture(second)),
            Binding::Storage(0, palette),
            Binding::Uniform(0, bytemuck::bytes_of(&style)),
        ],
    };
    let c = full(s, v);
    let r = s.submit(
        &[
            upload(records, bytemuck::cast_slice(&values)),
            upload(palette, bytemuck::cast_slice(&colors)),
            Begin(v),
            Custom {
                material,
                vertices: 3,
                instances: 1,
            },
            Resolve,
            Capture(c),
        ],
        None,
    )?;
    let _ = finish(s, r, 1)?;
    pixels(s, c, SIZE, |_, _| [0, 64, 64, 255]);
    println!("VS stride80 + FS 512B + UBO32 + 2 samplers: 512/512 [0,64,64,255]");
    Ok(())
}

/// Red underlay, green mesh on the left, blue stripe spanning both.
pub fn interleaved(s: &mut Session<'_, '_, '_>, white: TextureId) -> Result<(), Error> {
    let mut v = view(8001, CameraKey::WINDOW, CLEAR);
    let indices = s.buffer(g::BufferKind::Index16, 12)?;
    let vertices = s.buffer(g::BufferKind::Vertex, 48)?;
    let mut points = plane(-16., 0., 8.);
    for p in &mut points {
        p[2] = 0.;
    }
    let green = paint([0., 1., 0., 1.]);
    let bindings = [Binding::Uniform(0, bytemuck::bytes_of(&green))];
    let textures = [ImageSource::Texture(white)];
    let mut red = sprite();
    red.instance = red.instance.with_tint([1., 0., 0., 1.]);
    let mut blue = sprite();
    blue.instance = blue.instance.with_tint([0., 0., 1., 1.]);
    blue.scissor = Some(Rect {
        x: 8,
        y: 0,
        width: 16,
        height: 16,
    });
    let mut a = Scene2dBatcher::default();
    let mut b = Scene2dBatcher::default();
    let first = a.prepare(&v.camera, &[red]).expect("underlay");
    let last = b.prepare(&v.camera, &[blue]).expect("stripe");
    let capture = full(s, v);
    let token = s.reserve().expect("reservation");
    let id = token.id();
    let r = s.submit_reserved(
        token,
        &[
            upload(indices, bytemuck::cast_slice(&INDICES)),
            upload(vertices, bytemuck::cast_slice(&points)),
            Begin(v),
            Quads {
                scene: &first,
                textures: &textures,
            },
            mesh(vertices, indices, BlendMode::Opaque, &bindings),
            Quads {
                scene: &last,
                textures: &textures,
            },
            Resolve,
            Capture(capture),
        ],
        None,
    )?;
    let r = finish(s, r, 1)?;
    assert_eq!(r.submitted_view(id), Some(v));
    assert!(r.drew_shader(0) && r.drew_shader(1));
    assert_eq!(r.drawn_objects, 3);
    pixels(s, capture, SIZE, |x, _| match x {
        0..8 => GREEN,
        8..24 => BLUE,
        _ => RED,
    });
    steady::interleaved(
        s,
        v,
        &textures,
        mesh(vertices, indices, BlendMode::Opaque, &bindings),
    )?;
    s.release_buffer(indices)?;
    s.release_buffer(vertices)?;
    for generation in 2..=1001 {
        s.release_target(v.camera_id);
        v.generation = generation;
        let next = s.submit(&[Begin(v), Resolve], None)?;
        assert_eq!(next.tracked_cameras, r.tracked_cameras);
        assert_eq!(next.submitted_view(id), None);
    }
    println!(
        "interleaved: 512 pixels; 1000 target rebuilds, {} tracked cameras",
        r.tracked_cameras
    );
    Ok(())
}
