//! Conversions between JSON, Rhai values, and rendered text.

use rhai::{Array, Dynamic, ImmutableString, Map};
use serde_json::{Map as JsonMap, Value};

pub(crate) fn json_to_dynamic(value: &Value) -> Dynamic {
    match value {
        Value::Null => Dynamic::UNIT,
        Value::Bool(boolean) => Dynamic::from(*boolean),
        Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                Dynamic::from(integer)
            } else if let Some(float) = number.as_f64() {
                Dynamic::from(float)
            } else {
                Dynamic::UNIT
            }
        }
        Value::String(string) => Dynamic::from(string.clone()),
        Value::Array(array) => {
            let values: Array = array.iter().map(json_to_dynamic).collect();
            Dynamic::from(values)
        }
        Value::Object(object) => {
            let mut map = Map::new();
            for (key, value) in object {
                map.insert(key.clone().into(), json_to_dynamic(value));
            }
            Dynamic::from(map)
        }
    }
}

pub(crate) fn dynamic_to_json(value: &Dynamic) -> Value {
    if value.is_unit() {
        return Value::Null;
    }
    if let Some(boolean) = value.clone().try_cast::<bool>() {
        return Value::Bool(boolean);
    }
    if let Some(integer) = value.clone().try_cast::<i64>() {
        return Value::from(integer);
    }
    if let Some(float) = value.clone().try_cast::<f64>() {
        return Value::from(float);
    }
    if let Some(text) = value.clone().try_cast::<ImmutableString>() {
        return Value::String(text.to_string());
    }
    if let Some(character) = value.clone().try_cast::<char>() {
        return Value::String(character.to_string());
    }
    if let Some(array) = value.clone().try_cast::<Array>() {
        return Value::Array(array.iter().map(dynamic_to_json).collect());
    }
    if let Some(map) = value.clone().try_cast::<Map>() {
        let mut object = JsonMap::new();
        for (key, value) in map.iter() {
            object.insert(key.to_string(), dynamic_to_json(value));
        }
        return Value::Object(object);
    }

    Value::String(value.to_string())
}

/// Plain-text rendering used by `{{ ... }}` and `{{{ ... }}}`.
pub(crate) fn dynamic_to_string(value: &Dynamic) -> String {
    if value.is_unit() {
        return String::new();
    }
    if let Some(boolean) = value.clone().try_cast::<bool>() {
        return boolean.to_string();
    }
    if let Some(integer) = value.clone().try_cast::<i64>() {
        return integer.to_string();
    }
    if let Some(float) = value.clone().try_cast::<f64>() {
        return float.to_string();
    }
    if let Some(text) = value.clone().try_cast::<ImmutableString>() {
        return text.to_string();
    }
    if let Some(character) = value.clone().try_cast::<char>() {
        return character.to_string();
    }

    // Arrays/maps are rendered as JSON rather than Rust debug output. This is
    // predictable and useful when a template accidentally interpolates a whole
    // object.
    serde_json::to_string(&dynamic_to_json(value)).unwrap_or_else(|_| value.to_string())
}

/// Template truthiness.
///
/// `null`, `false`, zero, empty strings, empty arrays, and empty maps are false.
/// Everything else is true. This deliberately follows template-engine
/// conventions (an empty list is falsy) rather than JavaScript's `[] === true`.
pub(crate) fn is_truthy(value: &Dynamic) -> bool {
    if value.is_unit() {
        return false;
    }
    if let Some(boolean) = value.clone().try_cast::<bool>() {
        return boolean;
    }
    if let Some(integer) = value.clone().try_cast::<i64>() {
        return integer != 0;
    }
    if let Some(float) = value.clone().try_cast::<f64>() {
        return float != 0.0 && !float.is_nan();
    }
    if let Some(text) = value.clone().try_cast::<ImmutableString>() {
        return !text.is_empty();
    }
    if let Some(array) = value.clone().try_cast::<Array>() {
        return !array.is_empty();
    }
    if let Some(map) = value.clone().try_cast::<Map>() {
        return !map.is_empty();
    }
    true
}

/// Escape text for HTML, copying runs of ordinary characters in one go.
///
/// Only five ASCII bytes are special, so the loop jumps between them with
/// `memchr`-style scans instead of pushing one `char` at a time. UTF-8 is
/// safe: every special character is ASCII and never appears inside a
/// multi-byte sequence.
pub(crate) fn escape_html_into(text: &str, output: &mut String) {
    let bytes = text.as_bytes();
    let mut copied = 0;
    let mut index = 0;
    while index < bytes.len() {
        let escape = match bytes[index] {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#39;",
            _ => {
                index += 1;
                continue;
            }
        };
        output.push_str(&text[copied..index]);
        output.push_str(escape);
        index += 1;
        copied = index;
    }
    output.push_str(&text[copied..]);
}

pub(crate) fn is_valid_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}
