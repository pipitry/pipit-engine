#![cfg(feature = "ttf")]

#[path = "text/physical.rs"]
mod physical;
mod support;

use pipit_ui::text::{Error, Metrics, Run, TextAtlas, TtfHost, layout};
use support::system_font;

#[test]
#[should_panic(expected = "no system font: set PIPIT_TEXT_CJK_FONT")]
fn strict_mode_rejects_missing_cjk_font() {
    support::find_font("PIPIT_TEXT_CJK_FONT", &[], true);
}

fn run(text: &str) -> Run<'_> {
    Run {
        text,
        visible: true,
        alpha: 255,
    }
}

fn ink(atlas: &TextAtlas<'_>, ch: char) -> usize {
    let r = atlas.atlas().get(ch).unwrap();
    let count = atlas
        .atlas()
        .pixels()
        .as_chunks::<128>()
        .0
        .iter()
        .skip(r.y as usize)
        .take(r.height as usize)
        .flat_map(|row| &row[r.x as usize..(r.x + r.width) as usize])
        .filter(|&&p| p > 0)
        .count();
    assert!(count > 0, "no ink for {ch}");
    count
}

#[test]
fn memory_font_r8_and_full_pin_failure() {
    let host = TtfHost::new().unwrap();
    let Some(mut font) = system_font(&host, false) else {
        return;
    };
    assert_eq!(font.measure("", 0), Ok(Metrics::default()));
    assert!(font.measure("A123", 0).unwrap().width > font.advance('A').unwrap());
    let a = font.rasterize('A').unwrap();
    let (w, h) = (a.width, a.height);
    let expected = a.pixels.to_vec();
    assert!(expected.iter().any(|&p| p != 0 && p != 255));
    let one = font.rasterize('1').unwrap();
    let (width, height) = (w.max(one.width), h.max(one.height));
    let mut atlas = TextAtlas::new(font, width, height).unwrap();
    atlas
        .prepare(&[
            Run {
                visible: false,
                ..run("B")
            },
            Run {
                alpha: 0,
                ..run("C")
            },
            run(" \n"),
        ])
        .unwrap();
    assert!(atlas.atlas().is_empty());
    assert!(atlas.take_dirty_uploads().is_none());
    atlas.prepare(&[run("A")]).unwrap();
    let r = atlas.atlas().get('A').unwrap();
    let upload = atlas.take_dirty_uploads().unwrap();
    assert_eq!(upload.rect(), r);
    assert!(upload.rows().flatten().eq(expected.iter()));
    let before = atlas.atlas().pixels().to_vec();
    assert_eq!(atlas.prepare(&[run("1"), run("A")]), Err(Error::Full));
    assert_eq!(atlas.atlas().get('A'), Some(r));
    assert_eq!(atlas.atlas().pixels(), before);
    assert!(atlas.take_dirty_uploads().is_none());
    atlas.prepare(&[run("1")]).unwrap();
    assert!(atlas.atlas().get('A').is_none());
    let replacement = atlas.atlas().get('1').unwrap();
    assert_eq!(atlas.take_dirty_uploads().unwrap().rect(), replacement);
    atlas.prepare(&[run("A")]).unwrap();
    assert!(
        atlas
            .take_dirty_uploads()
            .unwrap()
            .rows()
            .flatten()
            .eq(expected.iter())
    );
}

