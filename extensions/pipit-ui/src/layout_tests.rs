use super::*;
use dom::Document;
struct Face;
impl Rasterizer for Face {
    fn advance_em(&self, _: char) -> f32 {
        0.5
    }
    fn height_em(&self) -> f32 {
        1.
    }
    fn rasterize(&mut self, _: char) -> Result<text::Bitmap<'_>, text::Error> {
        Ok(text::Bitmap {
            width: 1,
            height: 1,
            pixels: &[255],
        })
    }
}
#[test]
fn layout_borrows_actual_paint_override_and_wraps_without_counting_shadows() {
    let mut doc = Document::new();
    let parent = doc.create_element(doc.root(), "section");
    let node = doc.create_element(parent, "span");
    doc.set_text(node, "x");
    doc.add_css(
        "read",
        ":root { width: 100%; height: 100%; }
        section { width: 15px; height: 22px; overflow: hidden; transform:translateX(3px); }
        span { font-size:10px; width: 10px; height: 50px; word-break:break-all;
               text-shadow: 1px 1px 0 #fff; }",
    )
    .unwrap();
    let mut ui = UiRuntime::new(doc, Face, [8, 8]).unwrap();
    ui.set_fixed_text(node, Some("ABC\n\nD"));
    let mut s = UiSurface::new(CameraTargetId(2), ui);
    s.set_viewport([0; 2], [200; 2], 2., 1.).unwrap();
    let mut stack = UiStack::new();
    let id = stack.insert(s);
    assert!(stack.text_layout(id, node).is_none());
    let mut quads = Vec::new();
    stack
        .prepare_frame()
        .unwrap()
        .draw::<()>(|f| {
            quads.extend_from_slice(f.frame.instances);
            Ok(())
        })
        .unwrap();
    let read = stack.text_layout(id, node).unwrap();
    assert_eq!((read.font_size, read.raster_scale), (10., 2.));
    assert_eq!((read.size.width, read.size.height), (10., 40.));
    assert_eq!(read.line_count, 4);
    assert_eq!(read.glyph_count(), 4);
    assert!(read.glyphs().map(|g| (g.key.ch, g.line_index)).eq([
        ('A', 0),
        ('B', 0),
        ('C', 1),
        ('D', 3)
    ]));
    assert_eq!(read.glyphs().filter(|g| g.drawn).count(), 3);
    assert_eq!(quads.len(), 6);
    assert_eq!(read.clip.0, quads[0].clip_rect);
    assert_eq!(read.transform.to_array()[4..], quads[0].translation);
    assert!(stack.get(id).unwrap().text_layout(parent).is_none());
    stack.get_mut(id).unwrap().document_mut().remove_node(node);
    assert!(stack.text_layout(id, node).is_none());
    stack.remove(id);
    assert!(stack.text_layout(id, node).is_none());
}
