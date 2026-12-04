//! `@if` / `@else if` / `@else` / `@end`, plus the registry of block
//! directives.
//!
//! Every `@keyword … @end` block lives in its own file in this folder and
//! registers itself in [`block_directives!`]. That includes `@if`: it is a
//! normal block directive that also answers the `@else` continuation.
//!
//! Adding a syntax:
//!
//! 1. create `src/parser/directives/<name>.rs` with a struct that implements
//!    [`BlockDirective`] plus an inherent `open(header)` constructor that
//!    parses the directive header,
//! 2. add one line to [`block_directives!`] below.
//!
//! Adding a continuation such as `@else` is one line in [`CONTINUATIONS`] plus
//! [`BlockDirective::continuation`] on the directive it belongs to.
//!
//! Nothing else changes: the body scanner pushes children through
//! [`BlockDirective::body_mut`], `@end` closes whatever directive is on top of
//! the stack, and the renderer/client walk the [`crate::ast::Node`] the
//! directive produces.

use crate::ast::{Node, Span};
use crate::error::ParseError;

use super::body::BodyParser;
use super::sections::LineIndex;

mod for_loop;
mod if_chain;
mod switch;
mod while_loop;

/// The text after `@keyword` on a directive line.
///
/// It carries the source and line index, so directive code can turn an offset
/// into a [`Span`] without seeing the parser.
pub(crate) struct Header<'a> {
    /// Keyword without the `@`, for example `for`.
    pub(crate) keyword: &'a str,
    /// Header text with surrounding whitespace removed.
    pub(crate) text: &'a str,
    /// Byte offset of [`Header::text`] inside the template source.
    pub(crate) text_start: usize,
    /// Location of the `@`.
    pub(crate) span: Span,
    source: &'a str,
    lines: &'a LineIndex,
}

impl Header<'_> {
    /// Location of a byte offset in the template source.
    ///
    /// Directive code adds an offset inside the header to
    /// [`Header::text_start`] and resolves it with this method.
    pub(crate) fn span_at(&self, offset: usize) -> Span {
        self.lines.span(self.source, offset)
    }
}

/// A block directive: `@keyword <header>` … `@end`.
///
/// The parser stores one of these on the frame stack; `@end` calls
/// [`BlockDirective::finish`] to produce the AST node.
pub(crate) trait BlockDirective {
    /// Keyword used in "unclosed `@keyword` block" errors.
    fn keyword(&self) -> &'static str;
    /// Location of the opening directive line.
    fn span(&self) -> Span;
    /// Nodes parsed into the block so far.
    fn body_mut(&mut self) -> &mut Vec<Node>;
    /// Handle a continuation line such as `@else if cond` while this block is
    /// open. Return `None` when the keyword does not continue this block.
    fn continuation(&mut self, _header: &Header<'_>) -> Option<Result<(), ParseError>> {
        None
    }
    /// Build the finished AST node.
    fn finish(self: Box<Self>) -> Node;
}

/// Register every block directive: keyword → type with an `open` constructor.
///
/// The expansion is a plain `if` chain, so a keyword that is not listed falls
/// through to the "unknown directive" error.
macro_rules! block_directives {
    ($($keyword:literal => $directive:ty),* $(,)?) => {
        /// Open the registered block directive matching this keyword, if any.
        pub(crate) fn open(
            header: &Header<'_>,
        ) -> Option<Result<Box<dyn BlockDirective>, ParseError>> {
            $(
                if header.keyword == $keyword {
                    return Some(<$directive>::open(header).map(|frame| {
                        Box::new(frame) as Box<dyn BlockDirective>
                    }));
                }
            )*
            None
        }
    };
}

block_directives! {
    "if" => crate::parser::directives::if_chain::IfChain,
    "for" => crate::parser::directives::for_loop::ForLoop,
    "while" => crate::parser::directives::while_loop::WhileLoop,
    "switch" => crate::parser::directives::switch::Switch,
}