#[test]
fn counter_upload_payload() {
    let host = TtfHost::new().unwrap();
    let Some(font) = system_font(&host, false) else {
        return;
    };
    let mut atlas = TextAtlas::new(font, 128, 128).unwrap();
    let mut bytes = 0usize;
    let mut writes = 0;
    for n in 0..1000 {
        let label = n.to_string();
        atlas.prepare(&[run(&label)]).unwrap();
        if n < 10 {
            let ch = label.chars().next().unwrap();
            let r = atlas.atlas().get(ch).unwrap();
            let count = ink(&atlas, ch);
            let upload = atlas.take_dirty_uploads().unwrap();
            assert_eq!(upload.rect(), r);
            assert_eq!(upload.rows().flatten().filter(|&&p| p > 0).count(), count);
            bytes += upload.rows().map(<[u8]>::len).sum::<usize>();
            writes += 1;
        }
        assert!(atlas.take_dirty_uploads().is_none());
    }
    assert_eq!(atlas.atlas().len(), 10);
    assert_eq!(writes, 10);
    let full = atlas.atlas().pixels().len();
    assert!(bytes > 0 && bytes * 20 < writes * full);
    eprintln!(
        "0..999: {writes} writes, {bytes} R8 bytes vs {} (dirty frames) or {} (all frames)",
        writes * full,
        1000 * full
    );
    atlas.prepare(&[run("999")]).unwrap();
    assert!(atlas.take_dirty_uploads().is_none());
}

#[test]
fn mixed_cjk_wrap_and_rasterization() {
    let host = TtfHost::new().unwrap();
    let Some(font) = system_font(&host, true) else {
        return;
    };
    let text = "A中文 123 A中文 123";
    let line = font.measure(text, 0).unwrap();
    let width = font.measure("A中文 123", 0).unwrap().width + 4;
    let wrapped = font.measure(text, width).unwrap();
    assert!(line.baseline > 0 && line.baseline <= line.height);
    assert_eq!(wrapped.baseline, line.baseline);
    assert!(wrapped.height > line.height && wrapped.width <= width);
    let mut positions = Vec::new();
    let simple = layout(
        text,
        line.height,
        line.baseline,
        width,
        |ch| font.advance(ch),
        &mut positions,
    )
    .unwrap();
    assert!(simple.height > line.height && simple.width <= width);
    let mut atlas = TextAtlas::new(font, 128, 128).unwrap();
    atlas.prepare(&[run(text)]).unwrap();
    let counts: Vec<_> = "A中文123".chars().map(|ch| ink(&atlas, ch)).collect();
    assert_eq!(atlas.atlas().len(), counts.len());
    eprintln!("mixed: {line:?} -> {wrapped:?}, nonzero A中文123: {counts:?}");
    let upload = atlas.take_dirty_uploads().unwrap();
    assert_eq!(
        upload.rows().flatten().filter(|&&p| p > 0).count(),
        counts.iter().sum::<usize>()
    );
}

