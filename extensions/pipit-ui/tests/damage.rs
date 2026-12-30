//! End-to-end contracts against real emitted batches, not synthetic frame data.
use pipit_ui::{
    Frame, Image, Kind, Rasterizer, Surface, UiEmitter, UiInstance,
    css::{ComputedBoxShadow, CssColor},
    damage::*,
    dom::{
        CanvasSlotInfo, CustomSlotId, DisplayCommand as Cmd, DisplayList, Document, LayoutBox,
        NodeId, Viewport,
    },
    text::{Bitmap, Error},
};

#[path = "damage/routing.rs"]
mod routing;
#[path = "damage/visibility.rs"]
mod visibility;

struct Font;
impl Rasterizer for Font {
    fn advance_em(&self, _: char) -> f32 {
        1.
    }
    fn height_em(&self) -> f32 {
        1.
    }
    fn rasterize(&mut self, ch: char) -> Result<Bitmap<'_>, Error> {
        Ok(Bitmap {
            width: 1,
            height: 1,
            pixels: if ch == 'A' { &[100] } else { &[255] },
        })
    }
}

fn emitter() -> UiEmitter<Font> {
    UiEmitter::new(Font, [1, 1]).unwrap()
}

fn surface() -> Surface {
    Viewport {
        width: 200.,
        height: 100.,
        ..Default::default()
    }
    .into()
}

fn rect(x: f32) -> LayoutBox {
    LayoutBox {
        x,
        y: 20.,
        width: 10.,
        height: 8.,
        ..Default::default()
    }
}

fn panel(x: f32) -> Cmd {
    Cmd::Rect {
        rect: rect(x),
        radius: [0.; 4],
        color: CssColor::WHITE,
    }
}

fn slot(node: NodeId) -> Cmd {
    Cmd::CustomSlot {
        node,
        slot_id: CustomSlotId("slot".into()),
        rect: rect(0.),
    }
}

fn list(commands: Vec<Cmd>) -> DisplayList {
    DisplayList {
        commands,
        ..Default::default()
    }
}

fn ui(frame: &Frame<'_>) -> UiSegment {
    let [FrameSegment::Ui(segment)] = &segment_frame(frame)[..] else {
        panic!("expected one UI layer")
    };
    segment.clone()
}

fn observe(tracker: &mut SegmentDamageTracker, commands: Vec<Cmd>) -> SegmentDiff {
    let mut e = emitter();
    let l = list(commands);
    let frame = e.emit(&l, surface()).unwrap();
    tracker.diff(&frame, &ui(&frame))
}

fn partial(diff: &SegmentDiff) -> &[DamageRect] {
    let SegmentDiff::Partial { rects, .. } = diff else {
        panic!("expected partial, got {diff:?}")
    };
    assert!(!rects.spilled());
    rects
}

#[test]
fn sandwich_preserves_leading_adjacent_and_trailing_slots() {
    let mut e = emitter();
    let mut doc = Document::new();
    let a = doc.root();
    let b = doc.create_element(a, "canvas");
    for commands in [vec![], vec![panel(10.), panel(25.)]] {
        let l = list(commands);
        let f = e.emit(&l, surface()).unwrap();
        let only = ui(&f);
        assert_eq!(only.batch_range, 0..f.batches.len());
        assert_eq!(only.instance_range, 0..f.instances.len());
    }
    let l = list(vec![slot(a), panel(10.), panel(25.), slot(b), panel(40.)]);
    let f = e.emit(&l, surface()).unwrap();
    let lower = FrameSegment::Ui(UiSegment {
        ordinal: 0,
        batch_range: 0..1,
        instance_range: 0..2,
        static_breaks: 1..1,
    });
    let upper = FrameSegment::Ui(UiSegment {
        ordinal: 1,
        batch_range: 1..2,
        instance_range: 2..3,
        static_breaks: 2..2,
    });
    let bg = FrameSegment::Slot {
        break_index: 0,
        before_batch: 0,
        node: a,
    };
    let preview = FrameSegment::Slot {
        break_index: 1,
        before_batch: 1,
        node: b,
    };
    assert_eq!(
        segment_frame(&f),
        [bg.clone(), lower.clone(), preview, upper]
    );
    let l = list(l.commands[..3].to_vec());
    let f = e.emit(&l, surface()).unwrap();
    assert_eq!(segment_frame(&f), [bg, lower]);
    let l = list(vec![panel(1.), slot(a), slot(b)]);
    let f = e.emit(&l, surface()).unwrap();
    assert!(matches!(
        &segment_frame(&f)[..],
        [
            FrameSegment::Ui(_),
            FrameSegment::Slot {
                break_index: 0,
                before_batch: 1,
                ..
            },
            FrameSegment::Slot {
                break_index: 1,
                before_batch: 1,
                ..
            }
        ]
    ));
}

