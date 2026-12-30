use super::{Document, Kind, Stamp, Viewport, model};
use pipit_ui::{
    Image, Texture, UiEmitter, UiInstance,
    css::{ComputedBoxShadow, CssColor, LinearGradient, value::GradientStop},
    dom::{DisplayCommand as Cmd, DisplayList, LayoutBox},
};

fn panel(style: &str) -> (super::UiRuntime<Stamp>, super::NodeId, super::NodeId) {
    let mut doc = Document::new();
    let css = format!(
        "section {{position:absolute;{style}}}
        button {{position:absolute;left:-100px;top:-100px;
                 width:300px;height:300px;background-color:#fff;}}"
    );
    doc.add_css("panel", &css).unwrap();
    let parent = doc.create_element(doc.root(), "section");
    let child = doc.create_element(parent, "button");
    let mut ui = model(doc, [4, 4]);
    ui.advance(0, Viewport::default(), &[]);
    (ui, parent, child)
}

#[test]
fn overflow_only_clips_the_requested_axes_in_hit_tree_and_frame() {
    for (x, y) in [(true, false), (false, true), (true, true)] {
        let mode = |clip| if clip { "hidden" } else { "visible" };
        let (mut ui, _, child) = panel(&format!(
            "left:0px;top:0px;width:32px;height:32px;overflow-x:{};overflow-y:{};",
            mode(x),
            mode(y)
        ));
        let frame = ui.prepare_frame().unwrap();
        let [left, top, w, h] = frame.batches[0].scissor;
        for (i, j, visible) in [(5, 5, true), (50, 5, !x), (5, 50, !y), (32, 32, false)] {
            assert_eq!(
                (left..left + w).contains(&i) && (top..top + h).contains(&j),
                visible
            );
            assert_eq!(
                ui.document()
                    .hit_subtree(child, i as f32 + 0.5, j as f32 + 0.5),
                visible
            );
        }
    }
}

#[test]
fn rotated_overflow_and_hit_testing_agree_at_pixel_centers() {
    let (mut ui, parent, child) = panel(
        "left:100px;top:100px;width:100px;height:100px;transform:rotate(45deg);overflow:hidden;",
    );
    assert_eq!(ui.document().display_list().scissor_fallbacks, [parent]);
    let [x, y, w, h] = ui.prepare_frame().unwrap().batches[0].scissor;
    assert_eq!([x, y, w, h], [79, 79, 142, 142]);
    for row in 76..225 {
        for col in 76..225 {
            let painted = (x..x + w).contains(&col) && (y..y + h).contains(&row);
            assert_eq!(
                ui.document()
                    .hit_subtree(child, col as f32 + 0.5, row as f32 + 0.5),
                painted,
                "{col},{row}"
            );
        }
    }
}

fn emit(commands: Vec<Cmd>) -> Vec<UiInstance> {
    let list = DisplayList {
        commands,
        ..Default::default()
    };
    let mut emitter = UiEmitter::new(Stamp::default(), [4, 4]).unwrap();
    let frame = emitter.emit(&list, Viewport::default().into()).unwrap();
    assert_eq!(frame.bytes().len(), frame.instances.len() * 10 * 16);
    frame.instances.to_vec()
}

fn gradient(angle_deg: f32, [width, height]: [f32; 2], points: &[(f32, CssColor)]) -> Cmd {
    Cmd::LinearGradient {
        rect: LayoutBox {
            x: 10.,
            y: 20.,
            width,
            height,
            ..Default::default()
        },
        radius: [20.; 4],
        gradient: LinearGradient {
            angle_deg,
            stops: points
                .iter()
                .map(|&(p, color)| GradientStop {
                    position: Some(p),
                    color,
                })
                .collect(),
        },
    }
}

#[test]
fn near_axis_stops_keep_full_rounded_geometry_and_exact_short_intervals() {
    let red = CssColor::srgba(1., 0., 0., 1.);
    let blue = CssColor::srgba(0., 0., 1., 1.);
    let points = [
        (0., red),
        (0.02, blue),
        (0.04, red),
        (0.99, blue),
        (1., red),
    ];
    for (angle, axis, size) in [
        (359.999, [0., -1.], [200., 100.]),
        (359.991, [0., -1.], [4096., 64.]),
        (90.005, [1., 0.], [64., 4096.]),
        (179.995, [0., 1.], [4096., 64.]),
        (270.005, [-1., 0.], [64., 4096.]),
    ] {
        let items = emit(vec![gradient(angle, size, &points)]);
        assert_eq!(items.len(), 4);
        for (q, pair) in items.iter().zip(points.windows(2)) {
            let [(a, from), (b, to)] = [pair[0], pair[1]];
            assert_eq!(q.rect, [10., 20., size[0], size[1]]);
            assert_eq!(q.radius, [20.; 4]);
            assert_eq!(q.effect, [axis[0], axis[1], a, b]);
            assert_eq!(q.color, [from.r, from.g, from.b, 1.]);
            assert_eq!(q.secondary, [to.r, to.g, to.b, 1.]);
        }
        // Project both ends of the final 1% stripe along its entire long edge.
        let [dx, dy, start, end] = items[3].effect;
        for side in [-0.5, 0.5] {
            for t in [start, end] {
                let x = (dx * (t - 0.5) + dy * side) * size[0];
                let y = (dy * (t - 0.5) - dx * side) * size[1];
                let p = (x * dx + y * dy) / (size[0] * dx.abs() + size[1] * dy.abs()) + 0.5;
                assert!((p - t).abs() < 1e-6);
            }
        }
    }
    let diagonal = emit(vec![gradient(45., [200., 100.], &points[..2])]);
    let v = std::f32::consts::FRAC_1_SQRT_2;
    assert!((diagonal[0].effect[0] - v).abs() < 1e-6 && (diagonal[0].effect[1] + v).abs() < 1e-6);
}

#[test]
fn transparent_gradient_is_culled_only_when_both_endpoints_are_clear() {
    let clear = CssColor {
        a: 0.,
        ..CssColor::WHITE
    };
    let ramp = [
        (0., clear),
        (0.5, clear),
        (1., CssColor { a: 0.4, ..clear }),
    ];
    let items = emit(vec![gradient(90., [100., 60.], &ramp)]);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].kind, Kind::Gradient as u32);
    assert_eq!(items[0].effect, [1., 0., 0.5, 1.]);
    assert_eq!((items[0].color[3], items[0].secondary[3]), (0., 0.4));
}