#[test]
fn native_fallback_kerning_and_scale_rehint() {
    use pipit_ui::{
        FontBook, Rasterizer, Ttf, UiRuntime,
        css::{Affine2D, CssColor},
        dom::{Document, Viewport},
        text::{FaceId, TextStyle, WorldText, WorldTextLayout},
    };
    let host = TtfHost::new().unwrap();
    let Some(latin) = support::font_path(false) else {
        return;
    };
    let Some(chinese) = support::font_path(true) else {
        return;
    };
    let numeric = std::path::Path::new("/System/Library/Fonts/Supplemental/Courier New.ttf");
    let open = |p: &std::path::Path| Ttf::scalable(&host, std::fs::read(p).unwrap(), 24.).unwrap();
    let primary = open(&latin);
    let kern = primary.kerning_em('A', 'V');
    assert!(kern < -0.01, "{} must kern AV: {kern}em", latin.display());
    let mut book = FontBook::new(primary);
    let digits = book.add(open(if numeric.is_file() { numeric } else { &latin }));
    let cjk = book.add(open(&chinese));
    book.chain("", 400, &[FaceId::default(), cjk], Some(digits))
        .unwrap();
    let mut doc = Document::new();
    let id = doc.create_element(doc.root(), "span");
    doc.set_text(id, "AV9中");
    let mut ui = UiRuntime::with_fonts(doc, book, [256, 128]).unwrap();
    let first = ui.prepare_frame().unwrap();
    assert_eq!(first.instances.len(), 4);
    // Kerning is a pen distance, not the width of the padded ink quad.
    let run = ui.text_layout(id).unwrap();
    let a = run.glyphs[0].bounds.0;
    let v = run.glyphs[1].bounds.0;
    assert!(
        v[0] < a[0] + a[2] - 0.16,
        "V must move left of the unkerned origin"
    );
    assert!((v[0] - a[0] - a[2] - kern * 16.).abs() < 0.001);
    let key = run.glyphs[0].key;
    assert_eq!(key.px, 16);
    let initial = ui.atlas().get_key(key).unwrap();
    let count = ui.document().layout_run_count();
    let vp = Viewport {
        scale_factor: 2.,
        ..Default::default()
    };
    assert!(ui.advance(1, vp, &[]).needs_redraw);
    assert!(ui.document().layout_run_count() > count);
    let resized = ui.prepare_frame().unwrap();
    assert_eq!(resized.uploads().len(), 1);
    let instances = resized.instances.to_vec();
    let key = ui.text_layout(id).unwrap().glyphs[0].key;
    assert_eq!(key.px, 32);
    let large = ui.atlas().get_key(key).unwrap();
    assert!(large.height > initial.height && large.width > initial.width);
    let (_, mut emitter) = ui.into_parts();
    let mut layout = WorldTextLayout::default();
    emitter
        .layout_world(&mut layout, "AV9中", TextStyle::default(), 2.)
        .unwrap();
    let keys: Vec<_> = layout.glyphs().iter().map(|g| g.key.face).collect();
    assert_eq!(keys, [FaceId::default(), FaceId::default(), digits, cjk]);
    let draw = WorldText {
        layout: &layout,
        transform: Affine2D::IDENTITY,
        color: CssColor::WHITE,
    };
    let world = emitter.emit_world(&[draw], vp.into()).unwrap();
    assert!(world.uploads().is_empty());
    assert_eq!(instances.len(), world.instances.len());
    for (q, w) in instances.iter().zip(world.instances) {
        assert_eq!(q.uv, w.uv);
        assert_eq!(q.rect, w.rect);
    }
    eprintln!(
        "TTF AV9中: faces={keys:?}, kerning={kern}em A={initial:?} -> {large:?}; reused DOM UVs"
    );
}

#[test]
fn same_string_alignment_then_scale_rehints_only_when_coverage_changes() {
    use pipit_ui::{
        UiRuntime,
        dom::{Document, Viewport},
    };
    let host = TtfHost::new().unwrap();
    let Some(face) = support::scalable(&host, 18.) else {
        return;
    };
    let mut d = Document::new();
    d.add_css("line", "span {width:200px;height:50px;text-align:left;}")
        .unwrap();
    let label = d.create_element(d.root(), "span");
    d.set_text(label, "Hello");
    let mut ui = UiRuntime::new(d, face, [256, 128]).unwrap();
    let left = ui.prepare_frame().unwrap().instances[0];
    ui.document_mut()
        .set_inline_style(label, "text-align", "right");
    ui.advance(1, Viewport::default(), &[]);
    let right = ui.prepare_frame().unwrap();
    assert!(right.instances[0].rect[0] > left.rect[0]);
    assert!(right.uploads().is_empty());
    let first = ui.text_layout(label).unwrap().glyphs[0].key;
    let small = ui.atlas().get_key(first).unwrap();
    let doubled = Viewport {
        scale_factor: 2.,
        ..Default::default()
    };
    ui.advance(2, doubled, &[]);
    assert!(!ui.prepare_frame().unwrap().uploads().is_empty());
    let second = ui.text_layout(label).unwrap().glyphs[0].key;
    let big = ui.atlas().get_key(second).unwrap();
    assert_eq!(ui.atlas().get_key(first), Some(small));
    assert!(big.width > small.width && big.height > small.height);
    assert_eq!(ui.document().text(label), "Hello");
    assert!(!ui.advance(3, doubled, &[]).needs_redraw);
}
