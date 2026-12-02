//! Removing TypeScript type syntax from a `<script>` block.
//!
//! Templates can declare their shapes next to the code that uses them:
//!
//! ```text
//! interface Product {
//!   name: string
//!   price: number
//! }
//!
//! let products: Product[] = []
//! ```
//!
//! The engine does not run TypeScript. [`strip_types`] removes the
//! declarations and annotations before Rhai compiles the script (and before
//! the client generator extracts functions), replacing them with spaces so
//! every line and column keeps its original position. The editor reads the
//! original source, so the same declaration drives completion and hover.
//!
//! Only type syntax is removed: strings, comments and everything after the
//! annotation are left untouched.

/// Replace TypeScript-only syntax with spaces, keeping line/column positions.
pub(crate) fn strip_types(source: &str) -> String {
    let mut masked = vec![false; source.len()];
    mask_declarations(source, &mut masked);
    render(source, &masked)
}

fn render(source: &str, masked: &[bool]) -> String {
    let mut output = String::with_capacity(source.len());
    for (offset, character) in source.char_indices() {
        if masked[offset] && character != '\n' && character != '\r' {
            output.push(' ');
        } else {
            output.push(character);
        }
    }
    output
}

fn mask_range(masked: &mut [bool], start: usize, end: usize) {
    let end = end.min(masked.len());
    if start < end {
        masked[start..end].fill(true);
    }
}

#[derive(Clone, Copy, Default)]
struct State {
    quote: Option<char>,
    escaped: bool,
    line_comment: bool,
    block_comment: bool,
}

/// Walk the script and blank every TypeScript declaration at a statement
/// boundary. Annotations are handled by [`mask_annotations`] afterwards.
fn mask_declarations(source: &str, masked: &mut [bool]) {
    let mut state = State::default();
    let mut position = 0;
    let mut statement_start = true;

    while position < source.len() {
        if state.line_comment {
            let character = next_char(source, position);
            position += character.len_utf8();
            if character == '\n' {
                state.line_comment = false;
            }
            continue;
        }
        if state.block_comment {
            if source[position..].starts_with("*/") {
                state.block_comment = false;
                position += 2;
            } else {
                position += next_char(source, position).len_utf8();
            }
            continue;
        }
        if let Some(active) = state.quote {
            let character = next_char(source, position);
            if state.escaped {
                state.escaped = false;
            } else if character == '\\' {
                state.escaped = true;
            } else if character == active {
                state.quote = None;
            }
            position += character.len_utf8();
            continue;
        }

        if source[position..].starts_with("//") {
            state.line_comment = true;
            position += 2;
            continue;
        }
        if source[position..].starts_with("/*") {
            state.block_comment = true;
            position += 2;
            continue;
        }

        let character = next_char(source, position);
        if character == '"' || character == '\'' || character == '`' {
            state.quote = Some(character);
            position += character.len_utf8();
            continue;
        }

        if matches!(character, '\n' | ';' | '{' | '}') {
            statement_start = true;
            position += character.len_utf8();
            continue;
        }
        if character.is_whitespace() {
            position += character.len_utf8();
            continue;
        }

        if statement_start {
            if let Some(end) = mask_type_declaration(source, position, masked) {
                position = end;
                statement_start = true;
                continue;
            }
            let end = mask_annotations(source, position, masked);
            position = end;
            statement_start = false;
            continue;
        }

        position += character.len_utf8();
    }
}

/// `interface Name { ... }`, `type Name = ...`, and `declare ...` at the start
/// of a statement. Returns the position after the declaration.
fn mask_type_declaration(source: &str, start: usize, masked: &mut [bool]) -> Option<usize> {
    let mut keyword_start = start;
    let mut keyword = start;

    if word_at(source, start, "export") {
        keyword = skip_whitespace(source, start + "export".len());
        if !(word_at(source, keyword, "interface")
            || word_at(source, keyword, "type")
            || word_at(source, keyword, "declare"))
        {
            return None;
        }
    } else if word_at(source, start, "declare") {
        // `declare const name: Type` is an ambient declaration; the next
        // declaration keyword must follow, so an ordinary identifier named
        // `declare` is not swallowed.
        let after = skip_whitespace(source, start + "declare".len());
        if !(word_at(source, after, "const")
            || word_at(source, after, "let")
            || word_at(source, after, "var")
            || word_at(source, after, "function")
            || word_at(source, after, "fn")
            || word_at(source, after, "interface")
            || word_at(source, after, "type")
            || word_at(source, after, "module"))
        {
            return None;
        }
    } else {
        keyword_start = start;
    }

    if word_at(source, keyword, "interface") {
        let open = find_open_brace(source, keyword + "interface".len())?;
        let end = matching_delimiter(source, open, '{', '}')? + 1;
        mask_range(masked, keyword_start, end);
        return Some(end);
    }

    if word_at(source, keyword, "type") {
        let mut position = skip_whitespace(source, keyword + "type".len());
        let character = char_at(source, position)?;
        if !is_identifier_start(character) {
            return None;
        }
        position = skip_identifier(source, position);
        position = skip_whitespace(source, position);
        if source.as_bytes().get(position) == Some(&b'<') {
            position = matching_delimiter(source, position, '<', '>')? + 1;
            position = skip_whitespace(source, position);
        }
        if source.as_bytes().get(position) != Some(&b'=') {
            return None;
        }
        let end = type_alias_end(source, position + 1);
        mask_range(masked, keyword_start, end);
        return Some(end);
    }

    if word_at(source, keyword, "declare") {
        let end = statement_end(source, keyword + "declare".len());
        mask_range(masked, keyword_start, end);
        return Some(end);
    }

    None
}

