//! Small helpers for embedding values in the generated script.

use serde_json::Value;

pub(crate) fn js_string_literal(text: &str) -> String {
    let json = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string());
    escape_script_breakers(&json)
}

pub(crate) fn json_for_script(value: &Value) -> String {
    let json = serde_json::to_string(value).unwrap_or_else(|_| "{}".to_string());
    escape_script_breakers(&json)
}

/// Keep `</script>` and JavaScript line separators from breaking the tag.
fn escape_script_breakers(text: &str) -> String {
    text.replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_script_breakers() {
        assert_eq!(js_string_literal("</script>"), "\"\\u003c/script>\"");
    }
}
