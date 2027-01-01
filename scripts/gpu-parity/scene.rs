use super::{code, program, sample};
use pipit_2d::native::{FrameCommand::*, gpu::Submitter, resources::*, *};
use pipit_gpu::{
    self as g, Error, GpuDevice,
    pshd::{Kind, Shader, Stage},
};
const RED: [u8; 4] = [255, 0, 0, 255];
const WHITE: [u8; 4] = [255; 4];
const BLACK: [u8; 4] = [0, 0, 0, 255];
fn view(camera_id: u64, size: [u32; 2], key: CameraKey) -> View {
    let r = Rect::full(size);
    View {
        camera_id,
        generation: 1,
        camera: Camera2d::new(
            size,
            r,
            r.into(),
            [0.; 2],
            1.,
            LoadOp::Clear([0., 0., 0., 1.]),
        )
        .unwrap(),
        key,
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
fn capture(s: &mut Submitter<'_, '_, impl GpuDevice>, v: View) -> CaptureId {
    s.captures
        .enqueue(CaptureRequest {
            camera: v.camera_id,
            generation: v.generation,
            size: v.camera.target(),
        })
        .unwrap()
}
fn verify(
    s: &mut Submitter<'_, '_, impl GpuDevice>,
    mut receipt: RenderReceipt,
    id: CaptureId,
    label: &str,
    expected: impl Fn(u32, u32) -> [u8; 4],
) -> Result<(), Error> {
    assert!(s.captures_pending());
    s.poll_gpu(&mut receipt, true)?;
    assert!(receipt.gpu_completed());
    s.poll(&mut receipt, false)?;
    if s.captures_pending() {
        s.poll(&mut receipt, true)?;
    }
    assert!(!s.captures_pending());
    assert_eq!(receipt.completed_captures, 1);
    let Some(CaptureState::Ready(frame)) = s.captures.remove(id) else {
        panic!("no capture")
    };
    let [w, h] = frame.size;
    assert_eq!(frame.rgba8.len(), (w * h * 4) as usize);
    for (i, px) in frame.rgba8.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(
            *px,
            expected(i as u32 % w, i as u32 / w),
            "{label} index={i}"
        );
    }
    sample(label, &frame.rgba8, 0);
    Ok(())
}
fn quad(
    s: &mut Submitter<'_, '_, impl GpuDevice>,
    v: View,
    instance: QuadInstance,
    tex: TextureId,
) -> Result<(CaptureId, RenderReceipt), Error> {
    let mut cache = Scene2dBatcher::default();
    let scene = cache
        .prepare(
            &v.camera,
            &[Sprite2d {
                instance,
                ..Default::default()
            }],
        )
        .unwrap();
    let id = capture(s, v);
    let r = s.submit_offscreen(&[
        Begin(v),
        Quads {
            scene: &scene,
            textures: &[ImageSource::Texture(tex)],
        },
        Resolve,
        Capture(id),
    ])?;
    Ok((id, r))
}
pub fn run(d: &mut impl GpuDevice) -> Result<(), Error> {
    let data = [
        "Engine-vertex-quad_vertex",
        "Engine-quad-quad_fragment",
        "Engine-present-fullscreen",
        "Engine-present-storeEncoded",
        "Fixtures-vertices-streamVertex",
        "Fixtures-constant-constant",
    ]
    .map(code);
    let [vs, fs, vp, fp, vi, fi] = data.each_ref().map(|b| Shader::from_bytes(b).unwrap());
    let sprite = program(&vs, &fs);
    let store = program(&vp, &fp);
    let mesh = program(&vi, &fi);
    let code = ["Engine-storage-shadeVertex", "Engine-storage-shadePixel"].map(code);
    let [v, f] = code.each_ref().map(|b| Shader::from_bytes(b).unwrap());
    let storage = program(&v, &f);
    let format = d.format();
    for p in [&sprite, &store, &mesh, &storage] {
        assert!(p.select(d.formats())?.iter().all(|b| b.format == format));
    }
    let mut s = Submitter::new(d, &sprite, &store)?;
    let white = s
        .textures
        .create(desc([1; 2], TextureFormat::Rgba8Unorm), WHITE.to_vec())
        .unwrap();
    for (id, key, red) in [
        (1, CameraKey::WINDOW, 128),
        (2, CameraKey::OFFSCREEN, 128),
        (3, CameraKey::LINEAR, 188),
    ] {
        let q = QuadInstance {
            size: [16.; 2],
            ..Default::default()
        }
        .with_tint([1., 0., 0., 0.5]);
        let (c, r) = quad(&mut s, view(id, [16; 2], key), q, white)?;
        verify(
            &mut s,
            r,
            c,
            ["WINDOW", "OFFSCREEN storeEncoded", "LINEAR"][id as usize - 1],
            |_, _| [red, 0, 0, 255],
        )?;
    }
    let colors = [RED, [0, 255, 0, 255], [0, 0, 255, 255], WHITE];
    let tile = s
        .textures
        .create(desc([2; 2], TextureFormat::Rgba8Unorm), colors.concat())
        .unwrap();
    for (i, angle) in [0., std::f32::consts::FRAC_PI_2].into_iter().enumerate() {
        let q = QuadInstance {
            size: [8.; 2],
            anchor: [0.; 2],
            rotation: angle,
            ..Default::default()
        };
        let (c, r) = quad(&mut s, view(4, [16; 2], CameraKey::WINDOW), q, tile)?;
        verify(
            &mut s,
            r,
            c,
            ["four corners", "rotated anchor"][i],
            |x, y| {
                if x < 8 || (y < 8) == (i == 0) {
                    return BLACK;
                }
                let (u, v) = if i == 0 {
                    (x - 8, y - 8)
                } else {
                    (7 - y, x - 8)
                };
                colors[(u / 4 + 2 * (v / 4)) as usize]
            },
        )?;
    }
    compressed(&mut s, format != g::pshd::Format::Msl)?;
    s.register_instanced(1, &mesh, &[g::Attribute::Float2], &[g::Attribute::Float4])?;
    instanced(&mut s)?;
    s.register(3, &storage, &[])?;
    compute_render(&mut s, white)
}

// This time the draw consumes the dispatch output without a fence or CPU copy.
fn compute_render(
    s: &mut Submitter<'_, '_, impl GpuDevice>,
    white: TextureId,
) -> Result<(), Error> {
    let data = code("Engine-copy-copyValues");
    let abi = g::pshd::Layout::new(
        Stage::Compute,
        [8, 1, 1],
        [Kind::ReadBuffer, Kind::WriteBuffer]
            .map(|kind| g::pshd::Binding {
                kind,
                slot: 0,
                bytes: 16,
            })
            .to_vec(),
    )
    .unwrap();
    s.kernel(4, &g::ComputeKernel::parse(&data, "copyValues", &abi)?)?;
    let records = s.buffer(g::BufferKind::Storage, 160)?;
    let src = s.buffer(g::BufferKind::Storage, 512)?;
    let palette = s.buffer(g::BufferKind::Storage, 512)?;
    let v = view(7, [8; 2], CameraKey::WINDOW);
    let id = capture(s, v);
    let mut colors = [[0f32; 4]; 32];
    colors[31] = [0., 1., 0., 1.];
    let sample = ImageSource::Texture(white);
    let r = s.submit_offscreen(&[
        upload(records, bytemuck::cast_slice(&[1f32; 40])),
        upload(src, bytemuck::cast_slice(&colors)),
        Compute {
            kernel: 4,
            groups: [4, 1, 1],
            bindings: &[Binding::Storage(0, src), Binding::WriteStorage(0, palette)],
        },
        Begin(v),
        Custom {
            material: Material {
                shader: 3,
                blend: BlendMode::Opaque,
                vertex: &[Binding::Storage(0, records)],
                fragment: &[
                    Binding::Sampled(0, sample),
                    Binding::Sampled(1, sample),
                    Binding::Storage(0, palette),
                    Binding::Uniform(0, bytemuck::cast_slice(&[1f32; 8])),
                ],
            },
            vertices: 3,
            instances: 1,
        },
        Resolve,
        Capture(id),
    ])?;
    verify(s, r, id, "compute to fragment SSBO", |_, _| {
        [0, 255, 0, 255]
    })
}
// Auto must select each pair independently, not reject a legacy pair because
// another registration already chose WGSL. Repeated payloads share evidence.
pub fn mixed_formats() -> Result<(), Error> {
    let mut d = pipit_wgpu::GraphicsDevice::new(Default::default())?;
    let data = [
        "Engine-vertex-quad_vertex",
        "Engine-quad-quad_fragment",
        "Engine-present-fullscreen",
        "Engine-present-storeEncoded",
        "Legacy-Fixtures-vertices-streamVertex",
        "Legacy-Fixtures-constant-constant",
    ]
    .map(code);
    let [vs, fs, vp, fp, vi, fi] = data.each_ref().map(|b| Shader::from_bytes(b).unwrap());
    let sprite = program(&vs, &fs);
    let store = program(&vp, &fp);
    let mesh = program(&vi, &fi);
    assert_eq!(mesh.select(d.formats())?[0].format, g::pshd::Format::SpirV);
    let mut s = Submitter::new(&mut d, &sprite, &store)?;
    for key in [1, 2] {
        s.register_instanced(key, &mesh, &[g::Attribute::Float2], &[g::Attribute::Float4])?;
    }
    let vertices = s.buffer(g::BufferKind::Vertex, 24)?;
    let indices = s.buffer(g::BufferKind::Index16, 6)?;
    let inst = s.buffer(g::BufferKind::Vertex, 16)?;
    let idx = [0u16, 1, 2];
    let tint = [Binding::Uniform(0, bytemuck::cast_slice(&[1f32; 4]))];
    let draw = |shader| {
        Mesh(MeshDraw {
            vertices,
            indices,
            mirror: Indices::U16(&idx),
            instances: 1,
            instance_buffer: Some((inst, 0)),
            material: Material {
                shader,
                blend: BlendMode::Opaque,
                vertex: &[],
                fragment: &tint,
            },
        })
    };
    let v = view(1, [8; 2], CameraKey::OFFSCREEN);
    let r = s.submit_offscreen(&[
        upload(
            vertices,
            bytemuck::cast_slice(&[-1f32, -1., 3., -1., -1., 3.]),
        ),
        upload(indices, bytemuck::cast_slice(&idx)),
        upload(inst, &[0; 16]),
        Begin(v),
        draw(1),
        draw(2),
        Resolve,
    ])?;
    assert!(r.drew_shader(1) && !r.drew_shader(2) && r.drawn_objects == 2);
    drop(s);
    assert!(d.metrics().wgsl_pipelines > 0 && d.metrics().spirv_pipelines > 0);
    println!("Auto mixed PIPSHD01/PIPSHD02 and canonical alias PASS");
    Ok(())
}
fn compressed(s: &mut Submitter<'_, '_, impl GpuDevice>, must_fallback: bool) -> Result<(), Error> {
    let size = [37, 29];
    let v = view(5, size, CameraKey::WINDOW);
    for format in [TextureFormat::Bc7Unorm, TextureFormat::Astc4x4Unorm] {
        let mut block = [255; 16];
        let red = if format == TextureFormat::Bc7Unorm {
            block[0] = 0xc0;
            (0x20u128 | (0x3fff << 8) | (0xffff << 50)).to_le_bytes()
        } else {
            block[..2].copy_from_slice(&[0xfc, 0xfd]);
            let mut red = block;
            red[10..14].fill(0);
            red
        };
        let mut data = block.repeat(79);
        data.extend(red);
        let d = desc(size, format);
        assert_eq!(
            s.texture(d, vec![0; 1279], || panic!("bad payload")),
            Err(ResourceError::InvalidLength)
        );
        let mut fallback = false;
        let t = s
            .texture(d, data, || {
                fallback = true;
                let mut rgba = WHITE.repeat(1072);
                rgba.extend(RED);
                rgba
            })
            .unwrap();
        assert!(!must_fallback || fallback);
        let (id, r) = quad(
            s,
            v,
            QuadInstance {
                size: [37., 29.],
                ..Default::default()
            },
            t,
        )?;
        assert_eq!(r.uploaded_texture_bytes, if fallback { 4292 } else { 1280 });
        println!(
            "{format:?} fallback={fallback} bytes={}",
            r.uploaded_texture_bytes
        );
        verify(s, r, id, &format!("{format:?} 37x29"), |x, y| {
            if (x, y) == (36, 28) { RED } else { WHITE }
        })?;
    }
    Ok(())
}
fn upload(id: BufferId, data: &[u8]) -> FrameCommand<'_> {
    UploadBuffer {
        id,
        offset: 0,
        data,
    }
}
fn instanced(s: &mut Submitter<'_, '_, impl GpuDevice>) -> Result<(), Error> {
    let vertices = s.buffer(g::BufferKind::Vertex, 24)?;
    let indices = s.buffer(g::BufferKind::Index16, 6)?;
    let instances = s.buffer(g::BufferKind::Vertex, 32)?;
    let output = s.buffer(g::BufferKind::Storage, 16)?;
    let bytes = code("Engine-compute-sequence");
    s.kernel(
        2,
        &g::ComputeKernel::parse(
            &bytes,
            "sequence",
            &super::layout(Stage::Compute, &[(Kind::WriteBuffer, 0, 4)]),
        )?,
    )?;
    let v = view(6, [8; 2], CameraKey::WINDOW);
    let id = capture(s, v);
    let rb = s.captures.buffer(output, 0, 16).unwrap();
    let idx = [0u16, 1, 2];
    let red = [1f32, 0., 0., 1.];
    let mesh = MeshDraw {
        vertices,
        indices,
        instance_buffer: Some((instances, 0)),
        mirror: Indices::U16(&idx),
        instances: 2,
        material: Material {
            shader: 1,
            blend: BlendMode::Opaque,
            vertex: &[],
            fragment: &[Binding::Uniform(0, bytemuck::bytes_of(&red))],
        },
    };
    let mut r = s.submit_offscreen(&[
        upload(
            vertices,
            bytemuck::cast_slice(&[-1f32, -1., 3., -1., -1., 3.]),
        ),
        upload(indices, bytemuck::cast_slice(&idx)),
        upload(
            instances,
            bytemuck::cast_slice(&[0f32, 0., 2., 0., 0., 0., 0.5, 0.]),
        ),
        Compute {
            kernel: 2,
            groups: [4, 1, 1],
            bindings: &[Binding::WriteStorage(0, output)],
        },
        Begin(v),
        Mesh(mesh),
        Resolve,
        Capture(id),
        Capture(rb),
    ])?;
    s.poll(&mut r, true)?;
    assert_eq!((r.completed_captures, r.drawn_objects), (2, 2));
    let Some(CaptureState::Ready(frame)) = s.captures.remove(id) else {
        panic!("mesh")
    };
    assert_eq!(frame.rgba8, RED.repeat(64));
    sample("instanced mesh", &frame.rgba8, 0);
    let Some(CaptureState::BufferReady(bytes)) = s.captures.remove(rb) else {
        panic!("compute")
    };
    assert_eq!(
        bytes,
        (0x12340000u32..0x12340004)
            .flat_map(u32::to_ne_bytes)
            .collect::<Vec<_>>()
    );
    sample("compute before render", &bytes, 0);
    Ok(())
}
