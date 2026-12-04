//! `@for item in items` and `@for (item, index) in items`.
//!
//! This is the reference implementation of a block directive: it owns its
//! header grammar and registers itself in
//! [`super::block_directives!`].

use crate::ast::{Expr, Node, Span};
use crate::error::ParseError;

use super::{BlockDirective, Header};

/// An open `@for` block.
pub(crate) struct ForLoop {
    span: Span,
    item: String,
    pattern: Option<Vec<String>>,
    index: Option<String>,
    iterable: Expr,
    body: Vec<Node>,
    empty: Option<Vec<Node>>,
}

impl ForLoop {
    /// Parse the `@for` header and open the block.
    pub(crate) fn open(header: &Header<'_>) -> Result<Self, ParseError> {
        if header.text.is_empty() {
            return Err(ParseError::new(
                "`@for` expects `item in expression`",
                Some(header.span),
            ));
        }

        let (item, pattern, index, iterable) = parse_header(header)?;
        Ok(Self {
            span: header.span,
            item,
            pattern,
            index,
            iterable,
            body: Vec::new(),
            empty: None,
        })
    }
}

impl ForLoop {
    /// `@empty` starts the fallback body rendered when the array is empty.
    fn empty_section(&mut self, header: &Header<'_>) -> Result<(), ParseError> {
        if !header.text.is_empty() {
            return Err(ParseError::new(
                "unexpected text after `@empty`",
                Some(header.span),
            ));
        }
        if self.empty.is_some() {
            return Err(ParseError::new("duplicate `@empty`", Some(header.span)));
        }
        self.empty = Some(Vec::new());
        Ok(())
    }
}

impl BlockDirective for ForLoop {
    fn keyword(&self) -> &'static str {
        "for"
    }

    fn span(&self) -> Span {
        self.span
    }

    fn body_mut(&mut self) -> &mut Vec<Node> {
        match self.empty.as_mut() {
            Some(empty) => empty,
            None => &mut self.body,
        }
    }

    fn continuation(&mut self, header: &Header<'_>) -> Option<Result<(), ParseError>> {
        (header.keyword == "empty").then(|| self.empty_section(header))
    }

    fn finish(self: Box<Self>) -> Node {
        Node::For {
            item: self.item,
            pattern: self.pattern,
            index: self.index,
            iterable: self.iterable,
            body: self.body,
            empty: self.empty.unwrap_or_default(),
            span: self.span,
        }
    }
}

/// Parsed loop header: item name, optional pattern, optional index, iterable.
type ForHeader = (String, Option<Vec<String>>, Option<String>, Expr);