/// Keywords that continue the open block instead of opening a new one:
/// `(keyword, keyword of the directive it belongs to)`.
const CONTINUATIONS: &[(&str, &str)] = &[
    ("else", "if"),
    ("empty", "for"),
    ("case", "switch"),
    ("default", "switch"),
];

fn continuation_owner(keyword: &str) -> Option<&'static str> {
    CONTINUATIONS
        .iter()
        .find(|(continuation, _)| *continuation == keyword)
        .map(|(_, owner)| *owner)
}

impl<'a> BodyParser<'a> {
    pub(crate) fn parse_directive(&mut self) -> Result<(), ParseError> {
        let source = self.source;
        let line_start = self.position;
        let at = self.skip_hspace(line_start);
        let word_start = at + 1;
        let mut word_end = word_start;

        while word_end < self.end {
            let byte = source.as_bytes()[word_end];
            if byte.is_ascii_alphabetic() || byte == b'_' {
                word_end += 1;
            } else {
                break;
            }
        }

        let keyword = &source[word_start..word_end];
        let (header_end, next_position) = self.line_bounds(word_end);
        let raw_header = &source[word_end..header_end];
        let span = self.lines.span(source, at);

        match keyword {
            "end" | "endif" | "endfor" => {
                if !raw_header.trim().is_empty() {
                    return Err(ParseError::new(
                        format!("unexpected text after `@{keyword}`"),
                        Some(span),
                    ));
                }
                let Some(frame) = self.frames.pop() else {
                    return Err(ParseError::new("`@end` without an open block", Some(span)));
                };
                self.push_node(frame.finish());
            }
            "" if source.as_bytes().get(word_start) == Some(&b'#') => {
                // @# line comment
            }
            "" if source.as_bytes().get(word_start) == Some(&b'@') => {
                // @@ escapes a literal @ at the start of a line.
                self.push_node(Node::Text("@".to_string()));
                self.position = word_start + 1;
                return Ok(());
            }
            _ => {
                let header = Header {
                    keyword,
                    text: raw_header.trim(),
                    text_start: word_end + (raw_header.len() - raw_header.trim_start().len()),
                    span,
                    source,
                    lines: self.lines,
                };

                match continuation_owner(keyword) {
                    Some(owner) => self.continue_block(&header, owner)?,
                    None => match open(&header) {
                        Some(Ok(frame)) => self.frames.push(frame),
                        Some(Err(error)) => return Err(error),
                        None => {
                            return Err(ParseError::new(
                                if keyword.is_empty() {
                                    "expected a directive name after `@`".to_string()
                                } else {
                                    format!("unknown directive `@{keyword}`")
                                },
                                Some(span),
                            ))
                        }
                    },
                }
            }
        }

        self.position = next_position;
        Ok(())
    }

    /// Hand a continuation line (`@else`, …) to the open directive.
    fn continue_block(
        &mut self,
        header: &Header<'_>,
        owner: &'static str,
    ) -> Result<(), ParseError> {
        let Some(frame) = self.frames.last_mut() else {
            return Err(ParseError::new(
                format!("`@{}` without a matching `@{owner}`", header.keyword),
                Some(header.span),
            ));
        };

        match frame.continuation(header) {
            Some(result) => result,
            None => Err(ParseError::new(
                format!("`@{}` without a matching `@{owner}`", header.keyword),
                Some(header.span),
            )),
        }
    }

    fn line_bounds(&self, from: usize) -> (usize, usize) {
        let bytes = self.source.as_bytes();
        let mut position = from;
        while position < self.end {
            match bytes[position] {
                b'\n' => return (position, position + 1),
                b'\r' => {
                    let next = if position + 1 < self.end && bytes[position + 1] == b'\n' {
                        position + 2
                    } else {
                        position + 1
                    };
                    return (position, next);
                }
                _ => position += 1,
            }
        }
        (self.end, self.end)
    }
}
