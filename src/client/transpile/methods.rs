//! Rhai method names that differ from JavaScript, and template expressions.

use super::is_ident_char;

/// Normalize a template expression for JavaScript.
pub(crate) fn js_expr(source: &str) -> String {
    let trimmed = source.trim();
    if trimmed == "()" {
        return "undefined".to_string();
    }
    rewrite_methods(trimmed)
}

/// Translate the small set of Rhai method names that differ from JavaScript.
pub(crate) fn rewrite_methods(source: &str) -> String {
    let mut output = String::with_capacity(source.len());
    let mut position = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut block_comment = false;

    while position < source.len() {
        let character = source[position..]
            .chars()
            .next()
            .expect("position is inside source");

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
            output.push_str(&source[position..]);
            break;
        }
        if source[position..].starts_with("/*") {
            output.push_str("/*");
            position += 2;
            block_comment = true;
            continue;
        }

        if character == '"' || character == '\'' || character == '`' {
            quote = Some(character);
            output.push(character);
            position += character.len_utf8();
            continue;
        }

        if character == '.' {
            let rest = &source[position..];
            if let Some(after) = rest.strip_prefix(".to_string") {
                let boundary = after
                    .chars()
                    .next()
                    .map_or(true, |next| !is_ident_char(next));
                if boundary {
                    output.push_str(".toString");
                    position += ".to_string".len();
                    continue;
                }
            }
            if rest.starts_with(".len()") {
                output.push_str(".length");
                position += ".len()".len();
                continue;
            }
        }

        output.push(character);
        position += character.len_utf8();
    }

    output
}

/// Does `source` reference the identifier `name`?
///
/// Property access (`.name`) also counts, which can only cause an extra
/// rebuild, never a stale one.
pub(crate) fn expr_uses_identifier(source: &str, name: &str) -> bool {
    let bytes = source.as_bytes();
    let mut position = 0;
    let mut quote: Option<u8> = None;
    let mut escaped = false;

    while position < bytes.len() {
        let byte = bytes[position];

        if let Some(active) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == active {
                quote = None;
            }
            position += 1;
            continue;
        }

        match byte {
            b'"' | b'\'' | b'`' => {
                quote = Some(byte);
                position += 1;
            }
            b'/' if bytes.get(position + 1) == Some(&b'/') => {
                while position < bytes.len() && bytes[position] != b'\n' {
                    position += 1;
                }
            }
            byte if byte.is_ascii_alphabetic() || byte == b'_' => {
                let start = position;
                while position < bytes.len()
                    && (bytes[position].is_ascii_alphanumeric() || bytes[position] == b'_')
                {
                    position += 1;
                }
                if &source[start..position] == name {
                    return true;
                }
            }
            _ => position += 1,
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_rhai_methods() {
        assert_eq!(rewrite_methods("price.to_string()"), "price.toString()");
        assert_eq!(rewrite_methods("items.len()"), "items.length");
        assert_eq!(
            rewrite_methods("\"a.to_string()\" + x.to_string()"),
            "\"a.to_string()\" + x.toString()"
        );
    }

    #[test]
    fn finds_identifiers_outside_strings() {
        assert!(expr_uses_identifier("items[i].name", "i"));
        assert!(expr_uses_identifier("price + total", "total"));
        assert!(!expr_uses_identifier("\"total\" + item", "total"));
        // Property access counts as a use: it can only cause an extra rebuild.
        assert!(expr_uses_identifier("item.index", "index"));
    }
}