#[test]
fn static_breaks_retain_paint_position_and_geometry_in_the_cache_key() {
    let mut e = emitter();
    let mut tracker = SegmentDamageTracker::default();
    let node = Document::new().root();
    let mut l = list(vec![panel(10.), slot(node), panel(25.), slot(node)]);
    l.canvas_slots.push(CanvasSlotInfo {
        node,
        slot_id: CustomSlotId("slot".into()),
        rect: rect(10.),
        clip_rect: None,
        visible: true,
        paint_order: 0,
    });
    for (x, revision, expected) in [
        (10., 0, SegmentDiff::Full),
        (10., 0, SegmentDiff::Unchanged),
        (20., 0, SegmentDiff::Full),
        (20., 1, SegmentDiff::Full),
    ] {
        l.canvas_slots[0].rect.x = x;
        let f = e.emit(&l, surface()).unwrap();
        let segments = segment_frame_with_static(&f, |s| s.node == node);
        let [FrameSegment::Ui(layer)] = &segments[..] else {
            panic!()
        };
        assert_eq!(layer.batch_range, 0..2);
        assert_eq!(layer.static_breaks, 0..2);
        assert_eq!(
            f.slot_breaks[layer.static_breaks.clone()]
                .iter()
                .map(|s| s.before_batch)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(tracker.diff_with_revision(&f, layer, revision), expected);
    }
    let l = list(vec![slot(node)]);
    let f = e.emit(&l, surface()).unwrap();
    assert!(matches!(&segment_frame_with_static(&f, |_| true)[..],
        [FrameSegment::Ui(s)] if s.batch_range.is_empty() && s.static_breaks == (0..1)));
}

#[test]
fn cache_keys_are_local_to_the_layer_not_absolute_offsets() {
    let mut e = emitter();
    let mut tracker = SegmentDamageTracker::default();
    let node = Document::new().root();
    for n in 0..3 {
        let mut commands = vec![panel(0.); n];
        commands.extend([slot(node), panel(40.)]);
        let l = list(commands);
        let f = e.emit(&l, surface()).unwrap();
        let segments = segment_frame(&f);
        let Some(FrameSegment::Ui(last)) = segments.last() else {
            panic!()
        };
        assert_eq!(
            tracker.diff(&f, last),
            if n == 0 {
                SegmentDiff::Full
            } else {
                SegmentDiff::Unchanged
            }
        );
    }
}

#[test]
fn old_and_new_footprints_and_sparse_insertions() {
    let mut t = SegmentDamageTracker::default();
    let original = vec![panel(10.), panel(70.), panel(150.)];
    assert_eq!(observe(&mut t, original.clone()), SegmentDiff::Full);
    assert_eq!(observe(&mut t, original.clone()), SegmentDiff::Unchanged);
    let mut edited = original.clone();
    edited.insert(1, panel(35.));
    assert_eq!(partial(&observe(&mut t, edited)), [[34, 19, 12, 10]]);
    assert_eq!(partial(&observe(&mut t, original)), [[34, 19, 12, 10]]);
    let diff = observe(&mut t, vec![panel(10.), panel(100.), panel(150.)]);
    assert_eq!(partial(&diff), [[69, 19, 12, 10], [99, 19, 12, 10]]);
    assert_eq!(diff.dirty_ratio(), 240. / 20000.);
    let diff = observe(&mut t, vec![panel(10.), panel(105.), panel(150.)]);
    assert_eq!(partial(&diff), [[99, 19, 17, 10]]);
    assert_eq!(partial(&observe(&mut t, vec![])).len(), 3);
    assert_eq!(observe(&mut t, vec![]), SegmentDiff::Unchanged);
    t.reset();
    assert_eq!(observe(&mut t, vec![]), SegmentDiff::Full);
}

#[test]
fn instance_bounds_mirror_the_vertex_shader_and_world_clip() {
    let s = Surface {
        physical: [400, 300],
        ..surface()
    };
    let mut q = UiInstance {
        rect: [10., 20., 10., 8.],
        clip_rect: [0., 0., 200., 100.],
        linear: [0., 1., -1., 0.],
        translation: [60., 0.],
        kind: Kind::Shadow as u32,
        effect: [2., -3., 4., 1.],
        ..Default::default()
    };
    // Local [7..27,12..30], world [30..48,7..27], then anisotropic DPI and AA.
    assert_eq!(instance_damage_rect(&q, s), Some([59, 20, 38, 62]));
    q.flags = 1;
    assert_eq!(instance_damage_rect(&q, s), Some([63, 29, 18, 32]));
    q.kind = Kind::Border as u32;
    q.widths = [6.; 4];
    assert_eq!(instance_damage_rect(&q, s), Some([63, 29, 18, 32]));
    q.kind = Kind::Glyph as u32;
    assert_eq!(instance_damage_rect(&q, s), Some([59, 23, 26, 44]));
    q.clip_rect = [32., 10., 3.25, 4.5];
    assert_eq!(instance_damage_rect(&q, s), Some([63, 29, 9, 16]));
    q.clip_rect = [0., 0., 2., 2.];
    assert_eq!(instance_damage_rect(&q, s), None);
    q.linear = [1., 0., 0., 1.];
    q.translation = [-10., -20.];
    assert_eq!(instance_damage_rect(&q, s), Some([0, 0, 5, 7]));
}

#[test]
fn removed_shadow_and_emitted_outline_do_not_leave_or_double_count_soft_edges() {
    let mut t = SegmentDamageTracker::default();
    let shadow = Cmd::BoxShadow {
        rect: rect(10.),
        radius: [0.; 4],
        shadow: ComputedBoxShadow {
            offset_x: 3.,
            offset_y: 2.,
            blur: 5.,
            spread: -1.,
            color: CssColor::WHITE,
            inset: false,
        },
    };
    observe(&mut t, vec![shadow]);
    let outline = Cmd::Outline {
        rect: rect(100.),
        width: 3.,
        offset: 1.,
        color: CssColor::WHITE,
        radius: [0.; 4],
    };
    assert_eq!(
        partial(&observe(&mut t, vec![outline])),
        [[8, 17, 20, 18], [95, 15, 20, 18]]
    );
}

#[test]
fn bounded_disjoint_merges_cover_all_changes_and_full_threshold_is_inclusive() {
    let mut t = SegmentDamageTracker::default();
    observe(&mut t, vec![]);
    let positions = [10., 40., 80., 120., 160., 22.];
    let diff = observe(&mut t, positions.map(panel).into());
    let rects = partial(&diff);
    assert!(rects.len() <= 4);
    let mut pixels = 0;
    for x in 0..200 {
        let hits = rects
            .iter()
            .filter(|&&[l, _, w, _]| l <= x && x < l + w)
            .count();
        assert!(hits <= 1);
        if positions
            .iter()
            .any(|&p| (p as u32 - 1..p as u32 + 11).contains(&x))
        {
            assert_eq!(hits, 1);
        }
        pixels += hits * 10;
    }
    assert_eq!(diff.dirty_ratio(), pixels as f32 / 20000.);
    let mut t = SegmentDamageTracker::new(120. / 20000.);
    observe(&mut t, vec![]);
    assert_eq!(observe(&mut t, vec![panel(10.)]), SegmentDiff::Full);
    let mut t = SegmentDamageTracker::default();
    observe(&mut t, vec![]);
    assert_eq!(observe(&mut t, vec![panel(10.); 300]), SegmentDiff::Full);
}

#[test]
fn identical_instance_bytes_do_not_hide_rebound_images_or_surface_changes() {
    let mut t = SegmentDamageTracker::default();
    let mut e = emitter();
    let l = list(vec![Cmd::Image {
        rect: rect(10.),
        src: "test".into(),
        image_rect: None,
        tint: CssColor::WHITE,
        radius: [0.; 4],
    }]);
    let mut s = surface();
    for (id, w) in [(1, 200), (2, 200), (2, 300)] {
        s.physical[0] = w;
        e.set_image("test", Image { id, size: [5, 5] });
        let f = e.emit(&l, s).unwrap();
        let layer = ui(&f);
        let diff = t.diff(&f, &layer);
        if (id, w) == (2, 200) {
            assert_eq!(partial(&diff), [[9, 19, 12, 10]]);
        } else {
            assert_eq!(diff, SegmentDiff::Full);
        }
        assert_eq!(t.diff(&f, &layer), SegmentDiff::Unchanged);
    }
}

#[test]
fn reused_glyph_uv_and_new_ink_damage_the_same_quad() {
    let mut t = SegmentDamageTracker::default();
    let mut e = emitter();
    let mut previous = None;
    for text in ["A", "B"] {
        let l = list(vec![Cmd::TextRun {
            node: Document::new().root(),
            rect: rect(20.),
            text: text.into(),
            font_family: String::new(),
            font_size: 8.,
            font_weight: 400,
            line_height: None,
            letter_spacing: 0.,
            color: CssColor::WHITE,
            text_align: Default::default(),
            white_space: Default::default(),
            word_break: Default::default(),
            shadow: None,
        }]);
        let f = e.emit(&l, surface()).unwrap();
        assert_eq!(f.uploads().len(), 1);
        let layer = ui(&f);
        let diff = t.diff(&f, &layer);
        if let Some(old) = previous {
            assert_eq!(old, f.instances[0]);
            assert_eq!(partial(&diff), [[19, 19, 10, 10]]);
        }
        previous = Some(f.instances[0]);
        assert_eq!(t.diff(&f, &layer), SegmentDiff::Unchanged);
    }
}
