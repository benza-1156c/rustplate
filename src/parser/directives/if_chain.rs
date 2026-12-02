//! `@if` / `@else if` / `@else` / `@end`.
//!
//! `@if` is a normal registered block directive; the only special part is
//! [`BlockDirective::continuation`], which handles the `@else` keyword while
//! the chain is open.

use crate::ast::{Branch, Expr, Node, Span};
use crate::error::ParseError;
use std::mem;

use super::{BlockDirective, Header};

/// An open `@if` chain. Branches are collected as `@else` lines arrive; the
/// last branch (condition or not) is added by `finish`.
pub(crate) struct IfChain {
    span: Span,
    branches: Vec<Branch>,
    condition: Option<Expr>,
    body: Vec<Node>,
    seen_else: bool,
}

impl IfChain {
    /// Parse the `@if` header and open the block.
    pub(crate) fn open(header: &Header<'_>) -> Result<Self, ParseError> {
        if header.text.is_empty() {
            return Err(ParseError::new(
                "`@if` requires a condition",
                Some(header.span),
            ));
        }

        Ok(Self {
            span: header.span,
            branches: Vec::new(),
            condition: Some(Expr::new(header.text, header.span_at(header.text_start))),
            body: Vec::new(),
            seen_else: false,
        })
    }

    /// `@else` or `@else if <condition>`.
    fn else_branch(&mut self, header: &Header<'_>) -> Result<(), ParseError> {
        if self.seen_else {
            return Err(ParseError::new("duplicate `@else`", Some(header.span)));
        }

        let text = header.text;
        let condition = if text.is_empty() {
            None
        } else {
            let after_if = text.strip_prefix("if").ok_or_else(|| {
                ParseError::new(
                    "expected `@else` or `@else if <condition>`",
                    Some(header.span),
                )
            })?;
            if !after_if.is_empty() && !after_if.starts_with(char::is_whitespace) {
                return Err(ParseError::new(
                    "expected `@else` or `@else if <condition>`",
                    Some(header.span),
                ));
            }
            let condition = after_if.trim();
            if condition.is_empty() {
                return Err(ParseError::new(
                    "`@else if` requires a condition",
                    Some(header.span),
                ));
            }
            let offset = header.text_start
                + (text.len() - after_if.len())
                + (after_if.len() - after_if.trim_start().len());
            Some(Expr::new(condition, header.span_at(offset)))
        };

        self.branches.push(Branch {
            condition: self.condition.take(),
            body: mem::take(&mut self.body),
        });
        self.condition = condition;
        if self.condition.is_none() {
            self.seen_else = true;
        }
        Ok(())
    }
}

impl BlockDirective for IfChain {
    fn keyword(&self) -> &'static str {
        "if"
    }

    fn span(&self) -> Span {
        self.span
    }

    fn body_mut(&mut self) -> &mut Vec<Node> {
        &mut self.body
    }

    fn continuation(&mut self, header: &Header<'_>) -> Option<Result<(), ParseError>> {
        (header.keyword == "else").then(|| self.else_branch(header))
    }

    fn finish(mut self: Box<Self>) -> Node {
        self.branches.push(Branch {
            condition: self.condition.take(),
            body: mem::take(&mut self.body),
        });
        Node::If {
            branches: self.branches,
            span: self.span,
        }
    }
}
