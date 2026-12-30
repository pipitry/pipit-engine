use crate::{
    Bounds, FontBook, Rasterizer,
    css::{TextAlign, WhiteSpace, WordBreak},
    dom::{DisplayCommand, TextMeasureRequest, TextMeasureResult, TextMeasurer},
    text::{Error, GlyphKey, PositionedGlyph, TextStyle, fonts::Chain},
};

pub(crate) struct Measure<'a, R>(pub &'a FontBook<R>);

impl<R: Rasterizer> TextMeasurer for Measure<'_, R> {
    fn measure(&mut self, req: &TextMeasureRequest<'_>) -> TextMeasureResult {
        TextStyle {
            family: req.font_family,
            weight: req.font_weight,
            size: req.font_size,
            line_height: req.line_height,
            spacing: req.letter_spacing,
            white_space: req.white_space,
            word_break: req.word_break,
            align: TextAlign::Left,
            max_width: req.max_width,
        }
        .layout::<PositionedGlyph>(self.0, req.text, None, |_, _, _, _| {})
        .map(|(size, _)| size)
        .unwrap_or_default() // Infallible measurement; emission reports invalid geometry.
    }
}

#[derive(Clone, Copy, Default)]
struct Pen {
    x: f32,
    ascent: f32,
    descent: f32,
    prev: Option<GlyphKey>,
    count: usize,
}

fn cjk(c: char) -> bool {
    matches!(c as u32, 0x2e80..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0xff00..=0xffef | 0x20000..=0x323af)
}

fn opportunity(a: char, b: char) -> bool {
    a.is_whitespace()
        || a == '-'
        || ((cjk(a) || cjk(b))
            && !"（《【「『“‘".contains(a)
            && !"，。！？：；、）》】」』”’".contains(b))
}

