#![forbid(unsafe_code)]
#![doc = r##"
A small, Vue-like server-side template engine for Rust.

```text
<script>
  // Rendering blocks until `fetch` answers, so there is no `loading`
  // state to show. If the fetch fails, the render fails with an error.
  // `fetch` returns an axios-like response: `res.data` is the body,
  // `res.status` the HTTP status.
  let res = fetch("https://api.example.com/products")
  let products: Product[] = res.data
</script>

<template>
  <h1>Products</h1>

  @if products.length == 0
    <p>Nothing here yet.</p>
  @else
    <ul>
      @for product in products
        <li>{{ product.name }} — {{ product.price }}</li>
      @end
    </ul>
  @end
</template>

<style>
  li { margin: 0.25rem 0; }
</style>
```

Design rules:

- Directives are line-based and need an explicit `@end`.
- `{{ value }}` is HTML-escaped; `{{{ value }}}` is raw.
- Scripts are Rhai with a small JavaScript-friendly normalization pass
  (`const`/`var` → `let`, `function` → `fn`, optional semicolons, `ref()` as
  identity). `:=` is rejected with a clear error; declare with `let`.
- `count++`, `count--`, `++count`, and `--count` are accepted as a whole
  statement and normalized to `count = count + 1` / `count = count - 1`, which
  is valid on both sides. Inside a larger expression they are rejected with an
  explanation instead of failing in Rhai.
- `fetch()` is disabled unless the renderer is given a [`Fetcher`]. `fetch` returns an axios-like response envelope: `res.data` is the parsed JSON body, `res.status` the HTTP status.
- Arrays/maps use Rhai property access, plus `.length` on arrays and strings.
- Script-defined functions (`fn` or `function`) are callable from template
  expressions. Native Rust helpers can be added with
  [`RendererBuilder::configure_engine`].
- `@click="..."` and other event attributes are extracted by the parser and
  bound by the optional client runtime.

# Client rendering

[`Renderer::render_hydrated`] renders with Rhai and returns a [`Hydrated`] value:
the SSR markup wrapped in a plain `<div>`, a JSON snapshot of the script state,
and generated JavaScript. The script builds the same DOM itself — elements with
`document.createElement`, text with `createTextNode` — keeps each dynamic node
in a closure variable (`_el0`, `_tx1`, ...), and patches `nodeValue` and
attributes in place. There is no virtual DOM, no `innerHTML` re-render, and no
framework attribute in the markup.

```no_run
use serde_json::json;

let template = rustplate::Template::parse(
    r#"       <script>
         fn label(n) { "Clicked " + n + " times" }
         let count = 0
       </script>
       <template>
         <button @click="count = count + 1">{{ label(count) }}</button>
       </template>"#,
)?;

let renderer = rustplate::Renderer::new();
let hydrated = renderer.render_hydrated(&template, &json!({}))?;
println!("{}", hydrated.page());
# Ok::<(), Box<dyn std::error::Error>>(())
```

Parse once and keep the [`Renderer`] for the life of the server. It caches
compiled scripts (as Rhai Grain bytecode) and expressions by source, and
generated client programs by template, so repeated renders skip Rhai
compilation and JavaScript code generation. A
one-shot [`Template::render`] / [`Template::hydrate`] builds a new renderer and
pays that cost on every call.

The client-side subset is deliberately smaller than full Rhai:

- expressions use JavaScript-compatible operators and property access,
- `@if`/`@for` are generated from the AST, so they behave the same,
- script functions may use `if`, `for ... in`, `while`, `let`, and `return`;
  Rhai-only constructs (`#{}`, ranges, closures, `fetch`) stay server-only,
- `/` follows JavaScript rules on the client; write `100.0` when you need the
  same floating-point result on both sides.

Updates are fine-grained: `@if` swaps only its own branch and `@for` reuses the
DOM of unchanged items, so a click on one row does not rebuild the list. The
host is the element right before the generated `<script>` (what
[`Hydrated::page`] emits); the server markup is used for the first paint and
replaced by the client-built tree on start-up.

[`Hydrated::js`] embeds the runtime so a page works on its own. To keep pages
small, serve [`RUNTIME_JS`] once with a long cache header and use
[`Hydrated::page_with_runtime`]: the browser then downloads the runtime one
time for the whole site and each page only carries its own program.
"##]

mod ast;
mod client;
mod dom;
mod error;
mod events;
mod parser;
mod renderer;
mod script;
mod value;

#[cfg(feature = "http")]
mod http;

/// Re-exported so native helper functions can be registered through
/// [`RendererBuilder::configure_engine`] without adding a direct dependency on
/// a matching Rhai version.
pub use rhai;

pub use ast::{Branch, EventBinding, Expr, Node, Script, Span, Template};
pub use client::{Hydrated, RUNTIME_JS};
pub use error::{ParseError, RenderError, TemplateError};
pub use renderer::{Fetcher, Limits, Renderer, RendererBuilder};

#[cfg(feature = "http")]
pub use http::HttpFetcher;

use serde_json::Value;

impl Template {
    /// Parse a template.
    ///
    /// A source file may contain `<script>`, `<template>`, and `<style>` blocks.
    /// When no `<template>` block is present, the whole file is treated as the
    /// template body.
    pub fn parse(source: &str) -> Result<Self, ParseError> {
        parser::parse(source)
    }

    /// Render with a default [`Renderer`] (`fetch` disabled, default limits).
    ///
    /// This creates a throwaway renderer, so it gets no warm cache. In a server
    /// loop, parse once and call [`Renderer::render`] on a reused renderer.
    pub fn render(&self, data: &Value) -> Result<String, RenderError> {
        Renderer::new().render(self, data)
    }

    /// Render with a configured [`Renderer`].
    pub fn render_with(&self, renderer: &Renderer, data: &Value) -> Result<String, RenderError> {
        renderer.render(self, data)
    }

    /// Render and generate the client rendering runtime with a default
    /// [`Renderer`].
    ///
    /// This creates a throwaway renderer, so it gets no warm cache. In a server
    /// loop, parse once and call [`Renderer::render_hydrated`] on a reused
    /// renderer.
    pub fn hydrate(&self, data: &Value) -> Result<Hydrated, RenderError> {
        Renderer::new().render_hydrated(self, data)
    }
}

/// Parse and render in one call.
///
/// Reuse [`Template::parse`] + [`Renderer::render`] in a server loop; parsing
/// and renderer setup on every request are wasted work.
pub fn render(source: &str, data: &Value) -> Result<String, TemplateError> {
    Ok(Template::parse(source)?.render(data)?)
}
