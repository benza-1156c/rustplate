//! Small source-to-source pass that makes the user-facing script syntax closer
//! to JavaScript and less noisy than raw Rhai.
//!
//! Three things happen here:
//!
//! 1. `const`/`var` at the start of a statement become `let` (Rhai's `let` is
//!    mutable, which is what `ref()` + later assignment needs).
//! 2. A statement that is only `name++`, `name--`, `++name`, or `--name`
//!    becomes `name = name + 1` / `name = name - 1`. Rhai has no increment
//!    operator, while JavaScript does, so normalizing on the server keeps one
//!    syntax valid on both sides.
//! 3. A semicolon is inserted at the end of a line when the line is a complete
//!    statement. This lets templates be written without trailing semicolons:
//!
//!    ```text
//!    let products = ref([])
//!    products = fetch("...")
//!    ```
//!
//! The pass is line-oriented and quote/comment aware. It is deliberately not a
//! JavaScript transpiler: unsupported syntax fails loudly in Rhai.
//!
//! TypeScript type declarations (`interface`, `type`, `declare`) and type
//! annotations are stripped first, so a template can declare the shape of its
//! data without the engine having to understand it. See [`strip`].

mod strip;

pub(crate) use strip::strip_types;

#[derive(Clone, Copy, Default)]
struct ScanState {
    quote: Option<char>,
    escaped: bool,
    block_comment: bool,
}

struct LineScan {
    /// Byte offset where a trailing `//` comment starts (or `line.len()`).
    code_end: usize,
    last_significant: Option<char>,
    has_code: bool,
    in_quote: bool,
    in_block_comment: bool,
}

pub(crate) fn normalize(source: &str) -> String {
    let source = strip_types(source);
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut state = ScanState::default();
    let mut output = String::with_capacity(source.len() + 16);

    for (index, raw_line) in lines.iter().enumerate() {
        let (line, ending) = split_line_ending(raw_line);

        let rewritten;
        let line = if state.block_comment || state.quote.is_some() {
            line
        } else {
            rewritten = rewrite_declaration(line);
            rewritten.as_str()
        };

        let scan = scan_line(line, &mut state);
        let code = &line[..scan.code_end];
        let comment = &line[scan.code_end..];
        let trimmed_code = code.trim_end();

        let rendered = rewrite_increment(trimmed_code).unwrap_or_else(|| trimmed_code.to_string());
        output.push_str(&rendered);
        if should_insert_semicolon(&scan, next_significant(&lines, index))
            && !rendered.ends_with(';')
        {
            output.push(';');
        }
        if !comment.is_empty() {
            if !trimmed_code.is_empty() {
                output.push(' ');
            }
            output.push_str(comment);
        }
        output.push_str(ending);
    }

    output
}

fn split_line_ending(line: &str) -> (&str, &str) {
    if let Some(line) = line.strip_suffix("\r\n") {
        (line, "\r\n")
    } else if let Some(line) = line.strip_suffix('\n') {
        (line, "\n")
    } else {
        (line, "")
    }
}

fn rewrite_declaration(line: &str) -> String {
    let indent_len = line.len() - line.trim_start().len();
    let (indent, rest) = line.split_at(indent_len);

    for keyword in ["const", "var"] {
        if let Some(after) = rest.strip_prefix(keyword) {
            if after.is_empty() || after.starts_with(char::is_whitespace) {
                return format!("{indent}let{after}");
            }
        }
    }

    // JavaScript-style function declarations are a nicer fit for Vue/Svelte
    // habits than Rhai's `fn`, so accept both.
    if let Some(after) = rest.strip_prefix("function") {
        if after.starts_with(char::is_whitespace) {
            return format!("{indent}fn{after}");
        }
    }

    line.to_string()
}

