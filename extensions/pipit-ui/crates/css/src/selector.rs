//! CSS selector AST, strict whitelist parsing, specificity, matching, and indexing.

use crate::{
    CssError, SourceLoc, StyleRule,
    lexer::{Token, TokenKind},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Allowed HTML element tags in Game CSS selectors.
pub const ALLOWED_TAGS: &[&str] = &[
    "div", "section", "button", "span", "img", "h1", "h2", "h3", "h4", "nav", "canvas", "p", "ul",
    "li", "label", "slot",
];

pub fn is_allowed_tag(tag: &str) -> bool {
    ALLOWED_TAGS.contains(&tag)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Specificity {
    pub ids: u16,
    pub classes: u16,
    pub tags: u16,
}

impl Specificity {
    pub const ZERO: Self = Self {
        ids: 0,
        classes: 0,
        tags: 0,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PseudoClass {
    Root,
    Host,
    Hover,
    Active,
    Focus,
    FocusVisible,
    Disabled,
    Checked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Combinator {
    Descendant,
    Child,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompoundSelector {
    pub tag: Option<String>,
    pub universal: bool,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub pseudos: Vec<PseudoClass>,
    pub part: Option<String>,
}

impl CompoundSelector {
    pub fn is_empty(&self) -> bool {
        self.tag.is_none()
            && !self.universal
            && self.id.is_none()
            && self.classes.is_empty()
            && self.pseudos.is_empty()
            && self.part.is_none()
    }

    pub fn specificity(&self) -> Specificity {
        Specificity {
            ids: u16::from(self.id.is_some()),
            classes: u16::try_from(self.classes.len().saturating_add(self.pseudos.len()))
                .unwrap_or(u16::MAX),
            tags: u16::from(self.tag.is_some()) + u16::from(self.part.is_some()),
        }
    }
}

/// A complex selector represented from left to right:
/// `parts[0] (combinators[0]) parts[1] ... parts[n-1]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selector {
    pub parts: Vec<CompoundSelector>,
    pub combinators: Vec<Combinator>,
    pub specificity: Specificity,
}

impl Selector {
    pub fn subject(&self) -> &CompoundSelector {
        self.parts.last().expect("selector has at least one part")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectorList(pub Vec<Selector>);

/// Minimal view of a DOM element for selector matching.
pub trait ElementView {
    fn tag(&self) -> &str;
    fn id(&self) -> Option<&str>;
    fn has_class(&self, class: &str) -> bool;
    fn classes(&self) -> &[String];
    fn part(&self) -> Option<&str>;
    fn is_root(&self) -> bool;
    fn is_host(&self) -> bool;
    fn has_pseudo(&self, pseudo: PseudoClass) -> bool;
    fn parent(&self) -> Option<Self>
    where
        Self: Sized;
}

impl CompoundSelector {
    pub fn matches<E: ElementView>(&self, el: &E) -> bool {
        if let Some(tag) = &self.tag
            && el.tag() != tag
        {
            return false;
        }
        if let Some(id) = &self.id
            && el.id() != Some(id.as_str())
        {
            return false;
        }
        if let Some(part) = &self.part
            && el.part() != Some(part.as_str())
        {
            return false;
        }
        for class in &self.classes {
            if !el.has_class(class) {
                return false;
            }
        }
        for &pseudo in &self.pseudos {
            let ok = match pseudo {
                PseudoClass::Root => el.is_root(),
                PseudoClass::Host => el.is_host(),
                other => el.has_pseudo(other),
            };
            if !ok {
                return false;
            }
        }
        true
    }
}

impl Selector {
    pub fn matches<E: ElementView>(&self, el: &E) -> bool {
        let Some(last) = self.parts.last() else {
            return false;
        };
        if !last.matches(el) {
            return false;
        }
        if self.parts.len() == 1 {
            return true;
        }
        if self.parts.len() > MAX_PARTS || self.combinators.len() + 1 != self.parts.len() {
            return false;
        }
        // Bit i means part i may match this ancestor. A descendant edge can wait;
        // a child edge must match immediately. Visit each ancestor only once.
        let mut pending = 1u64 << (self.parts.len() - 2);
        let mut cursor = el.parent();
        for _ in 0..MAX_ANCESTORS {
            let Some(parent) = cursor else { break };
            let mut next = 0;
            while pending != 0 {
                let i = pending.trailing_zeros() as usize;
                pending &= pending - 1;
                if self.combinators[i] == Combinator::Descendant {
                    next |= 1 << i;
                }
                if self.parts[i].matches(&parent) {
                    if i == 0 {
                        return true;
                    }
                    next |= 1 << (i - 1);
                }
            }
            if next == 0 {
                break;
            }
            pending = next;
            cursor = parent.parent();
        }
        false
    }
}

const MAX_PARTS: usize = 64;
const MAX_SIMPLE: usize = 256;
const MAX_ANCESTORS: usize = 4096;

/// Candidate rule reference inside a [`SelectorIndex`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexedSelector {
    pub rule_index: usize,
    pub selector_index: usize,
}

/// Bucketed selector index by `#id`, `.class`, `tag`, `::part()`, and universal fallback.
#[derive(Clone, Debug, Default)]
pub struct SelectorIndex {
    by_id: HashMap<String, Vec<IndexedSelector>>,
    by_class: HashMap<String, Vec<IndexedSelector>>,
    by_tag: HashMap<String, Vec<IndexedSelector>>,
    by_part: HashMap<String, Vec<IndexedSelector>>,
    fallback: Vec<IndexedSelector>,
}

impl SelectorIndex {
    pub fn build(rules: &[StyleRule]) -> Self {
        let mut index = Self::default();
        for (rule_index, rule) in rules.iter().enumerate() {
            for (selector_index, sel) in rule.selectors.0.iter().enumerate() {
                let entry = IndexedSelector {
                    rule_index,
                    selector_index,
                };
                let subj = sel.subject();
                if let Some(id) = &subj.id {
                    index.by_id.entry(id.clone()).or_default().push(entry);
                } else if let Some(class) = subj.classes.first() {
                    index.by_class.entry(class.clone()).or_default().push(entry);
                } else if let Some(part) = &subj.part {
                    index.by_part.entry(part.clone()).or_default().push(entry);
                } else if let Some(tag) = &subj.tag {
                    index.by_tag.entry(tag.clone()).or_default().push(entry);
                } else {
                    index.fallback.push(entry);
                }
            }
        }
        index
    }

    /// Collect candidate `(rule_index, selector_index)` entries for an element.
    pub fn candidates<E: ElementView>(&self, el: &E, out: &mut Vec<IndexedSelector>) {
        out.clear();
        if let Some(id) = el.id()
            && let Some(bucket) = self.by_id.get(id)
        {
            out.extend_from_slice(bucket);
        }
        for class in el.classes() {
            if let Some(bucket) = self.by_class.get(class) {
                out.extend_from_slice(bucket);
            }
        }
        if let Some(part) = el.part()
            && let Some(bucket) = self.by_part.get(part)
        {
            out.extend_from_slice(bucket);
        }
        if let Some(bucket) = self.by_tag.get(el.tag()) {
            out.extend_from_slice(bucket);
        }
        out.extend_from_slice(&self.fallback);
    }
}

/// Parse a comma-separated selector list from lexer tokens.
pub fn parse_selector_list(
    tokens: &[Token],
    file: &str,
    fallback_loc: &SourceLoc,
) -> Result<SelectorList, CssError> {
    let mut selectors = Vec::new();
    let mut start = 0;
    for i in 0..=tokens.len() {
        let is_sep = i == tokens.len() || matches!(tokens[i].kind, TokenKind::Comma);
        if is_sep {
            let slice = trim_ws(&tokens[start..i]);
            if slice.is_empty() {
                let loc = tokens
                    .get(start)
                    .map(|t| SourceLoc::new(file, t.line, t.col))
                    .unwrap_or_else(|| fallback_loc.clone());
                return Err(CssError::new(loc.file, loc.line, loc.col, "empty selector"));
            }
            selectors.push(parse_complex_selector(slice, file)?);
            start = i + 1;
        }
    }
    Ok(SelectorList(selectors))
}

fn trim_ws(mut tokens: &[Token]) -> &[Token] {
    while matches!(tokens.first().map(|t| &t.kind), Some(TokenKind::Whitespace)) {
        tokens = &tokens[1..];
    }
    while matches!(tokens.last().map(|t| &t.kind), Some(TokenKind::Whitespace)) {
        tokens = &tokens[..tokens.len() - 1];
    }
    tokens
}

fn parse_complex_selector(tokens: &[Token], file: &str) -> Result<Selector, CssError> {
    let mut parts = Vec::new();
    let mut combinators = Vec::new();
    let mut i = 0;
    let mut current = CompoundSelector::default();
    let mut pending_ws = false;
    let mut simple_count = 0;

    while i < tokens.len() {
        let tok = &tokens[i];
        match &tok.kind {
            TokenKind::Whitespace => {
                if !current.is_empty() {
                    pending_ws = true;
                }
                i += 1;
            }
            TokenKind::Greater => {
                if current.is_empty() {
                    return Err(CssError::new(
                        file,
                        tok.line,
                        tok.col,
                        "unexpected '>' combinator without left selector",
                    ));
                }
                parts.push(std::mem::take(&mut current));
                combinators.push(Combinator::Child);
                pending_ws = false;
                i += 1;
                while i < tokens.len() && matches!(tokens[i].kind, TokenKind::Whitespace) {
                    i += 1;
                }
            }
            _ => {
                if pending_ws {
                    parts.push(std::mem::take(&mut current));
                    combinators.push(Combinator::Descendant);
                    pending_ws = false;
                }
                simple_count += 1;
                if parts.len() >= MAX_PARTS || simple_count > MAX_SIMPLE {
                    return Err(CssError::new(
                        file,
                        tok.line,
                        tok.col,
                        "selector exceeds 64 compounds or 256 simple selectors",
                    ));
                }
                i = parse_simple_into(tokens, i, file, &mut current)?;
            }
        }
    }

    if current.is_empty() {
        let last = tokens.last().unwrap();
        return Err(CssError::new(
            file,
            last.line,
            last.col,
            "trailing combinator in selector",
        ));
    }
    parts.push(current);

    let mut spec = Specificity::ZERO;
    for part in &parts {
        let s = part.specificity();
        spec.ids += s.ids;
        spec.classes += s.classes;
        spec.tags += s.tags;
    }

    Ok(Selector {
        parts,
        combinators,
        specificity: spec,
    })
}

fn parse_simple_into(
    tokens: &[Token],
    i: usize,
    file: &str,
    out: &mut CompoundSelector,
) -> Result<usize, CssError> {
    let tok = &tokens[i];
    match &tok.kind {
        TokenKind::Star => {
            out.universal = true;
            Ok(i + 1)
        }
        TokenKind::Ident(tag) => {
            let lower = tag.to_ascii_lowercase();
            if !is_allowed_tag(&lower) {
                return Err(CssError::new(
                    file,
                    tok.line,
                    tok.col,
                    format!("unsupported HTML tag selector '{tag}'"),
                ));
            }
            if out.tag.is_some() {
                return Err(CssError::new(
                    file,
                    tok.line,
                    tok.col,
                    format!("duplicate tag selector '{tag}'"),
                ));
            }
            out.tag = Some(lower);
            Ok(i + 1)
        }
        TokenKind::Hash(id) => {
            if out.id.is_some() {
                return Err(CssError::new(
                    file,
                    tok.line,
                    tok.col,
                    format!("duplicate id selector '#{id}'"),
                ));
            }
            out.id = Some(id.clone());
            Ok(i + 1)
        }
        TokenKind::Dot => {
            let Some(Token {
                kind: TokenKind::Ident(class),
                ..
            }) = tokens.get(i + 1)
            else {
                return Err(CssError::new(
                    file,
                    tok.line,
                    tok.col,
                    "expected class name after '.'",
                ));
            };
            out.classes.push(class.clone());
            Ok(i + 2)
        }
        TokenKind::Colon => {
            let Some(next) = tokens.get(i + 1) else {
                return Err(CssError::new(
                    file,
                    tok.line,
                    tok.col,
                    "expected pseudo-class name after ':'",
                ));
            };
            let TokenKind::Ident(name) = &next.kind else {
                return Err(CssError::new(
                    file,
                    next.line,
                    next.col,
                    "expected pseudo-class identifier after ':'",
                ));
            };
            let pseudo = match name.to_ascii_lowercase().as_str() {
                "root" => PseudoClass::Root,
                "host" => PseudoClass::Host,
                "hover" => PseudoClass::Hover,
                "active" => PseudoClass::Active,
                "focus" => PseudoClass::Focus,
                "focus-visible" => PseudoClass::FocusVisible,
                "disabled" => PseudoClass::Disabled,
                "checked" => PseudoClass::Checked,
                unsupported => {
                    return Err(CssError::new(
                        file,
                        tok.line,
                        tok.col,
                        format!("unsupported pseudo-class ':{unsupported}'"),
                    ));
                }
            };
            if matches!(tokens.get(i + 2).map(|t| &t.kind), Some(TokenKind::LParen)) {
                return Err(CssError::new(
                    file,
                    tok.line,
                    tok.col,
                    format!("functional pseudo-class ':{name}(...)' is not supported"),
                ));
            }
            out.pseudos.push(pseudo);
            Ok(i + 2)
        }
        TokenKind::DoubleColon => parse_pseudo_element(tokens, i, file, out),
        _ => Err(CssError::new(
            file,
            tok.line,
            tok.col,
            format!("unsupported selector token {:?}", tok.kind),
        )),
    }
}

fn parse_pseudo_element(
    tokens: &[Token],
    i: usize,
    file: &str,
    out: &mut CompoundSelector,
) -> Result<usize, CssError> {
    let tok = &tokens[i];
    let Some(Token {
        kind: TokenKind::Ident(name),
        ..
    }) = tokens.get(i + 1)
    else {
        return Err(CssError::new(
            file,
            tok.line,
            tok.col,
            "expected pseudo-element name after '::'",
        ));
    };
    if !name.eq_ignore_ascii_case("part") {
        return Err(CssError::new(
            file,
            tok.line,
            tok.col,
            format!("unsupported pseudo-element '::{name}' (only ::part(name) is supported)"),
        ));
    }
    if !matches!(tokens.get(i + 2).map(|t| &t.kind), Some(TokenKind::LParen)) {
        return Err(CssError::new(
            file,
            tok.line,
            tok.col,
            "expected '(' after '::part'",
        ));
    }
    let mut k = i + 3;
    while k < tokens.len() && matches!(tokens[k].kind, TokenKind::Whitespace) {
        k += 1;
    }
    let Some(Token {
        kind: TokenKind::Ident(part_name),
        ..
    }) = tokens.get(k)
    else {
        return Err(CssError::new(
            file,
            tok.line,
            tok.col,
            "expected part name inside ::part(...)",
        ));
    };
    k += 1;
    while k < tokens.len() && matches!(tokens[k].kind, TokenKind::Whitespace) {
        k += 1;
    }
    if !matches!(tokens.get(k).map(|t| &t.kind), Some(TokenKind::RParen)) {
        return Err(CssError::new(
            file,
            tok.line,
            tok.col,
            "expected ')' closing ::part(...)",
        ));
    }
    out.part = Some(part_name.clone());
    Ok(k + 1)
}
