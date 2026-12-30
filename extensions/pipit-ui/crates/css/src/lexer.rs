//! Byte-level CSS lexer with exact 1-based line and column tracking.

use crate::CssError;

#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    Ident(String),
    Hash(String),
    Number(f32),
    Dimension(f32, String),
    Percentage(f32),
    String(String),
    Colon,
    DoubleColon,
    Semicolon,
    Comma,
    Dot,
    Greater,
    Star,
    LBrace,
    RBrace,
    LParen,
    RParen,
    Bang,
    At(String),
    Slash,
    Plus,
    Minus,
    Whitespace,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub line: u32,
    pub col: u32,
    pub start: usize,
    pub end: usize,
}

/// Lex CSS input into tokens, stripping `/* ... */` comments while preserving
/// exact 1-based `(line, col)` locations.
pub fn tokenize(input: &str, file: &str) -> Result<Vec<Token>, CssError> {
    let bytes = input.as_bytes();
    let mut pos = 0;
    let mut line = 1u32;
    let mut col = 1u32;
    let mut out = Vec::new();

    while pos < bytes.len() {
        let b = bytes[pos];
        if b == b'/' && pos + 1 < bytes.len() && bytes[pos + 1] == b'*' {
            skip_block_comment(input, file, &mut pos, &mut line, &mut col)?;
            continue;
        }
        out.push(lex_next_token(input, file, &mut pos, &mut line, &mut col)?);
    }

    Ok(out)
}

fn skip_block_comment(
    input: &str,
    file: &str,
    pos: &mut usize,
    line: &mut u32,
    col: &mut u32,
) -> Result<(), CssError> {
    let bytes = input.as_bytes();
    let tok_line = *line;
    let tok_col = *col;
    *pos += 2;
    *col += 2;
    while *pos + 1 < bytes.len() {
        if bytes[*pos] == b'*' && bytes[*pos + 1] == b'/' {
            *pos += 2;
            *col += 2;
            return Ok(());
        }
        advance_one(input, pos, line, col);
    }
    Err(CssError::new(
        file,
        tok_line,
        tok_col,
        "unterminated block comment",
    ))
}

fn lex_next_token(
    input: &str,
    file: &str,
    pos: &mut usize,
    line: &mut u32,
    col: &mut u32,
) -> Result<Token, CssError> {
    let bytes = input.as_bytes();
    let start = *pos;
    let tok_line = *line;
    let tok_col = *col;
    let b = bytes[*pos];

    if b.is_ascii_whitespace() {
        while *pos < bytes.len() && bytes[*pos].is_ascii_whitespace() {
            advance_one(input, pos, line, col);
        }
        return Ok(Token {
            kind: TokenKind::Whitespace,
            line: tok_line,
            col: tok_col,
            start,
            end: *pos,
        });
    }

    let kind = lex_non_ws_kind(input, file, pos, line, col, tok_line, tok_col)?;
    Ok(Token {
        kind,
        line: tok_line,
        col: tok_col,
        start,
        end: *pos,
    })
}

fn lex_non_ws_kind(
    input: &str,
    file: &str,
    pos: &mut usize,
    line: &mut u32,
    col: &mut u32,
    tok_line: u32,
    tok_col: u32,
) -> Result<TokenKind, CssError> {
    let bytes = input.as_bytes();
    let b = bytes[*pos];
    match b {
        b':' => {
            *pos += 1;
            *col += 1;
            if *pos < bytes.len() && bytes[*pos] == b':' {
                *pos += 1;
                *col += 1;
                Ok(TokenKind::DoubleColon)
            } else {
                Ok(TokenKind::Colon)
            }
        }
        b';' | b',' | b'.' | b'>' | b'*' | b'{' | b'}' | b'(' | b')' | b'!' | b'/' => {
            *pos += 1;
            *col += 1;
            Ok(single_punct_kind(b))
        }
        b'"' | b'\'' => Ok(TokenKind::String(lex_string(
            input, file, pos, line, col, tok_line, tok_col,
        )?)),
        b'#' => {
            *pos += 1;
            *col += 1;
            let name = lex_ident_chars(input, pos, col);
            if name.is_empty() {
                return Err(CssError::new(
                    file,
                    tok_line,
                    tok_col,
                    "expected identifier or hex color after '#'",
                ));
            }
            Ok(TokenKind::Hash(name))
        }
        b'@' => {
            *pos += 1;
            *col += 1;
            let name = lex_ident_chars(input, pos, col);
            if name.is_empty() {
                return Err(CssError::new(
                    file,
                    tok_line,
                    tok_col,
                    "expected at-rule name after '@'",
                ));
            }
            Ok(TokenKind::At(name))
        }
        b'+' | b'-' if starts_number(bytes, *pos) => {
            lex_number(input, file, pos, col, tok_line, tok_col)
        }
        b'0'..=b'9' => lex_number(input, file, pos, col, tok_line, tok_col),
        b'+' => {
            *pos += 1;
            *col += 1;
            Ok(TokenKind::Plus)
        }
        b'-' if is_ident_start(bytes, *pos) => {
            Ok(TokenKind::Ident(lex_ident_chars(input, pos, col)))
        }
        b'-' => {
            *pos += 1;
            *col += 1;
            Ok(TokenKind::Minus)
        }
        _ if is_ident_start(bytes, *pos) => Ok(TokenKind::Ident(lex_ident_chars(input, pos, col))),
        _ => {
            let ch = input[*pos..].chars().next().unwrap_or('?');
            Err(CssError::new(
                file,
                tok_line,
                tok_col,
                format!("unexpected character '{ch}'"),
            ))
        }
    }
}

