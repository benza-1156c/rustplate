# rustplate

A small, Vue-like template engine for Rust. It runs **Rhai** on the server to produce HTML (escaped by default) and compiles the same AST into plain JavaScript that builds and updates the DOM directly on the client — SolidJS style, with no virtual DOM, no framework attributes (`data-*`), and no frontend build step.

```html
<script>
  fn label(n) {
    "Clicked " + n + " times"
  }

  let count = 0
</script>

<template>
  <button @click="count++">{{ label(count) }}</button>
</template>
```

## Overview

- **Single-file templates:** Write `<script>`, `<template>`, and `<style>` in `.rpl` or `.html` files. If `<template>` is omitted, the whole file is treated as the template body.
- **Safe SSR by default:** `{{ expr }}` escapes HTML automatically, Rhai runs under configurable sandbox limits, and `fetch()` is disabled unless you explicitly provide a `Fetcher`.
- **Fine-grained client updates:** The generated script creates DOM nodes with `document.createElement` and binds one effect per dynamic value. Changing a state key only updates the text nodes or attributes that actually read it; `@if` swaps only its own branch, and `@for` reuses item DOM nodes by identity.
- **Spanned diagnostics:** Both parse and runtime errors report the exact `line` and `column` in the template.

## Installation & Quick Start

Add `rustplate` and `serde_json` to `Cargo.toml`:

```toml
[dependencies]
rustplate = "0.1"
serde_json = "1"

# Enable `HttpFetcher` if you want built-in blocking HTTP support for `fetch()`
# rustplate = { version = "0.1", features = ["http"] }
```

### One-shot rendering

Good for quick tests or CLI scripts (parses and renders in a single call):

```rust
use rustplate::render;
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let html = render(
        "<template><h1>Hello, {{ name }}</h1></template>",
        &json!({ "name": "Ben" }),
    )?;
    assert_eq!(html, "<h1>Hello, Ben</h1>");
    Ok(())
}
```

### Production SSR (parse once, render many)

In a web server, parse the template once into a `Template` and reuse a `Renderer` across requests. The renderer caches compiled scripts, parsed expressions, and the generated hydration program, so later renders skip Rhai compilation and client code generation:

```rust
use rustplate::{Renderer, Template};
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = r#"
    <template>
      <p>Hello, {{ user.name }}</p>
    </template>
    "#;

    let template = Template::parse(source)?;
    let renderer = Renderer::new();

    let html = renderer.render(&template, &json!({
        "user": { "name": "Ben" }
    }))?;

    println!("{html}");
    Ok(())
}
```

### SSR + Client Hydration

```rust
use rustplate::{Renderer, Template};
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = include_str!("examples/counter.rpl");
    let template = Template::parse(source)?;
    let renderer = Renderer::new();
    let hydrated = renderer.render_hydrated(&template, &json!({}))?;

    // Full HTML document ready to serve
    println!("{}", hydrated.page());
    Ok(())
}
```

`Hydrated` gives you four fields:

- `hydrated.html` — SSR markup wrapped in a plain `<div>` mount host.
- `hydrated.state` — `serde_json::Value` snapshot of the `<script>` scope after SSR.
- `hydrated.program` — the generated page script without the shared runtime.
- `hydrated.js` — `RUNTIME_JS` + `hydrated.program`, standalone and ready to inline.

## Template Syntax

A file can contain at most one `<script>`, `<template>`, and `<style>` block. Directives only count when they appear at the start of a line (leading whitespace is fine).

### Interpolation and comments

| Syntax           | Meaning                                                                   |
| ---------------- | ------------------------------------------------------------------------- |
| `{{ expr }}`     | Escaped output (`<`, `>`, `&`, `"`, `'`)                                  |
| `{{{ expr }}}`   | Raw HTML output (client updates via `<template>.innerHTML` in `$rp_html`) |
| `{{! comment }}` | Template comment (omitted from output)                                    |
| `@# comment`     | Line comment (must start the line)                                        |
| `@@if`           | Escapes `@if` so it renders literally                                     |

