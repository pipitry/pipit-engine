//! Stylesheet, `@keyframes`, and inline declaration parser.

use crate::{
    CssError, Declaration, KeyframeStop, KeyframesRule, PropertyRegistry, SourceLoc, StyleRule,
    Stylesheet,
    lexer::{Token, TokenKind, tokenize},
    properties::parse_declaration,
    selector::{SelectorIndex, parse_selector_list},
};

/// Parse and validate a CSS stylesheet with built-in game extension properties.
pub fn parse_stylesheet(input: &str, file: &str) -> Result<Stylesheet, CssError> {
    parse_stylesheet_with_registry(input, file, &PropertyRegistry::with_builtins())
}

/// Parse and validate a CSS stylesheet using a custom [`PropertyRegistry`].
pub fn parse_stylesheet_with_registry(
    input: &str,
    file: &str,
    registry: &PropertyRegistry,
) -> Result<Stylesheet, CssError> {
    let tokens = tokenize(input, file)?;
    let mut rules = Vec::new();
    let mut keyframes = Vec::new();
    let mut pos = 0;
    let mut order = 0u32;

    while pos < tokens.len() {
        skip_ws(&tokens, &mut pos);
        if pos >= tokens.len() {
            break;
        }
        if let TokenKind::At(at_name) = &tokens[pos].kind {
            let loc = SourceLoc::new(file, tokens[pos].line, tokens[pos].col);
            if at_name.eq_ignore_ascii_case("keyframes") {
                let kf = parse_keyframes(input, &tokens, &mut pos, file, loc, registry)?;
                keyframes.push(kf);
            } else {
                return Err(CssError::new(
                    file,
                    loc.line,
                    loc.col,
                    format!("unsupported at-rule '@{at_name}'"),
                ));
            }
            continue;
        }
        let rule = parse_style_rule(input, &tokens, &mut pos, file, order, registry)?;
        order += 1;
        rules.push(rule);
    }

    let index = SelectorIndex::build(&rules);
    Ok(Stylesheet {
        source_file: file.to_owned(),
        rules,
        keyframes,
        index,
    })
}

/// Parse inline CSS declarations (e.g. `color: #fff; opacity: 0.5`).
pub fn parse_inline_declarations(
    input: &str,
    file: &str,
    registry: &PropertyRegistry,
) -> Result<Vec<Declaration>, CssError> {
    let tokens = tokenize(input, file)?;
    parse_declaration_slice(input, &tokens, file, registry)
}

fn skip_ws(tokens: &[Token], pos: &mut usize) {
    while *pos < tokens.len() && matches!(tokens[*pos].kind, TokenKind::Whitespace) {
        *pos += 1;
    }
}

fn parse_style_rule(
    input: &str,
    tokens: &[Token],
    pos: &mut usize,
    file: &str,
    order: u32,
    registry: &PropertyRegistry,
) -> Result<StyleRule, CssError> {
    let start_tok = &tokens[*pos];
    let loc = SourceLoc::new(file, start_tok.line, start_tok.col);
    let sel_start = *pos;
    while *pos < tokens.len() && !matches!(tokens[*pos].kind, TokenKind::LBrace) {
        if matches!(tokens[*pos].kind, TokenKind::RBrace) {
            let t = &tokens[*pos];
            return Err(CssError::new(file, t.line, t.col, "unexpected '}'"));
        }
        *pos += 1;
    }
    if *pos >= tokens.len() {
        return Err(CssError::new(
            file,
            loc.line,
            loc.col,
            "expected '{' after selector",
        ));
    }
    let sel_tokens = &tokens[sel_start..*pos];
    let sel_text = if let (Some(first), Some(last)) = (sel_tokens.first(), sel_tokens.last()) {
        input[first.start..last.end].trim().to_owned()
    } else {
        String::new()
    };
    let selectors = parse_selector_list(sel_tokens, file, &loc)?;
    let block = consume_block(tokens, pos, file)?;
    let declarations = parse_declaration_slice(input, block, file, registry)?;
    Ok(StyleRule {
        selector_text: sel_text,
        selectors,
        declarations,
        loc,
        order,
    })
}

