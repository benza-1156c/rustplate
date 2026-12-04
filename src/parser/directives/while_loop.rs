//! `@while condition` loops.
//!
//! The condition is re-evaluated before every iteration. Both SSR and the
//! client runtime cap the number of iterations through `Limits::max_iterations`
//! so a template cannot hang a request or a browser tab.

use crate::ast::{Expr, Node, Span};
use crate::error::ParseError;

use super::{BlockDirective, Header};

/// An open `@while` block.
pub(crate) struct WhileLoop {
    span: Span,
    condition: Expr,
    body: Vec<Node>,
}

impl WhileLoop {
    /// Parse the `@while` header and open the block.
    pub(crate) fn open(header: &Header<'_>) -> Result<Self, ParseError> {
        if header.text.is_empty() {
            return Err(ParseError::new(
                "`@while` requires a condition",
                Some(header.span),
            ));
        }

        Ok(Self {
            span: header.span,
            condition: Expr::new(header.text, header.span_at(header.text_start)),
            body: Vec::new(),
        })
    }
}

impl BlockDirective for WhileLoop {
    fn keyword(&self) -> &'static str {
        "while"
    }

    fn span(&self) -> Span {
        self.span
    }

    fn body_mut(&mut self) -> &mut Vec<Node> {
        &mut self.body
    }

    fn finish(self: Box<Self>) -> Node {
        Node::While {
            condition: self.condition,
            body: self.body,
            span: self.span,
        }
    }
}
