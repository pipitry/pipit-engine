//! Strict, line/column-tracked HTML template parser limited to Pipit UI v2's
//! 4 declarative binding primitives.

use crate::html_validate::{decode_html_entities, is_declarative_path, validate_attr_primitive};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlLoc {
    pub file: String,
    pub line: u32,
    pub col: u32,
}

impl fmt::Display for HtmlLoc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.file, self.line, self.col)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlError {
    pub loc: HtmlLoc,
    pub message: String,
}

impl HtmlError {
    pub fn new(file: &str, line: u32, col: u32, message: impl Into<String>) -> Self {
        Self {
            loc: HtmlLoc {
                file: file.to_owned(),
                line,
                col,
            },
            message: message.into(),
        }
    }
}

impl fmt::Display for HtmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.loc, self.message)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextPart {
    Literal(String),
    Interp { expr: String, loc: HtmlLoc },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlAttr {
    pub name: String,
    pub value: String,
    pub loc: HtmlLoc,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HtmlNode {
    Element(HtmlElement),
    Text(Vec<TextPart>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlElement {
    pub tag: String,
    pub attrs: Vec<HtmlAttr>,
    pub children: Vec<HtmlNode>,
    pub loc: HtmlLoc,
}

const VOID_TAGS: &[&str] = &["img", "br", "hr", "input"];

pub fn parse_html(input: &str, file: &str) -> Result<Vec<HtmlNode>, HtmlError> {
    let mut parser = Parser {
        input,
        bytes: input.as_bytes(),
        file,
        pos: 0,
        line: 1,
        col: 1,
    };
    let nodes = parser.parse_nodes(None)?;
    Ok(nodes)
}

struct Parser<'a> {
    input: &'a str,
    bytes: &'a [u8],
    file: &'a str,
    pos: usize,
    line: u32,
    col: u32,
}

impl<'a> Parser<'a> {
    fn eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn starts_with(&self, s: &str) -> bool {
        self.input[self.pos..].starts_with(s)
    }

    fn advance(&mut self) -> Option<char> {
        let ch = self.input[self.pos..].chars().next()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(ch)
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if b.is_ascii_whitespace() {
                self.advance();
            } else {
                break;
            }
        }
    }

    fn parse_nodes(&mut self, closing_tag: Option<&str>) -> Result<Vec<HtmlNode>, HtmlError> {
        let mut nodes = Vec::new();
        while !self.eof() {
            if self.starts_with("<!--") {
                self.skip_comment()?;
                continue;
            }
            if self.starts_with("</") {
                let close_line = self.line;
                let close_col = self.col;
                self.pos += 2;
                self.col += 2;
                let name = self.read_name();
                self.skip_ws();
                if self.peek() != Some(b'>') {
                    return Err(HtmlError::new(
                        self.file,
                        self.line,
                        self.col,
                        format!("expected '>' closing </{name}>"),
                    ));
                }
                self.advance();
                match closing_tag {
                    Some(expected) if expected == name => return Ok(nodes),
                    Some(expected) => {
                        return Err(HtmlError::new(
                            self.file,
                            close_line,
                            close_col,
                            format!("mismatched closing tag </{name}>, expected </{expected}>"),
                        ));
                    }
                    None => {
                        return Err(HtmlError::new(
                            self.file,
                            close_line,
                            close_col,
                            format!("unexpected closing tag </{name}>"),
                        ));
                    }
                }
            }
            if self.peek() == Some(b'<') {
                nodes.push(HtmlNode::Element(self.parse_element()?));
            } else {
                let parts = self.parse_text()?;
                if !parts.is_empty() {
                    nodes.push(HtmlNode::Text(parts));
                }
            }
        }
        if let Some(expected) = closing_tag {
            return Err(HtmlError::new(
                self.file,
                self.line,
                self.col,
                format!("unclosed tag <{expected}>"),
            ));
        }
        Ok(nodes)
    }

    fn skip_comment(&mut self) -> Result<(), HtmlError> {
        let start_line = self.line;
        let start_col = self.col;
        for _ in 0..4 {
            self.advance();
        }
        while !self.eof() {
            if self.starts_with("-->") {
                for _ in 0..3 {
                    self.advance();
                }
                return Ok(());
            }
            self.advance();
        }
        Err(HtmlError::new(
            self.file,
            start_line,
            start_col,
            "unterminated HTML comment",
        ))
    }

    fn parse_element(&mut self) -> Result<HtmlElement, HtmlError> {
        let start_line = self.line;
        let start_col = self.col;
        self.advance(); // '<'
        let tag = self.read_name().to_ascii_lowercase();
        if tag.is_empty() {
            return Err(HtmlError::new(
                self.file,
                start_line,
                start_col,
                "expected element tag name after '<'",
            ));
        }
        if tag == "script" || tag == "style" || !pipit_css::selector::is_allowed_tag(&tag) {
            return Err(HtmlError::new(
                self.file,
                start_line,
                start_col,
                format!("unsupported HTML tag '<{tag}>' in Pipit UI template"),
            ));
        }
        let mut attrs = Vec::new();
        let mut self_closing = false;
        loop {
            self.skip_ws();
            if self.eof() {
                return Err(HtmlError::new(
                    self.file,
                    start_line,
                    start_col,
                    format!("unclosed start tag <{tag}>"),
                ));
            }
            if self.starts_with("/>") {
                self.advance();
                self.advance();
                self_closing = true;
                break;
            }
            if self.peek() == Some(b'>') {
                self.advance();
                break;
            }
            attrs.push(self.parse_attr()?);
        }
        let children = if self_closing || VOID_TAGS.contains(&tag.as_str()) {
            Vec::new()
        } else {
            self.parse_nodes(Some(&tag))?
        };
        if tag == "canvas" && !attrs.iter().any(|a| a.name == "slot-id") {
            return Err(HtmlError::new(
                self.file,
                start_line,
                start_col,
                "<canvas> element requires a non-empty static slot-id=\"...\" attribute",
            ));
        }
        Ok(HtmlElement {
            tag,
            attrs,
            children,
            loc: HtmlLoc {
                file: self.file.to_owned(),
                line: start_line,
                col: start_col,
            },
        })
    }

    fn parse_attr(&mut self) -> Result<HtmlAttr, HtmlError> {
        let attr_line = self.line;
        let attr_col = self.col;
        let name = self.read_attr_name();
        if name.is_empty() {
            return Err(HtmlError::new(
                self.file,
                attr_line,
                attr_col,
                "expected attribute name",
            ));
        }
        self.skip_ws();
        let value = if self.peek() == Some(b'=') {
            self.advance();
            self.skip_ws();
            self.read_attr_value(attr_line, attr_col)?
        } else {
            String::new()
        };
        let loc = HtmlLoc {
            file: self.file.to_owned(),
            line: attr_line,
            col: attr_col,
        };
        validate_attr_primitive(&name, &value, &loc)?;
        Ok(HtmlAttr { name, value, loc })
    }

    fn read_name(&mut self) -> String {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
                self.advance();
            } else {
                break;
            }
        }
        self.input[start..self.pos].to_owned()
    }

