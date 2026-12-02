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
    index: Option<String>,
    iterable: Expr,
    body: Vec<Node>,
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

        let (item, index, iterable) = parse_header(header)?;
        Ok(Self {
            span: header.span,
            item,
            index,
            iterable,
            body: Vec::new(),
        })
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
        &mut self.body
    }

    fn finish(self: Box<Self>) -> Node {
        Node::For {
            item: self.item,
            index: self.index,
            iterable: self.iterable,
            body: self.body,
            span: self.span,
        }
    }
}

/// `item in expression` or `(item, index) in expression`.
fn parse_header(header: &Header<'_>) -> Result<(String, Option<String>, Expr), ParseError> {
    let text = header.text;
    let base = header.text_start;

    let (item, index, rest, rest_at) = if text.starts_with('(') {
        let close = text
            .find(')')
            .ok_or_else(|| ParseError::new("missing `)` in `@for` target", Some(header.span_at(base))))?;
        let inside = &text[1..close];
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
        (item, Some(index), &text[rest_at..], rest_at)
    } else {
        let item_end = text.find(char::is_whitespace).ok_or_else(|| {
            ParseError::new(
                "`@for` expects `item in expression`",
                Some(header.span_at(base)),
            )
        })?;
        let item = &text[..item_end];
        validate_ident(item, "loop variable", header.span_at(base))?;
        (item, None, &text[item_end..], item_end)
    };

    let (iterable, iterable_offset) = split_in(rest, rest_at)
        .map_err(|message| ParseError::new(message, Some(header.span_at(base + rest_at))))?;

    Ok((
        item.to_string(),
        index.map(str::to_string),
        Expr::new(iterable, header.span_at(base + iterable_offset)),
    ))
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
