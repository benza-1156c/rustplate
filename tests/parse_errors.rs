use rustplate::{ParseError, Template};

fn parse_error(source: &str) -> ParseError {
    Template::parse(source).unwrap_err()
}

#[test]
fn unclosed_if_is_reported() {
    let error = parse_error("<template>@if true\nhello</template>");
    assert!(error.message().contains("unclosed `@if`"), "{error}");
    assert!(error.span().is_some());
}

#[test]
fn unclosed_for_is_reported() {
    let error = parse_error("<template>@for item in items\nhello</template>");
    assert!(error.message().contains("unclosed `@for`"), "{error}");
}

#[test]
fn unexpected_end_is_reported() {
    let error = parse_error("<template>@end</template>");
    assert!(error.message().contains("without an open block"), "{error}");
}

#[test]
fn unexpected_else_is_reported() {
    let error = parse_error("<template>@else</template>");
    assert!(
        error.message().contains("without a matching `@if`"),
        "{error}"
    );
}

#[test]
fn duplicate_else_is_reported() {
    let error = parse_error("<template>@if true\n@else\n@else\n@end</template>");
    assert!(error.message().contains("duplicate `@else`"), "{error}");
}

#[test]
fn unknown_directive_is_reported() {
    let error = parse_error("<template>@nope</template>");
    assert!(
        error.message().contains("unknown directive `@nope`"),
        "{error}"
    );
}

#[test]
fn missing_if_condition_is_reported() {
    let error = parse_error("<template>@if\nx\n@end</template>");
    assert!(error.message().contains("requires a condition"), "{error}");
}

#[test]
fn malformed_for_is_reported() {
    let error = parse_error("<template>@for item items\nx\n@end</template>");
    assert!(error.message().contains("expected `in`"), "{error}");

    let error = parse_error("<template>@for 1item in items\nx\n@end</template>");
    assert!(error.message().contains("invalid loop variable"), "{error}");

    let error = parse_error("<template>@for (item, i, j) in items\nx\n@end</template>");
    assert!(error.message().contains("(item, index)"), "{error}");

    let error = parse_error("<template>@for {name in items\nx\n@end</template>");
    assert!(error.message().contains("missing `}`"), "{error}");

    let error = parse_error("<template>@for {name, name} in items\nx\n@end</template>");
    assert!(
        error.message().contains("duplicate pattern field"),
        "{error}"
    );

    let error = parse_error("<template>@for {} in items\nx\n@end</template>");
    assert!(error.message().contains("at least one field"), "{error}");

    let error = parse_error("<template>@for ({ name }) in items\nx\n@end</template>");
    assert!(error.message().contains("(item, index)"), "{error}");
}

#[test]
fn unclosed_interpolation_is_reported() {
    let error = parse_error("<template>{{ name</template>");
    assert!(
        error.message().contains("unclosed interpolation"),
        "{error}"
    );
}

#[test]
fn empty_interpolation_is_reported() {
    let error = parse_error("<template>{{   }}</template>");
    assert!(error.message().contains("empty interpolation"), "{error}");
}

#[test]
fn duplicate_template_blocks_are_reported() {
    let error = parse_error("<template>a</template><template>b</template>");
    assert!(error.message().contains("duplicate <template>"), "{error}");
}

#[test]
fn markup_outside_template_is_reported() {
    let error = parse_error("hello<template>world</template>");
    assert!(
        error.message().contains("content outside <template>"),
        "{error}"
    );
}

#[test]
fn missing_closing_tag_is_reported() {
    let error = parse_error("<template>hello");
    assert!(error.message().contains("missing `</template>`"), "{error}");
}

#[test]
fn for_inside_else_is_allowed_but_else_inside_for_is_not() {
    let source = "<template>@for item in items\n@else\n@end</template>";
    let error = parse_error(source);
    assert!(
        error.message().contains("without a matching `@if`"),
        "{error}"
    );
}

#[test]
fn else_if_after_else_is_rejected() {
    let error = parse_error("<template>@if false\na\n@else\nb\n@else if true\nc\n@end</template>");
    assert!(error.message().contains("duplicate `@else`"), "{error}");
}
