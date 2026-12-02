'use strict';

// End-to-end checks of `extension.js` with a mocked `vscode` module.
//
// This is the part the pure core tests cannot cover: which providers are
// registered, which patterns they trigger on, and that the providers answer
// through the same pure core the editor uses. The mock is installed by
// intercepting `require('vscode')`, so no VS Code test host is needed.

const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const Module = require('node:module');

function makeVscode() {
  const registered = [];
  const vscode = {
    CompletionItemKind: { Field: 10, Method: 2, Keyword: 14, Variable: 6, Class: 7, Text: 1, Function: 3, Snippet: 15, Event: 23, Property: 10 },
    Position: class Position {
      constructor(line, character) {
        this.line = line;
        this.character = character;
      }
    },
    Range: class Range {
      constructor(startLine, startCharacter, endLine, endCharacter) {
        this.start = { line: startLine, character: startCharacter };
        this.end = { line: endLine, character: endCharacter };
      }
    },
    CompletionItem: class CompletionItem {
      constructor(label, kind) {
        this.label = label;
        this.kind = kind;
      }
    },
    SnippetString: class SnippetString {
      constructor(value) {
        this.value = value;
      }
    },
    Hover: class Hover {
      constructor(contents, range) {
        this.contents = contents;
        this.range = range;
      }
    },
    MarkdownString: class MarkdownString {
      constructor(value) {
        this.value = value || '';
      }
      appendMarkdown(text) {
        this.value += text;
      }
      appendText(text) {
        this.value += text;
      }
      appendCodeblock(text) {
        this.value += text;
      }
    },
    Location: class Location {
      constructor(uri, range) {
        this.uri = uri;
        this.range = range;
      }
    },
    Uri: { file: (value) => ({ fsPath: value }) },
    languages: {
      // Real API names only: a wrong name here once masked a bug where the
      // extension called `registerCompletionProvider` (which does not exist)
      // and failed to activate in a real editor.
      registerCompletionItemProvider: (selector, provider, ...triggers) => {
        registered.push({ selector, provider, triggers });
        return { dispose() {} };
      },
      registerHoverProvider: (selector, provider) => {
        registered.push({ selector, provider });
        return { dispose() {} };
      },
      registerDefinitionProvider: (selector, provider) => {
        registered.push({ selector, provider });
        return { dispose() {} };
      },
    },
    workspace: {
      workspaceFolders: [],
      getWorkspaceFolder: () => undefined,
      getConfiguration: () => ({ get: () => '' }),
      findFiles: async () => [],
      openTextDocument: async () => ({ getText: () => '' }),
      fs: { readFile: async () => new TextEncoder().encode('') },
    },
    window: {
      activeTextEditor: undefined,
      createOutputChannel: () => ({ appendLine() {} }),
    },
  };
  return { vscode, registered };
}

function loadExtension() {
  const { vscode, registered } = makeVscode();
  const originalLoad = Module._load;
  Module._load = function (request, parent, isMain) {
    if (request === 'vscode') {
      return vscode;
    }
    return originalLoad.apply(this, arguments);
  };
  try {
    const extensionPath = require.resolve('../extension');
    delete require.cache[extensionPath];
    const extension = require('../extension');
    extension.activate({ subscriptions: [], extensionUri: { fsPath: path.join(__dirname, '..') } });
  } finally {
    Module._load = originalLoad;
  }
  return { vscode, registered };
}

/// A minimal VS Code document over a string.
function makeDocument(text, languageId) {
  const lines = text.split('\n');
  const offsets = [];
  let at = 0;
  for (const line of lines) {
    offsets.push(at);
    at += line.length + 1;
  }
  return {
    languageId: languageId || 'rustplate',
    uri: { fsPath: '/tmp/test.rpl' },
    getText: () => text,
    offsetAt: (position) => offsets[position.line] + position.character,
    positionAt: (offset) => {
      let line = 0;
      while (line + 1 < lines.length && offsets[line + 1] <= offset) {
        line += 1;
      }
      return { line, character: offset - offsets[line] };
    },
    lineAt: (line) => ({ text: lines[line] }),
  };
}

function completionsFor(registered, text, needle) {
  const provider = registered.find((entry) => entry.triggers).provider;
  const document = makeDocument(text);
  const offset = text.indexOf(needle) + needle.length;
  const position = document.positionAt(offset);
  const items = provider.provideCompletionItems(document, position);
  return (Array.isArray(items) ? items : items.items).map((item) => item.label);
}

test('extension registers completion, hover and definition providers', () => {
  const { registered } = loadExtension();
  assert.ok(registered.length >= 3, 'providers are registered');

  const completion = registered.find((entry) => entry.triggers);
  assert.ok(completion, 'a completion provider is registered');
  assert.ok(completion.triggers.includes('.'), 'member completion triggers on a dot');
  assert.ok(completion.triggers.includes(':'), 'type annotation completion triggers on a colon');
  assert.ok(completion.triggers.includes('@'), 'directive completion triggers on @');

  assert.ok(registered.some((entry) => typeof entry.provider.provideHover === 'function'));
  assert.ok(registered.some((entry) => typeof entry.provider.provideDefinition === 'function'));
  assert.ok(typeof completion.provider.provideCompletionItems === 'function');
});

