use super::*;
use pipit_ui::gpu::Submitter;
use pipit_ui::{GradientColorSpace, RadialGradient};

fn stops(colors: &[CssColor]) -> Vec<GradientStop> {
    colors
        .iter()
        .map(|&color| GradientStop {
            color,
            position: None,
        })
        .collect()
}

fn reference() -> DisplayList {
    let transparent = CssColor {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 0.,
    };
    let ramp = stops(&[transparent, CssColor { a: 0.4, ..WHITE }]);
    let radius = [0.; 4];
    let mut scene = list(vec![
        Cmd::LinearGradient {
            rect: rect(0., 60., 100., 60.),
            gradient: LinearGradient {
                angle_deg: 90.,
                stops: ramp.clone(),
            },
            radius,
        },
        Cmd::RadialGradient {
            rect: rect(110., 60., 100., 60.),
            gradient: RadialGradient::closest_side(ramp),
            radius,
        },
        Cmd::BoxShadow {
            rect: rect(280., 60., 50., 60.),
            shadow: ComputedBoxShadow {
                offset_x: 0.,
                offset_y: 0.,
                spread: 3.,
                blur: 40.,
                color: WHITE,
                inset: false,
            },
            radius,
        },
    ]);
    for (left, color_space) in [
        (0.5, GradientColorSpace::Srgb),
        (50.5, GradientColorSpace::Linear),
    ] {
        scene.commands.push(Cmd::RadialGradient {
            rect: rect(left, 0.5, 40., 40.),
            gradient: RadialGradient {
                anchor: [0.5, 0.5],
                offset: [-2., 2.],
                color_space,
                stops: stops(&[
                    CssColor {
                        a: 1.,
                        ..transparent
                    },
                    WHITE,
                    RED,
                ]),
            },
            radius: [4.; 4],
        });
    }
    scene
}

pub fn run(gpu: &mut impl GpuDevice, submit: &mut Submitter<'_>) -> Result<(), Error> {
    let target = gpu.gpu_texture(TextureDesc {
        size: [400, 180],
        ..TARGET
    })?;
    let mut emitter = UiEmitter::new(Stamp::default(), [16, 16]).unwrap();
    let scene = reference();
    let frame = emitter
        .emit(
            &scene,
            Viewport {
                width: 400.,
                height: 180.,
                ..Default::default()
            }
            .into(),
        )
        .unwrap();
    let _ = submit.submit(
        gpu,
        &frame,
        target,
        LoadOp::Clear([0.; 4]),
        |_| unreachable!(),
        |_, _| unreachable!(),
    )?;
    let mut buf = vec![[0; 4]; 400 * 180];
    gpu.read_texture(target, buf.as_flattened_mut())?;
    let samples = [4, 96, 160, 190, 334, 353, 374].map(|x| buf[90 * 400 + x][3]);
    let [left, right, center, edge, near, far, outside] = samples.map(|v| v as f32 / 255.);
    println!("Metal UI y=90 linear/radial/halo alpha: {samples:?}");
    assert!(left < 0.04 && (0.35..0.41).contains(&right));
    assert!(center < 0.03 && (0.37..0.41).contains(&edge));
    assert!((0.40..0.51).contains(&near) && (0.10..0.20).contains(&far));
    assert_eq!(outside, 0.);
    // Center (28.5,12.5), nearest side 12px away. Halfway through each interval.
    let row = &buf[12 * 400..];
    for (x, value) in [(28, 128), (78, 188)] {
        println!("offset gradient x={x}: {:?}, {:?}", row[x + 3], row[x + 9]);
        assert_eq!(row[x], BLACK);
        for c in &row[x + 3][..3] {
            assert!(c.abs_diff(value) <= 1);
        }
        assert_eq!(row[x + 6], [255; 4]);
        assert_eq!(row[x + 9][0], 255);
        assert!(row[x + 9][1].abs_diff(value) <= 1);
        assert_eq!(row[x - 13], [255, 0, 0, 255]);
    }
    gpu.release_texture(target)
}
