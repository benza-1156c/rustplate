//! `@switch value` / `@case value` / `@default` / `@end`.
//!
//! The subject is evaluated once per render and compared with each `@case`
//! value. `@default` is optional and, like `@else`, must come last.

use crate::ast::{Branch, Expr, Node, Span};
use crate::error::ParseError;
use std::mem;

use super::{BlockDirective, Header};

/// An open `@switch` block.
pub(crate) struct Switch {
    span: Span,
    subject: Expr,
    branches: Vec<Branch>,
    current: Option<Option<Expr>>,
    body: Vec<Node>,
    started: bool,
    seen_default: bool,
}

impl Switch {
    /// Parse the `@switch` header and open the block.
    pub(crate) fn open(header: &Header<'_>) -> Result<Self, ParseError> {
        if header.text.is_empty() {
            return Err(ParseError::new(
                "`@switch` requires a value",
                Some(header.span),
            ));
        }

        Ok(Self {
            span: header.span,
            subject: Expr::new(header.text, header.span_at(header.text_start)),
            branches: Vec::new(),
            current: None,
            body: Vec::new(),
            started: false,
            seen_default: false,
        })
    }

    fn case(&mut self, header: &Header<'_>) -> Result<(), ParseError> {
        if header.text.is_empty() {
            return Err(ParseError::new(
                "`@case` requires a value",
                Some(header.span),
            ));
        }
        if self.seen_default {
            return Err(ParseError::new(
                "`@case` cannot appear after `@default`",
                Some(header.span),
            ));
        }

        self.flush_branch();
        self.current = Some(Some(Expr::new(
            header.text,
            header.span_at(header.text_start),
        )));
        self.started = true;
        Ok(())
    }

    fn default(&mut self, header: &Header<'_>) -> Result<(), ParseError> {
        if !header.text.is_empty() {
            return Err(ParseError::new(
                "unexpected text after `@default`",
                Some(header.span),
            ));
        }
        if self.seen_default {
            return Err(ParseError::new("duplicate `@default`", Some(header.span)));
        }

        self.flush_branch();
        self.current = Some(None);
        self.started = true;
        self.seen_default = true;
        Ok(())
    }

    fn flush_branch(&mut self) {
        if let Some(condition) = self.current.take() {
            self.branches.push(Branch {
                condition,
                body: mem::take(&mut self.body),
            });
        }
    }
}

impl BlockDirective for Switch {
    fn keyword(&self) -> &'static str {
        "switch"
    }

    fn span(&self) -> Span {
        self.span
    }

    fn body_mut(&mut self) -> &mut Vec<Node> {
        &mut self.body
    }

    fn continuation(&mut self, header: &Header<'_>) -> Option<Result<(), ParseError>> {
        match header.keyword {
            "case" => Some(self.case(header)),
            "default" => Some(self.default(header)),
            _ => None,
        }
    }

    fn finish(mut self: Box<Self>) -> Node {
        self.flush_branch();
        Node::Switch {
            subject: self.subject,
            branches: self.branches,
            span: self.span,
        }
    }
}