fn single_punct_kind(b: u8) -> TokenKind {
    match b {
        b';' => TokenKind::Semicolon,
        b',' => TokenKind::Comma,
        b'.' => TokenKind::Dot,
        b'>' => TokenKind::Greater,
        b'*' => TokenKind::Star,
        b'{' => TokenKind::LBrace,
        b'}' => TokenKind::RBrace,
        b'(' => TokenKind::LParen,
        b')' => TokenKind::RParen,
        b'!' => TokenKind::Bang,
        b'/' => TokenKind::Slash,
        _ => unreachable!(),
    }
}

fn advance_one(input: &str, pos: &mut usize, line: &mut u32, col: &mut u32) {
    let ch = input[*pos..].chars().next().unwrap();
    *pos += ch.len_utf8();
    if ch == '\n' {
        *line += 1;
        *col = 1;
    } else {
        *col += 1;
    }
}

fn starts_number(bytes: &[u8], pos: usize) -> bool {
    let mut i = pos;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    if i < bytes.len() && bytes[i].is_ascii_digit() {
        return true;
    }
    i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit()
}

fn is_ident_start(bytes: &[u8], pos: usize) -> bool {
    let b = bytes[pos];
    if b.is_ascii_alphabetic() || b == b'_' || b >= 0x80 {
        return true;
    }
    if b == b'-' && pos + 1 < bytes.len() {
        let next = bytes[pos + 1];
        return next == b'-' || next.is_ascii_alphabetic() || next == b'_' || next >= 0x80;
    }
    false
}

fn lex_ident_chars(input: &str, pos: &mut usize, col: &mut u32) -> String {
    let start = *pos;
    let bytes = input.as_bytes();
    while *pos < bytes.len() {
        let b = bytes[*pos];
        if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
            *pos += 1;
            *col += 1;
        } else if b >= 0x80 {
            let ch = input[*pos..].chars().next().unwrap();
            *pos += ch.len_utf8();
            *col += 1;
        } else {
            break;
        }
    }
    input[start..*pos].to_owned()
}

fn lex_number(
    input: &str,
    file: &str,
    pos: &mut usize,
    col: &mut u32,
    tok_line: u32,
    tok_col: u32,
) -> Result<TokenKind, CssError> {
    let start = *pos;
    let bytes = input.as_bytes();
    if *pos < bytes.len() && (bytes[*pos] == b'+' || bytes[*pos] == b'-') {
        *pos += 1;
        *col += 1;
    }
    while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
        *pos += 1;
        *col += 1;
    }
    if *pos + 1 < bytes.len() && bytes[*pos] == b'.' && bytes[*pos + 1].is_ascii_digit() {
        *pos += 1;
        *col += 1;
        while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
            *pos += 1;
            *col += 1;
        }
    }
    let raw = &input[start..*pos];
    let val: f32 = raw
        .parse()
        .map_err(|_| CssError::new(file, tok_line, tok_col, format!("invalid number '{raw}'")))?;
    if !val.is_finite() {
        return Err(CssError::new(
            file,
            tok_line,
            tok_col,
            format!("non-finite number '{raw}'"),
        ));
    }
    if *pos < bytes.len() && bytes[*pos] == b'%' {
        *pos += 1;
        *col += 1;
        return Ok(TokenKind::Percentage(val));
    }
    if *pos < bytes.len() && is_ident_start(bytes, *pos) {
        let unit = lex_ident_chars(input, pos, col).to_ascii_lowercase();
        return Ok(TokenKind::Dimension(val, unit));
    }
    Ok(TokenKind::Number(val))
}

fn lex_string(
    input: &str,
    file: &str,
    pos: &mut usize,
    line: &mut u32,
    col: &mut u32,
    tok_line: u32,
    tok_col: u32,
) -> Result<String, CssError> {
    let quote = input.as_bytes()[*pos];
    *pos += 1;
    *col += 1;
    let mut out = String::new();
    while *pos < input.len() {
        let b = input.as_bytes()[*pos];
        if b == quote {
            *pos += 1;
            *col += 1;
            return Ok(out);
        }
        if b == b'\n' {
            return Err(CssError::new(
                file,
                tok_line,
                tok_col,
                "unterminated string literal",
            ));
        }
        if b == b'\\' {
            *pos += 1;
            *col += 1;
            if *pos >= input.len() {
                break;
            }
            let ch = input[*pos..].chars().next().unwrap();
            *pos += ch.len_utf8();
            *col += 1;
            match ch {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                other => out.push(other),
            }
        } else {
            let ch = input[*pos..].chars().next().unwrap();
            out.push(ch);
            advance_one(input, pos, line, col);
        }
    }
    Err(CssError::new(
        file,
        tok_line,
        tok_col,
        "unterminated string literal",
    ))
}
