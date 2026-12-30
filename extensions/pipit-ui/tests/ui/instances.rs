use super::{Document, Kind, Viewport, element, model};
use pipit_ui::{Bounds, Error, Image, Surface, Texture, UiInstance, dom::CustomSlotId};

#[test]
fn closest_side_reuses_stop_intervals_and_preserves_corner_radii() {
    use pipit_ui::{
        GradientColorSpace, RadialGradient, UiEmitter,
        css::{CssColor, value::GradientStop},
        dom::{DisplayCommand, DisplayList, LayoutBox},
    };
    let mut emitter = UiEmitter::new(super::Stamp::default(), [8, 8]).unwrap();
    let stops = [Some(0.25), None, Some(0.75)].map(|position| GradientStop {
        color: CssColor::WHITE,
        position,
    });
    let radius = [1., 2., 3., 4.];
    let list = DisplayList {
        commands: vec![
            DisplayCommand::PushOpacity(0.5),
            DisplayCommand::RadialGradient {
                rect: LayoutBox {
                    width: 100.,
                    height: 60.,
                    ..Default::default()
                },
                gradient: RadialGradient {
                    anchor: [-0.5, 0.5],
                    offset: [5., 2.],
                    color_space: GradientColorSpace::Linear,
                    stops: stops.to_vec(),
                },
                radius,
            },
            DisplayCommand::PopOpacity,
        ],
        ..Default::default()
    };
    let frame = emitter.emit(&list, Viewport::default().into()).unwrap();
    assert_eq!(frame.bytes().len(), 4 * 160);
    for (index, item) in frame.instances.iter().enumerate() {
        assert_eq!((item.kind, item.flags), (Kind::Gradient as u32, 1));
        assert_eq!(item.radius, radius);
        assert_eq!(item.widths, [17., 1., 0., 0.]);
        let start = index as f32 * 0.25;
        assert_eq!(item.effect, [-20., -13., start, start + 0.25]);
        assert_eq!((item.color[3], item.secondary[3]), (0.5, 0.5));
    }
}

