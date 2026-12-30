mod allocations;
mod behavior;
mod edges;
mod instances;
#[path = "../../examples/scene/mod.rs"]
mod scene;

use pipit_ui::{
    Frame, Kind, Rasterizer, UiRuntime,
    dom::{Document, NodeId, PointerButton, UiInputEvent as Event, Viewport},
    text::{Bitmap, Error},
};
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
struct Stamp {
    fail_scale: bool,
    pixels: [u8; 4],
    calls: Rc<Cell<usize>>,
}

impl Rasterizer for Stamp {
    fn set_scale(&mut self, scale: f32) -> Result<bool, Error> {
        if self.fail_scale && scale == 2. {
            Err(Error::InvalidSize)
        } else {
            Ok(false)
        }
    }
    fn advance_em(&self, _: char) -> f32 {
        0.5
    }
    fn height_em(&self) -> f32 {
        1.
    }
    fn rasterize(&mut self, ch: char) -> Result<Bitmap<'_>, Error> {
        self.calls.set(self.calls.get() + 1);
        self.pixels
            .fill(if ch == '~' { 0 } else { (ch as u8).max(1) });
        Ok(Bitmap {
            width: 2,
            height: 2,
            pixels: &self.pixels,
        })
    }
}

fn element(doc: &mut Document, parent: NodeId, tag: &str, label: &str) -> NodeId {
    let id = doc.create_element(parent, tag);
    doc.set_text(id, label);
    id
}

fn model(doc: Document, size: [u32; 2]) -> UiRuntime<Stamp> {
    UiRuntime::new(doc, Stamp::default(), size).unwrap()
}

fn click(x: f32, y: f32) -> [Event; 2] {
    let button = PointerButton::Primary;
    [
        Event::PointerDown { x, y, button },
        Event::PointerUp { x, y, button },
    ]
}

fn apply_uploads(frame: &Frame<'_>, pixels: &mut [u8]) -> usize {
    let mut bytes = 0;
    for upload in frame.uploads() {
        let r = upload.rect();
        assert_eq!(upload.rows().len(), r.height as usize);
        for (i, row) in upload.rows().enumerate() {
            assert_eq!(row.len(), r.width as usize);
            let start = (r.y as usize + i) * frame.atlas_size[0] as usize + r.x as usize;
            pixels[start..start + row.len()].copy_from_slice(row);
            bytes += row.len();
        }
    }
    bytes
}

fn idle_frames(ui: &mut UiRuntime<impl Rasterizer>, start: u64) {
    let ptr = ui.prepare_frame().unwrap().instances.as_ptr();
    for ms in start..start + 300 {
        assert!(!ui.advance(ms, scene::narrow(), &[]).needs_redraw);
        let still = ui.prepare_frame().unwrap();
        assert!(!still.dirty && still.uploads().is_empty());
        assert_eq!(still.instances.as_ptr(), ptr);
        std::hint::black_box(still.bytes());
    }
}

fn exercise(font: impl Rasterizer) {
    let scene::Hud {
        mut ui,
        button,
        score,
        scroll,
    } = scene::mount(font);
    ui.advance(0, Viewport::default(), &[]);
    assert!(!ui.document().hit_subtree(button, 260., 32.));
    let mut mirror = vec![0; ui.atlas().pixels().len()];
    let initial = ui.prepare_frame().unwrap();
    assert!(initial.dirty);
    assert!(apply_uploads(&initial, &mut mirror) > 0);
    assert_eq!(
        initial
            .instances
            .iter()
            .filter(|q| q.kind == Kind::Glyph as u32)
            .count(),
        17
    );
    assert_eq!(mirror, ui.atlas().pixels());
    assert!(ui.atlas().get('C').is_some() && ui.atlas().get('D').is_none());

    let vp = scene::narrow();
    let state = ui.advance(1, vp, &click(260., 32.));
    assert!(state.needs_redraw);
    assert_eq!(ui.document().layout_box(button).x, 216.);
    assert_eq!(ui.document().focused_node(), Some(button));
    assert_eq!(ui.rebuild_count(), 1);
    assert!(ui.advance(2, vp, &[]).needs_redraw);
    assert_eq!(ui.pop_action(), Some(scene::Launch));
    assert!(ui.pop_action::<scene::Launch>().is_none());
    assert_eq!(ui.drain_activated()[0].node, button);
    let resized = ui.prepare_frame().unwrap();
    assert_eq!(resized.canvas_slots[0].slot_id.0, "world");
    assert_eq!(
        resized.physical_slots().next().unwrap().scissor,
        [260, 208, 320, 180]
    );
    assert!(resized.dirty && resized.uploads().is_empty());
    let counts = |ui: &UiRuntime<_>| {
        (
            ui.rebuild_count(),
            ui.document().layout_run_count(),
            ui.document().restyle_run_count(),
        )
    };
    let before = counts(&ui);
    idle_frames(&mut ui, 3);
    assert_eq!(counts(&ui), before);

    // A DOM string mutation, not a pre-baked atlas or a synthetic upload.
    ui.document_mut().set_text(score, "989");
    ui.advance(303, vp, &[]);
    let digits = ui.prepare_frame().unwrap();
    let bytes = apply_uploads(&digits, &mut mirror);
    assert!(bytes > 0 && bytes * 32 < mirror.len());
    assert_eq!(mirror, ui.atlas().pixels());
    eprintln!(
        "1280 -> 320 click: 1; 300 idle: 0 rebuilds/uploads; 100 -> 989: {bytes}/{} B",
        mirror.len()
    );
    let wheel = Event::Wheel {
        x: 24.,
        y: 114.,
        delta_x: 0.,
        delta_y: -72.,
    };
    ui.advance(304, vp, &[wheel]);
    assert_eq!(ui.document().scroll_offset(scroll), [0., 72.]);
    let scrolled = ui.prepare_frame().unwrap();
    assert!(apply_uploads(&scrolled, &mut mirror) > 0);
    assert_eq!(mirror, ui.atlas().pixels());
    assert!(ui.atlas().get('F').is_some() && ui.atlas().get('G').is_none());
}

#[test]
fn bitmap_hud() {
    exercise(Stamp::default());
}

#[cfg(feature = "ttf")]
#[test]
fn sdl_hud() {
    let host = pipit_ui::text::TtfHost::new().unwrap();
    exercise(scene::native(&host));
}
