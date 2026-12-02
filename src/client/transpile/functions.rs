//! Finding script function definitions and normalising their bodies.

use super::{is_ident_char, is_word_start, skip_whitespace};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FunctionDef {
    pub(crate) name: String,
    pub(crate) params: String,
    pub(crate) body: String,
}

pub(crate) fn extract_functions(source: &str) -> Vec<FunctionDef> {
    let mut functions = Vec::new();
    let mut position = 0;
    let mut depth = 0usize;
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
            position += character.len_utf8();
            if character == '\n' {
                line_comment = false;
            }
            continue;
        }

        if block_comment {
            if source[position..].starts_with("*/") {
                position += 2;
                block_comment = false;
            } else {
                position += character.len_utf8();
            }
            continue;
        }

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

        if source[position..].starts_with("//") {
            line_comment = true;
            position += 2;
            continue;
        }
        if source[position..].starts_with("/*") {
            block_comment = true;
            position += 2;
            continue;
        }

        if character == '"' || character == '\'' || character == '`' {
            quote = Some(character);
            position += character.len_utf8();
            continue;
        }

        match character {
            '{' => {
                depth += 1;
                position += 1;
            }
            '}' => {
                depth = depth.saturating_sub(1);
                position += 1;
            }
            'f' if depth == 0 && is_word_start(source, position) => {
                let keyword = if source[position..].starts_with("function") {
                    Some("function")
                } else if source[position..].starts_with("fn") {
                    Some("fn")
                } else {
                    None
                };

                if let Some(keyword) = keyword {
                    let after = &source[position + keyword.len()..];
                    if after.starts_with(char::is_whitespace) {
                        if let Some((function, end)) = parse_function(source, position, keyword) {
                            functions.push(function);
                            position = end;
                            continue;
                        }
                    }
                }

                position += 1;
            }
            _ => position += character.len_utf8(),
        }
    }

    functions
}

fn parse_function(source: &str, start: usize, keyword: &str) -> Option<(FunctionDef, usize)> {
    let mut position = start + keyword.len();
    position = skip_whitespace(source, position);

    let name_start = position;
    while position < source.len() {
        let character = source[position..].chars().next()?;
        if is_ident_char(character) {
            position += character.len_utf8();
        } else {
            break;
        }
    }
    if position == name_start {
        return None;
    }
    let name = source[name_start..position].to_string();

    position = skip_whitespace(source, position);
    if source.as_bytes().get(position) != Some(&b'(') {
        return None;
    }
    let params_end = find_matching(source, position, b'(', b')')?;
    let params = source[position + 1..params_end].trim().to_string();

    position = skip_whitespace(source, params_end + 1);
    if source.as_bytes().get(position) != Some(&b'{') {
        return None;
    }
    let body_end = find_matching(source, position, b'{', b'}')?;
    let body = source[position + 1..body_end].to_string();

    Some((FunctionDef { name, params, body }, body_end + 1))
}

/// Byte offset of the bracket matching the one at `open_at`.
pub(super) fn find_matching(
    source: &str,
    open_at: usize,
    open: u8,
    close: u8,
) -> Option<usize> {
    let mut position = open_at;
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut line_comment = false;
    let mut block_comment = false;

    while position < source.len() {
        let byte = source.as_bytes()[position];
        let character = source[position..].chars().next()?;

        if line_comment {
            position += character.len_utf8();
            if byte == b'\n' {
                line_comment = false;
            }
            continue;
        }
        if block_comment {
            if source[position..].starts_with("*/") {
                position += 2;
                block_comment = false;
            } else {
                position += character.len_utf8();
            }
            continue;
        }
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

        if source[position..].starts_with("//") {
            line_comment = true;
            position += 2;
            continue;
        }
        if source[position..].starts_with("/*") {
            block_comment = true;
            position += 2;
            continue;
        }
        if character == '"' || character == '\'' || character == '`' {
            quote = Some(character);
            position += character.len_utf8();
            continue;
        }

        if byte == open {
            depth += 1;
        } else if byte == close {
            depth -= 1;
            if depth == 0 {
                return Some(position);
            }
        }
        position += character.len_utf8();
    }

    None
}

/// Add an implicit `return` for a function whose last statement is an
/// expression, matching Rhai's behaviour.
pub(crate) fn add_return(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let start = match last_statement_boundary(trimmed) {
        Some(boundary) => boundary,
        None => match last_line_statement_start(trimmed) {
            Some(start) => start,
            None => return trimmed.to_string(),
        },
    };

    let head = trimmed[..start].trim_end();
    let tail = trimmed[start..].trim();
    if tail.is_empty() {
        return trimmed.to_string();
    }

    let first = tail
        .split(|character: char| !is_ident_char(character))
        .next()
        .unwrap_or("");

    if matches!(
        first,
        "return"
            | "let"
            | "const"
            | "var"
            | "if"
            | "else"
            | "for"
            | "while"
            | "do"
            | "switch"
            | "try"
            | "function"
            | "fn"
            | "throw"
            | "break"
            | "continue"
            | "class"
    ) || tail.starts_with('{')
        || tail.starts_with('}')
    {
        return trimmed.to_string();
    }

    if head.is_empty() {
        format!("return {tail}")
    } else {
        format!("{head}\nreturn {tail}")
    }
}