#[test]
fn ten_lanes_preserve_border_edges_gradients_shadows_and_opacity() {
    let mut doc = Document::new();
    doc.add_css(
        "effects",
        ":root { opacity: 0.5; width: 300px; height: 200px; }
        section { width: 150px; height: 120px; border-radius: 12px; opacity: 0.5;
          background-color: #ff0000; border: 4px solid #ffffff; border-left-color: #00ff00;
          background-image: linear-gradient(90deg, #f00 20%, #fff, #00f 80%);
          box-shadow: 2px 4px 6px 1px #000; outline: 1px solid #0ff; outline-offset: 3px;
          text-shadow: 1px 2px 0px #000; }",
    )
    .unwrap();
    let root = doc.root();
    element(&mut doc, root, "section", "A");
    let mut ui = model(doc, [2, 2]);
    let frame = ui.prepare_frame().unwrap();
    let q = frame.instances;
    assert_eq!(q.len(), 13);
    assert_eq!(frame.bytes().len(), 13 * 160);
    assert_eq!(bytemuck::cast_slice::<u8, UiInstance>(frame.bytes()), q);
    assert_eq!(q[0].kind, Kind::Shadow as u32);
    assert_eq!(q[0].effect, [2., 4., 6., 1.]);
    assert_eq!(q[1].kind, Kind::Panel as u32);
    assert_eq!(q[1].color, [1., 0., 0., 0.25]);
    assert_eq!(q[1].radius, [12.; 4]);
    assert!(q[2..6].iter().all(|g| g.kind == Kind::Gradient as u32));
    assert_eq!(&q[3].effect[2..], &[0.2, 0.5]);
    assert_eq!(q[3].secondary, q[4].color);
    for (i, edge) in q[6..10].iter().enumerate() {
        assert_eq!(edge.kind, Kind::Border as u32);
        assert_eq!(edge.flags, 1 + i as u32);
        assert_eq!(edge.widths, [4.; 4]);
    }
    assert_eq!(q[9].color, [0., 1., 0., 0.25]);
    assert_eq!(q[10].radius, [16.; 4]);
    assert_eq!(q[10].widths, [1.; 4]);
    assert_eq!(q[11].uv, q[12].uv);
    assert_eq!(q[11].rect[0], q[12].rect[0] + 1.);
    assert_eq!(frame.batches[1].texture, Texture::R8);
    assert_eq!(frame.batches[1].instances, 11..13);
}

#[test]
fn resolves_subimages_splits_nine_slice_and_retries_missing_binding() {
    let mut doc = Document::new();
    doc.add_css(
        "tiles",
        r#"section { width: 128px; height: 64px;
        background-image: url("skin"); border-image-source: url("skin");
        border-image-slice: 8 8 8 8 fill; --pipit-image-rect: 32 16 64 32; }"#,
    )
    .unwrap();
    doc.create_element(doc.root(), "section");
    let mut ui = model(doc, [4, 4]);
    assert!(matches!(ui.prepare_frame(), Err(Error::MissingImage(_))));
    ui.set_image(
        "skin",
        Image {
            id: 7,
            size: [32, 32],
        },
    );
    assert!(matches!(ui.prepare_frame(), Err(Error::InvalidImage(_))));
    ui.set_image(
        "skin",
        Image {
            id: 7,
            size: [128, 64],
        },
    );
    let frame = ui.prepare_frame().unwrap();
    assert_eq!(frame.batches.len(), 1);
    assert_eq!(frame.batches[0].texture, Texture::Image(7));
    assert_eq!(frame.batches[0].instances, 0..10);
    assert_eq!(frame.instances[0].uv, [0.25, 0.25, 0.75, 0.75]);
    assert_eq!(frame.instances[5].uv, [0.3125, 0.375, 0.6875, 0.625]);
    assert_eq!(frame.instances[5].rect, [8., 8., 112., 48.]);
    assert!(
        frame
            .instances
            .iter()
            .map(|q| q.flags)
            .eq([15, 5, 4, 6, 1, 0, 2, 9, 8, 10])
    );
}

#[test]
fn slot_preserves_unclipped_destination_and_interrupts_matching_batches() {
    let mut doc = Document::new();
    doc.add_css(
        "slots",
        "div { width: 100%; height: 100%; }
        section { position: absolute; top: 10px; left: 5px; width: 80px; height: 60px;
            overflow: scroll; flex-direction: column; transform: translateX(10px); }
        canvas, span { width: 60px; height: 40px; flex-shrink: 0; background-color: #ccc; }
        #hidden { visibility: hidden; }",
    )
    .unwrap();
    let scroll = doc.create_element(doc.root(), "section");
    let slot = doc.create_element(scroll, "canvas");
    doc.set_custom_slot(slot, Some(CustomSlotId("portrait".into())));
    doc.create_element(scroll, "span");
    let hidden = doc.create_element(scroll, "canvas");
    doc.set_id(hidden, Some("hidden"));
    doc.set_custom_slot(hidden, Some(CustomSlotId("off".into())));
    let mut ui = model(doc, [4, 4]);
    let logical = Viewport {
        width: 100.,
        height: 100.,
        ..Viewport::default()
    };
    let mut surface = Surface {
        logical,
        physical: [200, 300],
    };
    ui.advance(0, surface, &[]);
    ui.document_mut().set_scroll_offset(scroll, [0., 15.]);
    ui.advance(1, surface, &[]);
    let original = ui.document().canvas_slots().to_vec();
    let frame = ui.prepare_frame().unwrap();
    assert_eq!(frame.canvas_slots, original);
    assert_eq!(frame.canvas_slots.len(), 2);
    assert!(!frame.canvas_slots[1].visible);
    assert_eq!(frame.slot_breaks.len(), 1);
    assert_eq!(frame.slot_breaks[0].before_batch, 1);
    assert_eq!(frame.batches.len(), 2);
    assert_eq!(frame.batches[0].scissor, [30, 30, 160, 180]);
    let p = frame.physical_slots().next().unwrap();
    assert_eq!(p.rect, Bounds([30., -15., 120., 120.]));
    assert_eq!(p.clip_rect, Some(Bounds([30., 30., 160., 180.])));
    assert_eq!(p.scissor, [30, 30, 120, 75]);
    surface.physical = [100, 100];
    ui.advance(2, surface, &[]);
    let changed = ui.prepare_frame().unwrap();
    assert!(changed.dirty);
    assert_eq!(
        changed.physical_slots().next().unwrap().scissor,
        [15, 10, 60, 25]
    );
}

#[test]
fn shared_measure_and_emit_handle_newlines_alignment_and_whitespace() {
    let mut doc = Document::new();
    doc.add_css(
        "wrap",
        "div { align-items: flex-start; } span { font-size: 16px; width: 24px; text-align: right; line-height: 20px; }",
    )
    .unwrap();
    let root = doc.root();
    let label = element(&mut doc, root, "span", "A BC\r\nD");
    let mut ui = model(doc, [8, 2]);
    let items = ui.prepare_frame().unwrap().instances;
    assert_eq!(items.len(), 4);
    assert_eq!(items[0].rect, [16., 2., 8., 16.]);
    // The full second word moves together instead of splitting B and C.
    assert_eq!(items[1].rect, [8., 22., 8., 16.]);
    assert_eq!(items[2].rect, [16., 22., 8., 16.]);
    assert_eq!(items[3].rect, [16., 42., 8., 16.]);
    assert_eq!(ui.document().layout_box(label).height, 60.);
    assert!(ui.atlas().get(' ').is_none());
}

#[test]
fn standalone_emitter_rejects_mismatches_and_culls_rotated_empty_corner() {
    use pipit_ui::{
        UiEmitter,
        css::{Affine2D, CssColor},
        dom::{DisplayCommand as Cmd, DisplayList, LayoutBox},
    };
    let mut emitter = UiEmitter::new(super::Stamp::default(), [2, 2]).unwrap();
    let surface = Viewport::default().into();
    let mut list = DisplayList::default();
    for bad in [
        vec![Cmd::PushOpacity(1.)],
        vec![Cmd::PopClip],
        vec![Cmd::PushOpacity(1.), Cmd::PopTransform],
    ] {
        list.commands = bad;
        assert!(matches!(
            emitter.emit(&list, surface),
            Err(Error::UnbalancedStack)
        ));
    }
    let quad = Cmd::Rect {
        rect: LayoutBox {
            width: 10.,
            height: 10.,
            ..Default::default()
        },
        color: CssColor::WHITE,
        radius: [0.; 4],
    };
    let clip = LayoutBox {
        x: 14.,
        y: 0.,
        width: 1.,
        height: 1.,
        ..Default::default()
    };
    list.commands = vec![
        Cmd::PushClip { rect: clip },
        Cmd::PushTransform {
            matrix: Affine2D::translation(20., 0.).to_array(),
        },
        Cmd::PushTransform {
            matrix: Affine2D::rotation_deg(45.).to_array(),
        },
        quad.clone(),
        Cmd::PopTransform,
        Cmd::PopTransform,
        Cmd::PopClip,
        quad,
    ];
    let drawn = emitter.emit(&list, surface).unwrap();
    assert_eq!(drawn.instances.len(), 1);
    assert_eq!(drawn.instances[0].translation, [0.; 2]);
}
