//! Tag and attribute parsing for the raw markup chunks the parser produces.

use super::entities::decode_entities;
use super::{Attr, Part};

pub(super) fn starts_tag(rest: &str) -> bool {
    rest.chars().next().is_some_and(|character| {
        character.is_ascii_alphabetic() || character == '/' || character == '!'
    })
}

pub(super) fn tag_name(rest: &str) -> String {
    let mut name = String::new();
    for character in rest.trim_start().chars() {
        if character.is_ascii_alphanumeric()
            || character == '-'
            || character == '_'
            || character == ':'
        {
            name.push(character.to_ascii_lowercase());
        } else {
            break;
        }
    }
    name
}

/// Parse `name="value"` attributes from the rest of an open tag.
///
/// `exprs` holds the interpolations that were embedded in the tag as sentinel
/// placeholders; quoted values containing a sentinel become [`Attr::Dynamic`].
pub(super) fn parse_attributes(rest: &str, exprs: &[(bool, String)]) -> Vec<Attr> {
    let mut attrs = Vec::new();
    let bytes = rest.as_bytes();
    let mut position = 0;

    while position < rest.len() {
        while position < rest.len()
            && (bytes[position].is_ascii_whitespace() || bytes[position] == b'/')
        {
            position += 1;
        }
        if position >= rest.len() {
            break;
        }

        let name_start = position;
        while position < rest.len()
            && !bytes[position].is_ascii_whitespace()
            && bytes[position] != b'='
            && bytes[position] != b'/'
            && bytes[position] != b'>'
        {
            position += 1;
        }
        let name = rest[name_start..position].to_string();

        while position < rest.len() && bytes[position].is_ascii_whitespace() {
            position += 1;
        }

        let mut value = None;
        if position < rest.len() && bytes[position] == b'=' {
            position += 1;
            while position < rest.len() && bytes[position].is_ascii_whitespace() {
                position += 1;
            }
            if position < rest.len() {
                let quote = bytes[position];
                if quote == b'"' || quote == b'\'' {
                    position += 1;
                    let start = position;
                    while position < rest.len() && bytes[position] != quote {
                        position += 1;
                    }
                    value = Some(rest[start..position].to_string());
                    if position < rest.len() {
                        position += 1;
                    }
                } else {
                    let start = position;
                    while position < rest.len()
                        && !bytes[position].is_ascii_whitespace()
                        && bytes[position] != b'/'
                    {
                        position += 1;
                    }
                    value = Some(rest[start..position].to_string());
                }
            }
        }

        if let Some(kind) = name.strip_prefix("data-rp-on-") {
            if let Some(id) = value
                .as_deref()
                .and_then(|value| value.trim().parse::<usize>().ok())
            {
                attrs.push(Attr::Event {
                    kind: kind.to_string(),
                    id,
                });
                continue;
            }
        }

        if !valid_attribute_name(&name) {
            continue;
        }

        match value {
            Some(value) if value.contains('\u{e000}') => attrs.push(Attr::Dynamic {
                name,
                parts: parse_parts(&value, exprs),
            }),
            Some(value) => attrs.push(Attr::Static {
                name,
                value: Some(decode_entities(&value)),
            }),
            None => attrs.push(Attr::Static { name, value: None }),
        }
    }

    attrs
}

fn valid_attribute_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' || first == ':' => {}
        _ => return false,
    }
    chars.all(|character| {
        character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | ':' | '.')
    })
}

fn parse_parts(value: &str, exprs: &[(bool, String)]) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut literal = String::new();
    let mut position = 0;

    while position < value.len() {
        let character = value[position..]
            .chars()
            .next()
            .expect("position is inside value");

        if character == '\u{e000}' {
            let digits_start = position + character.len_utf8();
            if let Some(offset) = value[digits_start..].find('\u{e001}') {
                let digits = &value[digits_start..digits_start + offset];
                if let Ok(index) = digits.parse::<usize>() {
                    if let Some((raw, source)) = exprs.get(index) {
                        if !literal.is_empty() {
                            parts.push(Part::Text(decode_entities(&std::mem::take(
                                &mut literal,
                            ))));
                        }
                        parts.push(Part::Expr {
                            source: source.clone(),
                            raw: *raw,
                        });
                        position = digits_start + offset + '\u{e001}'.len_utf8();
                        continue;
                    }
                }
            }
        }

        literal.push(character);
        position += character.len_utf8();
    }

    if !literal.is_empty() {
        parts.push(Part::Text(decode_entities(&literal)));
    }

    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_attribute_names() {
        assert!(valid_attribute_name("data-x"));
        assert!(valid_attribute_name(":prop"));
        assert!(!valid_attribute_name("{ {x"));
        assert!(!valid_attribute_name(""));
    }
}
