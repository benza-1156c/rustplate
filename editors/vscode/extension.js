'use strict';

// Rustplate editor support: go-to-definition, hover and completion for template
// expressions, directives and the script dialect.
//
// This file is the only place that imports `vscode`. The scanning rules,
// completion items and the `.d.ts` reader live in `src/` as plain CommonJS
// with no build step, so the packaged extension runs exactly the files
// that are committed and `node --test` can exercise them. The single
// dependency is `vscode-html-languageservice`, which supplies the HTML
// attribute data for tag completion (see `src/htmlData.js`).

const fs = require('fs');
const path = require('path');
const vscode = require('vscode');

const { completionsFor } = require('./src/completions');
const {
  declarations,
  findSymbol,
  fnSignature,
  isTemplate,
  nameType,
  resolveMember,
  scripts,
  symbolAt,
} = require('./src/document');
const { methodsFor } = require('./src/builtins');
const { TypeIndex } = require('./src/types');

/// Name of the declaration file looked up next to the workspace when the
/// `rustplate.typesFile` setting is empty.
const TYPES_FILENAME = 'rustplate.d.ts';

/// How deep the lookup walks a workspace folder.
const TYPES_SEARCH_DEPTH = 4;

const SKIPPED_DIRECTORIES = new Set(['node_modules', '.git', 'target', 'dist', 'build']);

const COMPLETION_KINDS = {
  class: vscode.CompletionItemKind.Class,
  keyword: vscode.CompletionItemKind.Keyword,
  event: vscode.CompletionItemKind.Event,
  property: vscode.CompletionItemKind.Property,
  function: vscode.CompletionItemKind.Function,
  variable: vscode.CompletionItemKind.Variable,
  field: vscode.CompletionItemKind.Field,
  method: vscode.CompletionItemKind.Method,
};

/// Workspace folder of the document, if any.
function workspaceRootFor(document) {
  const folder = vscode.workspace.getWorkspaceFolder(document.uri);
  return folder ? folder.uri.fsPath : undefined;
}

/// The `rustplate.typesFile` setting, resolved against the workspace.
function configuredTypesFile(document) {
  const setting = vscode.workspace
    .getConfiguration('rustplate', document.uri)
    .get('typesFile', '');
  if (!setting) {
    return undefined;
  }

  const base = workspaceRootFor(document);
  const file = path.isAbsolute(setting)
    ? setting
    : path.join(base || path.dirname(document.uri.fsPath), setting);

  return fs.existsSync(file) ? file : undefined;
}

/// `rustplate.d.ts` in the workspace root, in `types/`, or nearby.
function nearbyTypesFile(document) {
    const root = workspaceRootFor(document);
    if (!root) {
        return undefined;
    }

    if (nearbyCache.root === root) {
        return nearbyCache.file;
    }

    for (const candidate of [path.join(root, TYPES_FILENAME), path.join(root, 'types', TYPES_FILENAME)]) {
        if (fs.existsSync(candidate)) {
            nearbyCache = { root: root, file: candidate };
            return candidate;
        }
    }

    const found = searchForTypes(root);
    nearbyCache = { root: root, file: found };
    return found;
}

/// A workspace's declarations file does not change just because the document
/// does, so the breadth-first search runs once per root.
let nearbyCache = { root: '', file: undefined };

/// Breadth-first, so a declarations file near the templates wins over a deeper
/// one (a sample shipped inside a tool's folder, for example).
function searchForTypes(root) {
  let level = [root];

  for (let depth = 0; depth <= TYPES_SEARCH_DEPTH && level.length > 0; depth += 1) {
    const next = [];

    for (const directory of level) {
      let entries;
      try {
        entries = fs.readdirSync(directory, { withFileTypes: true });
      } catch (error) {
        continue;
      }

      for (const entry of entries) {
        if (entry.isFile() && entry.name === TYPES_FILENAME) {
          return path.join(directory, entry.name);
        }
      }

      for (const entry of entries) {
        if (entry.isDirectory() && !SKIPPED_DIRECTORIES.has(entry.name)) {
          next.push(path.join(directory, entry.name));
        }
      }
    }

    level = next;
  }

  return undefined;
}

