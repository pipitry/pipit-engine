use super::*;
use pipit_ui::gpu::Submitter;

fn emit(
    gpu: &mut impl GpuDevice,
    target: GpuTextureId,
    submit: &mut Submitter<'_>,
    list: DisplayList,
    image: Option<GpuTextureId>,
) -> Result<(), Error> {
    let mut e = UiEmitter::new(Stamp::default(), [16, 16]).expect("atlas");
    e.set_image(
        "tiles",
        Image {
            id: 42,
            size: [3, 3],
        },
    );
    let frame = e.emit(&list, surface()).expect("emit");
    let _ = submit.submit(
        gpu,
        &frame,
        target,
        CLEAR,
        |key| {
            assert_eq!(key, 42);
            Ok(image.expect("image"))
        },
        |_, _| panic!("unexpected slot"),
    )?;
    Ok(())
}

// Reference distance in physical pixel coordinates. Derivatives are computed
// independently from the four pixel centers of each 2x2 fragment quad.
fn sdf(x: u32, y: u32, radius: [f32; 4]) -> f32 {
    let x = x as f32 + 0.5 - 48.;
    let y = y as f32 + 0.5 - 32.;
    let r = match (x < 0., y < 0.) {
        (true, true) => radius[0],
        (false, true) => radius[1],
        (false, false) => radius[2],
        (true, false) => radius[3],
    };
    let (a, b) = (x.abs() - 32. + r, y.abs() - 24. + r);
    if a > 0. && b > 0. {
        a.hypot(b) - r
    } else {
        a.max(b) - r
    }
}
fn byte(n: f32) -> u8 {
    (n * 255.).round() as u8
}
fn bounds(x: u32, y: u32) -> bool {
    (16..80).contains(&x) && (8..56).contains(&y)
}
fn shapes(
    gpu: &mut impl GpuDevice,
    target: GpuTextureId,
    submit: &mut Submitter<'_>,
) -> Result<(), Error> {
    let area = rect(8., 4., 32., 24.);
    let radius = [10., 7., 4., 0.];
    emit(
        gpu,
        target,
        submit,
        list(vec![Cmd::Rect {
            rect: area,
            color: RED,
            radius,
        }]),
        None,
    )?;
    compare(gpu, target, "panel/4 radii/AA", 1, |x, y| {
        if !bounds(x, y) {
            return BLACK;
        }
        let d = |x, y| sdf(x, y, [20., 14., 8., 0.]);
        let w = (d(x, y) - d(x ^ 1, y)).abs() + (d(x, y) - d(x, y ^ 1)).abs();
        [byte(0.5 - d(x, y) / w.max(1e-5)), 0, 0, 255]
    })?;
    let border = ComputedBorder {
        top_width: 1.,
        right_width: 2.,
        bottom_width: 3.,
        left_width: 4.,
        top_color: RED,
        right_color: GREEN,
        bottom_color: BLUE,
        left_color: WHITE,
        radius: [0.; 4],
    };
    emit(
        gpu,
        target,
        submit,
        list(vec![Cmd::Border { rect: area, border }]),
        None,
    )?;
    compare(gpu, target, "border/4 widths and miters", 0, |x, y| {
        if !bounds(x, y) {
            return BLACK;
        }
        let edges = [
            (2 * y - 15) * 12,
            (159 - 2 * x) * 6,
            (111 - 2 * y) * 4,
            (2 * x - 31) * 3,
        ];
        let min = edges.iter().min().expect("four sides");
        if *min >= 48 {
            return BLACK;
        }
        let index = edges.iter().position(|d| d == min).expect("edge");
        [
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [255; 4],
        ][index]
    })?;
    let ring = ComputedBorder {
        top_width: 2.,
        right_width: 2.,
        bottom_width: 2.,
        left_width: 2.,
        top_color: RED,
        right_color: RED,
        bottom_color: RED,
        left_color: RED,
        radius: [8.; 4],
    };
    emit(
        gpu,
        target,
        submit,
        list(vec![Cmd::Border {
            rect: area,
            border: ring,
        }]),
        None,
    )?;
    compare(gpu, target, "rounded border", 1, |x, y| {
        if !bounds(x, y) {
            return BLACK;
        }
        let d = |x, y| sdf(x, y, [16.; 4]);
        let w = (d(x, y) - d(x ^ 1, y)).abs() + (d(x, y) - d(x, y ^ 1)).abs();
        let a = |v: f32| (0.5 - v / w.max(1e-5)).clamp(0., 1.);
        [byte(a(d(x, y)) - a(d(x, y) + 4.)), 0, 0, 255]
    })?;
    shadows(gpu, target, submit, area)
}

