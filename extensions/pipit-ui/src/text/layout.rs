use crate::text::Error;

/// Pixel dimensions and distance from the top to the first baseline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Metrics {
    pub width: u32,
    pub height: u32,
    pub baseline: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphPosition {
    pub ch: char,
    pub x: u32,
    pub baseline: u32,
}

/// Refill `out` using scalar advances, not shaping. Wrap before overflow (0 =
/// explicit breaks only); even a wider-than-line glyph makes forward progress.
/// An error leaves the successfully positioned prefix in `out`.
pub fn layout(
    text: &str,
    line_height: u32,
    baseline: u32,
    wrap_width: u32,
    mut advance: impl FnMut(char) -> Result<u32, Error>,
    out: &mut Vec<GlyphPosition>,
) -> Result<Metrics, Error> {
    out.clear();
    if text.is_empty() {
        return Ok(Metrics::default());
    }
    if line_height == 0 || baseline > line_height {
        return Err(Error::InvalidSize);
    }
    let mut size = Metrics {
        width: 0,
        height: line_height,
        baseline,
    };
    let mut x = 0u32;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let newline = matches!(ch, '\r' | '\n');
        if ch == '\r' {
            chars.next_if_eq(&'\n');
        }
        let step = if newline { 0 } else { advance(ch)? };
        if newline || (wrap_width != 0 && x != 0 && step > wrap_width.saturating_sub(x)) {
            size.height = size
                .height
                .checked_add(line_height)
                .ok_or(Error::InvalidSize)?;
            x = 0;
        }
        if !newline {
            let next = x.checked_add(step).ok_or(Error::InvalidSize)?;
            out.push(GlyphPosition {
                ch,
                x,
                baseline: size.height - line_height + baseline,
            });
            x = next;
            size.width = size.width.max(x);
        }
    }
    Ok(size)
}