### Conditionals and loops (`@if`, `@for`, `@while`, `@switch`)

Every block closes with `@end` (`@endif`, `@endfor`, and `@endwhile` are also accepted):

```html
<template>
  @if products.length == 0
  <p>Nothing here yet.</p>
  @else if products.length == 1
  <p>Only one item: {{ products[0].name }}</p>
  @else
  <ul>
    @for (product, index) in products
    <li>{{ index + 1 }}. {{ product.name }} — ${{ product.price }}</li>
    @end
  </ul>
  @end
</template>
```

`@for` also supports an `@empty` continuation, map iteration, and `{ name, age }` destructuring. Maps bind the value as the item and the key as the optional index:

```html
@for (score, key) in scores
<li>{{ key }}: {{ score }}</li>
@empty
<li>No scores yet.</li>
@end

@for { name, age } in people
<li>{{ name }} is {{ age }}</li>
@end
```

`@while` re-evaluates its condition before every iteration, and `@switch` selects the first matching `@case` (or `@default`):

```html
@while queue.length > 0
<button @click="shift(queue)">{{ queue[0] }}</button>
@end

@switch kind
@case "a"
<p>A</p>
@case "b"
<p>B</p>
@default
<p>Other</p>
@end
```

Notes:

- `@for item in list` and `@for (item, index) in list` accept arrays and maps. `null` (`()`) iterates zero times; any other value returns a `RenderError`.
- `@for { a, b } in list` destructures each map item; a non-map item is a spanned `RenderError`. Use `@for ({ a, b }, index) in list` when the index is needed too.
- A single `@for` / `@while` block may run at most `Limits::max_iterations` times per render (default `10_000`). SSR returns a spanned `RenderError`; the generated client throws a clear `Error` instead of freezing. Raise the limit for genuinely large lists.
- Truthiness: `null`, `false`, `0`, `0.0`, `""`, `[]`, and `{}` are falsy. Everything else is truthy.
- Template whitespace is preserved verbatim, except directive lines (`@if`, `@else`, `@for`, `@while`, `@switch`, `@case`, `@default`, `@empty`, `@end`) whose entire line and trailing newline are consumed.

### Attributes and events

```html
<div class="card {{ kind }}" hidden="{{ is_hidden }}">
  <button @click="count++">Add</button>
  <input value="{{ query }}" @input="query = event.target.value" />
</div>
```

- Attributes starting with `@` (`@click`, `@input`, `@submit`, etc.) are extracted by the parser and bound only in the browser via `addEventListener`. **SSR strips all internal event markers before returning HTML.**
- Event modifiers are supported: `.stop`, `.prevent`, `.self`, `.once`, `.capture`, `.passive`, and key modifiers `.enter`, `.esc`/`.escape`, `.space`, `.tab`, `.up`, `.down`, `.left`, `.right`, `.delete`. They are applied before the handler runs, e.g. `@click.stop.prevent.once="save()"`.
- `value`, `checked`, `selected`, and `disabled` are updated as DOM properties (`$rp_prop`) on the client so live input state isn't overwritten by attribute writes.

## `<script>` & Rhai/JS Compatibility

Server scripts run on **Rhai** after a lightweight normalization pass (`src/script.rs`) so they read comfortably like JavaScript:

- `const` and `var` at statement start normalize to `let` (`:=` is explicitly rejected with an error).
- `function` is accepted as an alias for `fn`; both can be called from `{{ }}`, `@if`, `@for`, and `@event` handlers.
- Trailing semicolons are optional; `//` and `/* */` comments are supported.
- Standalone `count++`, `count--`, `++count`, and `--count` statements rewrite to `count = count + 1` / `count = count - 1` on the server (using them inside larger expressions like `x = count++` is rejected so server and client semantics never diverge).
- TypeScript declarations (`interface`, `type`) and type annotations (`let products: Product[] = res.data`) are stripped before Rhai compiles the script, so editor tooling works without affecting runtime behavior.
- `ref(value)` is an identity function on the server; the client runtime wraps the state snapshot in a `Proxy` automatically.
- `.length` works on arrays and strings, and `.join(sep)` works on arrays.