/// Mask `: Type` in `let name: Type = value` and in function signatures.
/// Returns the position where the caller can continue scanning.
fn mask_annotations(source: &str, start: usize, masked: &mut [bool]) -> usize {
    if let Some(end) = mask_variable_type(source, start, masked) {
        return end;
    }
    if let Some(end) = mask_function_types(source, start, masked) {
        return end;
    }
    start
}

fn mask_variable_type(source: &str, start: usize, masked: &mut [bool]) -> Option<usize> {
    let keyword_len = if word_at(source, start, "let") {
        3
    } else if word_at(source, start, "const") {
        5
    } else if word_at(source, start, "var") {
        3
    } else {
        return None;
    };

    let mut position = skip_whitespace(source, start + keyword_len);
    let character = char_at(source, position)?;
    if !is_identifier_start(character) {
        return None;
    }
    position = skip_identifier(source, position);
    position = skip_whitespace(source, position);
    if source.as_bytes().get(position) != Some(&b':') {
        return None;
    }

    let end = annotation_end(source, position + 1);
    mask_range(masked, position, end);
    Some(end)
}

fn mask_function_types(source: &str, start: usize, masked: &mut [bool]) -> Option<usize> {
    let keyword_len = if word_at(source, start, "function") {
        "function".len()
    } else if word_at(source, start, "fn") {
        "fn".len()
    } else {
        return None;
    };

    let mut position = skip_whitespace(source, start + keyword_len);
    if char_at(source, position).is_some_and(is_identifier_start) {
        position = skip_identifier(source, position);
    }
    position = skip_whitespace(source, position);
    if source.as_bytes().get(position) != Some(&b'(') {
        return None;
    }
    let close = matching_delimiter(source, position, '(', ')')?;
    mask_parameter_types(source, position + 1, close, masked);

    let mut after = skip_whitespace(source, close + 1);
    if source.as_bytes().get(after) == Some(&b':') {
        let end = return_type_end(source, after + 1);
        mask_range(masked, after, end);
        after = end;
    }
    Some(after)
}

fn mask_parameter_types(source: &str, start: usize, end: usize, masked: &mut [bool]) {
    let mut position = start;
    let mut state = State::default();
    let mut depth: i32 = 0;
    let mut angle: i32 = 0;
    let mut default_value = false;

    while position < end {
        if state.line_comment {
            let character = next_char(source, position);
            position += character.len_utf8();
            if character == '\n' {
                state.line_comment = false;
            }
            continue;
        }
        if state.block_comment {
            if source[position..].starts_with("*/") {
                state.block_comment = false;
                position += 2;
            } else {
                position += next_char(source, position).len_utf8();
            }
            continue;
        }
        if let Some(active) = state.quote {
            let character = next_char(source, position);
            if state.escaped {
                state.escaped = false;
            } else if character == '\\' {
                state.escaped = true;
            } else if character == active {
                state.quote = None;
            }
            position += character.len_utf8();
            continue;
        }

        if source[position..].starts_with("//") {
            state.line_comment = true;
            position += 2;
            continue;
        }
        if source[position..].starts_with("/*") {
            state.block_comment = true;
            position += 2;
            continue;
        }

        let character = next_char(source, position);
        if character == '"' || character == '\'' || character == '`' {
            state.quote = Some(character);
            position += character.len_utf8();
            continue;
        }

        match character {
            '<' => angle += 1,
            '>' if angle > 0 => angle -= 1,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 && angle == 0 => default_value = false,
            '=' if depth == 0 && angle == 0 && !source[position..].starts_with("=>") => {
                default_value = true;
            }
            '?' if depth == 0 && angle == 0 && !default_value => {
                // TypeScript's optional parameter marker: `name?: Type`.
                mask_range(masked, position, position + 1);
            }
            ':' if depth == 0 && angle == 0 && !default_value => {
                let annotation_start = position;
                position += 1;
                while position < end {
                    let inner = next_char(source, position);
                    if inner == '"' || inner == '\'' || inner == '`' {
                        position = skip_quoted(source, position, end);
                        continue;
                    }
                    match inner {
                        '<' => angle += 1,
                        '>' if angle > 0 => angle -= 1,
                        '(' | '[' | '{' => depth += 1,
                        ')' | ']' | '}' => depth -= 1,
                        ',' | '=' if depth == 0 && angle == 0 => break,
                        _ => {}
                    }
                    position += inner.len_utf8();
                }
                mask_range(masked, annotation_start, position);
                continue;
            }
            _ => {}
        }
        position += character.len_utf8();
    }
}

