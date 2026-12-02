'use strict';

// TextMate tokenization checks for the Rustplate grammars.
//
// These need `vscode-textmate` + `vscode-oniguruma`, which are not
// dependencies of the extension, so the file skips itself when they are not
// installed (`bun add vscode-textmate vscode-oniguruma` in a scratch project,
// or the VS Code test host, which bundles both). The assertions compare
// scope names, which is how the highlighting the user sees is decided.

const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const SYNTAXES = path.join(__dirname, '..', 'syntaxes');

function loadModule(name) {
  try {
    return require(name);
  } catch (_) {
    return undefined;
  }
}

async function tokenize() {
  const textmate = loadModule('vscode-textmate');
  const oniguruma = loadModule('vscode-oniguruma');
  if (!textmate || !oniguruma) {
    return undefined;
  }

  let wasm;
  const candidates = [
    path.join(__dirname, '..', 'node_modules', 'vscode-oniguruma', 'release', 'onig.wasm'),
    '/tmp/tmtest/node_modules/vscode-oniguruma/release/onig.wasm',
  ];
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) {
      wasm = candidate;
      break;
    }
  }
  if (!wasm) {
    return undefined;
  }

  await oniguruma.loadWASM(fs.readFileSync(wasm).buffer);
  const onigLib = Promise.resolve({
    createOnigScanner: (patterns) => new oniguruma.OnigScanner(patterns),
    createOnigString: (text) => new oniguruma.OnigString(text),
  });

  // The suite runs in plain Node, where the built-in `source.js` / HTML
  // grammars are not available. They are only needed as the JS engine behind
  // the Rustplate ones, so a minimal stand-in that still tokenizes strings
  // and comment markers is enough to prove the Rustplate scopes win.
  const grammars = {
    'text.rustplate': read('rustplate.tmLanguage.json'),
    'source.rustplate.inline': read('rustplate.inline.tmLanguage.json'),
    'source.rustplate.script': read('rustplate.script.tmLanguage.json'),
    'source.rustplate.script-injection': read('rustplate.script-injection.tmLanguage.json'),
  };
  // Prefer VS Code's real JS grammar when the test host provides it.
  const jsGrammar = findBuiltInJs();
  if (jsGrammar) {
    grammars['source.js'] = JSON.parse(fs.readFileSync(jsGrammar, 'utf8'));
    grammars['text.html.basic'] = JSON.parse(
      fs.readFileSync(path.join(path.dirname(jsGrammar), '..', '..', 'html', 'syntaxes', 'html.tmLanguage.json'), 'utf8')
    );
    grammars['source.css'] = JSON.parse(
      fs.readFileSync(path.join(path.dirname(jsGrammar), '..', '..', 'css', 'syntaxes', 'css.tmLanguage.json'), 'utf8')
    );
  } else {
    grammars['source.js'] = {
      scopeName: 'source.js',
      patterns: [
        { match: '"[^"\\n]*"', name: 'string.quoted.double.js' },
        { match: '\\b(let|var|const)\\b', name: 'keyword.declaration.js' },
        { match: '\\b(for|if|while)\\b', name: 'keyword.control.js' },
        { match: '[A-Za-z_$][A-Za-z0-9_$]*', name: 'variable.other.readwrite.js' },
        { match: '[()+*/-]', name: 'keyword.operator.js' },
      ],
    };
  }

  const registry = new textmate.Registry({
    onigLib,
    loadGrammar: async (scope) => grammars[scope],
    getInjections: (scope) => (scope === 'source.js' ? ['source.rustplate.script-injection'] : undefined),
  });
  const grammar = await registry.loadGrammar('text.rustplate');
  return (text) => {
    let previous = null;
    const lines = text.split('\n').map((line) => {
      const result = grammar.tokenizeLine(line, previous);
      previous = result.ruleStack;
      return result.tokens.map((token) => ({
        text: line.slice(token.startIndex, token.endIndex),
        scopes: token.scopes,
      }));
    });
    return lines;
  };
}

function read(name) {
  return JSON.parse(fs.readFileSync(path.join(SYNTAXES, name), 'utf8'));
}

function findBuiltInJs() {
  const candidates = [
    '/opt/vscodium-bin/resources/app/extensions/javascript/syntaxes/JavaScript.tmLanguage.json',
    '/usr/share/code/resources/app/extensions/javascript/syntaxes/JavaScript.tmLanguage.json',
  ];
  return candidates.find((candidate) => fs.existsSync(candidate));
}

function findScope(lines, needle) {
  for (const line of lines) {
    for (const token of line) {
      if (token.text.trim() && needle.includes(token.text.trim()) && token.scopes.some((scope) => scope.includes('rustplate'))) {
        return token.scopes;
      }
    }
  }
  return undefined;
}

test('grammar: script for and fn are Rustplate keywords', async (t) => {
  const tokenizeLine = await tokenize();
  if (!tokenizeLine) {
    t.skip('vscode-textmate is not installed');
    return;
  }

  const forLoop = findScope(tokenizeLine('<script>\nfor product in products {\n}\n</script>'), 'for');
  assert.ok(forLoop && forLoop.some((scope) => scope.startsWith('keyword.control.loop.rustplate')), forLoop);

  const pair = findScope(tokenizeLine('<script>\nfor (item, i) in items {\n}\n</script>'), 'for');
  assert.ok(pair && pair.some((scope) => scope.startsWith('keyword.control.loop.rustplate')), pair);

  const fn = findScope(tokenizeLine('<script>\nfn label(n) {\n}\n</script>'), 'fn');
  assert.ok(fn && fn.some((scope) => scope.startsWith('storage.type.function.rustplate')), fn);
});

test('grammar: directives and interpolations stay Rustplate scopes', async (t) => {
  const tokenizeLine = await tokenize();
  if (!tokenizeLine) {
    t.skip('vscode-textmate is not installed');
    return;
  }

  const lines = tokenizeLine('<template>\n@if loading\n<p>{{ product.name }}</p>\n@end\n</template>');
  assert.ok(findScope(lines, '@if'));
  assert.ok(findScope(lines, '{{'));
});
