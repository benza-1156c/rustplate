//! `for item in items { ... }` to `for (const item of ...)`.

use super::functions::find_matching;
use super::{is_ident_char, is_identifier, skip_whitespace};

/// Parse a Rhai `for` loop starting at `start` (the `f` of `for`).
///
/// Returns the JavaScript replacement and the offset just after the `{`.
pub(super) fn parse_for_loop(source: &str, start: usize) -> Option<(String, usize)> {
    let mut position = skip_whitespace(source, start + 3);

    let (item, index) = if source.as_bytes().get(position) == Some(&b'(') {
        let close = find_matching(source, position, b'(', b')')?;
        let inside = &source[position + 1..close];
        let mut parts = inside.split(',');
        let item = parts.next()?.trim();
        let index = parts.next().map(str::trim);
        if parts.next().is_some() {
            return None;
        }
        position = close + 1;
        (item, index)
    } else {
        let item_start = position;
        while position < source.len() {
            let character = source[position..].chars().next()?;
            if is_ident_char(character) {
                position += character.len_utf8();
            } else {
                break;
            }
        }
        if position == item_start {
            return None;
        }
        (&source[item_start..position], None)
    };

    if !is_identifier(item) || index.is_some_and(|name| !is_identifier(name)) {
        return None;
    }

    position = skip_whitespace(source, position);
    if !source[position..].starts_with("in") {
        return None;
    }
    let after_in = &source[position + 2..];
    if !after_in.is_empty() && !after_in.starts_with(char::is_whitespace) {
        return None;
    }
    position = skip_whitespace(source, position + 2);

    let expression_start = position;
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    while position < source.len() {
        let character = source[position..].chars().next()?;
        if let Some(active_quote) = quote {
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

        match character {
            '"' | '\'' | '`' => quote = Some(character),
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            '{' if depth == 0 => {
                let expression = source[expression_start..position].trim();
                if expression.is_empty() {
                    return None;
                }
                let replacement = match index {
                    Some(index) => format!(
                        "for (const [$rp_i, {item}] of $rp_iter({expression}).entries()) {{ const {index} = $rp_i;"
                    ),
                    None => format!("for (const {item} of $rp_iter({expression})) {{"),
                };
                return Some((replacement, position + 1));
            }
            _ => {}
        }
        position += character.len_utf8();
    }

    None
}
