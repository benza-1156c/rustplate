//! Script-to-JavaScript translation for the shared Rhai/JS subset.
//!
//! Templates are written in Rhai with a few JavaScript-friendly shortcuts. The
//! server runs them through Rhai; the browser needs plain JavaScript, so this
//! module handles the differences:
//!
//! - `function` declarations become JS functions,
//! - `for item in items { ... }` becomes `for (const item of ...)`,
//! - `if cond { ... }` / `while cond { ... }` get their parentheses,
//! - `.to_string()` / `.len()` become `.toString()` / `.length`,
//! - an implicit `return` is added for the final expression.

mod functions;
mod loops;
mod methods;

pub(crate) use functions::{add_return, extract_functions, strip_param_types};
pub(crate) use methods::{expr_uses_identifier, js_expr, rewrite_methods};

use loops::parse_for_loop;

/// Byte offset of the `{` that opens a block, skipping strings and brackets.
fn find_block_open(source: &str, from: usize) -> Option<usize> {
    let mut position = from;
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
            '{' if depth == 0 => return Some(position),
            _ => {}
        }
        position += character.len_utf8();
    }

    None
}

/// Translate `for item in items { ... }` into a JavaScript `for ... of`.
pub(crate) fn transpile_for_loops(source: &str) -> String {
    let mut output = String::with_capacity(source.len());
    let mut position = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut block_comment = false;
    let mut line_comment = false;

    while position < source.len() {
        let character = source[position..]
            .chars()
            .next()
            .expect("position is inside source");

        if line_comment {
            output.push(character);
            position += character.len_utf8();
            if character == '\n' {
                line_comment = false;
            }
            continue;
        }
        if block_comment {
            output.push(character);
            if source[position..].starts_with("*/") {
                output.push('*');
                position += 3;
                block_comment = false;
            } else {
                position += character.len_utf8();
            }
            continue;
        }
        if let Some(active_quote) = quote {
            output.push(character);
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

        if source[position..].starts_with("//") {
            line_comment = true;
            output.push_str("//");
            position += 2;
            continue;
        }
        if source[position..].starts_with("/*") {
            block_comment = true;
            output.push_str("/*");
            position += 2;
            continue;
        }
        if character == '"' || character == '\'' || character == '`' {
            quote = Some(character);
            output.push(character);
            position += character.len_utf8();
            continue;
        }

        if character == 'f'
            && source[position..].starts_with("for")
            && is_word_start(source, position)
        {
            let after = &source[position + 3..];
            if after.starts_with(char::is_whitespace) {
                if let Some((replacement, end)) = parse_for_loop(source, position) {
                    output.push_str(&replacement);
                    position = end;
                    continue;
                }
            }
        }

        output.push(character);
        position += character.len_utf8();
    }

    output
}

/// Give `if`/`while` conditions their JavaScript parentheses.
///
/// Rhai writes `if ready { ... }`; JavaScript needs `if (ready) { ... }`. Only
/// the condition of a statement keyword is rewritten, and strings/comments are
/// copied verbatim.
pub(crate) fn transpile_conditions(source: &str) -> String {
    let mut output = String::with_capacity(source.len());
    let mut position = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut block_comment = false;
    let mut line_comment = false;

    while position < source.len() {
        let character = source[position..]
            .chars()
            .next()
            .expect("position is inside source");

        if line_comment {
            output.push(character);
            position += character.len_utf8();
            if character == '\n' {
                line_comment = false;
            }
            continue;
        }
        if block_comment {
            output.push(character);
            if source[position..].starts_with("*/") {
                output.push('*');
                position += 3;
                block_comment = false;
            } else {
                position += character.len_utf8();
            }
            continue;
        }
        if let Some(active_quote) = quote {
            output.push(character);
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

        if source[position..].starts_with("//") {
            line_comment = true;
            output.push_str("//");
            position += 2;
            continue;
        }
        if source[position..].starts_with("/*") {
            block_comment = true;
            output.push_str("/*");
            position += 2;
            continue;
        }
        if character == '"' || character == '\'' || character == '`' {
            quote = Some(character);
            output.push(character);
            position += character.len_utf8();
            continue;
        }

        if character.is_ascii_alphabetic() && is_word_start(source, position) {
            let start = position;
            while position < source.len()
                && (source.as_bytes()[position].is_ascii_alphanumeric()
                    || source.as_bytes()[position] == b'_')
            {
                position += 1;
            }
            let word = &source[start..position];

            if word == "if" || word == "while" {
                let after = skip_whitespace(source, position);
                if source.as_bytes().get(after) != Some(&b'(') {
                    if let Some(open) = find_block_open(source, after) {
                        let condition = source[after..open].trim_end();
                        output.push_str(word);
                        output.push_str(&source[position..after]);
                        output.push('(');
                        output.push_str(condition);
                        output.push_str(") ");
                        position = open;
                        continue;
                    }
                }
            }

            output.push_str(word);
            continue;
        }

        output.push(character);
        position += character.len_utf8();
    }

    output
}

fn skip_whitespace(source: &str, mut position: usize) -> usize {
    while position < source.len() {
        let character = source[position..].chars().next().unwrap();
        if character.is_whitespace() {
            position += character.len_utf8();
        } else {
            break;
        }
    }
    position
}

fn is_word_start(source: &str, position: usize) -> bool {
    position == 0
        || source[..position]
            .chars()
            .next_back()
            .map_or(true, |character| !is_ident_char(character))
}

fn is_ident_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_' || character == '$'
}

fn is_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transpiles_rhai_for_loops() {
        assert_eq!(
            transpile_for_loops("for item in items { total += item }"),
            "for (const item of $rp_iter(items)) { total += item }"
        );
        assert_eq!(
            transpile_for_loops("for (item, i) in items { total += item * i }"),
            "for (const [$rp_i, item] of $rp_iter(items).entries()) { const i = $rp_i; total += item * i }"
        );
    }

    #[test]
    fn adds_parentheses_to_rhai_conditions() {
        assert_eq!(
            transpile_conditions("if index != i { total += 1 }"),
            "if (index != i) { total += 1 }"
        );
        assert_eq!(
            transpile_conditions("if (ready) { run() }"),
            "if (ready) { run() }"
        );
        assert_eq!(
            transpile_conditions("while used.len() > 0 { used = [] }"),
            "while (used.len() > 0) { used = [] }"
        );
        assert_eq!(transpile_conditions("\"if x {\""), "\"if x {\"");
    }
}