test('completion provider: count. offers number methods', () => {
  const { registered } = loadExtension();
  const text = '<script>\n  let count = 0\n  count.\n</script>';
  assert.deepStrictEqual(completionsFor(registered, text, 'count.'), ['to_string()']);
});

test('completion provider: product. inside a script for loop offers fields', () => {
  const { registered } = loadExtension();
  const text = [
    '<script>',
    '  interface Product {',
    '    name: string',
    '    price: number',
    '  }',
    '  let products: Product[] = []',
    '  for product in products {',
    '    product.',
    '  }',
    '</script>',
  ].join('\n');
  assert.deepStrictEqual(completionsFor(registered, text, 'product.'), ['name', 'price']);
});

test('completion provider: bare if at line start offers the @if block', () => {
  const { registered } = loadExtension();
  const provider = registered.find((entry) => entry.triggers).provider;
  const text = '<template>\n  if\n</template>';
  const document = makeDocument(text);
  const offset = text.indexOf('\n  if') + '\n  if'.length;
  const items = provider.provideCompletionItems(document, document.positionAt(offset));
  const found = items.map((item) => item.label);
  assert.ok(found.includes('if'), found.join(', '));
  const ifItem = items.find((item) => item.label === 'if');
  assert.ok(
    ifItem.insertText && ifItem.insertText.value.includes('@if'),
    'the if item inserts an @if block'
  );
});

test('completion provider: interface field type offers declared types', () => {
  const { registered } = loadExtension();
  const text = [
    '<script>',
    '  interface Product {',
    '    name: string',
    '  }',
    '  interface Order {',
    '    item: ',
    '  }',
    '</script>',
  ].join('\n');
  const found = completionsFor(registered, text, 'item: ');
  assert.ok(found.includes('Product'), found.join(', '));
  assert.ok(found.includes('string'), found.join(', '));
});

test('hover provider reports the loop variable type', () => {
  const { registered } = loadExtension();
  const provider = registered.find((entry) => typeof entry.provider.provideHover === 'function').provider;
  const text = [
    '<script>',
    '  interface Product {',
    '    name: string',
    '    price: number',
    '  }',
    '  let products: Product[] = []',
    '  for product in products {',
    '    product.',
    '  }',
    '</script>',
  ].join('\n');
  const document = makeDocument(text);
  const offset = text.indexOf('product.') + 3;
  const hover = provider.provideHover(document, document.positionAt(offset));
  assert.ok(hover, 'hover answers for a loop variable');
  const rendered = Array.isArray(hover.contents) ? hover.contents.map((part) => part.value).join(' ') : hover.contents.value;
  assert.ok(rendered.includes('Product'), rendered);
});

test('hover provider shows the fn signature with its return type', () => {
  const { registered } = loadExtension();
  const provider = registered.find((entry) => typeof entry.provider.provideHover === 'function').provider;
  const text = [
    '<script>',
    '  let count = 0',
    '  fn label(n: number): string {',
    '    "p" + n',
    '  }',
    '</script>',
    '<template>',
    '  {{ label(count) }}',
    '</template>',
  ].join('\n');
  const document = makeDocument(text);
  const offset = text.indexOf('label(count)') + 2;
  const hover = provider.provideHover(document, document.positionAt(offset));
  assert.ok(hover, 'hover answers for a fn call');
  const rendered = Array.isArray(hover.contents) ? hover.contents.map((part) => part.value).join(' ') : hover.contents.value;
  assert.ok(rendered.includes('fn label(n: number): string'), rendered);
  assert.ok(rendered.includes('Returns `string`'), rendered);
});

test('completion provider: product. inside @click offers interface fields', () => {
  const { registered } = loadExtension();
  const text = [
    '<script>',
    '  interface Product {',
    '    name: string',
    '    price: number',
    '    tags: string[]',
    '  }',
    '  let products: Product[] = []',
    '</script>',
    '<template>',
    '  @for product in products',
    '  <button @click="product.">x</button>',
    '  @end',
    '</template>',
  ].join('\n');
  const found = completionsFor(registered, text, '@click="product.');
  assert.ok(found.includes('name'), found.join(', '));
  assert.ok(found.includes('price'), found.join(', '));
  assert.ok(found.includes('tags'), found.join(', '));
});

test('completion provider: res. after fetch() offers data and status', () => {
  const { registered } = loadExtension();
  const text = [
    '<script>',
    '  let res = fetch("/api/products")',
    '  res.',
    '</script>',
  ].join('\n');
  const found = completionsFor(registered, text, 'res.');
  assert.ok(found.includes('data'), found.join(', '));
  assert.ok(found.includes('status'), found.join(', '));
});

