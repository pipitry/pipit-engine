use pipit_ui::{
    Error, FontBook, Rasterizer, UiEmitter, UiRuntime,
    css::{Affine2D, CssColor, TextAlign, WhiteSpace, WordBreak},
    dom::{Document, Viewport},
    text::{Bitmap, Error as TextError, FaceId, TextStyle, WorldText, WorldTextLayout},
};

struct Stamp(u8);
impl Rasterizer for Stamp {
    fn advance_em(&self, _: char) -> f32 {
        self.0 as f32 / 8.
    }
    fn height_em(&self) -> f32 {
        1.
    }
    fn has_glyph(&self, ch: char) -> bool {
        self.0 == 8 || ch.is_ascii()
    }
    fn kerning_em(&self, a: char, b: char) -> f32 {
        if (a, b) == ('A', 'V') { -0.125 } else { 0. }
    }
    fn rasterize(&mut self, ch: char) -> Result<Bitmap<'_>, TextError> {
        Ok(Bitmap {
            width: 1,
            height: 1,
            pixels: match ch {
                'B' => b"B",
                'C' => b"C",
                _ => std::slice::from_ref(&self.0),
            },
        })
    }
}
fn label(layout: &WorldTextLayout) -> WorldText<'_> {
    WorldText {
        layout,
        transform: Affine2D::translation(8., 5.),
        color: CssColor::WHITE,
    }
}
fn style() -> TextStyle<'static> {
    TextStyle {
        size: 8.,
        line_height: Some(10.),
        ..Default::default()
    }
}

struct Probe(bool);
impl Rasterizer for Probe {
    fn advance_em(&self, _: char) -> f32 {
        0.5
    }
    fn height_em(&self) -> f32 {
        1.
    }
    fn has_glyph(&self, ch: char) -> bool {
        self.0 || ch.is_ascii()
    }
    fn kerning_em(&self, a: char, b: char) -> f32 {
        match (a, b) {
            ('A', 'V') => -0.125,
            ('1', '2') => 0.,
            _ => panic!("unexpected kerning across faces or lines: {a}{b}"),
        }
    }
    fn rasterize(&mut self, _: char) -> Result<Bitmap<'_>, TextError> {
        unreachable!()
    }
}

#[test]
fn kerning_queries_never_cross_faces_or_lines() {
    let mut book = FontBook::new(Probe(false));
    let digits = book.add(Probe(false));
    let cjk = book.add(Probe(true));
    book.chain("", 400, &[FaceId::default(), cjk], Some(digits))
        .unwrap();
    let mut e = UiEmitter::with_fonts(book, [8, 1]).unwrap();
    let mut layout = WorldTextLayout::default();
    e.layout_world(&mut layout, "AV12中A\nA", style(), 1.)
        .unwrap();
    let cells = layout.glyphs();
    let latin = FaceId::default();
    assert!(
        cells
            .iter()
            .map(|g| g.key.face)
            .eq([latin, latin, digits, digits, cjk, latin, latin])
    );
    assert!(
        cells
            .iter()
            .map(|g| g.bounds.0[0])
            .eq([0., 3., 7., 11., 15., 19., 0.])
    );
    assert_eq!(cells[6].bounds.0[1], 11.);
}

#[test]
fn normal_wrap_never_invents_blank_lines() {
    let mut e = UiEmitter::new(Stamp(4), [8, 1]).unwrap();
    let mut layout = WorldTextLayout::default();
    for (text, width, lines, measured) in [
        (" AB", 8., 1., 8.),
        ("", 8., 1., 0.),
        ("    ", 8., 1., 0.),
        ("AB   ", 8., 1., 8.),
        ("A  ", 16., 1., 4.),
        ("  A B", 8., 2., 4.),
        ("\n\n", 8., 3., 0.),
        ("\r\n  \r\n AB\n", 8., 4., 8.),
        (" AB", 0., 2., 4.),
        (" AB", 3., 2., 4.),
    ] {
        let style = TextStyle {
            max_width: Some(width),
            ..style()
        };
        e.layout_world(&mut layout, text, style, 1.).unwrap();
        assert_eq!(layout.size().height, lines * 10., "{text:?} at {width}");
        assert_eq!(layout.size().width, measured, "{text:?} at {width}");
        assert_eq!(
            layout.glyphs().len(),
            text.chars().filter(|c| !c.is_whitespace()).count()
        );
    }
    let pre = TextStyle {
        white_space: WhiteSpace::PreWrap,
        max_width: Some(8.),
        ..style()
    };
    e.layout_world(&mut layout, "  A\r\n ", pre, 1.).unwrap();
    assert_eq!(layout.size().height, 30.);
    assert_eq!(layout.glyphs()[0].bounds.0[1], 11.);
}

