use super::{CustomSlotId, DisplayCommand, DisplayList, LayoutBox, Node, NodeId};
use pipit_css::{LinearGradient, properties::BackgroundImageValue};

#[derive(Default)]
pub(in crate::dom) struct PaintScratch {
    pub(super) order: Vec<(i32, usize, NodeId)>,
    strings: Vec<String>,
    gradients: Vec<LinearGradient>,
    slots: Vec<String>,
}

fn refill(pool: &mut Vec<String>, value: &str) -> String {
    let mut buffer = pool.pop().unwrap_or_default();
    if buffer != value {
        buffer.clear();
        buffer.push_str(value);
    }
    buffer
}

impl PaintScratch {
    // Recycle by payload, not by command offset: adding opacity, a shadow or
    // a clip must not displace all subsequent text runs. Reverse drain makes
    // the next frame reuse the same strings in emission order.
    pub(super) fn recycle(&mut self, display: &mut DisplayList) {
        for cmd in display.commands.drain(..).rev() {
            match cmd {
                DisplayCommand::TextRun {
                    text, font_family, ..
                } => {
                    self.strings.push(font_family);
                    self.strings.push(text);
                }
                DisplayCommand::CustomSlot { slot_id, .. } => self.strings.push(slot_id.0),
                DisplayCommand::Image { src, .. } | DisplayCommand::NineSlice { src, .. } => {
                    self.strings.push(src)
                }
                DisplayCommand::LinearGradient { gradient, .. } => self.gradients.push(gradient),
                _ => {}
            }
        }
        self.slots
            .extend(display.canvas_slots.drain(..).rev().map(|s| s.slot_id.0));
    }

    pub(super) fn slot(&mut self, id: &CustomSlotId) -> CustomSlotId {
        CustomSlotId(refill(&mut self.slots, &id.0))
    }

    fn string(&mut self, value: &str) -> String {
        refill(&mut self.strings, value)
    }

    fn gradient(&mut self, value: &LinearGradient) -> LinearGradient {
        let mut stops = self.gradients.pop().map(|g| g.stops).unwrap_or_default();
        stops.clone_from(&value.stops);
        LinearGradient {
            angle_deg: value.angle_deg,
            stops,
        }
    }

    pub(super) fn emit_self_visuals(&mut self, id: NodeId, node: &Node, display: &mut DisplayList) {
        let style = &node.computed;
        let rect = node.layout;

        for shadow in &style.box_shadows {
            display.commands.push(DisplayCommand::BoxShadow {
                rect,
                radius: style.border.radius,
                shadow: *shadow,
            });
        }

        if style.background_color.a > 0.0 && rect.width > 0.0 && rect.height > 0.0 {
            display.commands.push(DisplayCommand::Rect {
                rect,
                color: style.background_color,
                radius: style.border.radius,
            });
        }

        match &style.background_image {
            BackgroundImageValue::LinearGradient(gradient) => {
                display.commands.push(DisplayCommand::LinearGradient {
                    rect,
                    gradient: self.gradient(gradient),
                    radius: style.border.radius,
                });
            }
            BackgroundImageValue::Url(src) => self.emit_plain_image_cmd(rect, src, style, display),
            BackgroundImageValue::None => {}
        }

        if let Some(src) = &style.border_image_source {
            self.emit_border_image_cmd(rect, src, style, display);
        }

        if let Some(src) = &node.image_src {
            self.emit_plain_image_cmd(rect, src, style, display);
        }

        if style.border.top_width > 0.0
            || style.border.right_width > 0.0
            || style.border.bottom_width > 0.0
            || style.border.left_width > 0.0
        {
            display.commands.push(DisplayCommand::Border {
                rect,
                border: style.border,
            });
        }

        if style.outline_width > 0.0 && style.outline_color.a > 0.0 {
            display.commands.push(DisplayCommand::Outline {
                rect,
                width: style.outline_width,
                offset: style.outline_offset,
                color: style.outline_color,
                radius: style.border.radius,
            });
        }

        if let Some(slot_id) = &node.custom_slot
            && let Some(slot) = display.canvas_slots.last().filter(|s| s.visible)
        {
            display.commands.push(DisplayCommand::CustomSlot {
                node: id,
                slot_id: CustomSlotId(self.string(&slot_id.0)),
                rect: slot.rect,
            });
        }

        if !node.text.is_empty() {
            display.commands.push(DisplayCommand::TextRun {
                node: id,
                rect,
                text: self.string(&node.text),
                font_family: self.string(&style.font_family),
                font_size: style.font_size,
                font_weight: style.font_weight,
                line_height: style.line_height,
                letter_spacing: style.letter_spacing,
                color: style.color,
                text_align: style.text_align,
                white_space: style.white_space,
                word_break: style.word_break,
                shadow: style.text_shadow,
            });
        }
    }

    fn emit_plain_image_cmd(
        &mut self,
        rect: LayoutBox,
        src: &str,
        style: &pipit_css::ComputedStyle,
        display: &mut DisplayList,
    ) {
        display.commands.push(DisplayCommand::Image {
            rect,
            src: self.string(src),
            image_rect: style.image_rect,
            tint: style.image_tint,
            radius: style.border.radius,
        });
    }

    fn emit_border_image_cmd(
        &mut self,
        rect: LayoutBox,
        src: &str,
        style: &pipit_css::ComputedStyle,
        display: &mut DisplayList,
    ) {
        if let Some(slice) = style.nine_slice {
            display.commands.push(DisplayCommand::NineSlice {
                rect,
                src: self.string(src),
                image_rect: style.image_rect,
                slice,
                tint: style.image_tint,
            });
        } else {
            self.emit_plain_image_cmd(rect, src, style, display);
        }
    }
}