/// Parsed declarations, cached by path and modification time.
let typesCache = { file: '', mtimeMs: 0, size: 0, index: TypeIndex.parse('') };

function typesFromFile(file) {
  try {
    const stat = fs.statSync(file);
    if (typesCache.file === file && typesCache.mtimeMs === stat.mtimeMs && typesCache.size === stat.size) {
      return typesCache.index;
    }

    const index = TypeIndex.parse(fs.readFileSync(file, 'utf8'));
    typesCache = { file: file, mtimeMs: stat.mtimeMs, size: stat.size, index: index };
    return index;
  } catch (error) {
    return undefined;
  }
}

/// The type declarations that apply to `document`: a `rustplate.d.ts` file,
/// then `interface` / `type` declarations and typed `let` lines written inside
/// the template itself, later declarations winning.
function typeIndexFor(document) {
    const file = configuredTypesFile(document) || nearbyTypesFile(document);
    const stamp = fileStamp(file);
    const key = document.uri.toString();
    if (
        typeIndexCache.key === key &&
        typeIndexCache.version === document.version &&
        typeIndexCache.file === file &&
        typeIndexCache.stamp === stamp
    ) {
        return typeIndexCache.index;
    }

    const text = document.getText();
    const fromFile = file ? typesFromFile(file) || TypeIndex.parse('') : TypeIndex.parse('');
    const declared = declarations(text);

  // Copy: `fromFile` is cached and must stay exactly the file's declarations.
  const combined = new TypeIndex(
    new Map(fromFile.interfaces),
    new Map(fromFile.aliases),
    new Map(fromFile.globals)
  );

  for (const script of scripts(text)) {
    combined.extend(TypeIndex.parse(script.code));
  }
  for (const name of declared) {
    if (name.type) {
      combined.globals.set(name.name, name.type);
    } else if (name.inferred && !combined.globals.has(name.name)) {
      // `let count = 0` types `count` as a number even without an
      // annotation or a `.d.ts` entry, so `count.` offers `to_string()`.
      // An explicit `.d.ts` declaration (already in `combined`) wins.
      combined.globals.set(name.name, name.inferred);
    }
  }
    typeIndexCache = {
        key: key,
        version: document.version,
        file: file,
        stamp: stamp,
        index: combined,
    };
    return combined;
}

/// Modification time of the declarations file, so editing it invalidates the
/// cached index even when the template did not change.
function fileStamp(file) {
    if (!file) {
        return '';
    }
    try {
        const stat = fs.statSync(file);
        return String(stat.mtimeMs) + ':' + String(stat.size);
    } catch (error) {
        return '';
    }
}

/// Last combined index, keyed by document version and declarations file.
let typeIndexCache = { key: '', version: -1, file: undefined, stamp: '', index: TypeIndex.parse('') };

/// Markdown list of an interface's members.
function memberLines(members) {
  return members
    .map((member) => '* `' + member.name + (member.kind === 'method' ? '()' : '') + '`: `' + member.type + '`')
    .join('\n');
}

/// Append a type's members, following `T[]` to the element type `T`.
function appendMembers(contents, index, type) {
  const resolved = index.resolve(type);
  const members = index.membersOf(resolved);
  if (members.length > 0) {
    contents.appendMarkdown('\n\n**`' + resolved + '`**\n\n' + memberLines(members));
    return;
  }

  const element = index.elementOf(resolved);
  if (!element) {
    return;
  }

  const elementMembers = index.membersOf(element);
  if (elementMembers.length > 0) {
    contents.appendMarkdown('\n\n**`' + element + '[]`** — each item is a `' + element + '`\n\n' + memberLines(elementMembers));
  }
}