#[test]
fn zero_advance_does_not_emit_a_blurred_quad_or_pin_ink() {
    use pipit_ui::{
        css::ComputedTextShadow,
        dom::{DisplayCommand, DisplayList, LayoutBox},
    };
    let mut list = DisplayList::default();
    list.commands.push(DisplayCommand::TextRun {
        node: Document::new().root(),
        rect: LayoutBox {
            width: 20.,
            height: 20.,
            ..Default::default()
        },
        text: "B".into(),
        font_family: String::new(),
        font_weight: 400,
        font_size: 8.,
        line_height: None,
        letter_spacing: 0.,
        text_align: Default::default(),
        white_space: Default::default(),
        word_break: Default::default(),
        color: CssColor::WHITE,
        shadow: Some(ComputedTextShadow {
            offset_x: 2.,
            offset_y: 2.,
            blur: 2.,
            color: CssColor::WHITE,
        }),
    });
    let mut ui = UiEmitter::new(Stamp(0), [2, 1]).unwrap();
    let f = ui.emit(&list, Viewport::default().into()).unwrap();
    assert!(
        f.instances.is_empty(),
        "degenerate glyph: {:?}",
        f.instances
    );
    assert!(ui.atlas().is_empty());
}

#[test]
fn world_rejects_nonfinite_geometry() {
    let mut e = UiEmitter::new(Stamp(4), [8, 1]).unwrap();
    let mut layout = WorldTextLayout::default();
    for n in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for invalid in [
            TextStyle { size: n, ..style() },
            TextStyle {
                spacing: n,
                ..style()
            },
            TextStyle {
                line_height: Some(n),
                ..style()
            },
            TextStyle {
                max_width: Some(n),
                ..style()
            },
        ] {
            assert_eq!(
                e.layout_world(&mut layout, "AB", invalid, 1.),
                Err(Error::Text(TextError::InvalidSize))
            );
        }
        e.layout_world(&mut layout, "AB", style(), 1.).unwrap();
        let bad = WorldText {
            transform: Affine2D::translation(n, 0.),
            ..label(&layout)
        };
        assert!(matches!(
            e.emit_world(&[bad], Viewport::default().into()),
            Err(Error::Text(TextError::InvalidSize))
        ));
        let invalid = Viewport {
            width: n,
            ..Default::default()
        };
        assert!(matches!(
            e.emit_world(&[label(&layout)], invalid.into()),
            Err(Error::Text(TextError::InvalidSize))
        ));
    }
    assert!(e.atlas().is_empty());
}

#[test]
fn weighted_faces_have_distinct_keys_and_share_pinning_with_dom() {
    let mut fonts = FontBook::new(Stamp(4));
    let bold = fonts.add(Stamp(5));
    let digits = fonts.add(Stamp(6));
    let cjk = fonts.add(Stamp(8));
    let regular = FaceId::default();
    fonts
        .chain("hud", 400, &[regular, cjk], Some(digits))
        .unwrap();
    fonts.chain("hud", 700, &[bold, cjk], Some(digits)).unwrap();
    let mut doc = Document::new();
    doc.add_css(
        "face",
        "span {font-family: hud; font-weight: 700; font-size: 8px;}",
    )
    .unwrap();
    let id = doc.create_element(doc.root(), "span");
    doc.set_text(id, "A1中");
    let mut ui = UiRuntime::with_fonts(doc, fonts, [4, 1]).expect("four shared atlas cells");
    assert!(ui.atlas().is_empty());
    let f = ui.prepare_frame().unwrap();
    assert_eq!(
        f.instances.iter().map(|q| q.rect[2]).collect::<Vec<_>>(),
        [5., 6., 8.]
    );
    let (doc, mut e) = ui.into_parts();
    let mut layout = WorldTextLayout::default();
    let style = TextStyle {
        family: "HUD",
        weight: 420,
        spacing: 1.,
        ..style()
    };
    e.layout_world(&mut layout, "A1中", style, 1.).unwrap();
    assert_eq!(layout.size().width, 20.);
    assert!(
        layout
            .glyphs()
            .iter()
            .map(|g| g.key.face)
            .eq([regular, digits, cjk])
    );
    let frame = e
        .emit_with_world(
            doc.display_list(),
            &[label(&layout)],
            Viewport::default().into(),
        )
        .unwrap();
    assert_eq!(frame.instances.len(), 6);
    assert_eq!(frame.atlas_pixels, [5, 6, 8, 4]);
    assert_ne!(frame.instances[0].uv, frame.instances[3].uv);
    assert_eq!(frame.instances[1].uv, frame.instances[4].uv);
    assert_eq!(frame.instances[3].translation, [8., 5.]);
}