/// Rewrite a statement that is only an increment or decrement.
///
/// `count++`, `count--`, `++count`, `--count`, and member forms such as
/// `item.count++` all become `x = x + 1` / `x = x - 1`, which Rhai and
/// JavaScript both accept. Anything else is left alone, so an increment inside
/// a larger expression is rejected later with a clear message instead of being
/// silently rewritten into something with different meaning.
fn rewrite_increment(code: &str) -> Option<String> {
    let indent_len = code.len() - code.trim_start().len();
    let (indent, rest) = code.split_at(indent_len);
    let trimmed = rest.trim_end();

    let (body, semicolon) = match trimmed.strip_suffix(';') {
        Some(body) => (body.trim_end(), ";"),
        None => (trimmed, ";"),
    };
    let body = body.trim();

    let (prefix, rest) = if let Some(rest) = body.strip_prefix("++") {
        (Some('+'), rest)
    } else if let Some(rest) = body.strip_prefix("--") {
        (Some('-'), rest)
    } else {
        (None, body)
    };

    let (place, suffix) = if let Some(place) = rest.strip_suffix("++") {
        (place, Some('+'))
    } else if let Some(place) = rest.strip_suffix("--") {
        (place, Some('-'))
    } else {
        (rest, None)
    };

    // Both `++x++` and a plain expression are not increments we support.
    if prefix.is_some() == suffix.is_some() {
        return None;
    }

    let operator = prefix.or(suffix)?;
    let place = place.trim();
    if !is_place_expression(place) {
        return None;
    }

    Some(format!("{indent}{place} = {place} {operator} 1{semicolon}"))
}

/// `name`, `name.field`, `name[0].field`, ... — something assignable.
fn is_place_expression(text: &str) -> bool {
    let bytes = text.as_bytes();
    let is_start = |byte: u8| byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$';
    let is_part = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$';

    if !bytes.first().is_some_and(|byte| is_start(*byte)) {
        return false;
    }

    let mut position = 0;
    while position < bytes.len() && is_part(bytes[position]) {
        position += 1;
    }

    while position < bytes.len() {
        match bytes[position] {
            b'.' => {
                position += 1;
                if !bytes.get(position).is_some_and(|byte| is_start(*byte)) {
                    return false;
                }
                while position < bytes.len() && is_part(bytes[position]) {
                    position += 1;
                }
            }
            b'[' => {
                let mut depth = 0i32;
                let mut quote: Option<u8> = None;
                loop {
                    let Some(byte) = bytes.get(position).copied() else {
                        return false;
                    };
                    match quote {
                        Some(active) if byte == active => quote = None,
                        Some(_) => {}
                        None if byte == b'"' || byte == b'\'' => quote = Some(byte),
                        None if byte == b'[' => depth += 1,
                        None if byte == b']' => {
                            depth -= 1;
                            if depth == 0 {
                                position += 1;
                                break;
                            }
                        }
                        None => {}
                    }
                    position += 1;
                }
            }
            _ => return false,
        }
    }

    true
}

fn scan_line(line: &str, state: &mut ScanState) -> LineScan {
    let mut position = 0;
    let mut code_end = line.len();
    let mut last_significant = None;
    let mut has_code = false;

    while position < line.len() {
        if state.block_comment {
            if line[position..].starts_with("*/") {
                state.block_comment = false;
                position += 2;
            } else {
                position += next_char_len(line, position);
            }
            continue;
        }

        if let Some(active_quote) = state.quote {
            let character = line[position..].chars().next().unwrap();
            if state.escaped {
                state.escaped = false;
            } else if character == '\\' {
                state.escaped = true;
            } else if character == active_quote {
                state.quote = None;
            }

            if !character.is_whitespace() {
                has_code = true;
                last_significant = Some(character);
            }
            position += character.len_utf8();
            continue;
        }

        if line[position..].starts_with("//") {
            code_end = position;
            break;
        }
        if line[position..].starts_with("/*") {
            state.block_comment = true;
            position += 2;
            continue;
        }

        let character = line[position..].chars().next().unwrap();
        if character == '"' || character == '\'' {
            state.quote = Some(character);
        }
        if !character.is_whitespace() {
            has_code = true;
            last_significant = Some(character);
        }
        position += character.len_utf8();
    }

    LineScan {
        code_end,
        last_significant,
        has_code,
        in_quote: state.quote.is_some(),
        in_block_comment: state.block_comment,
    }
}

fn next_char_len(text: &str, position: usize) -> usize {
    text[position..].chars().next().map_or(1, char::len_utf8)
}

