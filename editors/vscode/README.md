# Rustplate for VS Code

Highlighting, completion, inline types, hover and go-to-definition for Rustplate
templates.

HTML attribute names inside a tag come from `vscode-html-languageservice`
(the same data VS Code's HTML language service ships): `<a h` offers
`href`, `<button` does not. It is the extension's only dependency,
installed once with `bun install` (or `npm install`) in `editors/vscode`;
the extension loads as plain CommonJS with no build step.

## What you get

- **Highlighting for `.html` templates** — injected into the built-in HTML
  grammar, so ordinary HTML highlighting still applies. `{{ }}`, `{{{ }}}`,
  `{{! comments }}`, `@if` / `@else if` / `@else` / `@end`, `@for`, `@#` line
  comments and `@click="…"` handlers are scoped, and expression bodies reuse
  the JavaScript grammar (the template dialect is a Rhai/JS subset).
- **Highlighting for `.rpl`** files (also `.rustplate.html`), using the full HTML
  grammar plus the rustplate rules.
- **Completion**, in `.rpl` everywhere and in `.html` only inside a template:
  - `@` at the start of a line lists the directives, and typing a bare
    `if` / `for` at the start of a line completes the whole block with its
    matching `@end`;
  - inside `{{ }}`, `@if`, `@for` and `@click="…"` it lists the `<script>`
    declarations, the loop variables in scope, and `ref` / `fetch`;
  - inside `<script>` it adds the script keywords;
  - after a `.` it lists the fields of the declared type, or the portable
    method set (`len()`, `to_string()`, `push()`, `join()`, …).
- **Types** — a template declares its own shapes in `<script>` with ordinary
  TypeScript syntax: `interface Product { … }` and
  `let products: Product[] = ref([])`. The editor uses them for field
  completion and hover; the renderer strips them, so they change nothing at
  runtime.
- **`rustplate.d.ts`** — interfaces, aliases and `declare const` from a shared
  declaration file still work when several templates use one shape. Nothing is
  compiled or run.
- **Go-to-definition** (`F12`, or Ctrl/Cmd-click) inside a template:
  - a variable in `{{ }}`, `@if`, `@for` or an event handler jumps to its
    `let` / `const` / `var` / `fn` / `function` declaration in `<script>`;
  - a variable introduced by `@for` jumps to the `@for` header that introduces
    it — the innermost loop wins, and the name stops resolving at its `@end`.
- **Hover** — shows what a name is (a `@for` loop variable with its header, or a
  `<script>` declaration), its type when one is declared, and what a directive
  does.

## `.rpl` or `.html`?

Both work. Prefer `.rpl`: it is the language this extension provides, so the
whole file is a template and HTML features stay out of the way. An `.html` file
keeps VS Code's HTML language — that is what keeps HTML validation, tag
completion and Emmet working — and the extension only answers inside the
template regions. Outside them it returns nothing, so the HTML tooling is never
overridden.

## Install

```bash
cd editors/vscode
npx @vscode/vsce package                          # needs npm
# or, with no npm at all:
python3 scripts/build-vsix.py

code --install-extension rustplate-0.2.4.vsix     # VS Code
codium --install-extension rustplate-0.2.4.vsix   # VSCodium
```

Then reload the window (`Developer: Reload Window`): VS Code registers the
grammars and turns the extension on when the window starts.

There is no build step: `extension.js` plus `src/` is the extension, loaded
as-is. The one dependency is HTML attribute data (see above); without it,
attribute completion is empty and the rest of the extension keeps working.

## Types

A template declares its shapes in `<script>` with ordinary TypeScript syntax:

```html
<script>
  interface Product {
    name: string
    price: number
    tags?: string[]
  }

  let products: Product[] = ref([])
</script>
```

The renderer strips the declarations and annotations before evaluating the
script, keeping line and column positions for errors; they are editor-only and
cannot change what the template does.

Fields, methods, optional `?` members, object `type Name = { … }` aliases and
arrays are read; `Name[]` resolves to `Name` for loop variables, and
`@for (product, i) in products` makes `i` a `number`. While writing
`let item: `, completion offers the template's interfaces and aliases.

Hover shows the type: on `products` you get `Product[]` and the fields of its
items, and on `Product` you get the interface.

### Sharing types with `.d.ts`

A normal `rustplate.d.ts` next to the templates (workspace root, `types/`, or
the `rustplate.typesFile` setting) still works when several templates share one
shape:

```ts
interface Product {
  name: string
  price: number
  tags?: string[]
}

declare const products: Product[]
```

Because it is a real `.d.ts`, VS Code's own TypeScript support completes it
while you write. The extension only reads the file: nothing is compiled,
bundled or run. Inline declarations win over the file.

### Why not TypeScript checking?

Because it would be a third language. A template expression runs in Rhai on the
server and in JavaScript in the browser: `items.len()` is rewritten to
`items.length`, `price.to_string()` to `price.toString()`, functions return
their last expression, and `fn`, `@if` and `{{ }}` are not TypeScript at all.
A real TypeScript checker would flag working templates (`len()`, `to_string()`,
`ref`, `fetch`) and miss the parts that are not expressions. The declarations
here are read as plain text for completion and hover, so they cannot disagree
with the renderer.

## The `<script>` block shows red errors

VS Code's built-in HTML language features validate `<script>` contents as
JavaScript, so rustplate's Rhai reports `Unexpected keyword or identifier.` on
a line such as `fn label(n) {`. The template is not JavaScript; turn that
validator off for the workspace:

```json
{
  "html.validate.scripts": false
}
```

Style validation stays on, because `<style>` really is CSS. `.rpl` files are
not HTML, so they never have this problem.

## Files

| Path | Responsibility |
| --- | --- |
| `extension.js` | The only file that imports `vscode`: providers, the `.d.ts` lookup and the setting. |
| `src/document.js` | Scanning: scripts, directives, declarations, annotations, cursor context, symbol resolution. |
| `src/builtins.js` | The language tables: directives, engine functions, keywords, methods. Add a name here. |
| `src/types.js` | The type reader: interfaces, aliases, members and type kinds, from `<script>` or a `.d.ts`. |
| `src/htmlData.js` | HTML attribute data from `vscode-html-languageservice` (real HTML data, per tag). |
| `src/completions.js` | Completion items from the scanned document and the type index. |
| `test/core.test.js` | `node --test` checks for the pure modules. |
| `scripts/build-vsix.py` | Builds the `.vsix` with Python, for machines without npm. |
| `syntaxes/*.tmLanguage.json` | Standalone grammar for `.rpl`, shared rules, injection into HTML. |
| `language-configuration.json` | Comments, brackets, folding and indentation for directives. |

Adding a method or a directive is a one-line change in `src/builtins.js`; the
completion and hover read the tables, and `test/core.test.js` covers the rules.

```bash
cd editors/vscode && bun install && node --test test
```

The attribute tests need the dependency installed; without it they skip and
the rest of the suite still runs green (same rule the grammar tests use).

## Template rules the extension follows

- Directives only count at the start of a line, as in the parser.
- `@end`, `@endif` and `@endfor` close the innermost open block.
- `@for (item, index) in items` introduces both names; `@for item in items`
  introduces one.
- `<script>` is evaluated once by the renderer, so its declarations are visible
  everywhere in the template.
