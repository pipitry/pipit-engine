use pipit_ui::text::{Bitmap, GlyphAtlas, GlyphPosition, layout};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

#[cfg(feature = "ttf")]
mod support;

struct Counting;

#[global_allocator]
static ALLOCATOR: Counting = Counting;

thread_local! {
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: all operations forward the unchanged pointer, size and layout to
// System. Default zeroed allocation and reallocation also route through alloc.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCS.try_with(|n| n.set(n.get().saturating_add(1)));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn draw(atlas: &mut GlyphAtlas, out: &mut Vec<GlyphPosition>, text: &str) {
    layout(text, 10, 8, 40, |_| Ok(5), out).unwrap();
    let mut pins = atlas.begin_frame();
    for pos in out.iter() {
        pins.pin(pos.ch, true, 255);
    }
    let mut frame = pins.finish_pinning();
    for pos in out {
        let rect = frame
            .ensure_glyph(pos.ch, || {
                Ok(Bitmap {
                    width: 5,
                    height: 10,
                    pixels: &[128; 50],
                })
            })
            .unwrap()
            .unwrap();
        black_box((pos.x, pos.baseline, rect));
    }
    black_box(frame.end_frame().get('0'));
}

fn probe(mut frame: impl FnMut(usize)) {
    ALLOCS.set(0);
    for i in 0..10_000 {
        frame(black_box(i % 2));
    }
    let hits = ALLOCS.replace(0);
    black_box(vec![1u8; black_box(256)]);
    let control = ALLOCS.get();
    assert!(control > 0);
    assert_eq!(hits, 0);
    eprintln!("10000 frames, 120000 hits: {hits} allocations, positive control: {control}");
}

#[test]
fn warm_hits_and_reused_layout_buffer() {
    let mut atlas = GlyphAtlas::new(64, 64).unwrap();
    let mut out = Vec::new();
    let strings = ["0123456789中文", "文9876543210中"];
    draw(&mut atlas, &mut out, strings[0]);
    assert!(atlas.take_dirty_uploads().is_some());
    probe(|i| {
        draw(&mut atlas, &mut out, strings[i]);
        assert!(atlas.take_dirty_uploads().is_none());
    });
}

#[cfg(feature = "ttf")]
#[test]
fn warm_sized_world_glyphs() {
    use pipit_ui::{
        WorldTextLayout,
        css::{Affine2D, CssColor},
        dom::Viewport,
        text::{TextStyle, TtfHost, WorldText},
    };
    let host = TtfHost::new().unwrap();
    let Some(mut emitter) = support::world_emitter(&host, 512) else {
        return;
    };
    let viewport = Viewport {
        scale_factor: 2.,
        ..Default::default()
    };
    let surface = viewport.into();
    let mut layout = WorldTextLayout::default();
    emitter
        .layout_world(
            &mut layout,
            "AV12",
            TextStyle::default(),
            viewport.scale_factor,
        )
        .unwrap();
    let labels = [0.5, 1., 3.].map(|k| WorldText {
        layout: &layout,
        transform: Affine2D::scale(k, k),
        color: CssColor::WHITE,
    });
    assert_eq!(
        emitter
            .emit_world(&labels, surface)
            .unwrap()
            .instances
            .len(),
        12
    );
    assert_eq!(emitter.atlas().len(), 12);
    probe(|_| {
        let frame = emitter.emit_world(&labels, surface).unwrap();
        assert!(frame.uploads().is_empty());
        black_box(frame.instances);
    });
}

#[cfg(feature = "ttf")]
#[test]
fn warm_native_atlas_rust_allocations() {
    use pipit_ui::text::{Run, TextAtlas, TtfHost};
    let host = TtfHost::new().unwrap();
    let Some(font) = support::system_font(&host, false) else {
        return;
    };
    let mut atlas = TextAtlas::new(font, 128, 128).unwrap();
    let runs = ["AB0123456789", "B9876543210A"].map(|text| Run {
        text,
        visible: true,
        alpha: 255,
    });
    atlas.prepare(&runs[..1]).unwrap();
    assert_eq!(atlas.atlas().len(), 12);
    assert!(atlas.take_dirty_uploads().is_some());
    probe(|i| {
        atlas.prepare(&runs[i..=i]).unwrap();
        assert!(atlas.take_dirty_uploads().is_none());
    });
}
