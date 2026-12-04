//! Client-side JavaScript generation, Solid-style.
//!
//! The generator walks the public AST, turns markup into a DOM tree
//! ([`crate::dom`]), and emits a program that:
//!
//! - creates elements itself with `document.createElement` / `createTextNode`,
//! - keeps every dynamic node in a closure variable (`_el0`, `_tx1`, ...),
//! - updates `nodeValue` and attributes in place (no virtual DOM, no
//!   `innerHTML` re-rendering),
//! - attaches listeners with `addEventListener`, capturing loop values in the
//!   closure instead of serialising a `data-*` context,
//! - rebuilds only the `@if` branch or `@for` item that actually changed.
//!
//! Each dynamic binding is an effect. Effects record which state keys they read
//! (signals), so a state change re-runs only the bindings that depend on it
//! instead of walking the whole tree.
//!
//! The server markup carries no framework attributes at all. The generated
//! script finds its host as the element right before `document.currentScript`
//! (the wrapper emitted by [`Hydrated::html`]), empties it, and mounts the DOM
//! it built.

mod codegen;
mod emit;
mod js;
mod transpile;

use crate::ast::Template;
use crate::error::RenderError;
use serde_json::Value;

/// The client runtime (`runtime.js`) as a standalone classic script.
///
/// [`Hydrated::js`] already embeds it. Serve this constant once from your
/// server (for example at `/rustplate-runtime.js`) and emit pages with
/// [`Hydrated::page_with_runtime`], so the browser downloads and caches one
/// copy for the whole site instead of re-reading it on every page.
///
/// It is a classic script: its top-level `var`/`function` declarations become
/// globals, which is what the program half of [`Hydrated::js`] reads.
pub const RUNTIME_JS: &str = include_str!("runtime.js");

/// Server-rendered markup plus the JavaScript needed to take over in the
/// browser.
///
/// `html` is the server output wrapped in a plain `<div>` with no attributes.
/// `js` is a classic (non-module) script: the generated runtime uses `with`
/// for state resolution, which modules and strict mode forbid. Use
/// [`Hydrated::page`] for a complete HTML document.
#[derive(Debug, Clone, PartialEq)]
pub struct Hydrated {
    /// Server-rendered body, wrapped in a plain host element.
    pub html: String,
    /// Standalone client script: [`RUNTIME_JS`] followed by
    /// [`Hydrated::program`].
    pub js: String,
    /// This page's generated program, without the runtime.
    ///
    /// Load [`RUNTIME_JS`] first (it only defines the helpers, once per site)
    /// and this is the only JavaScript left to download per page.
    pub program: String,
    /// Snapshot of the script state after SSR. This is also embedded in `js`
    /// and `program`.
    pub state: Value,
}

impl Hydrated {
    /// Wrap the generated runtime in a `<script>` tag.
    pub fn script_tag(&self) -> String {
        format!("<script>{}</script>", self.js)
    }

    /// Build a complete HTML document with the runtime inlined.
    ///
    /// The script is a classic script: the generated runtime uses `with` for
    /// scope resolution, which module/strict-mode scripts forbid. It is placed
    /// directly after the host element so the runtime can find the host
    /// without a marker attribute.
    pub fn page(&self) -> String {
        self.document(self.script_tag())
    }

    /// Build a complete HTML document that loads the runtime from
    /// `runtime_url` instead of inlining it.
    ///
    /// Serve [`RUNTIME_JS`] at that URL with a long-lived cache header; the
    /// browser then keeps one copy for every page. The tag order matters: the
    /// runtime script comes before the host element, and this page's script
    /// after it, so the host is still `document.currentScript`
    /// `.previousElementSibling`.
    ///
    /// ```no_run
    /// # let hydrated: rustplate::Hydrated = unimplemented!();
    /// println!("{}", hydrated.page_with_runtime("/rustplate-runtime.js"));
    /// ```
    pub fn page_with_runtime(&self, runtime_url: &str) -> String {
        let url = escape_attribute(runtime_url);
        let body = format!(
            "<script src=\"{url}\"></script>\n{}\n<script>{}</script>",
            self.html, self.program
        );
        self.document(body)
    }

    fn document(&self, body: String) -> String {
        format!(
            "<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
             </head>\n<body>\n{body}\n</body>\n</html>\n"
        )
    }
}

/// Escape a value for a double-quoted HTML attribute.
fn escape_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}

/// Build the standalone client program for a template.
pub(crate) fn program(template: &Template, max_iterations: usize) -> Result<String, RenderError> {
    codegen::program(template, max_iterations)
}

/// Finish a hydrated page: fill the snapshot into the program and wrap the
/// rendered body in its host element.
pub(crate) fn hydrate(program: &str, state: Value, body: &str) -> Hydrated {
    let generated = codegen::merge(program, &state);
    Hydrated {
        // The wrapper is also the mount host. It has no attribute: the runtime
        // discovers it as the element before its own `<script>` tag.
        html: format!("<div>{body}</div>"),
        js: generated.js,
        program: generated.program,
        state,
    }
}