fn should_insert_semicolon(scan: &LineScan, next: Option<&str>) -> bool {
    if !scan.has_code || scan.in_quote || scan.in_block_comment {
        return false;
    }
    let Some(last) = scan.last_significant else {
        return false;
    };
    if last == ';' {
        return false;
    }

    // A line that ends with these characters is clearly incomplete.
    if matches!(
        last,
        '{' | '['
            | '('
            | ','
            | '.'
            | '+'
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
            | '~'
            | '\\'
    ) {
        return false;
    }

    if let Some(next) = next {
        let first = next.chars().next().unwrap_or(' ');
        if matches!(
            first,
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
        ) {
            return false;
        }

        // `} else {`, `} catch {`, ...
        if last == '}' && matches!(first_word(next), "else" | "catch" | "while") {
            return false;
        }
    }

    true
}

fn first_word(text: &str) -> &str {
    text.trim_start()
        .split(|character: char| !character.is_ascii_alphabetic())
        .next()
        .unwrap_or("")
}

/// A script problem that can be reported at a line/column inside `<script>`.
pub(crate) struct ScriptDiagnostic {
    pub(crate) message: String,
    /// 1-based line inside the script block.
    pub(crate) line: usize,
    /// 1-based column inside the script block.
    pub(crate) column: usize,
}

/// Reject syntax this engine deliberately does not support.
///
/// `:=` used to be rewritten to `let`, but it is a second declaration syntax
/// that only adds ways to be confused with assignment. Reporting it directly is
/// clearer than letting Rhai fail with "Expression expected".
pub(crate) fn reject_removed_syntax(source: &str) -> Option<ScriptDiagnostic> {
    let source = strip_types(source);
    let mut state = ScanState::default();

    for (index, raw_line) in source.split_inclusive('\n').enumerate() {
        let (line, _) = split_line_ending(raw_line);
        let scan = scan_line(line, &mut state);
        let code = &line[..scan.code_end];

        if let Some(at) = find_outside_quotes(code, ":=") {
            return Some(ScriptDiagnostic {
                message: "`:=` is not supported; declare with `let name = value`".to_string(),
                line: index + 1,
                column: code[..at].chars().count() + 1,
            });
        }

        // `++`/`--` is sugar for a statement, not an operator Rhai can evaluate.
        let increment = [
            find_outside_quotes(code, "++"),
            find_outside_quotes(code, "--"),
        ]
        .into_iter()
        .flatten()
        .min();

        if let Some(at) = increment {
            if rewrite_increment(code.trim()).is_none() {
                return Some(ScriptDiagnostic {
                    message:
                        "`++`/`--` is only supported as a whole statement; write `name = name + 1`"
                            .to_string(),
                    line: index + 1,
                    column: code[..at].chars().count() + 1,
                });
            }
        }
    }

    None
}

/// Find `needle` on a line, ignoring quoted strings.
fn find_outside_quotes(text: &str, needle: &str) -> Option<usize> {
    let mut position = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    while position < text.len() {
        let character = text[position..].chars().next()?;

        if let Some(active) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == active {
                quote = None;
            }
            position += character.len_utf8();
            continue;
        }

        if character == '"' || character == '\'' {
            quote = Some(character);
            position += character.len_utf8();
            continue;
        }

        if text[position..].starts_with(needle) {
            return Some(position);
        }

        position += character.len_utf8();
    }

    None
}

