//! Used by both the downstream Metal host and the standalone backend tests.
use pipit_gpu::*;

const PATCH: Rect = Rect {
    x: 2,
    y: 1,
    width: 3,
    height: 1,
};
const STRIPE: [[u8; 4]; 3] = [[245, 31, 92, 255], [230, 15, 55, 255], [213, 42, 114, 255]];

// Pixel-center linear sampling with clamp-to-edge. Work in linear space even
// for sRGB images; the GPU's intermediate eight-bit rounding has a small tolerance.
fn resize(input: &[[f32; 4]], [w, h]: [usize; 2], [ow, oh]: [usize; 2]) -> Vec<[f32; 4]> {
    let axis = |i: usize, src: usize, dst: usize| {
        let p = ((i as f32 + 0.5) * src as f32 / dst as f32 - 0.5).max(0.);
        let lo = p as usize;
        (lo, (lo + 1).min(src - 1), p.fract())
    };
    (0..ow * oh)
        .map(|i| {
            let (x, xx, u) = axis(i % ow, w, ow);
            let (y, yy, v) = axis(i / ow, h, oh);
            std::array::from_fn(|c| {
                let line = |j: usize| input[j * w + x][c] * (1. - u) + input[j * w + xx][c] * u;
                line(y) * (1. - v) + line(yy) * v
            })
        })
        .collect()
}

fn verify(reference: &[[u8; 4]], format: TextureFormat, outputs: &[[u8; 256]; 3]) {
    let mut linear: Vec<_> = reference
        .iter()
        .map(|p| {
            std::array::from_fn(|c| {
                let value = p[c] as f32 / 255.;
                if format == TextureFormat::Rgba8UnormSrgb && c < 3 {
                    if value <= 0.04045 {
                        value / 12.92
                    } else {
                        ((value + 0.055) / 1.055).powf(2.4)
                    }
                } else {
                    value
                }
            })
        })
        .collect();
    let mut size = [7, 5];
    for (level, pixels) in outputs.iter().enumerate() {
        let expected = resize(&linear, size, [8, 8]);
        for (i, (p, e)) in pixels.as_chunks::<4>().0.iter().zip(expected).enumerate() {
            let e = e.map(|v| (255. * v).round() as u8);
            assert!(
                p.iter().zip(e).all(|(v, r)| v.abs_diff(r) <= 2),
                "{format:?} LOD{level} pixel {i} {p:?} vs {e:?}"
            );
        }
        for other in &outputs[..level] {
            assert!(pixels.iter().zip(other).any(|(a, b)| a.abs_diff(*b) > 8));
        }
        let next = size.map(|n| (n / 2).max(1));
        linear = resize(&linear, size, next);
        size = next;
    }
}

pub fn exercise<D: GpuDevice>(
    d: &mut D,
    program: &Program<'_>,
    pipe: CustomPipelineId<'_>,
    target: GpuTextureId,
    sampler: GpuSamplerId,
    format: TextureFormat,
    mut sample: impl FnMut(&str, &[u8], u8),
) -> Result<(), Error> {
    let texture = d.gpu_texture(TextureDesc {
        size: [7, 5],
        format,
        usage: TextureUsage::Mipmapped,
        samples: SampleCount::One,
    })?;
    let mut pattern: Vec<_> = (0..35u8)
        .map(|i| {
            let (x, y) = (i % 7, i / 7);
            [
                20 + x * 32,
                18 + y * 53,
                if (x + y).is_multiple_of(2) { 65 } else { 187 },
                255,
            ]
        })
        .collect();
    let _ = d.frame(|f| f.write_texture(texture, pattern.as_flattened()))?;
    let render = |d: &mut D, level: usize| {
        let params = [level as f32, 0., 0., 0.].map(f32::to_ne_bytes);
        d.frame(|f| {
            f.custom_pass(
                pipe,
                RenderTargets::new(target, LoadOp::Clear([0.; 4])),
                &CustomDrawPass {
                    program,
                    vertex: &[],
                    fragment: &[
                        ComputeBinding {
                            slot: 0,
                            resource: Resource::Sampled {
                                texture: texture.key(),
                                sampler: sampler.key(),
                            },
                        },
                        ComputeBinding {
                            slot: 0,
                            resource: Resource::Uniform(params.as_flattened()),
                        },
                    ],
                    blend: Blend::Opaque,
                    size: [8, 8],
                    draws: &[DrawStream::procedural(3, 1, Rect::full([8, 8]))],
                },
            )
        })
    };
    let mut initial = [[0; 256]; 3];
    for patched in [false, true] {
        if patched {
            let _ = d.frame(|f| f.patch_texture(texture, PATCH, STRIPE.as_flattened()))?;
            pattern[9..12].copy_from_slice(&STRIPE);
        }
        let mut base = [0; 140];
        d.read_texture(texture, &mut base)?;
        assert_eq!(base.as_slice(), pattern.as_flattened());
        let mut outputs = [[0; 256]; 3];
        for (level, pixels) in outputs.iter_mut().enumerate() {
            let _ = render(d, level)?;
            d.read_texture(target, pixels)?;
            if patched {
                assert_ne!(*pixels, initial[level], "stale LOD{level}");
            }
            sample(
                &format!("{format:?} NPOT patch={patched} LOD{level}"),
                pixels,
                1,
            );
        }
        verify(&pattern, format, &outputs);
        initial = outputs;
    }
    assert!(
        d.frame(|f| {
            f.patch_texture(texture, PATCH, &[0; 12])?;
            Err(Error::InvalidDispatch)
        })
        .is_err()
    );
    let _ = render(d, 2)?;
    let mut after = [0; 256];
    d.read_texture(target, &mut after)?;
    assert_eq!(after, initial[2]);
    d.release_texture(texture)
}