    fn read_attr_name(&mut self) -> String {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':') {
                self.advance();
            } else {
                break;
            }
        }
        self.input[start..self.pos].to_owned()
    }

    fn read_attr_value(&mut self, line: u32, col: u32) -> Result<String, HtmlError> {
        let Some(quote) = self.peek().filter(|&b| b == b'"' || b == b'\'') else {
            return Err(HtmlError::new(
                self.file,
                self.line,
                self.col,
                "attribute values must be quoted",
            ));
        };
        self.advance();
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b == quote {
                let raw = &self.input[start..self.pos];
                self.advance();
                return Ok(decode_html_entities(raw));
            }
            self.advance();
        }
        Err(HtmlError::new(
            self.file,
            line,
            col,
            "unterminated attribute string",
        ))
    }

    fn parse_text(&mut self) -> Result<Vec<TextPart>, HtmlError> {
        let mut parts = Vec::new();
        let mut lit = String::new();
        while !self.eof() && self.peek() != Some(b'<') {
            if self.starts_with("{{") {
                let expr_line = self.line;
                let expr_col = self.col;
                if !lit.is_empty() {
                    parts.push(TextPart::Literal(decode_html_entities(&std::mem::take(
                        &mut lit,
                    ))));
                }
                self.advance();
                self.advance();
                let start = self.pos;
                let mut closed = false;
                while !self.eof() {
                    if self.starts_with("}}") {
                        let expr = self.input[start..self.pos].trim().to_owned();
                        self.advance();
                        self.advance();
                        if expr.is_empty() || !is_declarative_path(&expr) {
                            return Err(HtmlError::new(
                                self.file,
                                expr_line,
                                expr_col,
                                format!(
                                    "invalid text interpolation '{{{{ {expr} }}}}': only field/item paths are allowed"
                                ),
                            ));
                        }
                        parts.push(TextPart::Interp {
                            expr,
                            loc: HtmlLoc {
                                file: self.file.to_owned(),
                                line: expr_line,
                                col: expr_col,
                            },
                        });
                        closed = true;
                        break;
                    }
                    self.advance();
                }
                if !closed {
                    return Err(HtmlError::new(
                        self.file,
                        expr_line,
                        expr_col,
                        "unterminated '{{' interpolation",
                    ));
                }
            } else if let Some(ch) = self.advance() {
                lit.push(ch);
            }
        }
        if !lit.is_empty() {
            parts.push(TextPart::Literal(decode_html_entities(&lit)));
        }
        // Drop pure whitespace text nodes between elements.
        let all_ws = parts
            .iter()
            .all(|p| matches!(p, TextPart::Literal(s) if s.trim().is_empty()));
        if all_ws {
            return Ok(Vec::new());
        }
        Ok(parts)
    }
}
