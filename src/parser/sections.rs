//! `<script>` / `<template>` / `<style>` extraction and span lookup.

use crate::ast::{Script, Span};
use crate::error::ParseError;

const SECTION_TAGS: [(&str, Section); 3] = [
    ("script", Section::Script),
    ("template", Section::Template),
    ("style", Section::Style),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Script,
    Template,
    Style,
}

impl Section {
    fn name(self) -> &'static str {
        match self {
            Self::Script => "script",
            Self::Template => "template",
            Self::Style => "style",
        }
    }

    fn close(self) -> &'static str {
        match self {
            Self::Script => "</script>",
            Self::Template => "</template>",
            Self::Style => "</style>",
        }
    }
}

/// Find the next section tag. Attributes are allowed and ignored, so
/// `<script setup>`, `<style scoped>`, etc. work like in Vue/Svelte files.
fn find_section_open(source: &str, from: usize) -> Option<(usize, Section)> {
    let mut position = from;

    while let Some(offset) = source[position..].find('<') {
        let tag_start = position + offset;
        let rest = &source[tag_start + 1..];

        for (name, section) in SECTION_TAGS {
            let Some(after) = rest.strip_prefix(name) else {
                continue;
            };
            let boundary = after
                .chars()
                .next()
                .is_some_and(|character| character == '>' || character.is_whitespace());
            if boundary {
                return Some((tag_start, section));
            }
        }

        position = tag_start + 1;
    }

    None
}

/// Maps byte offsets to 1-based line/column pairs.
pub(crate) struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    pub(crate) fn new(source: &str) -> Self {
        let mut starts = vec![0];
        for (offset, byte) in source.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(offset + 1);
            }
        }
        Self { starts }
    }

    pub(crate) fn span(&self, source: &str, offset: usize) -> Span {
        let offset = offset.min(source.len());
        let line_index = self
            .starts
            .partition_point(|start| *start <= offset)
            .saturating_sub(1);
        let line_start = self.starts[line_index];
        let column = source[line_start..offset].chars().count() + 1;
        Span {
            line: line_index + 1,
            column,
        }
    }
}

/// Byte ranges of the extracted blocks.
pub(crate) struct Extracted {
    pub(crate) script: Option<Script>,
    pub(crate) style: Option<String>,
    pub(crate) body: (usize, usize),
}

pub(crate) fn extract_sections(
    source: &str,
    lines: &LineIndex,
) -> Result<Extracted, ParseError> {
    let mut position = 0;
    let mut outside = Vec::new();
    let mut script: Option<(usize, usize)> = None;
    let mut template: Option<(usize, usize)> = None;
    let mut style: Option<(usize, usize)> = None;

    while let Some((tag_start, section)) = find_section_open(source, position) {
        let Some(relative_gt) = source[tag_start..].find('>') else {
            return Err(ParseError::new(
                format!("missing `>` after `<{}`", section.name()),
                Some(lines.span(source, tag_start)),
            ));
        };
        let content_start = tag_start + relative_gt + 1;
        let close = section.close();
        let Some(relative_close) = source[content_start..].find(close) else {
            return Err(ParseError::new(
                format!("missing `{close}` for `<{}>`", section.name()),
                Some(lines.span(source, tag_start)),
            ));
        };
        let content_end = content_start + relative_close;
        let tag_end = content_end + close.len();
        outside.push((position, tag_start));

        let span = lines.span(source, tag_start);
        match section {
            Section::Script => set_once(&mut script, (content_start, content_end), "script", span)?,
            Section::Template => set_once(
                &mut template,
                (content_start, content_end),
                "template",
                span,
            )?,
            Section::Style => set_once(&mut style, (content_start, content_end), "style", span)?,
        }

        position = tag_end;
    }
    outside.push((position, source.len()));

    let has_sections = script.is_some() || template.is_some() || style.is_some();
    let body = if let Some(range) = template {
        check_outside(source, lines, &outside, "content outside <template>")?;
        range
    } else if has_sections {
        check_outside(
            source,
            lines,
            &outside,
            "markup must be inside <template> when using <script> or <style>",
        )?;
        (0, 0)
    } else {
        (0, source.len())
    };

    Ok(Extracted {
        script: script.map(|(start, end)| Script {
            code: source[start..end].to_string(),
            start: lines.span(source, start),
        }),
        style: style.map(|(start, end)| source[start..end].to_string()),
        body,
    })
}

fn set_once(
    slot: &mut Option<(usize, usize)>,
    value: (usize, usize),
    name: &str,
    span: Span,
) -> Result<(), ParseError> {
    if slot.is_some() {
        return Err(ParseError::new(
            format!("duplicate <{name}> block"),
            Some(span),
        ));
    }
    *slot = Some(value);
    Ok(())
}

fn check_outside(
    source: &str,
    lines: &LineIndex,
    ranges: &[(usize, usize)],
    message: &str,
) -> Result<(), ParseError> {
    for &(start, end) in ranges {
        if let Some((offset, _)) = source[start..end]
            .char_indices()
            .find(|(_, character)| !character.is_whitespace())
        {
            return Err(ParseError::new(
                message,
                Some(lines.span(source, start + offset)),
            ));
        }
    }
    Ok(())
}
