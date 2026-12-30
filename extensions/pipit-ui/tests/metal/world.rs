//! Compare real, nonuniform font rasters with the CPU atlas before and after
//! re-hinting. This checks byte packing and row pitch, not just solid stamps.
use super::*;
use pipit_ui::{
    FontBook, Ttf,
    css::Affine2D,
    text::{FaceId, TextStyle, TtfHost, WorldText, WorldTextLayout},
};

pub fn run(
    gpu: &mut GraphicsDevice<'_>,
    target: GpuTextureId,
    program: &Program<'_>,
    patch: &Program<'_>,
) -> Result<(), Error> {
    let host = TtfHost::new().expect("TTF");
    let open = |var: &str, default: &str| {
        let path = std::env::var_os(var).map_or_else(|| PathBuf::from(default), PathBuf::from);
        Ttf::scalable(&host, fs::read(path).expect("font bytes"), 14.).expect("14pt")
    };
    let mut book = FontBook::new(open(
        "PIPIT_TEXT_FONT",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
    ));
    let digits = book.add(open(
        "PIPIT_TEXT_DIGITS_FONT",
        "/System/Library/Fonts/Supplemental/Courier New.ttf",
    ));
    let cjk = book.add(open(
        "PIPIT_TEXT_CJK_FONT",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
    ));
    book.chain("", 400, &[FaceId::default(), cjk], Some(digits))
        .expect("chain");
    let mut emitter = UiEmitter::with_fonts(book, [128, 64]).expect("atlas");
    let mut submit = Submitter::new(gpu, program, patch, [128, 64], 8)?;
    let mut layout = WorldTextLayout::default();
    for scale in [1., 2.] {
        let style = TextStyle {
            size: 14.,
            spacing: 1.,
            ..Default::default()
        };
        emitter
            .layout_world(&mut layout, "A9中", style, scale)
            .expect("layout");
        assert!(
            layout
                .glyphs()
                .iter()
                .map(|g| g.key.face)
                .eq([FaceId::default(), digits, cjk])
        );
        let surface = Viewport {
            width: 96. / scale,
            height: 64. / scale,
            scale_factor: scale,
            ..Default::default()
        }
        .into();
        let label = WorldText {
            layout: &layout,
            transform: Affine2D::translation(2., 2.),
            color: WHITE,
        };
        let f = emitter.emit_world(&[label], surface).expect("world frame");
        let (_, upload) = submit.submit(
            gpu,
            &f,
            target,
            CLEAR,
            |_| unreachable!(),
            |_, _| unreachable!(),
        )?;
        assert_eq!(f.instances.len(), 3);
        if scale == 2. {
            assert!((1..8192).contains(&upload.atlas_bytes));
        }
        println!("TTF scale={scale}x {upload:?}");
        compare(gpu, target, "world TTF A9中", 2, |x, y| {
            let mut alpha = 0;
            for item in f.instances {
                let [l, t, w, h] = item.rect;
                let u = ((x as f32 + 0.5) / scale - 2. - l) / w;
                let v = ((y as f32 + 0.5) / scale - 2. - t) / h;
                if (0.0..1.).contains(&u) && (0.0..1.).contains(&v) {
                    alpha = sample(f.atlas_pixels, item.uv, u, v);
                }
            }
            [alpha, alpha, alpha, 255]
        })?;
    }
    submit.release(gpu)
}

fn sample(bytes: &[u8], [l, t, r, b]: [f32; 4], u: f32, v: f32) -> u8 {
    let x = ((l + (r - l) * u) * 128. - 0.5).clamp(l * 128., r * 128. - 1.);
    let y = ((t + (b - t) * v) * 64. - 0.5).clamp(t * 64., b * 64. - 1.);
    let row = |y: usize| {
        let stride = y * 128;
        bytes[stride + x.floor() as usize] as f32 * (1. - x.fract())
            + bytes[stride + x.ceil() as usize] as f32 * x.fract()
    };
    (row(y.floor() as usize) * (1. - y.fract()) + row(y.ceil() as usize) * y.fract()).round() as u8
}
