//! `{{ expression }}` and `{{{ raw }}}`.

use crate::ast::{Expr, Node};
use crate::error::ParseError;

use super::body::{find_close, BodyParser};

impl<'a> BodyParser<'a> {
    pub(crate) fn parse_interpolation(&mut self) -> Result<(), ParseError> {
        let start = self.position;

        // Template comment: {{! ... }}
        if self.source[start..].starts_with("{{!") {
            let content_start = start + 3;
            let Some(relative_close) = self.source[content_start..self.end].find("}}") else {
                return Err(ParseError::new(
                    "unclosed template comment, expected `}}`",
                    Some(self.lines.span(self.source, start)),
                ));
            };
            self.position = content_start + relative_close + 2;
            return Ok(());
        }

        let (raw, open_len, close) = if self.source[start..].starts_with("{{{") {
            (true, 3, "}}}")
        } else {
            (false, 2, "}}")
        };

        let content_start = start + open_len;
        let Some(relative_close) = find_close(self.source, content_start, self.end, close) else {
            return Err(ParseError::new(
                format!("unclosed interpolation, expected `{close}`"),
                Some(self.lines.span(self.source, start)),
            ));
        };
        let content_end = content_start + relative_close;
        let inner = &self.source[content_start..content_end];
        let trimmed = inner.trim();

        if trimmed.is_empty() {
            return Err(ParseError::new(
                "empty interpolation",
                Some(self.lines.span(self.source, content_start)),
            ));
        }

        let leading = inner.len() - inner.trim_start().len();
        let span = self.lines.span(self.source, content_start + leading);
        self.push_node(Node::Interpolation {
            expr: Expr::new(trimmed, span),
            raw,
        });
        self.position = content_end + close.len();
        Ok(())
    }
}