**Unsupported in `<script>`:** arrow functions (`=>`), destructuring, template literals (`` `...${x}` ``), `class`, `async`/`await`, and `import`/`export`.

## Fetching Data (`fetch`)

`fetch(...)` is disabled by default and fails with an error unless you register a `Fetcher`.

`fetch(url)` is synchronous (blocking until the response arrives), so there is no `loading` state to manage. It returns an axios-like envelope:

- `res.data` — parsed JSON body (`serde_json::Value`)
- `res.status` — HTTP status code (`200` by default, or the actual status when overriding `fetch_with_status`)

### Custom `Fetcher` (DB, cache, or in-memory test double)

```rust
use rustplate::{Fetcher, Renderer};
use serde_json::{json, Value};
use std::sync::Arc;

struct MyApi;

impl Fetcher for MyApi {
    fn fetch(&self, url: &str) -> Result<Value, String> {
        match url {
            "/api/products" => Ok(json!([
                { "name": "Keyboard", "price": 120 },
                { "name": "Mouse", "price": 80 }
            ])),
            _ => Err(format!("unknown url: {url}")),
        }
    }
}

let renderer = Renderer::builder()
    .fetcher(Arc::new(MyApi))
    .build();
```

### Built-in `HttpFetcher` (feature `http`)

```rust
use rustplate::{HttpFetcher, Renderer};
use std::sync::Arc;

let fetcher = HttpFetcher::new()
    .allow_host("api.example.com")
    .max_bytes(1024 * 1024); // defaults: 10s timeout, 2 MiB max response size

let renderer = Renderer::builder()
    .fetcher(Arc::new(fetcher))
    .build();
```

## Client Runtime & Caching

The client compiler (`src/client/`) emits ES5-compatible region functions that build DOM nodes directly and track signal reads through a `Proxy` (`with ($rp_state)`):

```js
function _r0() {
  with ($rp_state) {
    const _owned = [];
    const _el0 = document.createElement("button");
    const _on0 = function (event) {
      count++;
    };
    _el0.addEventListener("click", _on0);
    const _tx1 = document.createTextNode("");
    _el0.appendChild(_tx1);
    $rp_effect(function () {
      _tx1.nodeValue = $rp_str(label(count));
    }, _owned);
    return {
      nodes: [_el0],
      dispose: function () {
        $rp_dispose(_owned);
      },
    };
  }
}
```

- **Shared cached runtime:** `hydrated.page()` inlines `src/client/runtime.js` (8,312 bytes) into every page. For multi-page apps, serve `rustplate::RUNTIME_JS` once with a long `Cache-Control` header and render pages with `hydrated.page_with_runtime("/rustplate-runtime.js")`.
- **Client subset & rules:**
  - Expressions used in templates or client-called functions must stay valid in both Rhai and JS (server-only Rhai features like `#{}` map literals, `0..10` ranges, closures, and `fetch` cannot run in the browser).
  - `/` performs floating-point division in JS; use a float literal (e.g. `100.0`) when integer division in Rhai would differ.
  - Deep mutation (`items[0].name = "x"`) does not notify effects; reassign the array or object key to trigger updates.
  - The host `<div>` must appear directly before the generated `<script>` (handled automatically by `page()` and `page_with_runtime()`), or mount manually via `globalThis.__rustplate.mount(element)`.

## Sandbox Limits & Native Helpers

Configure Rhai execution limits or expose Rust functions to templates with `Renderer::builder()`:

