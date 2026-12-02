'use strict';

// Everything the editor knows about the rustplate language lives here.
//
// Adding a directive, an engine function or a method is a one-line change in
// this file: completion, hover and the documentation all read these tables.
// Keep it that way — no other module should need editing to teach the editor a
// new name.

/// Directive keyword → what it does and what completion inserts.
///
/// `@endif` / `@endfor` are accepted spellings of `@end`, and `@else` is a
/// continuation answered by the `@if` directive.
const DIRECTIVES = {
  if: {
    insertText: 'if ${1:condition}\n$0\n@end',
    snippet: true,
    summary: 'Renders the block when the expression is truthy.',
  },
  else: {
    insertText: 'else',
    summary: 'Continues an `@if` chain: `@else if …` or a bare `@else`.',
  },
  for: {
    insertText: 'for ${1:item} in ${2:items}\n$0\n@end',
    snippet: true,
    summary: 'Loops over an array: `@for item in items` or `@for (item, index) in items`.',
  },
  end: {
    insertText: 'end',
    summary: 'Closes the innermost `@if` or `@for` block.',
  },
  endif: {
    insertText: 'endif',
    summary: 'Spelling of `@end` for `@if`.',
  },
  endfor: {
    insertText: 'endfor',
    summary: 'Spelling of `@end` for `@for`.',
  },
};

/// Directive completions, in the order they are offered.
///
/// `insertText` is inserted after the `@` when one was typed, and with a
/// leading `@` when completion fills a bare keyword at the start of a line.
/// A block opener carries its matching `@end` as a snippet.
///
/// `else if` is a completion only: the word after `@` is still `else`, so it
/// resolves through `DIRECTIVES.else`.
const DIRECTIVE_COMPLETIONS = [
  { label: 'if', insertText: DIRECTIVES.if.insertText, snippet: true, summary: DIRECTIVES.if.summary },
  {
    label: 'else if',
    insertText: 'else if ${1:condition}',
    snippet: true,
    summary: 'Adds a branch to the current `@if` chain.',
  },
  { label: 'else', insertText: 'else', summary: DIRECTIVES.else.summary },
  { label: 'for', insertText: DIRECTIVES.for.insertText, snippet: true, summary: DIRECTIVES.for.summary },
  { label: 'end', insertText: 'end', summary: DIRECTIVES.end.summary },
  { label: 'endif', insertText: 'endif', summary: DIRECTIVES.endif.summary },
  { label: 'endfor', insertText: 'endfor', summary: DIRECTIVES.endfor.summary },
];

/// Functions the renderer always (or optionally) provides.
const ENGINE_FUNCTIONS = [
  {
    name: 'ref',
    signature: 'ref(value)',
    summary: 'Identity on the server. The client wraps the state snapshot in a `Proxy`, which is what makes `let items = ref([])` reactive.',
  },
  {
    name: 'fetch',
    signature: 'fetch(url)',
    summary: 'Loads data through the host\'s `Fetcher`. Without one installed the render fails with a clear error.',
  },
];

/// Types offered while `let name: ` is being written, before any template or
/// `.d.ts` declaration is added.
const COMMON_TYPES = ['string', 'number', 'boolean', 'any'];

/// Keywords of the script dialect (Rhai plus the JS-friendly aliases).
///
/// The TypeScript words (`interface`, `type`, `declare`, `export`) are
/// included because a template declares its shapes in `<script>`; typing
/// `inter` in the script block should offer `interface`.
const SCRIPT_KEYWORDS = [
  'let',
  'const',
  'var',
  'fn',
  'function',
  'for',
  'in',
  'if',
  'else',
  'while',
  'return',
  'break',
  'continue',
  'interface',
  'type',
  'declare',
  'export',
  'true',
  'false',
];

/// Methods offered after a `.`.
///
/// Only methods that work on both sides are listed: a template expression runs
/// in Rhai on the server and in JavaScript in the browser. `len()` and
/// `to_string()` are in the table because the client rewrites them to
/// `.length` and `.toString()`. Rhai-only helpers such as `contains()` or
/// `to_upper_case()` are left out on purpose — suggesting them would hand the
/// user code that breaks in the browser.
const METHODS = {
  array: [
    { label: 'len()', insertText: 'len()', detail: 'number', summary: 'Number of items. Rewritten to `.length` for the client.' },
    { label: 'push()', insertText: 'push()', detail: 'array', summary: 'Appends one item.' },
    { label: 'pop()', insertText: 'pop()', detail: 'value', summary: 'Removes and returns the last item.' },
    { label: 'join()', insertText: 'join()', detail: 'string', summary: 'Joins the items with a separator.' },
    { label: 'sort()', insertText: 'sort()', detail: 'array', summary: 'Sorts the items in place.' },
    { label: 'reverse()', insertText: 'reverse()', detail: 'array', summary: 'Reverses the items in place.' },
  ],
  string: [
    { label: 'len()', insertText: 'len()', detail: 'number', summary: 'Number of characters. Rewritten to `.length` for the client.' },
    { label: 'to_string()', insertText: 'to_string()', detail: 'string', summary: 'The same string. Rewritten to `.toString()` for the client.' },
    { label: 'trim()', insertText: 'trim()', detail: 'string', summary: 'Removes surrounding whitespace.' },
    { label: 'split()', insertText: 'split()', detail: 'array', summary: 'Splits on a separator.' },
    { label: 'replace()', insertText: 'replace()', detail: 'string', summary: 'Replaces the first occurrence of a substring.' },
  ],
  number: [
    { label: 'to_string()', insertText: 'to_string()', detail: 'string', summary: 'Formats the number. Rewritten to `.toString()` for the client.' },
  ],
  boolean: [
    { label: 'to_string()', insertText: 'to_string()', detail: 'string', summary: 'Formats the boolean. Rewritten to `.toString()` for the client.' },
  ],
};

/// Fallback for a value whose type is not known yet: the array methods are the
/// ones templates reach for most, and every entry is valid on both sides.
function methodsFor(kind) {
  return (METHODS[kind] || METHODS.array).map((method) => ({
    label: method.label,
    insertText: method.insertText,
    kind: 'method',
    detail: method.detail,
    documentation: method.summary,
  }));
}

module.exports = {
  DIRECTIVES,
  DIRECTIVE_COMPLETIONS,
  ENGINE_FUNCTIONS,
  COMMON_TYPES,
  SCRIPT_KEYWORDS,
  METHODS,
  methodsFor,
};
