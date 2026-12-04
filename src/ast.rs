//! Syntax tree produced by the template parser.
//!
//! The AST is intentionally small and public. A future client-side code
//! generator can walk the same nodes without touching the parser or renderer.

/// A 1-based source location.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Span {
    /// 1-based line number.
    pub line: usize,
    /// 1-based column number, counted in Unicode scalar values.
    pub column: usize,
}

/// A Rhai expression embedded in a template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expr {
    /// Expression source, without the surrounding `{{ }}` or directive text.
    pub source: String,
    /// Location of the first character of [`Expr::source`].
    pub span: Span,
}

impl Expr {
    pub(crate) fn new(source: impl Into<String>, span: Span) -> Self {
        Self {
            source: source.into(),
            span,
        }
    }
}

/// One branch of an `@if` / `@else if` / `@else` chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    /// `None` means this is the final `@else` branch.
    pub condition: Option<Expr>,
    /// Nodes rendered when this branch is selected.
    pub body: Vec<Node>,
}

/// An event listener extracted from markup, for example
/// `<button @click="increment()">`.
///
/// The parser replaces the attribute with an internal
/// `data-rp-on-<kind>="<id>"` marker and records the handler here. The server
/// renderer strips the marker, and the client generator turns it into an
/// `addEventListener` call, so no framework attribute ever reaches the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventBinding {
    /// Stable zero-based id, unique inside one parsed [`Template`].
    pub id: usize,
    /// Event name without `@`, for example `click`.
    pub kind: String,
    /// Handler body. It runs in the browser, not in Rhai.
    pub handler: Expr,
    /// Dot-separated modifiers such as `prevent` or `once`, in source order.
    pub modifiers: Vec<String>,
}

/// A parsed template node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    /// Literal markup. It is emitted as-is.
    Text(String),

    /// `{{ expression }}` or `{{{ expression }}}`.
    Interpolation {
        /// Expression to evaluate.
        expr: Expr,
        /// When `true`, the result is not HTML-escaped (triple braces).
        raw: bool,
    },

    /// `@if` / `@else if` / `@else` chain.
    If {
        /// Branches in source order. The last branch may be the `@else`.
        branches: Vec<Branch>,
        /// Location of the opening `@if`.
        span: Span,
    },

    /// `@for item in items` loop.
    For {
        /// Loop variable name (`__rp_item` for destructuring patterns).
        item: String,
        /// Optional map/array destructuring pattern, e.g. `{ name, age }`.
        pattern: Option<Vec<String>>,
        /// Optional zero-based index variable.
        index: Option<String>,
        /// Expression producing the array to iterate.
        iterable: Expr,
        /// Loop body.
        body: Vec<Node>,
        /// Body of the optional `@empty` continuation.
        empty: Vec<Node>,
        /// Location of the opening `@for`.
        span: Span,
    },

    /// `@switch value` / `@case value` / `@default`.
    Switch {
        /// Expression evaluated once per render and compared with each case.
        subject: Expr,
        /// Branches in source order; the final `None` condition is `@default`.
        branches: Vec<Branch>,
        /// Location of the opening `@switch`.
        span: Span,
    },

    /// `@while condition` loop.
    While {
        /// Loop condition, re-evaluated before every iteration.
        condition: Expr,
        /// Loop body.
        body: Vec<Node>,
        /// Location of the opening `@while`.
        span: Span,
    },
}

/// Code extracted from a top-level `<script>` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    /// Raw script source.
    pub code: String,
    /// Location of the first character inside `<script>`.
    pub start: Span,
}

/// A fully parsed component/template.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Template {
    /// Optional top-level `<script>` block.
    pub script: Option<Script>,
    /// Markup from the `<template>` block (or the whole file when there is no
    /// `<template>` wrapper).
    pub nodes: Vec<Node>,
    /// Event handlers extracted from markup, in source order.
    pub events: Vec<EventBinding>,
    /// Optional top-level `<style>` block. Kept verbatim for the caller.
    pub style: Option<String>,
}