fn shadows(
    gpu: &mut impl GpuDevice,
    target: GpuTextureId,
    submit: &mut Submitter<'_>,
    area: LayoutBox,
) -> Result<(), Error> {
    for inset in [false, true] {
        let shadow = ComputedBoxShadow {
            offset_x: 2.,
            offset_y: 0.,
            blur: 2.,
            spread: 1.,
            color: BLUE,
            inset,
        };
        emit(
            gpu,
            target,
            submit,
            list(vec![Cmd::BoxShadow {
                rect: area,
                radius: [0.; 4],
                shadow,
            }]),
            None,
        )?;
        compare(
            gpu,
            target,
            if inset {
                "inset shadow"
            } else {
                "outer shadow"
            },
            1,
            |x, y| {
                if bounds(x, y) != inset {
                    return BLACK;
                }
                let d = if inset {
                    // Contracting a sharp box keeps radius zero: use the
                    // nearest point on the shifted 60 x 44 inner rectangle.
                    let dx = (x as f32 + 0.5 - 52.).abs() - 30.;
                    let dy = (y as f32 + 0.5 - 32.).abs() - 22.;
                    dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.)
                } else {
                    sdf(x.saturating_sub(4), y, [0.; 4]) - 2.
                };
                let t = (0.5 + d / 8.).clamp(0., 1.);
                let a = t * t * (3. - 2. * t);
                [0, 0, byte(if inset { a } else { 1. - a }), 255]
            },
        )?;
    }
    Ok(())
}

