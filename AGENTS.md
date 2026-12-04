# AGENTS.md

Instructions for AI coding agents working in this repository.
Human-facing documentation is `README.md` (Thai). This file is the English map of
the architecture, the invariants, and the places to change things.

## What this project is

`rustplate` is a small, Vue-like template engine for Rust:

- **Server side**: a template is parsed into a public AST; a Rhai script runs
  once, then every `{{ expr }}` / `@if` / `@for` / `@while` / `@switch`
  expression is evaluated with Rhai and rendered to HTML with escaping on by
  default.
- **Client side**: the same AST is compiled into a JavaScript program that
  **builds the DOM itself** (`document.createElement`) and patches text nodes
  and attributes in place. No virtual DOM, no `innerHTML` re-render, and no
  framework attributes in the markup (no `data-*` markers, no `x-data`).

The generated client is the SolidJS model:

1. create the element tree once,
2. keep every dynamic node in a closure variable (`_el0`, `_tx1`, ...),
3. one **effect per binding**, with **signal tracking** on state keys,
4. re-run only the effects that read a changed key,
5. `@if` swaps only its own branch, `@for` reuses item DOM by identity,
   `@while` rebuilds its guarded body, and every loop is capped by
   `Limits::max_iterations` on both server and client,
6. disposing a branch/item disposes its effects.

## Quick commands

```bash
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
cargo run --example counter          # interactive page (SSR + client renderer)
cargo run --example products         # SSR only, in-memory fetcher
```

Hydration tests execute the generated JavaScript with `node`. If `node` is not
installed those tests print a skip message and return; everything else still
runs. No test may touch the network.

## Data flow

```text
source .html
    │
    ├─ parser/  ──────────────► ast::Template { script, nodes, events, style }
    │                              │
    │                              ├─ renderer.rs ──► HTML (Rhai evaluates expressions)
    │                              │                  events::strip_event_attributes()
    │                              │
    │                              └─ dom/ ──────────► dom::Dom tree
    │                                                   │
    │                                                   └─ client/ ──► JavaScript
    │                                                                    │
    └────────────────────────────────────────────────────────────────────┘
                                                        client/runtime.js + codegen output
```

`Template::hydrate` / `Renderer::render_hydrated` returns
`Hydrated { html, js, program, state }`:

- `html` — SSR output wrapped in a **plain** `<div>` (the mount host),
- `state` — JSON snapshot of the script scope after SSR,
- `program` — the generated program without the runtime (`$rp_data` filled
  with `state`),
- `js` — `RUNTIME_JS` + `program`: a classic script (uses `with`, so it cannot
  be a module) that rebuilds the DOM and mounts it over the host.

