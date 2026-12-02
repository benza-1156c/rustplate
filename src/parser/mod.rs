//! Hand-written parser for the small, line-oriented template language.
//!
//! A hand-written scanner is used instead of a PEG grammar because directives
//! are line-based. That makes `@else`/`@end`/`@for` handling and "only at the
//! start of a line" rules explicit, and gives errors with exact line/column
//! locations.
//!
//! The work is split by concern:
//!
//! - [`sections`] finds the `<script>` / `<template>` / `<style>` blocks,
//! - [`body`] scans the template body into [`crate::ast::Node`]s,
//! - [`directives`] is the registry of `@keyword … @end` blocks (one file per
//!   syntax) plus the `@end` / `@else` dispatch, where
//!   [`directives::if_chain`] is `@if` and [`directives::for_loop`] is `@for`,
//! - [`interpolation`] handles `{{ }}` and `{{{ }}}`,
//! - [`events`] rewrites `@click="..."` into an internal marker.

mod body;
mod directives;
mod events;
mod interpolation;
mod sections;

use crate::ast::Template;
use crate::error::ParseError;

pub(crate) fn parse(source: &str) -> Result<Template, ParseError> {
    let lines = sections::LineIndex::new(source);
    let extracted = sections::extract_sections(source, &lines)?;
    let body = body::BodyParser::new(source, &lines, extracted.body.0, extracted.body.1);
    let mut nodes = body.parse()?;

    // Event attributes live inside otherwise-literal markup, so they are
    // extracted after the body is parsed. The marker is stripped for SSR and
    // turned into `addEventListener` by the client generator.
    let events = events::extract_events(&mut nodes);

    Ok(Template {
        script: extracted.script,
        nodes,
        events,
        style: extracted.style,
    })
}