fn paint(
    gpu: &mut impl GpuDevice,
    target: GpuTextureId,
    submit: &mut Submitter<'_>,
    image: GpuTextureId,
    tiles: [[u8; 4]; 9],
) -> Result<(), Error> {
    let stops = [(RED, 0.25), (GREEN, 0.5), (BLUE, 0.75)]
        .map(|(color, t)| GradientStop {
            color,
            position: Some(t),
        })
        .to_vec();
    let gradient = LinearGradient {
        angle_deg: 90.,
        stops,
    };
    emit(
        gpu,
        target,
        submit,
        list(vec![
            Cmd::PushOpacity(0.5),
            Cmd::LinearGradient {
                rect: rect(0., 0., 47.5, 32.),
                gradient,
                radius: [0.; 4],
            },
            Cmd::PopOpacity,
        ]),
        None,
    )?;
    compare(gpu, target, "gradient/stops/half-open", 1, |x, _| {
        if x >= 95 {
            return BLACK;
        }
        let t = 4. * (x as f32 + 0.5) / 95.;
        [
            byte(0.5 * (2. - t).clamp(0., 1.)),
            byte(0.5 * (1. - (t - 2.).abs())),
            byte(0.5 * (t - 2.).clamp(0., 1.)),
            255,
        ]
    })?;
    let img = |rect, image_rect, tint| Cmd::Image {
        rect,
        src: "tiles".into(),
        image_rect,
        tint,
        radius: [0.; 4],
    };
    let tile = ImageRect {
        x: 1.,
        y: 1.,
        width: 1.,
        height: 1.,
    };
    let slice = NineSlice {
        top: 1.,
        right: 1.,
        bottom: 1.,
        left: 1.,
        fill: true,
    };
    emit(
        gpu,
        target,
        submit,
        list(vec![
            img(rect(0., 0., 1.5, 1.5), None, WHITE),
            img(
                rect(0., 2., 12., 12.),
                Some(tile),
                CssColor { a: 0.5, ..GREEN },
            ),
            Cmd::NineSlice {
                rect: rect(16., 2., 24., 24.),
                slice,
                src: "tiles".into(),
                image_rect: None,
                tint: WHITE,
            },
        ]),
        Some(image),
    )?;
    compare(gpu, target, "image/UV/tint/9-slice", 1, |x, y| {
        if x < 3 && y < 3 {
            return tiles[(x + y * 3) as usize];
        }
        if x < 24 && (4..28).contains(&y) {
            return [0, tiles[4][1] / 2, 0, 255];
        }
        if (32..80).contains(&x) && (4..52).contains(&y) {
            let band = |v| {
                if v < 2 {
                    0
                } else if v >= 46 {
                    2
                } else {
                    1
                }
            };
            return tiles[band(x - 32) + 3 * band(y - 4)];
        }
        BLACK
    })?;
    emit(
        gpu,
        target,
        submit,
        list(vec![
            Cmd::PushClip {
                rect: rect(6., 7., 13., 10.),
            },
            Cmd::PushOpacity(0.5),
            Cmd::PushOpacity(0.5),
            Cmd::PushTransform {
                matrix: [0., 1., -1., 0., 20., 2.],
            },
            panel(rect(0., 0., 10., 12.), WHITE),
            Cmd::PopTransform,
            Cmd::PopOpacity,
            Cmd::PopOpacity,
            Cmd::PopClip,
        ]),
        None,
    )?;
    compare(gpu, target, "affine/scissor/opacity", 1, |x, y| {
        if (16..38).contains(&x) && (14..24).contains(&y) {
            [64, 64, 64, 255]
        } else {
            BLACK
        }
    })?;
    Ok(())
}

fn glyph(
    gpu: &mut impl GpuDevice,
    target: GpuTextureId,
    submit: &mut Submitter<'_>,
) -> Result<(), Error> {
    let glyph = Cmd::TextRun {
        node: Document::new().root(),
        rect: rect(4., 4., 20., 12.),
        text: "AZB".into(),
        font_family: String::new(),
        font_weight: 400,
        font_size: 4.,
        line_height: None,
        letter_spacing: 0.,
        text_align: Default::default(),
        white_space: Default::default(),
        word_break: Default::default(),
        color: RED,
        shadow: Some(ComputedTextShadow {
            offset_x: 0.,
            offset_y: 6.,
            blur: 1.,
            color: BLUE,
        }),
    };
    emit(gpu, target, submit, list(vec![glyph]), None)?;
    compare(
        gpu,
        target,
        "R8 glyph/clamp/blurred text shadow",
        1,
        |x, y| {
            let ink = |x: i32, y: i32| {
                if !(8..16).contains(&y) {
                    0
                } else if (8..16).contains(&x) {
                    255
                } else if (16..24).contains(&x) {
                    96
                } else {
                    0
                }
            };
            let (x, y) = (x as i32, y as i32);
            let mut inverse = 1.;
            for (left, value) in [(8, 255.), (16, 96.)] {
                let kernel = |v| match v {
                    -2..=1 | 6..=9 => {
                        if (0..8).contains(&v) {
                            0.75
                        } else {
                            0.25
                        }
                    }
                    2..=5 => 1.,
                    _ => 0.,
                };
                inverse *= 1. - value / 255. * kernel(x - left) * kernel(y - 20);
            }
            [ink(x, y), 0, byte(1. - inverse), 255]
        },
    )
}

