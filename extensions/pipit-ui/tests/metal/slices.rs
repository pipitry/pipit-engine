use super::*;
use pipit_ui::gpu::Submitter;

pub fn fractional(
    gpu: &mut impl GpuDevice,
    target: GpuTextureId,
    submit: &mut Submitter<'_>,
    image: GpuTextureId,
) -> Result<(), Error> {
    let _ = gpu.frame(|cmd| cmd.write_texture(image, &[255; 36]))?;
    let mut e = UiEmitter::new(Stamp::default(), [16, 16]).expect("atlas");
    e.set_image(
        "white",
        Image {
            id: 1,
            size: [3, 3],
        },
    );
    for scale in [1.25, 1.5] {
        let vp = Viewport {
            width: 96. / scale,
            height: 64. / scale,
            scale_factor: scale,
            ..Default::default()
        };
        for alpha in [255u8, 128] {
            let cmds = list(vec![Cmd::NineSlice {
                rect: rect(4., 4., 32., 24.),
                slice: NineSlice {
                    left: 1.,
                    top: 1.,
                    right: 1.,
                    bottom: 1.,
                    fill: true,
                },
                src: "white".into(),
                image_rect: None,
                tint: CssColor {
                    a: f32::from(alpha) / 255.,
                    ..WHITE
                },
            }]);
            let f = e.emit(&cmds, vp.into()).expect("sliced white");
            assert_eq!(f.instances.len(), 9);
            let _ = submit.submit(gpu, &f, target, CLEAR, |_| Ok(image), |_, _| unreachable!())?;
            let p = (scale * 4.) as u32;
            compare(
                gpu,
                target,
                &format!("9-slice {scale}x alpha={alpha}"),
                0,
                |x, y| {
                    if (p..9 * p).contains(&x) && (p..7 * p).contains(&y) {
                        [alpha, alpha, alpha, 255]
                    } else {
                        BLACK
                    }
                },
            )?;
        }
    }
    Ok(())
}