/// Hover for an interface or alias name declared in the template or a `.d.ts`.
function interfaceHover(document, word, index) {
  const range = new vscode.Range(document.positionAt(word.start), document.positionAt(word.end));
  const contents = new vscode.MarkdownString();

  const alias = index.aliases.get(word.name);
  if (alias) {
    contents.appendMarkdown('```ts\ntype ' + word.name + ' = ' + alias + '\n```');
  } else {
    contents.appendMarkdown('```ts\ninterface ' + word.name + '\n```');
  }

  const members = index.membersOf(word.name);
  if (members.length > 0) {
    contents.appendMarkdown('\n\n' + memberLines(members));
  }

  return new vscode.Hover(contents, range);
}

class RustplateDefinitionProvider {
  provideDefinition(document, position) {
    if (!isTemplate(document)) {
      return undefined;
    }

    const found = findSymbol(document.getText(), document.offsetAt(position));
    if (!found) {
      return undefined;
    }

    if (found.kind === 'directive') {
      // A directive is documented by the extension; it has no definition in the
      // workspace to jump to.
      return undefined;
    }

    return new vscode.Location(document.uri, document.positionAt(found.offset));
  }
}

class RustplateHoverProvider {
  provideHover(document, position) {
    if (!isTemplate(document)) {
      return undefined;
    }

    const text = document.getText();
    const offset = document.offsetAt(position);
    const types = typeIndexFor(document);

    const word = symbolAt(text, offset);
    if (word && (types.interfaces.has(word.name) || types.aliases.has(word.name))) {
      return interfaceHover(document, word, types);
    }

    // `product.name`: hovering the member shows the field's declared type.
    // This runs before findSymbol, so a field that shares a name with a
    // script variable still resolves as a member — positionally it is one.
    const memberFound = resolveMember(text, offset);
    if (memberFound) {
      const receiverType = nameType(text, memberFound.receiver, offset, types.globals);
      if (receiverType) {
        const range = new vscode.Range(
          document.positionAt(memberFound.start),
          document.positionAt(memberFound.end)
        );
        const contents = new vscode.MarkdownString();
        const resolved = types.resolve(receiverType);

        const member = types
          .membersOf(resolved)
          .find((entry) => entry.name === memberFound.name);
        if (member) {
          contents.appendMarkdown(
            '`' + member.name + (member.kind === 'method' ? '()' : '') + '` — ' +
              (member.kind === 'method' ? 'method' : 'field') +
              ' of `' + resolved + '`\n\nType: `' + member.type + '`' +
              (member.optional ? ' | undefined' : '')
          );
          return new vscode.Hover(contents, range);
        }

        // Primitive and array methods come from the portable table, the
        // same one member completion offers: `count.to_string()`.
        const kind = types.kindOf(receiverType);
        const method =
          kind === 'interface' || kind === 'unknown'
            ? undefined
            : methodsFor(kind).find((entry) => entry.label === memberFound.name + '()');
        if (method) {
          contents.appendMarkdown(
            '`' + memberFound.name + '()` — method of `' + resolved + '`\n\n' + method.summary
          );
          return new vscode.Hover(contents, range);
        }
      }
    }

    const found = findSymbol(text, offset);
    if (!found) {
      return undefined;
    }

    const range = new vscode.Range(
      document.positionAt(found.start),
      document.positionAt(found.end)
    );
    const contents = new vscode.MarkdownString();

    if (found.kind === 'directive') {
      contents.appendMarkdown('`@' + found.name + '` — rustplate directive\n\n');
      contents.appendMarkdown(found.directive.summary);
      return new vscode.Hover(contents, range);
    }

    // `@click`: an event attribute, documented by the table, not a directive.
    if (found.kind === 'event') {
      contents.appendMarkdown('`@' + found.name + '` — event attribute\n\n');
      contents.appendMarkdown(found.summary);
      return new vscode.Hover(contents, range);
    }

    // A script `fn` hovers with its declared signature, including the return
    // type: `fn label(n: number): string`.
    if (found.kind === 'script' && (found.keyword === 'fn' || found.keyword === 'function')) {
      const declared = declarations(text).find((candidate) => candidate.name === found.name);
      if (declared) {
        contents.appendMarkdown('`' + found.name + '` — script function\n\n');
        contents.appendCodeblock(fnSignature(declared), 'rust');
        if (declared.returnType) {
          contents.appendMarkdown('\n\nReturns `' + declared.returnType + '`');
        }
        return new vscode.Hover(contents, range);
      }
    }

    const type = nameType(text, found.name, offset, types.globals);

    if (found.kind === 'loop') {
      const inTemplate = found.header && found.header.trim().startsWith('@');
      contents.appendMarkdown(
        '`' + found.name + '` — ' + (inTemplate ? '`@for` loop variable' : 'script loop variable')
      );
      if (found.header) {
        contents.appendCodeblock(found.header, 'html');
      }
    } else {
      contents.appendMarkdown('`' + found.name + '` — declared in `<script>` with `' + found.keyword + '`');
    }

    if (type) {
      contents.appendMarkdown('\n\nType: `' + type + '`');
      appendMembers(contents, types, type);
    }

    return new vscode.Hover(contents, range);
  }
}