#[test]
fn offscreen_reference_box_still_emits_visible_halo() {
    for blur in [40., 60.] {
        let shadow = |x| Cmd::BoxShadow {
            rect: LayoutBox {
                x,
                y: 20.,
                width: 100.,
                height: 60.,
                ..Default::default()
            },
            radius: [8.; 4],
            shadow: ComputedBoxShadow {
                blur,
                spread: 3.,
                offset_x: 0.,
                offset_y: 0.,
                inset: false,
                color: CssColor::WHITE,
            },
        };
        let x = -100. - blur;
        let items = emit(vec![shadow(x), shadow(x - 4.)]);
        assert_eq!(items.len(), 1);
        let q = items[0];
        assert_eq!(q.kind, Kind::Shadow as u32);
        assert_eq!(q.rect, [x, 20., 100., 60.]);
        assert_eq!(q.effect, [0., 0., blur, 3.]);
        assert_eq!(q.radius, [8.; 4]);
    }
}

#[test]
fn equal_border_color_uses_one_instance_even_with_four_different_widths() {
    let mut doc = Document::new();
    doc.add_css(
        "sides",
        "section {width:80px;height:40px;border:1px solid #fff;
        border-top-width:0px;border-right-width:2px;border-bottom-width:3px;}",
    )
    .unwrap();
    doc.create_element(doc.root(), "section");
    let mut ui = model(doc, [4, 4]);
    let frame = ui.prepare_frame().unwrap();
    assert_eq!(frame.bytes().len(), 160);
    let q = frame.instances[0];
    assert_eq!((q.kind, q.flags), (Kind::Border as u32, 0));
    assert_eq!(q.widths, [0., 2., 3., 1.]);
}

#[test]
fn asymmetric_atlas_cuts_cover_all_nine_cells_or_leave_only_the_center_out() {
    for fill in [true, false] {
        let mut doc = Document::new();
        let suffix = if fill { "fill" } else { "" };
        let css = format!(
            r#"section {{position:absolute;left:20px;top:30px;width:240px;height:100px;
            border-image-source:url("skin");border-image-slice:10 14 12 8 {suffix};
            --pipit-image-rect:64 0 64 64;}}"#
        );
        doc.add_css("slice", &css).unwrap();
        doc.create_element(doc.root(), "section");
        let mut ui = model(doc, [4, 4]);
        ui.set_image(
            "skin",
            Image {
                id: 12,
                size: [128; 2],
            },
        );
        let frame = ui.prepare_frame().unwrap();
        assert_eq!(frame.batches[0].texture, Texture::Image(12));
        assert_eq!(frame.bytes().len(), (8 + usize::from(fill)) * 160);
        let mut cells = frame.instances.iter();
        let us = [64., 72., 114., 128.];
        let vs = [0., 10., 52., 64.];
        for (j, (y, h)) in [(30., 10.), (40., 78.), (118., 12.)]
            .into_iter()
            .enumerate()
        {
            for (i, (x, w)) in [(20., 8.), (28., 218.), (246., 14.)]
                .into_iter()
                .enumerate()
            {
                if !fill && i == 1 && j == 1 {
                    continue;
                }
                let cell = cells.next().unwrap();
                assert_eq!(cell.rect, [x, y, w, h]);
                assert_eq!(
                    cell.uv,
                    [us[i], vs[j], us[i + 1], vs[j + 1]].map(|v| v / 128.)
                );
                assert_eq!(cell.flags, [1, 0, 2][i] | [4, 0, 8][j]);
            }
        }
        assert!(cells.next().is_none());
    }
}