/// Start of the declaration value (or the end of the line) after a type
/// annotation.
fn annotation_end(source: &str, start: usize) -> usize {
    let mut position = start;
    let mut state = State::default();
    let mut depth: i32 = 0;
    let mut angle: i32 = 0;

    while position < source.len() {
        if state.line_comment {
            let character = next_char(source, position);
            position += character.len_utf8();
            if character == '\n' {
                state.line_comment = false;
            }
            continue;
        }
        if state.block_comment {
            if source[position..].starts_with("*/") {
                state.block_comment = false;
                position += 2;
            } else {
                position += next_char(source, position).len_utf8();
            }
            continue;
        }
        if let Some(active) = state.quote {
            let character = next_char(source, position);
            if state.escaped {
                state.escaped = false;
            } else if character == '\\' {
                state.escaped = true;
            } else if character == active {
                state.quote = None;
            }
            position += character.len_utf8();
            continue;
        }

        if source[position..].starts_with("//") {
            return position;
        }
        if source[position..].starts_with("/*") {
            state.block_comment = true;
            position += 2;
            continue;
        }

        let character = next_char(source, position);
        if character == '"' || character == '\'' || character == '`' {
            state.quote = Some(character);
            position += character.len_utf8();
            continue;
        }

        match character {
            '<' => angle += 1,
            '>' if angle > 0 => angle -= 1,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '=' if depth == 0 && angle == 0 && !source[position..].starts_with("=>") => {
                return position;
            }
            ';' | '\n' if depth == 0 && angle == 0 => return position,
            _ => {}
        }
        position += character.len_utf8();
    }

    source.len()
}

fn return_type_end(source: &str, start: usize) -> usize {
    let mut position = start;
    let mut state = State::default();
    let mut depth: i32 = 0;
    let mut angle: i32 = 0;
    let mut first_token = true;

    while position < source.len() {
        if state.line_comment {
            let character = next_char(source, position);
            position += character.len_utf8();
            if character == '\n' {
                state.line_comment = false;
            }
            continue;
        }
        if state.block_comment {
            if source[position..].starts_with("*/") {
                state.block_comment = false;
                position += 2;
            } else {
                position += next_char(source, position).len_utf8();
            }
            continue;
        }
        if let Some(active) = state.quote {
            let character = next_char(source, position);
            if state.escaped {
                state.escaped = false;
            } else if character == '\\' {
                state.escaped = true;
            } else if character == active {
                state.quote = None;
            }
            position += character.len_utf8();
            continue;
        }

        let character = next_char(source, position);
        if character == '"' || character == '\'' || character == '`' {
            state.quote = Some(character);
            position += character.len_utf8();
            continue;
        }

        match character {
            '<' => angle += 1,
            '>' if angle > 0 => angle -= 1,
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            '{' if depth == 0 && angle == 0 => {
                // A return type can itself be an object type:
                // `fn make(): { id: number } { … }`. Only the brace that opens
                // the body follows the annotation.
                if first_token {
                    if let Some(close) = matching_delimiter(source, position, '{', '}') {
                        position = close + 1;
                        first_token = false;
                        continue;
                    }
                }
                return position;
            }
            '\n' => return position,
            _ => {}
        }
        if !character.is_whitespace() {
            first_token = false;
        }
        position += character.len_utf8();
    }

    source.len()
}

fn statement_end(source: &str, start: usize) -> usize {
    let mut position = start;
    let mut depth: i32 = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    while position < source.len() {
        let character = next_char(source, position);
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
        if character == '"' || character == '\'' || character == '`' {
            quote = Some(character);
            position += character.len_utf8();
            continue;
        }
        match character {
            '{' => depth += 1,
            '}' => depth -= 1,
            ';' if depth == 0 => return position + 1,
            '\n' if depth == 0 => return position,
            _ => {}
        }
        position += character.len_utf8();
    }

    source.len()
}