test('completion provider: .rpl offers attribute names, .html does not', () => {
  const { registered } = loadExtension();
  const provider = registered.find((entry) => entry.triggers).provider;
  const text = [
    '<script>',
    '  let count = 0',
    '</script>',
    '<template>',
    '  <button cl',
    '</template>',
  ].join('\n');
  const offset = text.indexOf('<button cl') + '<button cl'.length;

  const rpl = makeDocument(text);
  const items = provider.provideCompletionItems(rpl, rpl.positionAt(offset));
  const found = (Array.isArray(items) ? items : items.items).map((item) => item.label);
  assert.ok(found.includes('class'), found.join(', '));
  assert.ok(found.includes('id'), found.join(', '));

  // In `.html`, VS Code's own provider lists attributes with per-tag value
  // hints; the extension stays out of the way instead of duplicating it.
  const html = makeDocument(text, 'html');
  const none = provider.provideCompletionItems(html, html.positionAt(offset));
  assert.deepStrictEqual(Array.isArray(none) ? none : none.items, []);
});

test('completion provider: @ inside a tag offers event names', () => {
  const { registered } = loadExtension();
  const text = [
    '<script>',
    '  let count = 0',
    '</script>',
    '<template>',
    '  <button @cl',
    '</template>',
  ].join('\n');
  const found = completionsFor(registered, text, '<button @cl');
  assert.ok(found.includes('click'), found.join(', '));
  assert.ok(found.includes('input'), found.join(', '));
});

test('hover provider shows the event summary on @click', () => {
  const { registered } = loadExtension();
  const provider = registered.find((entry) => typeof entry.provider.provideHover === 'function').provider;
  const text = [
    '<script>',
    '  let count = 0',
    '</script>',
    '<template>',
    '  <button @click="count++">x</button>',
    '</template>',
  ].join('\n');
  const document = makeDocument(text);
  const offset = text.indexOf('@click') + 3;
  const hover = provider.provideHover(document, document.positionAt(offset));
  assert.ok(hover, 'hover answers for an event attribute');
  const rendered = Array.isArray(hover.contents) ? hover.contents.map((part) => part.value).join(' ') : hover.contents.value;
  assert.ok(rendered.includes('`@click`'), rendered);
  assert.ok(rendered.includes('event attribute'), rendered);
  assert.ok(rendered.includes('clicked'), rendered);
});

test('hover provider shows the field of a fetch response', () => {
  const { registered } = loadExtension();
  const provider = registered.find((entry) => typeof entry.provider.provideHover === 'function').provider;
  const text = [
    '<script>',
    '  let res = fetch("/api/products")',
    '  let status = res.status',
    '</script>',
  ].join('\n');
  const document = makeDocument(text);
  const offset = text.indexOf('res.status') + 6;
  const hover = provider.provideHover(document, document.positionAt(offset));
  assert.ok(hover, 'hover answers for a fetch response field');
  const rendered = Array.isArray(hover.contents) ? hover.contents.map((part) => part.value).join(' ') : hover.contents.value;
  assert.ok(rendered.includes('`status`'), rendered);
  assert.ok(rendered.includes('field of `FetchResponse`'), rendered);
  assert.ok(rendered.includes('Type: `number`'), rendered);
});

test('hover provider shows the field type on an interface member', () => {
  const { registered } = loadExtension();
  const provider = registered.find((entry) => typeof entry.provider.provideHover === 'function').provider;
  const text = [
    '<script>',
    '  interface Product {',
    '    name: string',
    '    price: number',
    '  }',
    '  let products: Product[] = []',
    '</script>',
    '<template>',
    '  @for product in products',
    '  {{ product.name }}',
    '  @end',
    '</template>',
  ].join('\n');
  const document = makeDocument(text);
  const offset = text.indexOf('product.name') + 'product.na'.length;
  const hover = provider.provideHover(document, document.positionAt(offset));
  assert.ok(hover, 'hover answers for a field');
  const rendered = Array.isArray(hover.contents) ? hover.contents.map((part) => part.value).join(' ') : hover.contents.value;
  assert.ok(rendered.includes('`name`'), rendered);
  assert.ok(rendered.includes('field of `Product`'), rendered);
  assert.ok(rendered.includes('Type: `string`'), rendered);
});

test('hover provider shows the method of a primitive', () => {
  const { registered } = loadExtension();
  const provider = registered.find((entry) => typeof entry.provider.provideHover === 'function').provider;
  const text = [
    '<script>',
    '  let count = 0',
    '</script>',
    '<template>',
    '  {{ count.to_string() }}',
    '</template>',
  ].join('\n');
  const document = makeDocument(text);
  const offset = text.indexOf('to_string') + 3;
  const hover = provider.provideHover(document, document.positionAt(offset));
  assert.ok(hover, 'hover answers for a primitive method');
  const rendered = Array.isArray(hover.contents) ? hover.contents.map((part) => part.value).join(' ') : hover.contents.value;
  assert.ok(rendered.includes('method of `number`'), rendered);
  assert.ok(rendered.includes('to_string'), rendered);
});
