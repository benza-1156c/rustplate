//! Server-side cleanup for event attributes.
//!
//! The parser marks event handlers with internal `data-rp-on-*` attributes so
//! the client generator can find them. Those markers must never reach the
//! browser: the client creates elements with `createElement` and attaches
//! listeners directly.

use std::borrow::Cow;

/// Remove `data-rp-on-*="id"` attributes from markup.
pub(crate) fn strip_event_attributes(text: &str) -> Cow<'_, str> {
    if !text.contains("data-rp-on-") {
        return Cow::Borrowed(text);
    }

    let mut output = String::with_capacity(text.len());
    let mut position = 0;

    while let Some(offset) = text[position..].find('<') {
        let start = position + offset;
        output.push_str(&text[position..start]);

        if text[start..].starts_with("<!--") {
            let Some(close) = text[start + 4..].find("-->") else {
                output.push_str(&text[start..]);
                return Cow::Owned(output);
            };
            let end = start + 4 + close + 3;
            output.push_str(&text[start..end]);
            position = end;
            continue;
        }

        let mut cursor = start + 1;
        let mut quote: Option<char> = None;
        let mut end = None;

        while cursor < text.len() {
            let character = text[cursor..]
                .chars()
                .next()
                .expect("cursor is inside text");

            if let Some(active_quote) = quote {
                if character == active_quote {
                    quote = None;
                }
            } else if character == '"' || character == '\'' {
                quote = Some(character);
            } else if character == '>' {
                end = Some(cursor);
                break;
            }
            cursor += character.len_utf8();
        }

        let Some(end) = end else {
            output.push_str(&text[start..]);
            return Cow::Owned(output);
        };

        output.push('<');
        output.push_str(&strip_in_tag(&text[start + 1..end]));
        output.push('>');
        position = end + 1;
    }

    output.push_str(&text[position..]);
    Cow::Owned(output)
}

fn strip_in_tag(tag: &str) -> Cow<'_, str> {
    const PREFIX: &str = "data-rp-on-";

    if !tag.contains(PREFIX) {
        return Cow::Borrowed(tag);
    }

    let mut output = String::with_capacity(tag.len());
    let mut position = 0;

    while let Some(offset) = tag[position..].find(PREFIX) {
        let attribute = position + offset;
        let mut attribute_start = attribute;
        while attribute_start > position
            && tag.as_bytes()[attribute_start - 1].is_ascii_whitespace()
        {
            attribute_start -= 1;
        }
        output.push_str(&tag[position..attribute_start]);

        let rest = &tag[attribute..];
        let Some(equals) = rest.find('=') else {
            output.push_str(rest);
            return Cow::Owned(output);
        };
        let after_equals = &rest[equals + 1..];
        let value_offset = rest.len() - after_equals.len();
        let trimmed = after_equals.trim_start();
        let Some(quote) = trimmed.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            output.push_str(rest);
            return Cow::Owned(output);
        };
        let value_start = value_offset + (after_equals.len() - trimmed.len()) + 1;
        let Some(close) = rest[value_start..].find(quote) else {
            output.push_str(rest);
            return Cow::Owned(output);
        };

        position = attribute + value_start + close + 1;
    }

    output.push_str(&tag[position..]);
    Cow::Owned(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_event_attributes_from_tags() {
        let text = r#"<button class="x" data-rp-on-click="0">A</button>"#;
        assert_eq!(
            strip_event_attributes(text),
            Cow::Borrowed(r#"<button class="x">A</button>"#)
        );
    }

    #[test]
    fn handles_self_closing_tags() {
        let text = r#"<input data-rp-on-input="2" />"#;
        assert_eq!(strip_event_attributes(text), Cow::Borrowed("<input />"));
    }

    #[test]
    fn leaves_comments_and_text_alone() {
        let text = r#"<!-- data-rp-on-click="0" --> data-rp-on-click="0""#;
        assert_eq!(strip_event_attributes(text), text);
    }
}