class RustplateCompletionProvider {
  provideCompletionItems(document, position) {
    if (!isTemplate(document)) {
      return [];
    }

    // Bare `if` / `for` at the start of a line completes the whole block.
    // This is offered in `.html` templates too: a line containing only a
    // directive keyword is a strong signal, and `isTemplate` above already
    // keeps the provider out of ordinary HTML pages.
    const items = completionsFor(document.getText(), document.offsetAt(position), {
      types: typeIndexFor(document),
      bareDirectives: true,
      // Attribute-name completion is for `.rpl` only: in `.html`, VS Code's
      // own provider lists attributes with per-tag value hints, and the
      // providers would duplicate each other.
      attributes: document.languageId === 'rustplate',
    });
    const line = document.lineAt(position.line);
    const wordLength = /[A-Za-z0-9_$]*$/.exec(line.text.slice(0, position.character))[0].length;
    const range = new vscode.Range(
      position.line,
      position.character - wordLength,
      position.line,
      position.character
    );

    return items.map((item) => {
      const completion = new vscode.CompletionItem(
        item.label,
        COMPLETION_KINDS[item.kind] || vscode.CompletionItemKind.Text
      );
      // Without this VS Code merges our items with word-based completion
      // and sorts everything alphabetically, burying `to_string()` or
      // interface fields under thousands of words from the document.
      completion.sortText = '0' + item.label;
      completion.range = range;
      if (item.snippet) {
        completion.insertText = new vscode.SnippetString(item.insertText);
      } else if (item.insertText) {
        completion.insertText = item.insertText;
      }
      if (item.detail) {
        completion.detail = item.detail;
      }
      if (item.documentation) {
        completion.documentation = new vscode.MarkdownString(item.documentation);
      }
      return completion;
    });
  }
}

function activate(context) {
  const selector = [{ language: 'rustplate' }, { language: 'html' }];
  console.log('Rustplate: extension activated');

  context.subscriptions.push(
    vscode.languages.registerDefinitionProvider(selector, new RustplateDefinitionProvider()),
    vscode.languages.registerHoverProvider(selector, new RustplateHoverProvider()),
    vscode.languages.registerCompletionItemProvider(
      selector,
      new RustplateCompletionProvider(),
      '.',
      '@',
      '{',
      ':'
    )
  );
}

function deactivate() {}

module.exports = {
  activate: activate,
  deactivate: deactivate,
  // Exported for the extension's own checks: no `vscode` needed to exercise the
  // scanning and scoping rules.
  isTemplate: isTemplate,
  findSymbol: findSymbol,
};
