//! Event attribute extraction.
//!
//! `@click="handler"` is rewritten to an internal `data-rp-on-click="<id>"`
//! marker so the client generator can find it inside otherwise-literal markup.
//! The marker never reaches the browser: the server renderer strips it and the
//! client builds its own DOM with `addEventListener`.

use crate::ast::{EventBinding, Expr, Node, Span};

pub(crate) fn extract_events(nodes: &mut [Node]) -> Vec<EventBinding> {
    let mut events = Vec::new();
    walk_events(nodes, &mut events);
    events
}

fn walk_events(nodes: &mut [Node], events: &mut Vec<EventBinding>) {
    for node in nodes {
        match node {
            Node::Text(text) => {
                if text.contains('@') {
                    *text = rewrite_events(text, events);
                }
            }
            Node::If { branches, .. } => {
                for branch in branches {
                    walk_events(&mut branch.body, events);
                }
            }
            Node::For { body, empty, .. } => {
                walk_events(body, events);
                walk_events(empty, events);
            }
            Node::While { body, .. } => walk_events(body, events),
            Node::Switch { branches, .. } => {
                for branch in branches {
                    walk_events(&mut branch.body, events);
                }
            }
            Node::Interpolation { .. } => {}
        }
    }
}

/// Replace `@click="handler"` with `data-rp-on-click="<id>"` inside HTML tags.
///
/// Only attributes inside a `<...>` tag are considered, so an email address or
/// prose containing `@click="..."` is left alone.
fn rewrite_events(text: &str, events: &mut Vec<EventBinding>) -> String {
    let mut output = String::with_capacity(text.len());
    let mut position = 0;
    let mut in_tag = false;
    let mut quote: Option<char> = None;

    while position < text.len() {
        let character = text[position..]
            .chars()
            .next()
            .expect("position is inside text");

        if !in_tag {
            if character == '<' {
                in_tag = true;
            }
            output.push(character);
            position += character.len_utf8();
            continue;
        }

        if let Some(active_quote) = quote {
            output.push(character);
            if character == active_quote {
                quote = None;
            }
            position += character.len_utf8();
            continue;
        }

        match character {
            '"' | '\'' => {
                quote = Some(character);
                output.push(character);
                position += 1;
            }
            '>' => {
                in_tag = false;
                output.push(character);
                position += 1;
            }
            '@' if text[..position]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace) =>
            {
                match parse_event_attribute(text, position) {
                    Some((kind, modifiers, handler, end)) => {
                        let id = events.len();
                        output.push_str(&format!("data-rp-on-{kind}=\"{id}\""));
                        events.push(EventBinding {
                            id,
                            kind: kind.to_string(),
                            handler: Expr::new(handler, Span::default()),
                            modifiers: modifiers.iter().map(|m| m.to_string()).collect(),
                        });
                        position = end;
                    }
                    None => {
                        output.push(character);
                        position += 1;
                    }
                }
            }
            _ => {
                output.push(character);
                position += character.len_utf8();
            }
        }
    }

    output
}

/// Parse `@kind.modifier.modifier="handler"` starting at `at` (the `@`).
///
/// Returns `(kind, modifiers, handler, end_offset)`.
fn parse_event_attribute(text: &str, at: usize) -> Option<(&str, Vec<&str>, &str, usize)> {
    let after_at = at + 1;
    let name_start = after_at;
    let mut position = name_start;

    while position < text.len() {
        let byte = text.as_bytes()[position];
        let valid = if position == name_start {
            byte.is_ascii_alphabetic()
        } else {
            byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
        };
        if !valid {
            break;
        }
        position += 1;
    }

    if position == name_start {
        return None;
    }
    let kind = &text[name_start..position];

    let mut modifiers = Vec::new();
    while position < text.len() && text.as_bytes()[position] == b'.' {
        position += 1;
        let modifier_start = position;
        while position < text.len() {
            let byte = text.as_bytes()[position];
            if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' {
                position += 1;
            } else {
                break;
            }
        }
        if position == modifier_start {
            return None;
        }
        let modifier = &text[modifier_start..position];
        if !matches!(
            modifier,
            "stop"
                | "prevent"
                | "self"
                | "once"
                | "capture"
                | "passive"
                | "enter"
                | "esc"
                | "escape"
                | "space"
                | "tab"
                | "up"
                | "down"
                | "left"
                | "right"
                | "delete"
        ) {
            return None;
        }
        modifiers.push(modifier);
    }

    while position < text.len() && text.as_bytes()[position].is_ascii_whitespace() {
        position += 1;
    }
    if text.as_bytes().get(position) != Some(&b'=') {
        return None;
    }
    position += 1;
    while position < text.len() && text.as_bytes()[position].is_ascii_whitespace() {
        position += 1;
    }

    let quote = match text.as_bytes().get(position) {
        Some(b'"') => '"',
        Some(b'\'') => '\'',
        _ => return None,
    };
    position += 1;
    let value_start = position;

    while position < text.len() {
        let character = text[position..].chars().next()?;
        if character == quote {
            let handler = text[value_start..position].trim();
            if handler.is_empty() {
                return None;
            }
            return Some((kind, modifiers, handler, position + 1));
        }
        position += character.len_utf8();
    }

    None
}