impl TextStyle<'_> {
    // The pen is also the rollback checkpoint. No measurement scratch arena,
    // token strings or per-word vectors, even when a long word must split.
    fn line<T: From<PositionedGlyph>>(
        &self,
        book: &FontBook<impl Rasterizer>,
        chain: &Chain,
        text: &str,
        mut out: Option<&mut Vec<T>>,
    ) -> (Pen, usize) {
        let primary = book.face(chain.primary());
        let mut pen = Pen {
            ascent: primary.ascent_em() * self.size,
            descent: (primary.height_em() - primary.ascent_em()) * self.size,
            count: out.as_ref().map_or(0, |v| v.len()),
            ..Default::default()
        };
        let mut checkpoint = None;
        let mut before_space = None;
        let width = self.max_width.unwrap_or(f32::INFINITY);
        for (i, ch) in text.char_indices() {
            let space = ch.is_whitespace() && self.white_space == WhiteSpace::Normal;
            if space {
                before_space.get_or_insert(pen);
            } else if let Some(prev) = pen.prev {
                if self.word_break == WordBreak::BreakAll || opportunity(prev.ch, ch) {
                    checkpoint = Some((before_space.unwrap_or(pen), i));
                }
                before_space = None;
            }
            let key = book.resolve(chain, ch);
            let face = book.face(key.face);
            let kern = pen
                .prev
                .filter(|p| p.face == key.face)
                .map_or(0., |p| face.kerning_em(p.ch, ch) * self.size);
            let advance = face.advance_em(ch) * self.size;
            let x = pen.x + if i == 0 { 0. } else { self.spacing + kern };
            let next = (x + advance).max(0.);
            if self.white_space != WhiteSpace::NoWrap && i > 0 && next > width {
                if let Some(start) = before_space {
                    return (start, text.len() - text[i..].trim_start().len());
                }
                return checkpoint.unwrap_or((pen, i));
            }
            let height = face.height_em() * self.size;
            let ascent = face.ascent_em() * self.size;
            pen.ascent = pen.ascent.max(ascent);
            pen.descent = pen.descent.max(height - ascent);
            if !ch.is_whitespace()
                && let Some(buf) = &mut out
            {
                buf.push(
                    PositionedGlyph {
                        key,
                        bounds: Bounds([x, -ascent, advance, height]),
                    }
                    .into(),
                );
                pen.count += 1;
            }
            pen.prev = Some(key);
            pen.x = next;
        }
        (pen, text.len())
    }

    pub(crate) fn layout<T: From<PositionedGlyph>>(
        &self,
        book: &FontBook<impl Rasterizer>,
        text: &str,
        mut out: Option<&mut Vec<T>>,
        mut place: impl FnMut(&mut T, usize, f32, f32),
    ) -> Result<(TextMeasureResult, usize), Error> {
        if !self.size.is_finite()
            || !self.spacing.is_finite()
            || !self.line_height.is_none_or(f32::is_finite)
            || !self.max_width.is_none_or(f32::is_finite)
        {
            return Err(Error::InvalidSize);
        }
        let chain = book.select(self.family, self.weight);
        let mut rest = text;
        let mut line_index = 0;
        let (mut y, mut max) = (0f32, 0f32);
        loop {
            let end = rest.find(['\r', '\n']).unwrap_or(rest.len());
            let mut paragraph = &rest[..end];
            // Split explicit lines first. A whitespace-only paragraph still
            // owns one line, but spaces cannot create an empty wrap checkpoint.
            if self.white_space == WhiteSpace::Normal {
                paragraph = paragraph.trim();
            }
            loop {
                let start = out.as_ref().map_or(0, |buf| buf.len());
                let (pen, used) = self.line(book, chain, paragraph, out.as_deref_mut());
                let height = pen.ascent + pen.descent;
                let line = self.line_height.unwrap_or(height);
                if let Some(buf) = &mut out {
                    buf.truncate(pen.count);
                    let spare = self.max_width.unwrap_or(pen.x) - pen.x;
                    let dx = match self.align {
                        TextAlign::Left | TextAlign::Justify => 0.,
                        TextAlign::Center => spare * 0.5,
                        TextAlign::Right => spare,
                    };
                    let baseline = y + (line - height) * 0.5 + pen.ascent;
                    for glyph in &mut buf[start..] {
                        place(glyph, line_index, dx, baseline);
                    }
                }
                line_index += 1;
                max = max.max(pen.x);
                y += line;
                paragraph = &paragraph[used..];
                if paragraph.is_empty() {
                    break;
                }
            }
            if end == rest.len() {
                break;
            }
            let tail = &rest[end..];
            rest = tail.strip_prefix("\r\n").unwrap_or(&tail[1..]);
        }
        Ok((
            TextMeasureResult {
                width: max.ceil(),
                height: y.ceil(),
            },
            line_index,
        ))
    }
}

pub(crate) fn position(
    font: &FontBook<impl Rasterizer>,
    cmd: &DisplayCommand,
    text: &str,
    glyphs: &mut Vec<crate::GlyphRead>,
) -> Result<(TextMeasureResult, usize), Error> {
    let DisplayCommand::TextRun {
        rect,
        font_family,
        font_weight,
        font_size,
        line_height,
        letter_spacing,
        white_space,
        word_break,
        text_align,
        ..
    } = cmd
    else {
        unreachable!("only text runs are positioned");
    };
    let inset = |i: usize| rect.padding[i] + rect.border[i];
    let width = (rect.width - inset(1) - inset(3)).max(0.);
    TextStyle {
        family: font_family,
        weight: *font_weight,
        size: *font_size,
        line_height: *line_height,
        spacing: *letter_spacing,
        white_space: *white_space,
        word_break: *word_break,
        align: *text_align,
        max_width: Some(width),
    }
    .layout(
        font,
        text,
        Some(glyphs),
        |glyph, line_index, dx, baseline| {
            glyph.cell.bounds.0[0] += dx;
            glyph.cell.bounds.0[1] += baseline;
            glyph.cell.bounds.0[0] += rect.x + inset(3);
            glyph.cell.bounds.0[1] += rect.y + inset(0);
            glyph.line_index = line_index;
        },
    )
}