/// Start of the final statement when statements end with `;` or a block `}`.
fn last_statement_boundary(text: &str) -> Option<usize> {
    let mut boundary = None;
    let mut depth = 0i32;
    let mut position = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut line_comment = false;
    let mut block_comment = false;

    while position < text.len() {
        let character = text[position..]
            .chars()
            .next()
            .expect("position is inside text");

        if line_comment {
            position += character.len_utf8();
            if character == '\n' {
                line_comment = false;
            }
            continue;
        }
        if block_comment {
            if text[position..].starts_with("*/") {
                position += 2;
                block_comment = false;
            } else {
                position += character.len_utf8();
            }
            continue;
        }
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

        if text[position..].starts_with("//") {
            line_comment = true;
            position += 2;
            continue;
        }
        if text[position..].starts_with("/*") {
            block_comment = true;
            position += 2;
            continue;
        }
        if character == '"' || character == '\'' || character == '`' {
            quote = Some(character);
            position += character.len_utf8();
            continue;
        }

        match character {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    boundary = Some(position + 1);
                }
            }
            ';' if depth == 0 => boundary = Some(position + 1),
            _ => {}
        }
        position += character.len_utf8();
    }

    boundary
}

/// Fallback for newline-separated statements without semicolons.
///
/// Returns the byte offset where the final logical statement starts, or `None`
/// when the body ends with a block or a statement that cannot be returned.
fn last_line_statement_start(text: &str) -> Option<usize> {
    let mut lines: Vec<(usize, &str)> = Vec::new();
    let mut offset = 0;

    for line in text.split_inclusive('\n') {
        let content = line.trim_end_matches(&['\n', '\r'][..]);
        let trimmed = content.trim();
        if !trimmed.is_empty() && !trimmed.starts_with("//") && !trimmed.starts_with("/*") {
            let leading = content.len() - content.trim_start().len();
            lines.push((offset + leading, trimmed));
        }
        offset += line.len();
    }

    let (_, last) = *lines.last()?;
    if starts_block_or_declaration(last) {
        return None;
    }

    let mut index = lines.len() - 1;
    while index > 0 {
        let (_, previous) = lines[index - 1];
        let (_, current) = lines[index];
        if continues_expression(previous, current) {
            index -= 1;
        } else {
            break;
        }
    }

    Some(lines[index].0)
}

fn starts_block_or_declaration(line: &str) -> bool {
    let first = line
        .split(|character: char| !is_ident_char(character))
        .next()
        .unwrap_or("");

    matches!(
        first,
        "return"
            | "let"
            | "const"
            | "var"
            | "if"
            | "else"
            | "for"
            | "while"
            | "do"
            | "switch"
            | "try"
            | "function"
            | "fn"
            | "throw"
            | "break"
            | "continue"
            | "class"
    ) || line.starts_with('{')
        || line.starts_with('}')
}

fn continues_expression(previous: &str, current: &str) -> bool {
    let previous_ends = previous.chars().next_back();
    let current_starts = current.chars().next();

    let previous_continues = previous_ends.is_some_and(|character| {
        matches!(
            character,
            ',' | '+'
                | '-'
                | '*'
                | '/'
                | '%'
                | '&'
                | '|'
                | '^'
                | '='
                | '<'
                | '>'
                | '?'
                | ':'
                | '.'
                | '('
                | '['
                | '{'
        )
    });

    let current_continues = current_starts.is_some_and(|character| {
        matches!(
            character,
            '.' | '+'
                | '-'
                | '*'
                | '/'
                | '%'
                | '&'
                | '|'
                | '^'
                | '?'
                | ':'
                | '='
                | '<'
                | '>'
                | ')'
                | ']'
                | ','
        )
    });

    previous_continues || current_continues
}

pub(crate) fn strip_param_types(params: &str) -> String {
    params
        .split(',')
        .map(|param| param.split(':').next().unwrap_or("").trim())
        .filter(|param| !param.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_both_function_keywords() {
        let source = "fn a(x) { x }\nfunction b(y) {\n  y * 2\n}\nlet z = 1";
        let functions = extract_functions(source);
        assert_eq!(functions.len(), 2);
        assert_eq!(functions[0].name, "a");
        assert_eq!(functions[0].body.trim(), "x");
        assert_eq!(functions[1].name, "b");
    }

    #[test]
    fn extracts_functions_with_braces_in_strings() {
        let source = "fn a() { \"}\" }";
        let functions = extract_functions(source);
        assert_eq!(functions.len(), 1);
        assert_eq!(functions[0].body.trim(), "\"}\"");
    }

    #[test]
    fn adds_return_to_last_expression() {
        assert_eq!(add_return("x * 2"), "return x * 2");
        assert_eq!(add_return("let y = 1\ny"), "let y = 1\nreturn y");
        assert_eq!(
            add_return("for item in items { sum += item.price }\nsum"),
            "for item in items { sum += item.price }\nreturn sum"
        );
        assert_eq!(add_return("if (ok) { return 1 }"), "if (ok) { return 1 }");
    }

    #[test]
    fn strips_parameter_types() {
        assert_eq!(strip_param_types("x: i64, y: String"), "x, y");
        assert_eq!(strip_param_types(""), "");
    }
}