```rust
use rustplate::{Limits, Renderer};

let mut limits = Limits::default();
limits.max_operations = 500_000;

let renderer = Renderer::builder()
    .limits(limits)
    .configure_engine(|engine| {
        engine.register_fn("cents_to_usd", |cents: i64| {
            format!("${}.{:02}", cents / 100, cents % 100)
        });
    })
    .build();
```

Default `Limits`:

- `max_operations`: `200_000`
- `max_call_levels`: `64`
- `max_expr_depths`: `(64, 32)` (expression / statement)
- `max_string_size`: `512 KiB`
- `max_array_size`: `10_000`
- `max_map_size`: `10_000`

## Editor Support (VS Code / VSCodium / Antigravity)

[`editors/vscode/`](editors/vscode/) provides an extension for `.rpl`, `.rustplate.html`, and `.html` files with:

- Syntax highlighting for `<script>`, HTML, `@if`/`@for`/`@end`, `{{ }}`, and `@event="..."` handlers.
- Autocomplete for directives, `<script>` variables/functions, HTML tag attributes (via `vscode-html-languageservice`), TypeScript `interface`/`type` members, and `FetchResponse` (`res.data`, `res.status`) from `fetch()`.
- Go-to-definition (`F12`) and type/signature hover.

Package and install without `npm` (requires Python 3):

```bash
python3 editors/vscode/scripts/build-vsix.py
code --install-extension editors/vscode/rustplate-0.2.12.vsix --force
# Or for VSCodium / Antigravity:
# codium --install-extension editors/vscode/rustplate-0.2.12.vsix --force
```

See [`editors/vscode/README.md`](editors/vscode/README.md) for full details.

## Benchmark

Measured using [`examples/bench.rs`](examples/bench.rs), which parses the template once and runs 100,000 iterations of a 625-byte product-list page (including `<script>` loop totaling, `@if`, and `@for (product, i) in products`):

- **Hardware:** Intel(R) Core(TM) i5-10400F CPU @ 2.90GHz (single-threaded benchmark loop)
- **Command:** `cargo run --release --example bench`

| Mode                                                  | Avg Latency      | Throughput          |
| ----------------------------------------------------- | ---------------- | ------------------- |
| `Renderer::render` (SSR only)                         | **18.44 µs/op** | **54,217 renders/s** |
| `Renderer::render_hydrated` (SSR + JS client codegen) | **36.71 µs/op** | **27,239 renders/s** |

_Actual throughput varies with template size, Rhai expression complexity, and network I/O if `fetch()` is used._

The `<script>` block is normalized and lowered once to Rhai **Grain** bytecode (`rhai/grain`) and run on its VM, which removes the AST walk from the per-request path. Each template expression is also merged with the script's functions only once and cached with the script. Template expressions stay on the AST interpreter on purpose: they are tiny, and lowering each one per render cost more than interpreting it (measured on this page, ~2.5 µs vs ~1.7 µs for six expressions).

## Project Layout

```text
src/
├── lib.rs          Public API (Template, render, re-exports)
├── ast.rs          Public AST (Template, Node, Expr, EventBinding, Span)
├── error.rs        ParseError, RenderError, TemplateError with line/column spans
├── parser/         Section splitting, directives (@if/@for), interpolations, events
├── renderer.rs     Rhai execution (Grain VM) + cross-render caches → HTML
├── script.rs       JS-friendly script normalization and TS type stripping
├── dom/            AST → DOM tree representation for client codegen
├── client/         Client JS codegen + runtime.js (signals/effects)
├── events.rs       Server-side stripping of internal event markers
├── value.rs        JSON ↔ Rhai conversion, truthiness, HTML escaping
└── http.rs         Blocking HttpFetcher (behind the `http` feature)
```

For contributor invariants and architecture details, see [`AGENTS.md`](AGENTS.md).

## Running Tests & Examples

```bash
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings

cargo run --example counter > counter.html
cargo run --example products
cargo run --release --example bench
```

Hydration tests execute the generated JavaScript under `node` and are skipped if `node` is not installed. No test touches the network.

## License

MIT License