/// End of a `type Name = …` initializer: a newline at bracket depth zero, or
/// a semicolon. Leading `|` / `&` on the next line continues a union.
fn type_alias_end(source: &str, start: usize) -> usize {
    let mut position = start;
    let mut state = State::default();
    let mut depth: i32 = 0;
    let mut angle: i32 = 0;
    let mut last_significant = None;

    while position < source.len() {
        if state.line_comment {
            let character = next_char(source, position);
            position += character.len_utf8();
            if character == '\n' {
                state.line_comment = false;
            }
            continue;
        }
        if state.block_comment {
            if source[position..].starts_with("*/") {
                state.block_comment = false;
                position += 2;
            } else {
                position += next_char(source, position).len_utf8();
            }
            continue;
        }
        if let Some(active) = state.quote {
            let character = next_char(source, position);
            if state.escaped {
                state.escaped = false;
            } else if character == '\\' {
                state.escaped = true;
            } else if character == active {
                state.quote = None;
            }
            last_significant = Some(character);
            position += character.len_utf8();
            continue;
        }

        if source[position..].starts_with("//") {
            state.line_comment = true;
            position += 2;
            continue;
        }
        if source[position..].starts_with("/*") {
            state.block_comment = true;
            position += 2;
            continue;
        }

        let character = next_char(source, position);
        if character == '"' || character == '\'' || character == '`' {
            state.quote = Some(character);
            last_significant = Some(character);
            position += character.len_utf8();
            continue;
        }

        match character {
            '<' => angle += 1,
            '>' if angle > 0 => angle -= 1,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ';' if depth == 0 && angle == 0 => return position + 1,
            '\n' if depth == 0 && angle == 0 => {
                let continues = matches!(last_significant, Some('|' | '&' | '=' | ',' | '<'));
                let next = first_non_space(source, position + 1);
                if !continues && !matches!(next, Some('|' | '&')) {
                    return position;
                }
            }
            _ => {}
        }
        if !character.is_whitespace() {
            last_significant = Some(character);
        }
        position += character.len_utf8();
    }

    source.len()
}

fn first_non_space(source: &str, start: usize) -> Option<char> {
    source[start..]
        .chars()
        .find(|character| !character.is_whitespace())
}

fn find_open_brace(source: &str, start: usize) -> Option<usize> {
    let mut position = start;
    while position < source.len() {
        let character = next_char(source, position);
        if character == '\n' {
            return None;
        }
        if source[position..].starts_with("//") {
            return None;
        }
        if source[position..].starts_with("/*") {
            position += 2;
            while position < source.len() && !source[position..].starts_with("*/") {
                position += next_char(source, position).len_utf8();
            }
            position += 2;
            continue;
        }
        if character == '"' || character == '\'' || character == '`' {
            position = skip_quoted(source, position, source.len());
            continue;
        }
        if character == '{' {
            return Some(position);
        }
        position += character.len_utf8();
    }
    None
}

fn matching_delimiter(source: &str, open_at: usize, open: char, close: char) -> Option<usize> {
    let mut position = open_at;
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut line_comment = false;
    let mut block_comment = false;

    while position < source.len() {
        let character = next_char(source, position);

        if line_comment {
            position += character.len_utf8();
            if character == '\n' {
                line_comment = false;
            }
            continue;
        }
        if block_comment {
            if source[position..].starts_with("*/") {
                block_comment = false;
                position += 2;
            } else {
                position += character.len_utf8();
            }
            continue;
        }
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

        if character == open {
            depth += 1;
        } else if character == close {
            depth -= 1;
            if depth == 0 {
                return Some(position);
            }
        }
        position += character.len_utf8();
    }

    None
}

fn skip_quoted(source: &str, start: usize, end: usize) -> usize {
    let quote = next_char(source, start);
    let mut position = start + quote.len_utf8();
    let mut escaped = false;

    while position < end {
        let character = next_char(source, position);
        position += character.len_utf8();
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == quote {
            break;
        }
    }

    position
}

fn skip_whitespace(source: &str, mut position: usize) -> usize {
    while position < source.len() {
        let character = next_char(source, position);
        if !character.is_whitespace() {
            break;
        }
        position += character.len_utf8();
    }
    position
}

fn skip_identifier(source: &str, mut position: usize) -> usize {
    while position < source.len() {
        let character = next_char(source, position);
        if !is_identifier_continue(character) {
            break;
        }
        position += character.len_utf8();
    }
    position
}

