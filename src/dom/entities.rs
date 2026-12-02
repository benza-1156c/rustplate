//! HTML entity decoding for static attribute values.
//!
//! `createElement` + `setAttribute` bypass the HTML parser, so the entity
//! decoding a browser would normally do has to happen here.

/// Decode the HTML entities a browser would decode when parsing markup.
pub(super) fn decode_entities(value: &str) -> String {
    if !value.contains('&') {
        return value.to_string();
    }

    let mut output = String::with_capacity(value.len());
    let mut position = 0;

    while let Some(offset) = value[position..].find('&') {
        let ampersand = position + offset;
        output.push_str(&value[position..ampersand]);

        let rest = &value[ampersand..];
        let decoded = rest
            .find(';')
            .and_then(|end| decode_entity(&rest[1..end]).map(|character| (character, end)));

        match decoded {
            Some((character, end)) => {
                output.push(character);
                position = ampersand + end + 1;
            }
            None => {
                output.push('&');
                position = ampersand + 1;
            }
        }
    }

    output.push_str(&value[position..]);
    output
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{a0}'),
        _ => {
            if let Some(hex) = entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
            {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(decimal) = entity.strip_prefix('#') {
                decimal.parse::<u32>().ok().and_then(char::from_u32)
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_named_and_numeric_entities() {
        assert_eq!(decode_entities("a &amp; b &quot;c&quot;"), "a & b \"c\"");
        assert_eq!(decode_entities("&#65;&#x42; &unknown;"), "AB &unknown;");
    }
}
