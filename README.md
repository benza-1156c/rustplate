# rustplate

A small, Vue-like template engine for Rust. Rhai on the server, a generated
Solid-style renderer in the browser — no virtual DOM, no framework attributes,
no build step.

```html
<script>
  fn label(n) { "Clicked " + n + " times" }
  let count = 0
</script>

<template>
  <button @click="count = count + 1">{{ label(count) }}</button>
</template>
```

- `{{ expr }}` (escaped), `{{{ expr }}}` (raw), `{{! comment }}`
- `@if` / `@else if` / `@else` / `@for` / `@end`
- `@click="…"` and any other DOM event
- Rhai runs once per render; every expression is evaluated with sandbox limits
- the same AST compiles to JavaScript that builds the DOM itself
- errors carry the line and column of the template

## Install

```toml
[dependencies]
rustplate = "0.1"
serde_json = "1"
```

## Quick start

```rust
use rustplate::render;
use serde_json::json;

let html = render(
    "<template><h1>Hello, {{ name }}</h1></template>",
    &json!({ "name": "Ben" }),
)?;
assert_eq!(html, "<h1>Hello, Ben</h1>");
```

Parse once, render many:

```rust
let template = rustplate::Template::parse(source)?;
let renderer = rustplate::Renderer::new();
let html = renderer.render(&template, &data)?;
```

SSR plus hydration:

```rust
let hydrated = template.hydrate(&data)?;
println!("{}", hydrated.page());

// hydrated.html     SSR markup wrapped in a plain <div>
// hydrated.state    JSON snapshot of the script scope after SSR
// hydrated.program  this page's JavaScript, runtime excluded
// hydrated.js       runtime + program, usable on its own
```

## Syntax

A file holds at most one of each block. With no `<template>` the whole file is
the template body.

```html
<script>
  let products = fetch("https://api.example.com/products")
</script>

<template>
  @if products.length == 0
    <p>Nothing here yet.</p>
  @else
    <ul>
      @for (product, index) in products
        <li>{{ index + 1 }}. {{ product.name }} — ${{ product.price }}</li>
      @end
    </ul>
  @end
</template>

<style scoped>ul { padding-left: 1.25rem }</style>
```

- Directives start a line (leading whitespace is fine) and close with `@end`;
  `@endif` / `@endfor` also work.
- `@for` takes an array; `null` iterates zero times, anything else is an error.
- `@@if` renders a literal `@if`; `@#` comments out a whole line.
- Whitespace is preserved. A directive line is consumed with its newline.

Attributes:

```html
<button @click="count = count + 1">Add</button>
<input @input="query = event.target.value">
<div class="card {{ kind }}" hidden="{{ hidden }}">…</div>
```

`@event` handlers exist only in the browser; the server output contains no
markers at all.

## Script

The script is Rhai, normalized so it can be written like JavaScript:

- `let` / `const` / `var` all declare (`:=` is rejected with a clear error)
- `function` is an alias for `fn`; both are callable from `{{ }}`, `@if`,
  `@for` and event handlers
- trailing `;` is optional; `//` and `/* */` comments work
- `()` is the empty value; use `==` / `!=`, not `===` / `!==`
- `count++` / `--count` are rewritten to `count = count + 1` on the server

Not supported: arrow functions, destructuring, template literals, classes,
`async`/`await`, imports. Those fail loudly instead of being guessed.

`ref(value)` is the identity function: SSR has no signals, and the client wraps
the state snapshot in a `Proxy` on its own.

`fetch()` is off unless you provide a `Fetcher`:

```rust
struct Api;
impl rustplate::Fetcher for Api {
    fn fetch(&self, url: &str) -> Result<serde_json::Value, String> { /* … */ }
}

let renderer = rustplate::Renderer::builder()
    .fetcher(std::sync::Arc::new(Api))
    .build();
```

The `http` feature ships a blocking `HttpFetcher` with a timeout, a size limit
and an optional host allowlist.

## Client rendering

The client generator walks the same AST and emits JavaScript that creates
elements itself (`document.createElement`), keeps every dynamic node in a
closure variable, and updates it in place. Each binding is one effect, and
effects subscribe to the state keys they read:

```js
function _r0() {
  with ($rp_state) {
    const _owned = [];
    const _el0 = document.createElement("button");
    const _on0 = function(event) { count = count + 1 };
    _el0.addEventListener("click", _on0);
    const _tx1 = document.createTextNode("");
    _el0.appendChild(_tx1);
    $rp_effect(function() { _tx1.nodeValue = $rp_str(label(count)); }, _owned);
    return { nodes: [_el0], dispose: function() { $rp_dispose(_owned); } };
  }
}
```

