//! Body scanner: walks the `<template>` content and produces AST nodes.
//!
//! Directives are only recognized at the start of a line, so the scanner
//! repeatedly jumps to the next interesting position instead of guessing inside
//! a context-free grammar.

use crate::ast::Node;
use crate::error::ParseError;

use super::directives::BlockDirective;
use super::sections::LineIndex;

pub(crate) struct BodyParser<'a> {
    pub(crate) source: &'a str,
    pub(crate) lines: &'a LineIndex,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) position: usize,
    pub(crate) root: Vec<Node>,
    pub(crate) frames: Vec<Box<dyn BlockDirective>>,
}

impl<'a> BodyParser<'a> {
    pub(crate) fn new(source: &'a str, lines: &'a LineIndex, start: usize, end: usize) -> Self {
        Self {
            source,
            lines,
            start,
            end,
            position: start,
            root: Vec::new(),
            frames: Vec::new(),
        }
    }

    pub(crate) fn parse(mut self) -> Result<Vec<Node>, ParseError> {
        while self.position < self.end {
            if self.remaining().starts_with("{{") {
                self.parse_interpolation()?;
            } else if self.at_directive_line() {
                self.parse_directive()?;
            } else {
                let next = self.next_interesting();
                if next > self.position {
                    let text = self.source[self.position..next].to_string();
                    self.push_node(Node::Text(text));
                    self.position = next;
                } else {
                    // Defensive: never allow an unexpected interesting position
                    // to create an infinite loop.
                    self.position += self.char_len(self.position);
                }
            }
        }

        if let Some(frame) = self.frames.last() {
            return Err(ParseError::new(
                format!("unclosed `@{}` block", frame.keyword()),
                Some(frame.span()),
            ));
        }

        Ok(self.root)
    }

    fn remaining(&self) -> &'a str {
        &self.source[self.position..self.end]
    }

    pub(crate) fn push_node(&mut self, node: Node) {
        match self.frames.last_mut() {
            Some(frame) => frame.body_mut().push(node),
            None => self.root.push(node),
        }
    }

    fn char_len(&self, position: usize) -> usize {
        self.source[position..]
            .chars()
            .next()
            .map_or(1, char::len_utf8)
    }

    pub(crate) fn is_line_start(&self, position: usize) -> bool {
        if position == self.start {
            return true;
        }
        if position == 0 {
            return true;
        }

        let bytes = self.source.as_bytes();
        match bytes[position - 1] {
            b'\n' => true,
            b'\r' => bytes.get(position) != Some(&b'\n'),
            _ => false,
        }
    }

    pub(crate) fn skip_hspace(&self, mut position: usize) -> usize {
        let bytes = self.source.as_bytes();
        while position < self.end {
            match bytes[position] {
                b' ' | b'\t' => position += 1,
                _ => break,
            }
        }
        position
    }

    fn next_interesting(&self) -> usize {
        let mut position = self.position;
        while position < self.end {
            if self.source[position..].starts_with("{{") {
                return position;
            }

            if self.is_line_start(position) {
                let after_space = self.skip_hspace(position);
                if after_space < self.end && self.source.as_bytes()[after_space] == b'@' {
                    return position;
                }
            }

            position += self.char_len(position);
        }
        self.end
    }

    fn at_directive_line(&self) -> bool {
        self.is_line_start(self.position) && {
            let at = self.skip_hspace(self.position);
            at < self.end && self.source.as_bytes()[at] == b'@'
        }
    }
}

/// Find `close` without stopping inside a quoted Rhai string.
pub(crate) fn find_close(source: &str, start: usize, end: usize, close: &str) -> Option<usize> {
    let mut position = start;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    while position < end {
        if let Some(active_quote) = quote {
            let character = source[position..].chars().next()?;
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == active_quote {
                quote = None;
            }
            position += character.len_utf8();
            continue;
        }

        if source[position..].starts_with(close) {
            return Some(position - start);
        }

        let character = source[position..].chars().next()?;
        if character == '"' || character == '\'' {
            quote = Some(character);
        }
        position += character.len_utf8();
    }

    None
}