fn canvas(
    gpu: &mut impl GpuDevice,
    target: GpuTextureId,
    submit: &mut Submitter<'_>,
    program: &Program<'_>,
) -> Result<(), Error> {
    let mut doc = Document::new();
    let area = rect(4., 4., 24., 24.);
    let mut scene = list(vec![panel(rect(0., 0., 48., 32.), RED)]);
    let clips = [
        rect(8., 0., 40., 16.),
        rect(8., 16., 40., 16.),
        rect(14., 6., 4., 4.),
    ];
    for (index, clip) in clips.into_iter().enumerate() {
        if index == 2 {
            scene.commands.push(panel(rect(14., 0., 4., 32.), BLUE));
        }
        let node = doc.create_element(doc.root(), "canvas");
        let slot_id = CustomSlotId(format!("scene{index}"));
        scene.commands.push(Cmd::CustomSlot {
            node,
            slot_id: slot_id.clone(),
            rect: area,
        });
        scene.canvas_slots.push(CanvasSlotInfo {
            node,
            slot_id,
            rect: area,
            clip_rect: Some(clip),
            visible: true,
            paint_order: scene.commands.len() - 1,
        });
    }
    let mut e = UiEmitter::new(Stamp::default(), [16, 16]).expect("atlas");
    let host = CanvasQuad::new(gpu, program, area, GREEN)?;
    let f = e.emit(&scene, surface()).expect("canvas emit");
    assert!(f.slot_breaks.iter().map(|s| s.before_batch).eq([1, 1, 2]));
    assert_eq!(f.batches.len(), 2);
    // A failed callback must not commit a new upload cursor or the preceding
    // background draw. The retry below must still upload this frame.
    let before = gpu.stats().submitted;
    let cancelled = submit.submit(
        gpu,
        &f,
        target,
        CLEAR,
        |_| unreachable!(),
        |_, _| Err(Error::Graphics("cancel")),
    );
    assert_eq!(cancelled, Err(Error::Graphics("cancel")));
    assert_eq!(gpu.stats().submitted, before);
    let mut hits = 0;
    let (_, retry) = submit.submit(
        gpu,
        &f,
        target,
        CLEAR,
        |_| unreachable!(),
        |cmd, slot| {
            assert_eq!(
                slot.scissor,
                [[16, 8, 40, 24], [16, 32, 40, 24], [28, 12, 8, 8]][hits]
            );
            hits += 1;
            host.draw(cmd, target, slot.scissor)
        },
    )?;
    assert_eq!(hits, 3);
    assert_eq!(retry.instance_bytes, f.bytes().len());
    compare(
        gpu,
        target,
        "canvas x3: consecutive + trailing",
        0,
        |x, y| match (x, y) {
            (28..36, 12..20) => [0, 255, 0, 255],
            (28..36, _) => [0, 0, 255, 255],
            (16..56, 8..56) => [0, 255, 0, 255],
            _ => [255, 0, 0, 255],
        },
    )?;
    host.release(gpu)
}

pub fn run(
    gpu: &mut impl GpuDevice,
    target: GpuTextureId,
    submit: &mut Submitter<'_>,
    program: &Program<'_>,
) -> Result<(), Error> {
    let image = gpu.gpu_texture(TextureDesc {
        size: [3, 3],
        usage: TextureUsage::Sampled,
        ..TARGET
    })?;
    let tiles = [0u8, 1, 2, 3, 4, 5, 6, 7, 8].map(|v| [v * 20, 255 - v * 16, v * 30, 255]);
    let _ = gpu.frame(|cmd| cmd.write_texture(image, tiles.as_flattened()))?;
    shapes(gpu, target, submit)?;
    paint(gpu, target, submit, image, tiles)?;
    super::slices::fractional(gpu, target, submit, image)?;
    glyph(gpu, target, submit)?;
    canvas(gpu, target, submit, program)?;
    gpu.release_texture(image)
}
