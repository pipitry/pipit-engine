use pipit_ui::{
    Rasterizer, UiRuntime,
    dom::{CustomSlotId, Document, NodeId, Viewport},
    kit::{Button, ButtonProps, ScrollList, ScrollListProps},
};

const HUD: &str = r#"
    :root { width: 100%; height: 100%; color: #ebf4ff; font-size: 16px; }
    #title { position: absolute; top: 12px; left: 12px; font-size: 26px; }
    #score { position: absolute; top: 56px; left: 12px; width: 120px; height: 32px;
             font-size: 20px; white-space: nowrap; color: #99ffcc; }
    button { position: absolute; right: 12px; top: 12px; width: 92px; height: 40px;
             align-items: center; justify-content: center; background-color: #214975;
             border-radius: 8px; }
    button:hover { background-color: #469ac4; }
    button:active { background-color: #135485; }
    .kit-scroll-root { position: absolute; top: 104px; left: 12px; width: 96px; height: 72px; }
    .kit-scroll-viewport { width: 100%; height: 100%; }
    .kit-scroll-content { width: 100%; flex-direction: column; flex-shrink: 0; }
    .row { width: 100%; height: 24px; flex-shrink: 0; }
    canvas { position: absolute; left: 130px; top: 104px; width: 160px; height: 90px; }
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Launch;

pub struct Hud<R> {
    pub ui: UiRuntime<R>,
    pub button: NodeId,
    pub score: NodeId,
    pub scroll: NodeId,
}

pub fn mount<R: Rasterizer>(font: R) -> Hud<R> {
    let mut doc = Document::new();
    doc.add_css("hud.css", HUD).unwrap();
    let root = doc.root();
    let mut label = |id, text| {
        let node = doc.create_element(root, "span");
        doc.set_id(node, Some(id));
        doc.set_text(node, text);
        node
    };
    label("title", "Orbit");
    let score = label("score", "100");
    let button = Button::mount(
        &mut doc,
        root,
        &ButtonProps {
            label: "Launch",
            ..Default::default()
        },
    );
    Button::set_on_click(&mut doc, &button, Launch);
    let list = ScrollList::mount(&mut doc, root, &ScrollListProps::default());
    for ch in 'A'..='Z' {
        let row = doc.create_element(list.content, "span");
        doc.set_class(row, "row", true);
        doc.set_text(row, ch.encode_utf8(&mut [0; 4]));
    }
    let world = doc.create_element(root, "canvas");
    doc.set_custom_slot(world, Some(CustomSlotId("world".into())));
    Hud {
        ui: UiRuntime::new(doc, font, [512, 256]).unwrap(),
        button: button.root,
        score,
        scroll: list.viewport,
    }
}

pub fn narrow() -> Viewport {
    Viewport {
        width: 320.,
        height: 240.,
        scale_factor: 2.,
        ..Viewport::default()
    }
}

#[cfg(feature = "ttf")]
pub fn native(host: &pipit_ui::text::TtfHost) -> pipit_ui::Ttf<'_> {
    use std::path::PathBuf;
    let path = std::env::var_os("PIPIT_TEXT_FONT")
        .map(PathBuf::from)
        .or_else(|| {
            [
                "/System/Library/Fonts/Supplemental/Arial.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "C:/Windows/Fonts/arial.ttf",
            ]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
        })
        .expect("set PIPIT_TEXT_FONT to a Latin TrueType font");
    assert_eq!(host.version(), 3_002_002);
    eprintln!("SDL3_ttf 3.2.2, 24 pt: {}", path.display());
    pipit_ui::Ttf::open(host, std::fs::read(path).unwrap(), 24.).unwrap()
}