#[test]
fn mixed_wrap_kerning_long_words_and_explicit_lines() {
    let mut e = UiEmitter::new(Stamp(4), [8, 1]).unwrap();
    let mut layout = WorldTextLayout::default();
    let style = TextStyle {
        max_width: Some(13.),
        spacing: 1.,
        align: TextAlign::Center,
        ..style()
    };
    e.layout_world(&mut layout, "AV ab中中文\r\nword\n", style, 1.)
        .unwrap();
    assert_eq!(layout.size().width, 9.);
    assert_eq!(layout.size().height, 70.);
    let positions: Vec<_> = layout.glyphs().iter().map(|g| &g.bounds.0[..2]).collect();
    assert_eq!(
        positions,
        [
            [2.5, 1.],
            [6.5, 1.],
            [2., 11.],
            [7., 11.],
            [2., 21.],
            [7., 21.],
            [4.5, 31.],
            [2., 41.],
            [7., 41.],
            [2., 51.],
            [7., 51.]
        ]
    );
    let anywhere = TextStyle {
        word_break: WordBreak::BreakAll,
        max_width: Some(14.),
        ..style
    };
    e.layout_world(&mut layout, "A BC", anywhere, 1.).unwrap();
    assert_eq!(layout.glyphs()[1].bounds.0[1], 1.);
    e.layout_world(
        &mut layout,
        "ABCD",
        TextStyle {
            white_space: WhiteSpace::NoWrap,
            ..style
        },
        1.,
    )
    .unwrap();
    assert_eq!(layout.size().width, 19.);
    assert_eq!(layout.size().height, 10.);
    assert!(e.atlas().is_empty());
}

#[test]
fn geometry_survives_eviction_but_not_changed_scale_or_emitter() {
    let mut e = UiEmitter::new(Stamp(b'A'), [2, 1]).unwrap();
    let mut a = WorldTextLayout::default();
    let mut b = WorldTextLayout::default();
    let surface = Viewport::default().into();
    let mut c = WorldTextLayout::default();
    e.layout_world(&mut a, "AB", style(), 1.).unwrap();
    e.layout_world(&mut b, "BC", style(), 1.).unwrap();
    e.layout_world(&mut c, "CA", style(), 1.).unwrap();
    let original = e.emit_world(&[label(&a)], surface).unwrap().instances[0].uv;
    e.emit_world(&[label(&b)], surface).unwrap();
    assert!(e.atlas().get('A').is_none());
    e.emit_world(&[label(&c)], surface).unwrap();
    assert_eq!(e.atlas().pixels(), b"CA");
    let frame = e.emit_world(&[label(&a)], surface).unwrap();
    assert_eq!(frame.uploads()[0].rect().width, 1);
    assert_ne!(frame.instances[0].uv, original);
    assert_eq!(frame.atlas_pixels, b"BA");
    let quads = frame.instances.to_vec();
    assert_eq!(quads.len(), a.glyphs().len());
    for (q, g) in quads.iter().zip(a.glyphs()) {
        let r = e.atlas().get_key(g.key).unwrap();
        assert_eq!(q.uv, [r.x as f32 / 2., 0., (r.x + 1) as f32 / 2., 1.]);
        assert_eq!(e.atlas().pixels()[r.x as usize], g.key.ch as u8);
    }
    let scaled = Viewport {
        scale_factor: 2.,
        ..Default::default()
    }
    .into();
    assert!(matches!(
        e.emit_world(&[label(&a)], scaled),
        Err(Error::Text(TextError::StaleLayout))
    ));
    let mut other = UiEmitter::new(Stamp(8), [2, 1]).unwrap();
    assert!(matches!(
        other.emit_world(&[label(&a)], surface),
        Err(Error::Text(TextError::StaleLayout))
    ));
}
