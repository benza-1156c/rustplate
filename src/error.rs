//! Error types with source locations.

use crate::ast::{Expr, Span};
use rhai::Dynamic;
use std::fmt;

/// An error found while parsing a template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    message: String,
    span: Option<Span>,
}

impl ParseError {
    pub(crate) fn new(message: impl Into<String>, span: Option<Span>) -> Self {
        Self {
            message: message.into(),
            span,
        }
    }

    /// Human-readable description without the location suffix.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Location in the original template, when known.
    pub fn span(&self) -> Option<Span> {
        self.span
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.span {
            Some(span) => write!(
                f,
                "{} (line {}, column {})",
                self.message, span.line, span.column
            ),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for ParseError {}

/// An error found while evaluating a template or its script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderError {
    message: String,
    span: Option<Span>,
    expression: Option<String>,
}

impl RenderError {
    pub(crate) fn data(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            span: None,
            expression: None,
        }
    }

    pub(crate) fn expression_error(expr: &Expr, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            span: Some(expr.span),
            expression: Some(expr.source.clone()),
        }
    }

    pub(crate) fn script(message: impl Into<String>, span: Span) -> Self {
        Self {
            message: message.into(),
            span: Some(span),
            expression: None,
        }
    }

    pub(crate) fn not_iterable(expr: &Expr, value: &Dynamic) -> Self {
        Self::expression_error(
            expr,
            format!("expected an array (or null), got `{}`", value.type_name()),
        )
    }

    /// Human-readable description without the location suffix.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Location in the original template, when known.
    pub fn span(&self) -> Option<Span> {
        self.span
    }

    /// Expression that failed, when the error came from a template expression.
    pub fn expression(&self) -> Option<&str> {
        self.expression.as_deref()
    }
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.expression, self.span) {
            (Some(expr), Some(span)) => write!(
                f,
                "error in `{}` at line {}, column {}: {}",
                expr, span.line, span.column, self.message
            ),
            (None, Some(span)) => write!(
                f,
                "{} (line {}, column {})",
                self.message, span.line, span.column
            ),
            _ => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for RenderError {}

/// Combined parse/render error returned by the one-shot [`crate::render`] helper.
#[derive(Debug, thiserror::Error)]
pub enum TemplateError {
    /// The template could not be parsed.
    #[error(transparent)]
    Parse(#[from] ParseError),
    /// The template could not be rendered.
    #[error(transparent)]
    Render(#[from] RenderError),
}

impl TemplateError {
    /// Human-readable description without the location suffix.
    pub fn message(&self) -> &str {
        match self {
            Self::Parse(error) => error.message(),
            Self::Render(error) => error.message(),
        }
    }

    /// Location in the original template, when known.
    pub fn span(&self) -> Option<Span> {
        match self {
            Self::Parse(error) => error.span(),
            Self::Render(error) => error.span(),
        }
    }
}