/// `item in expression`, `(item, index) in expression`, or a `{ a, b }` pattern.
fn parse_header(header: &Header<'_>) -> Result<ForHeader, ParseError> {
    let text = header.text;
    let base = header.text_start;

    let (item, pattern, index, rest, rest_at) = if text.starts_with('{') {
        let (fields, close) = parse_pattern(text, base, header)?;
        let rest_at = close + 1;
        (
            "__rp_item".to_string(),
            Some(fields),
            None,
            &text[rest_at..],
            rest_at,
        )
    } else if text.starts_with('(') {
        let close = text.find(')').ok_or_else(|| {
            ParseError::new("missing `)` in `@for` target", Some(header.span_at(base)))
        })?;
        let inside = &text[1..close];
        let pattern_text = inside.trim_start();
        if pattern_text.starts_with('{') {
            let (fields, pattern_end) = parse_pattern(pattern_text, base + 1, header)?;
            let after = pattern_text[pattern_end + 1..].trim_start();
            if !after.starts_with(',') {
                return Err(ParseError::new(
                    "`@for` target must be `(item, index)` or `({ item }, index)`",
                    Some(header.span_at(base)),
                ));
            }
            let index = after[1..].trim();
            validate_ident(index, "index variable", header.span_at(base))?;
            if fields.iter().any(|field| field == index) {
                return Err(ParseError::new(
                    "loop and index variables must have different names",
                    Some(header.span_at(base)),
                ));
            }
            let rest_at = close + 1;
            (
                "__rp_item".to_string(),
                Some(fields),
                Some(index.to_string()),
                &text[rest_at..],
                rest_at,
            )
        } else {
            let mut parts = inside.split(',');
            let item = parts.next().unwrap_or("").trim();
            let index = parts.next().map(str::trim);
            if index.is_none() || parts.next().is_some() {
                return Err(ParseError::new(
                    "`@for` target must be `(item, index)`",
                    Some(header.span_at(base)),
                ));
            }
            let index = index.unwrap_or("");
            validate_ident(item, "loop variable", header.span_at(base))?;
            validate_ident(index, "index variable", header.span_at(base))?;
            if item == index {
                return Err(ParseError::new(
                    "loop and index variables must have different names",
                    Some(header.span_at(base)),
                ));
            }
            let rest_at = close + 1;
            (
                item.to_string(),
                None,
                Some(index.to_string()),
                &text[rest_at..],
                rest_at,
            )
        }
    } else {
        let item_end = text.find(char::is_whitespace).ok_or_else(|| {
            ParseError::new(
                "`@for` expects `item in expression`",
                Some(header.span_at(base)),
            )
        })?;
        let item = &text[..item_end];
        validate_ident(item, "loop variable", header.span_at(base))?;
        (item.to_string(), None, None, &text[item_end..], item_end)
    };

    let (iterable, iterable_offset) = split_in(rest, rest_at)
        .map_err(|message| ParseError::new(message, Some(header.span_at(base + rest_at))))?;

    Ok((
        item,
        pattern,
        index,
        Expr::new(iterable, header.span_at(base + iterable_offset)),
    ))
}

/// Parse a leading `{ a, b }` pattern and return its fields plus the `}` byte
/// offset relative to `text`.
fn parse_pattern(
    text: &str,
    base: usize,
    header: &Header<'_>,
) -> Result<(Vec<String>, usize), ParseError> {
    let close = text.find('}').ok_or_else(|| {
        ParseError::new("missing `}` in `@for` pattern", Some(header.span_at(base)))
    })?;
    if text[1..close].trim().is_empty() {
        return Err(ParseError::new(
            "`@for` pattern must name at least one field",
            Some(header.span_at(base)),
        ));
    }
    let mut fields = Vec::new();
    for field in text[1..close].split(',') {
        let field = field.trim();
        validate_ident(field, "pattern field", header.span_at(base))?;
        if fields.iter().any(|existing| existing == field) {
            return Err(ParseError::new(
                format!("duplicate pattern field `{field}`"),
                Some(header.span_at(base)),
            ));
        }
        fields.push(field.to_string());
    }
    Ok((fields, close))
}

fn split_in(rest: &str, rest_at: usize) -> Result<(&str, usize), &'static str> {
    let trimmed = rest.trim_start();
    let leading = rest.len() - trimmed.len();
    let after_in = trimmed.strip_prefix("in").ok_or("expected `in`")?;
    if !after_in.is_empty() && !after_in.starts_with(char::is_whitespace) {
        return Err("expected `in`");
    }
    let iterable = after_in.trim();
    if iterable.is_empty() {
        return Err("expected an iterable expression after `in`");
    }
    let iterable_leading = after_in.len() - after_in.trim_start().len();
    Ok((iterable, rest_at + leading + 2 + iterable_leading))
}

fn validate_ident(name: &str, kind: &str, span: Span) -> Result<(), ParseError> {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return Err(ParseError::new(format!("missing {kind} name"), Some(span)));
    };

    if !(first.is_ascii_alphabetic() || first == '_')
        || !characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
    {
        return Err(ParseError::new(
            format!("invalid {kind} `{name}`"),
            Some(span),
        ));
    }
    Ok(())
}