Generation is two steps: `codegen::program(template)` produces the program
with a marker where the snapshot goes, and `codegen::merge(program, state)`
fills it in. All three depend only on the template, so `Renderer` caches
compiled scripts (keyed by raw source), expressions (keyed by source, with
each script's function-merged copies cached alongside it), and the program
(keyed by `Template` equality) across renders;
per-request data never enters a cache and locks are held only for lookups.

## Module map

| Path | Responsibility |
| --- | --- |
| `src/lib.rs` | Public API, crate docs, `Template` methods, re-exports. |
| `src/ast.rs` | `Span`, `Expr`, `Branch`, `Node`, `EventBinding`, `Script`, `Template`. The public contract. |
| `src/error.rs` | `ParseError`, `RenderError`, `TemplateError` (all carry line/column). |
| `src/parser/mod.rs` | Entry point: `sections` → `body` → `events`. |
| `src/parser/sections.rs` | Finds `<script>` / `<template>` / `<style>`; `LineIndex` for spans. |
| `src/parser/body.rs` | Line-oriented body scanner; only directives at line start; `find_close`. |
| `src/parser/directives/mod.rs` | Directive registry: `BlockDirective`, `Header`, `block_directives!`, `@end` / `@else` dispatch. |
| `src/parser/directives/if_chain.rs` | `@if` / `@else if` / `@else` — a registered directive with one continuation. |
| `src/parser/directives/for_loop.rs` | `@for` / `@empty` plus `{ a, b }` destructuring — the reference block directive. |
| `src/parser/directives/while_loop.rs` | `@while` — condition re-evaluated per iteration. |
| `src/parser/directives/switch.rs` | `@switch` / `@case` / `@default` — compiles to a branch region. |
| `src/parser/interpolation.rs` | `{{ }}`, `{{{ }}}`, `{{! comment }}`. |
| `src/parser/events.rs` | `@click="..."` → internal `data-rp-on-click="<id>"` marker. |
| `src/events.rs` | Server-side removal of those markers (`strip_event_attributes`, `Cow`: borrows the text when there is nothing to strip). |
| `src/dom/mod.rs` | `Dom` tree types + builder (element stack, comments, directives). |
| `src/dom/markup.rs` | Tag/attribute parsing; interpolations inside attribute values. |
| `src/dom/entities.rs` | HTML entity decoding for `setAttribute` values. |
| `src/client/mod.rs` | `Hydrated` (`page()`, `page_with_runtime()`, `program`), `RUNTIME_JS`, entry point. |
| `src/client/codegen.rs` | `Dom` tree → `createElement` + `$rp_effect` calls + region functions. |
| `src/client/emit.rs` | Line/indent builder for the generated program tail. |
| `src/client/runtime.js` | Client runtime: proxy/signals/effects, `$rp_if`, `$rp_for`, DOM helpers. |
| `src/client/js.rs` | String/JSON embedding, `</script>` escaping. |
| `src/client/transpile/` | Rhai→JS for the shared subset (`for`, `if`/`while`, `.to_string()`, implicit return). |
| `src/renderer.rs` | `Renderer` (plus its cross-render script/expression/program caches), `RendererBuilder`, `Fetcher`, `Limits`; Rhai setup. |
| `src/script.rs` | Script normalization (`const`/`var` → `let`, `function` → `fn`, optional `;`); strips TypeScript type syntax (`interface`, `type`, annotations); rejects `:=`. |
| `src/value.rs` | JSON ↔ Rhai, stringify, truthiness, HTML escaping. |
| `src/http.rs` | `HttpFetcher` behind the `http` feature (blocking, opt-in). |

## Invariants (do not break)

1. **The AST is the contract.** `parser` must not know about Rhai; `renderer`
   must not know about template syntax; `client` must not re-parse source.
2. **No framework attributes in output.** SSR emits no `data-rp-*`, no `x-*`.
   The only internal marker is `data-rp-on-<kind>="<id>"` inside `Node::Text`,
   and it is stripped by `events::strip_event_attributes` before output.
3. **Client builds its own DOM.** No VDOM, no `$rp_out += html`, no
   `innerHTML` re-render of the root. `innerHTML` appears only in `$rp_html`,
   which implements explicit raw interpolation (`{{{ }}}`).
4. **Bindings are effects, not tree updates.** Every dynamic value is emitted as
   `$rp_effect(fn, _owned)`. Effects track state keys they read; `set` on the
   state proxy notifies only those effects. Do not reintroduce a global
   `update()` walk.
5. **Regions own their effects.** A region function returns
   `{ nodes, dispose }`; `dispose()` calls `$rp_dispose(_owned)`. `@if`,
   `@switch`, `@for`, and `@while` must dispose replaced children, otherwise
   effects leak.
6. **Loop values are captured by closure.** Handlers use loop variables
   directly; never serialize context into attributes.
7. **Escaping is on by default.** `{{ }}` escapes; `{{{ }}}` is raw and
   client-side parsed through `$rp_html`.
8. **`fetch` is opt-in.** Server rendering must never do network I/O unless the
   caller supplied a `Fetcher`.
9. **Errors carry spans.** New parse/render errors must include line/column.
10. **`:=` stays rejected** with the clear message from `script::reject_removed_syntax`.
11. **No `unsafe`** (`#![forbid(unsafe_code)`) and no global state in the
    renderer; keep it `Sync` and request-local. Caches are fields of one
    `Renderer`, keyed only by template-independent input (script and
    expression source, `Template` equality), hold nothing request-specific,
    and never keep a lock while Rhai runs.
12. **Directives register, they do not grow the parser.** One file in
    `parser/directives/` plus one line in `block_directives!`; a continuation
    such as `@else` is one line in `CONTINUATIONS` plus `continuation()`.
    `parse_directive` only knows `@end` and the two dispatch tables.

## Generated client code contract

Region functions look like this (names are stable conventions, not API):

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
    return {
      nodes: [_el0],
      dispose: function() { $rp_dispose(_owned); }
    };
  }
}
```

- `with ($rp_state)` exists so template expressions (`count`, `items`, script
  functions) resolve through the state proxy and get tracked. This is why the
  script must stay a classic script (non-strict).
- Naming: `_el` element, `_tx` text, `_cm` comment/anchor, `_on` listener,
  `_r` region. Numbers come from per-kind counters.
- `$rp_if(anchor, pick, builders, owned)` — `pick()` returns a branch index
  (`branches.len()` means "nothing"), builders are region function names.
- `$rp_for(anchor, items, build, usesIndex, owned)` — `items()` returns the
  array; items are reused when `previous.item === next` (and the index matches
  when `uses_index` is true).
- Dynamic attributes use `$rp_attr(el, name, value)` (skips redundant writes);
  `value`/`checked`/`selected`/`disabled` use `$rp_prop` so user input is not
  reverted.
- Mount: the host is `document.currentScript.previousElementSibling` (the
  `<div>` from `Hydrated::html`). `Hydrated::page()` places the script right
  after it. `globalThis.__rustplate = { state, root, mount, flush }` is exposed
  for tests and for mounting an external script.
- `Hydrated.js` is `RUNTIME_JS` + `Hydrated.program`. `page_with_runtime(url)`
  emits runtime `<script src>` → host `<div>` → program `<script>`; that order
  is what keeps `previousElementSibling` pointing at the host.
- First paint: regions build nodes synchronously, then mount, then `$rp_flush()`
  runs the queued effects. Effects created later (branch/item builds) are queued
  and run in the same flush loop.

## Where to change what

**Add a block directive** (`@keyword … @end`):

1. `src/parser/directives/<name>.rs` — a struct plus `impl BlockDirective`
   (`keyword` / `span` / `body_mut` / `finish`) and an inherent
   `open(header)` that parses the header, using `header.span_at()` for
   sub-expression spans.
2. one line in `block_directives!` (`src/parser/directives/mod.rs`):
   `"show" => crate::parser::directives::show::Show,`.

That is the whole parser side: `@end`, nesting, unclosed-block errors and
`push_node` all work through `BlockDirective`. Use
`src/parser/directives/for_loop.rs` as the template.

**Add a continuation** (`@else`-like): one line in `CONTINUATIONS` mapping the
keyword to its directive, plus `continuation()` on that directive. It runs only
when the directive is on top of the frame stack.

If the directive needs a new AST node, the compiler then lists the remaining
work: `ast.rs` (`Node` variant) → `renderer.rs` (SSR) → `dom/mod.rs` (Dom tree)
→ `client/codegen.rs` (emit) → `client/runtime.js` (block helper if needed).
A directive that only gates existing nodes (like `@if`) stops before `dom/`.

That chain is enforced, not just documented: `renderer.rs`, `dom::Builder`,
`codegen::Generator::emit` and `uses_identifier` all match without a wildcard
arm, so a variant that reaches the client compiler without a JS implementation
is a compile error. Do not add `_ =>` arms to those matches — "server renders
it, browser silently drops it" is the failure mode they exist to prevent. The
runtime helpers are the only half that cannot be type-checked from Rust;
the hydration tests in `tests/hydration.rs` cover those.

`@if` is registered like any other directive (`directives/if_chain.rs`); it
only adds `continuation()` for `@else` / `@else if`, which keeps its chain
state inside the directive instead of the parser.

**Support a new attribute form:**
`dom/markup.rs` (parse into `Attr`) → `client/codegen.rs::emit_attributes`
(static/dynamic/event) → `client/runtime.js` helper if it needs DOM logic.

**Add a runtime helper:**
`src/client/runtime.js`. Keep it ES5-compatible, no imports, no DOM APIs beyond
`createElement`/`createTextNode`/`createComment`/`insertBefore`/`removeChild`/
`setAttribute`/`addEventListener` (the hydration tests stub exactly these).

**Widen the client expression subset:**
`src/client/transpile/` (methods, loops, conditions, return insertion). Anything
accepted must be valid in **both** Rhai and JavaScript; otherwise document it as
server-only.

**Change reactivity:**
`$rp_state_proxy`, `$rp_track`, `$rp_effect`, `$rp_run`, `$rp_dispose` in
`runtime.js`, plus the `$rp_effect(...)` calls emitted by `codegen.rs`. Keep the
rule: effects only re-run when a key they read changed.

## About Rhai

Rhai is the embedded, pure-Rust scripting language used **server-side only**:

- the `<script>` block is lowered to Rhai Grain bytecode once per
  `Renderer` and runs on the VM once per render, producing the state snapshot;
  template expressions stay on the AST interpreter because lowering short
  expressions per render costs more than interpreting them;
- every `{{ expr }}`, `@if cond`, `@for iterable`, `@while cond`, and
  `@switch subject` is evaluated with Rhai;
- it provides arrays/maps, functions, sandbox limits
  (`max_operations`, call depth, string/array/map sizes) and no `unsafe`.

The **browser never runs Rhai**. Script functions are transpiled to JavaScript
for the shared subset. Keeping Rhai is a deliberate trade-off: one dependency
and a language-subset discipline, in exchange for a real expression evaluator
and sandboxing without writing our own.

Removing Rhai would mean writing a Rust expression evaluator (property access,
arithmetic, comparisons, calls, `.length`, indexing) and deciding what happens
to `fn` / `for` / `if` in `<script>`. That is a large, user-visible change; do
not attempt it as a side effect of another task. Ask first.

## Testing rules

- `cargo test --all-features` must pass; `cargo clippy --all-targets
  --all-features -- -D warnings` must be clean.
- `tests/engine.rs` — SSR behaviour, Rhai evaluation, errors, fetcher.
- `tests/hydration.rs` — generated JS. Runs under `node` with a minimal DOM stub
  (`DOM_STUB`) that supports `createElement`, `createTextNode`, `createComment`,
  `appendChild`, `insertBefore`, `removeChild`, `nextSibling`, attributes,
  `addEventListener`, and a counting `nodeValue` setter.
  Assertions cover: no `data-rp`/`@click` in SSR, `createElement`-based codegen,
  in-place text updates, list item reuse, branch swapping, attribute updates,
  and that unrelated state changes cause exactly one DOM write.
- `tests/parse_errors.rs` — parser diagnostics and spans.
- `tests/golden.rs` — one snapshot per `tests/golden/*.html` fixture: SSR
  markup, state JSON, and the client program (runtime stripped). Add coverage by
  dropping a fixture file; re-bless with
  `UPDATE_GOLDEN=1 cargo test --test golden`.
- Prefer asserting on generated code shape or serialized DOM; do not add tests
  that require a real browser.

## Code style

- Rust 2021, `#![forbid(unsafe_code)]`, module-per-concern; keep files small and
  split by responsibility (see `parser/`, `dom/`, `client/`).
- Doc comments and identifiers in English. `README.md` stays Thai (user docs).
- No `unwrap()` on user input paths; return `ParseError` / `RenderError` with
  `Span`.
- Generated JS stays readable: one statement per line, 2-space indent, no
  minification, stable `_el`/`_tx` names.

## Gotchas

- Directives only work at the start of a line; inside a one-line template they
  are treated as text.
- Template whitespace is preserved (including the newline after a directive
  line is consumed); the client rebuilds the same text nodes, so SSR and client
  DOM match.
- Tags may be split across nodes (`<div class="{{ cls }}">`); `dom/markup.rs`
  keeps partial tag state across chunks with sentinel placeholders.
- Nested property mutation (`items[0].name = "x"`) does not notify effects;
  reassign the array/object to trigger an update.
- `count++` / `--count` are statement sugar: `script::rewrite_increment` turns
  them into `count = count + 1` on the server, while the client keeps
  `count++` (valid JS). In expression position they are rejected with a clear
  message rather than rewritten with different meaning.
- `tauri`/`wasm`/async renderers are out of scope: rendering is synchronous.
