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
    CompletionItemKind: { Field: 10, Method: 2, Keyword: 14, Variable: 6, Class: 7, Text: 1, Function: 3, Snippet: 15 },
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
      registerCompletionProvider: (selector, provider, ...triggers) => {
        registered.push({ selector, provider, triggers });
        return { dispose() {} };
      },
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