- `@if` replaces only its own branch; `@for` reuses an item's DOM by identity.
- Replaced branches and items are disposed, so their effects stop running.
- Loop values are captured by closure — nothing is serialized into attributes.

Compared with Solid: the update model is Solid 1.x (one function per effect,
reads see a write immediately), while writes are batched into a microtask like
Solid 2.0. It does not have Solid 2.0's split `createEffect(compute, apply)`,
staged reads, async in the graph, or keyed stores.

### One cached runtime

`page()` inlines the runtime (~8 KB) in every page. To download it once per
site, serve `rustplate::RUNTIME_JS` yourself and use `page_with_runtime`:

```rust
let runtime = "/rustplate-runtime.js"; // Cache-Control: immutable
println!("{}", hydrated.page_with_runtime(runtime));
```

The tags come out as runtime `<script src>` → host `<div>` → program `<script>`;
that order is what lets the program find its host via
`document.currentScript.previousElementSibling`.

### Client subset

Expressions must be valid in both Rhai and JavaScript.

| Supported | Notes |
| --- | --- |
| property access, indexing, `+ - * / %`, comparisons, `&& \|\| !` | `/` is float on the client; write `100.0` for identical results |
| `@if` / `@for` | generated from the AST, so truthiness matches SSR |
| `fn` / `function`, `if`, `for … in`, `while`, `let`, `return` | transpiled |
| `.to_string()` / `.len()` | become `.toString()` / `.length` |

Server-only: `#{}` map literals, ranges, closures, `fetch`, `eval`. Using one
of them in a template that hydrates fails in the browser. TypeScript type
declarations and annotations are stripped first, so they are safe on both
sides.

### Limits

- One root per page; several components mean several pages or several runtimes.
- The generated script must stay a classic script (it uses `with`).
- Nested mutation (`items[0].name = "x"`) does not notify effects; reassign the
  array or object instead.
- The host must sit next to the program script; otherwise call
  `__rustplate.mount(element)`.

## Editor support

`editors/vscode/` holds a VS Code extension: syntax highlighting for `.html`
templates (injected, so normal HTML highlighting still applies) and for `.rpl`
files, completion, and go-to-definition — a variable in `{{ }}` jumps to its
`<script>` declaration or to the `@for` that introduced it. Hover shows where
the name came from and what a directive does. The extension is self-contained:
it does not need this checkout open.

Completion knows the directives, the `<script>` declarations, the loop
variables in scope and the portable method set. A template can declare its own
shapes in `<script>` with ordinary TypeScript syntax:

```html
<script>
  interface Product {
    name: string
    price: number
  }
  let products: Product[] = ref([])
</script>

@for product in products
  {{ product. }} <!-- completes name / price -->
@end
```

The renderer strips these declarations; they are editor-only and change nothing
at runtime. A `rustplate.d.ts` next to the templates still works when several
templates share one shape. Typing `if` or `for` at the start of a line also
completes the whole block, ending with `@end`. See
[`editors/vscode/README.md`](editors/vscode/README.md) for why a TypeScript
checker would disagree with the Rhai/JS subset.

```bash
python3 editors/vscode/scripts/build-vsix.py      # no npm needed
codium --install-extension editors/vscode/rustplate-0.2.4.vsix   # VSCodium
# code --install-extension editors/vscode/rustplate-0.2.4.vsix   # VS Code
```

Reload the window afterwards: grammars are registered when the window starts.

ถ้าบล็อก `<script>` ขึ้นขีดแดงว่า `Unexpected keyword or identifier.` นั่นคือตัวตรวจ
JavaScript ของ HTML ที่อ่านสคริปต์ Rhai เป็น JS — ปิดได้ด้วย
`"html.validate.scripts": false` (repo นี้ตั้งไว้ใน `.vscode/settings.json` แล้ว)

See [`editors/vscode/README.md`](editors/vscode/README.md).

## Project layout

```text
src/
├── lib.rs          public API
├── ast.rs          Span, Expr, Branch, Node, Template
├── parser/         source → AST (sections, body, directives/, interpolation)
├── renderer.rs     AST → HTML via Rhai
├── dom/            AST → DOM tree for the client generator
├── client/         DOM tree → JavaScript + runtime.js
└── script.rs       script normalization, `:=` rejection
```

`AGENTS.md` is the English map of the architecture, its invariants and where to
add syntax.

## Tests

```bash
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
cargo run --example counter      # interactive page
cargo run --example products     # SSR with an in-memory fetcher
```

Hydration tests execute the generated JavaScript with `node`; they are skipped
when `node` is missing. No test touches the network.

## License

MIT OR Apache-2.0