fn parse_keyframes(
    input: &str,
    tokens: &[Token],
    pos: &mut usize,
    file: &str,
    loc: SourceLoc,
    registry: &PropertyRegistry,
) -> Result<KeyframesRule, CssError> {
    *pos += 1; // skip @keyframes
    skip_ws(tokens, pos);
    let Some(Token {
        kind: TokenKind::Ident(name),
        ..
    }) = tokens.get(*pos)
    else {
        return Err(CssError::new(
            file,
            loc.line,
            loc.col,
            "expected animation name after '@keyframes'",
        ));
    };
    let name = name.clone();
    *pos += 1;
    skip_ws(tokens, pos);
    let block = consume_block(tokens, pos, file)?;
    let mut bpos = 0;
    let mut stops = Vec::new();
    while bpos < block.len() {
        skip_ws(block, &mut bpos);
        if bpos >= block.len() {
            break;
        }
        let stop_loc = SourceLoc::new(file, block[bpos].line, block[bpos].col);
        let mut offsets = Vec::new();
        while bpos < block.len() && !matches!(block[bpos].kind, TokenKind::LBrace) {
            match &block[bpos].kind {
                TokenKind::Whitespace | TokenKind::Comma => bpos += 1,
                TokenKind::Ident(kw) if kw.eq_ignore_ascii_case("from") => {
                    offsets.push(0.0);
                    bpos += 1;
                }
                TokenKind::Ident(kw) if kw.eq_ignore_ascii_case("to") => {
                    offsets.push(1.0);
                    bpos += 1;
                }
                TokenKind::Percentage(p) => {
                    offsets.push((*p / 100.0).clamp(0.0, 1.0));
                    bpos += 1;
                }
                _ => {
                    let t = &block[bpos];
                    return Err(CssError::new(
                        file,
                        t.line,
                        t.col,
                        "invalid @keyframes stop selector",
                    ));
                }
            }
        }
        if offsets.is_empty() {
            return Err(CssError::new(
                file,
                stop_loc.line,
                stop_loc.col,
                "empty @keyframes stop",
            ));
        }
        let inner = consume_block(block, &mut bpos, file)?;
        let declarations = parse_declaration_slice(input, inner, file, registry)?;
        for offset in offsets {
            stops.push(KeyframeStop {
                offset,
                declarations: declarations.clone(),
                loc: stop_loc.clone(),
            });
        }
    }
    stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    Ok(KeyframesRule { name, stops, loc })
}

fn consume_block<'a>(
    tokens: &'a [Token],
    pos: &mut usize,
    file: &str,
) -> Result<&'a [Token], CssError> {
    let open = tokens
        .get(*pos)
        .ok_or_else(|| CssError::new(file, 1, 1, "expected '{'"))?;
    if !matches!(open.kind, TokenKind::LBrace) {
        return Err(CssError::new(file, open.line, open.col, "expected '{'"));
    }
    *pos += 1;
    let start = *pos;
    let mut depth = 1u32;
    while *pos < tokens.len() {
        match tokens[*pos].kind {
            TokenKind::LBrace => depth += 1,
            TokenKind::RBrace => {
                depth -= 1;
                if depth == 0 {
                    let slice = &tokens[start..*pos];
                    *pos += 1;
                    return Ok(slice);
                }
            }
            _ => {}
        }
        *pos += 1;
    }
    Err(CssError::new(
        file,
        open.line,
        open.col,
        "unclosed '{' block",
    ))
}

fn parse_declaration_slice(
    input: &str,
    tokens: &[Token],
    file: &str,
    registry: &PropertyRegistry,
) -> Result<Vec<Declaration>, CssError> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        skip_ws(tokens, &mut i);
        if i >= tokens.len() {
            break;
        }
        if matches!(tokens[i].kind, TokenKind::Semicolon) {
            i += 1;
            continue;
        }
        let prop_tok = &tokens[i];
        let loc = SourceLoc::new(file, prop_tok.line, prop_tok.col);
        let TokenKind::Ident(prop_name) = &prop_tok.kind else {
            return Err(CssError::new(
                file,
                prop_tok.line,
                prop_tok.col,
                "expected CSS property name",
            ));
        };
        i += 1;
        skip_ws(tokens, &mut i);
        if !matches!(tokens.get(i).map(|t| &t.kind), Some(TokenKind::Colon)) {
            return Err(CssError::new(
                file,
                loc.line,
                loc.col,
                format!("expected ':' after property '{prop_name}'"),
            ));
        }
        i += 1;
        skip_ws(tokens, &mut i);
        let val_start = i;
        let mut paren_depth = 0u32;
        while i < tokens.len() {
            match tokens[i].kind {
                TokenKind::LParen => paren_depth += 1,
                TokenKind::RParen => paren_depth = paren_depth.saturating_sub(1),
                TokenKind::Semicolon if paren_depth == 0 => break,
                TokenKind::LBrace if paren_depth == 0 => {
                    let t = &tokens[i];
                    return Err(CssError::new(
                        file,
                        t.line,
                        t.col,
                        "nested blocks are not supported inside declaration lists",
                    ));
                }
                _ => {}
            }
            i += 1;
        }
        let val_tokens = &tokens[val_start..i];
        if i < tokens.len() && matches!(tokens[i].kind, TokenKind::Semicolon) {
            i += 1;
        }
        if val_tokens.is_empty() {
            return Err(CssError::new(
                file,
                loc.line,
                loc.col,
                format!("missing value for property '{prop_name}'"),
            ));
        }
        let raw_slice =
            input[val_tokens.first().unwrap().start..val_tokens.last().unwrap().end].trim();
        let (clean_val, important) = strip_important(raw_slice);
        let decls = parse_declaration(prop_name, clean_val, important, &loc, registry)?;
        out.extend(decls);
    }
    Ok(out)
}

fn strip_important(raw: &str) -> (&str, bool) {
    let trimmed = raw.trim_end();
    if let Some((val, tail)) = trimmed.rsplit_once('!')
        && tail.trim().eq_ignore_ascii_case("important")
    {
        return (val.trim_end(), true);
    }
    (trimmed, false)
}
