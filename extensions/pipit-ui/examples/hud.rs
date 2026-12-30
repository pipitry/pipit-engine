//! Headless host: consume every input tick but only present selected frames.
mod scene;
use pipit_ui::{
    dom::{PointerButton, UiInputEvent as Event, Viewport},
    text::TtfHost,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let host = TtfHost::new()?;
    let scene::Hud {
        mut ui,
        button,
        score,
        scroll,
    } = scene::mount(scene::native(&host));
    ui.advance(0, Viewport::default(), &[]);
    let initial = ui.prepare_frame()?;
    println!(
        "first frame: {} bytes, {} uploads",
        initial.bytes().len(),
        initial.uploads().len()
    );

    let (x, y, primary) = (260., 32., PointerButton::Primary);
    ui.advance(
        8,
        scene::narrow(),
        &[
            Event::PointerDown {
                x,
                y,
                button: primary,
            },
            Event::PointerUp {
                x,
                y,
                button: primary,
            },
        ],
    );
    assert_eq!(ui.pop_action(), Some(scene::Launch));
    assert_eq!(ui.document().focused_node(), Some(button));

    for (i, digits) in ["985", "307", "142"].into_iter().enumerate() {
        ui.set_fixed_text(score, Some(digits));
        ui.advance(
            16 + 16 * i as u64,
            scene::narrow(),
            &[Event::Wheel {
                x: 35.,
                y: 120.,
                delta_x: 0.,
                delta_y: -24.,
            }],
        );
        let offset = ui.document().scroll_offset(scroll)[1];
        let frame = ui.prepare_frame()?;
        for update in frame.uploads() {
            let bytes: usize = update.rows().map(<[u8]>::len).sum();
            println!(
                "{digits}, scroll {offset}: R8 {:?} ({bytes} B)",
                update.rect()
            );
        }
        for slot in frame.physical_slots() {
            println!("{}: {:?}", slot.slot.slot_id.0, slot.scissor);
        }
    }
    Ok(())
}