fn next_char(source: &str, position: usize) -> char {
    source[position..]
        .chars()
        .next()
        .expect("position is inside source")
}

fn char_at(source: &str, position: usize) -> Option<char> {
    source.get(position..)?.chars().next()
}

fn word_at(source: &str, position: usize, word: &str) -> bool {
    if !source[position..].starts_with(word) {
        return false;
    }
    let before = source[..position].chars().next_back();
    let after = source[position + word.len()..].chars().next();
    before.map_or(true, |character| !is_identifier_continue(character))
        && after.map_or(true, |character| !is_identifier_continue(character))
}

fn is_identifier_start(character: char) -> bool {
    character.is_ascii_alphabetic() || character == '_' || character == '$'
}

fn is_identifier_continue(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_' || character == '$'
}

#[cfg(test)]
mod tests {
    use super::strip_types;

    #[test]
    fn removes_interfaces_and_keeps_offsets() {
        let source = "interface Product {\n  name: string\n}\nlet products = []";
        let stripped = strip_types(source);
        assert_eq!(stripped.len(), source.len());
        assert!(!stripped.contains("interface"));
        assert!(!stripped.contains("name: string"));
        assert!(stripped.trim_end().ends_with("let products = []"));
        assert_eq!(stripped.lines().count(), source.lines().count());

        let typed = "interface P {\n  id: number\n}\nlet p: P = 1\nlet q = p.id";
        let stripped = strip_types(typed);
        assert!(stripped.contains("let q = p.id"));
        assert!(!stripped.contains("id: number"));
    }

    #[test]
    fn removes_type_aliases() {
        let source = "type Product = {\n  name: string\n}\nlet products = []";
        let stripped = strip_types(source);
        assert!(!stripped.contains("Product"));
        assert!(stripped.contains("let products = []"));
    }

    #[test]
    fn removes_variable_annotations() {
        let source = "let products: Product[] = []\nlet name: string = 'x'";
        let stripped = strip_types(source);
        assert_eq!(stripped.len(), source.len());
        assert!(!stripped.contains(':'));
        assert!(stripped.contains("let products"));
        assert!(stripped.contains("= []"));
        assert!(stripped.contains("let name"));
        assert!(stripped.contains("= 'x'"));
    }

    #[test]
    fn removes_function_annotations() {
        let source = "fn total(items: Product[]): number {\n  0\n}";
        let stripped = strip_types(source);
        assert_eq!(stripped.len(), source.len());
        assert!(!stripped.contains(':'));
        assert!(stripped.starts_with("fn total(items"));
        assert!(stripped.contains("{\n  0\n}"));
    }

    #[test]
    fn removes_object_return_types() {
        let source = "fn make(): { id: number } {\n  #{id: 1}\n}";
        let stripped = strip_types(source);
        assert!(!stripped.contains("id: number"));
        assert!(stripped.starts_with("fn make()"));
        assert!(stripped.contains("#{id: 1}"));
    }

    #[test]
    fn removes_exported_declarations() {
        let source = "export interface P { id: number }\nexport type Q = P | null\nlet p: P = 1";
        let stripped = strip_types(source);
        assert!(!stripped.contains("interface"));
        assert!(!stripped.contains("type Q"));
        assert!(stripped.contains("let p"));
    }

    #[test]
    fn removes_optional_parameter_markers_and_keeps_defaults() {
        let source = "fn greet(name?: string, loud: bool = false) { name }";
        let stripped = strip_types(source);
        assert!(!stripped.contains("name?"));
        assert!(!stripped.contains("string"));
        assert!(!stripped.contains("bool"));
        assert!(stripped.contains("= false"));
    }

    #[test]
    fn incomplete_declarations_do_not_panic() {
        for source in [
            "let",
            "let ",
            "const ",
            "fn",
            "function ",
            "type",
            "type ",
            "interface",
        ] {
            let _ = strip_types(source);
        }
    }

    #[test]
    fn leaves_strings_and_comments_alone() {
        let source =
            "let text = 'let x: Product = 1'\n// let y: Product = 2\nlet z = \"type X = Y\"";
        assert_eq!(strip_types(source), source);
    }

    #[test]
    fn keeps_normal_rhai_type_annotations_compilable() {
        let source = "let count: i64 = 1";
        let stripped = strip_types(source);
        assert_eq!(stripped.len(), source.len());
        assert!(!stripped.contains(':'));
        assert!(stripped.starts_with("let count"));
        assert!(stripped.trim_end().ends_with("= 1"));
    }
}