fn next_significant<'a>(lines: &'a [&'a str], index: usize) -> Option<&'a str> {
    lines[index + 1..].iter().copied().find_map(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("/*") {
            None
        } else {
            Some(trimmed)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{normalize, reject_removed_syntax};

    #[test]
    fn rejects_short_declarations_with_a_clear_error() {
        let diagnostic = reject_removed_syntax("let a = 1\ncount := 0").unwrap();
        assert!(diagnostic.message.contains("`let name = value`"));
        assert_eq!(diagnostic.line, 2);
        assert_eq!(diagnostic.column, 7);
        assert!(reject_removed_syntax("let total = price >= limit").is_none());
        assert!(reject_removed_syntax("let a = \"x := y\"").is_none());
    }

    #[test]
    fn rewrites_increment_statements() {
        assert_eq!(normalize("count++"), "count = count + 1;");
        assert_eq!(normalize("  count--"), "  count = count - 1;");
        assert_eq!(normalize("++count"), "count = count + 1;");
        assert_eq!(normalize("--count;"), "count = count - 1;");
        assert_eq!(normalize("item.count++"), "item.count = item.count + 1;");
        assert_eq!(
            normalize("items[i].total++"),
            "items[i].total = items[i].total + 1;"
        );
    }

    #[test]
    fn keeps_increments_inside_expressions_for_the_error_pass() {
        assert_eq!(normalize("let a = count++"), "let a = count++");
    }

    #[test]
    fn rejects_increments_that_are_not_statements() {
        let diagnostic = reject_removed_syntax("let a = count++").unwrap();
        assert!(diagnostic.message.contains("whole statement"));
        assert_eq!(diagnostic.line, 1);
        assert_eq!(diagnostic.column, 14);
        assert!(reject_removed_syntax("count++").is_none());
        assert!(reject_removed_syntax("items[i].total--").is_none());
        assert!(reject_removed_syntax("let a = \"x++\"").is_none());
    }

    #[test]
    fn adds_semicolons_between_simple_statements() {
        let source = "let a = 1\nlet b = 2\na = 3";
        assert_eq!(normalize(source), "let a = 1;\nlet b = 2;\na = 3;");
    }

    #[test]
    fn keeps_existing_semicolons() {
        let source = "let a = 1;\nlet b = 2;";
        assert_eq!(normalize(source), "let a = 1;\nlet b = 2;");
    }

    #[test]
    fn rewrites_const_and_var() {
        let source = "const a = 1\nvar b = 2";
        assert_eq!(normalize(source), "let a = 1;\nlet b = 2;");
    }

    #[test]
    fn rewrites_javascript_function_declarations() {
        let source = "function double(x) {\n  x * 2\n}";
        assert_eq!(normalize(source), "fn double(x) {\n  x * 2;\n};");
    }

    #[test]
    fn does_not_rewrite_identifiers_starting_with_function() {
        let source = "let functional = 1";
        assert_eq!(normalize(source), "let functional = 1;");
    }

    #[test]
    fn does_not_touch_declarations_inside_strings() {
        let source = "let a = \"const x\"\nlet b = 'var'";
        assert_eq!(normalize(source), "let a = \"const x\";\nlet b = 'var';");
    }

    #[test]
    fn keeps_line_comments() {
        let source = "let a = 1 // one\n// only a comment\nlet b = 2";
        assert_eq!(
            normalize(source),
            "let a = 1; // one\n// only a comment\nlet b = 2;"
        );
    }

    #[test]
    fn does_not_treat_comment_markers_inside_strings_as_comments() {
        let source = "let a = \"http://example.com\"\nlet b = \"/* text */\"";
        assert_eq!(
            normalize(source),
            "let a = \"http://example.com\";\nlet b = \"/* text */\";"
        );
    }

    #[test]
    fn keeps_multiline_arrays_open() {
        let source = "let a = [\n  1,\n  2,\n]\nlet b = 2";
        assert_eq!(normalize(source), "let a = [\n  1,\n  2,\n];\nlet b = 2;");
    }

    #[test]
    fn keeps_blocks_open() {
        let source = "for item in items {\n  total += item.price\n}\nlet done = true";
        assert_eq!(
            normalize(source),
            "for item in items {\n  total += item.price;\n};\nlet done = true;"
        );
    }

    #[test]
    fn keeps_else_on_the_line_after_a_block() {
        let source = "if ok {\n  let a = 1;\n}\nelse {\n  let a = 2;\n}";
        assert_eq!(
            normalize(source),
            "if ok {\n  let a = 1;\n}\nelse {\n  let a = 2;\n};"
        );
    }

    #[test]
    fn keeps_method_chaining_open() {
        let source = "let x = items\n  .filter(|item| item.ok)\n  .len();\nlet y = 1";
        assert_eq!(
            normalize(source),
            "let x = items\n  .filter(|item| item.ok)\n  .len();\nlet y = 1;"
        );
    }

    #[test]
    fn preserves_blank_lines() {
        let source = "let a = 1\n\nlet b = 2";
        assert_eq!(normalize(source), "let a = 1;\n\nlet b = 2;");
    }

    #[test]
    fn handles_crlf() {
        let source = "let a = 1\r\nlet b = 2\r\n";
        assert_eq!(normalize(source), "let a = 1;\r\nlet b = 2;\r\n");
    }
}
