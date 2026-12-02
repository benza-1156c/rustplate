'use strict';

// Completion items for a template, computed from the document text alone.
//
// `vscode` is not imported: `completionsFor(text, offset, { types })` returns
// plain objects, so the rules are testable with `node --test` and the extension
// only has to turn them into `vscode.CompletionItem`s.

const {
  DIRECTIVE_COMPLETIONS,
  ENGINE_FUNCTIONS,
  COMMON_TYPES,
  SCRIPT_KEYWORDS,
  EVENTS,
  methodsFor,
} = require('./builtins');
const { attributesForTag } = require('./htmlData');
const {
  contextAt,
  declarations,
  lastIdentifier,
  memberAt,
  nameType,
  scopeAt,
  fnSignature,
} = require('./document');
const { primitiveKind } = require('./types');

/// All completions for the cursor at `offset`.
function completionsFor(text, offset, options) {
  const types = options && options.types;
  const context = contextAt(text, offset, options);

  if (context.kind === 'none') {
    return [];
  }
  if (context.kind === 'directive') {
    return directiveItems(false);
  }
  if (context.kind === 'bareDirective') {
    return directiveItems(true);
  }
  if (context.kind === 'eventAttribute') {
    return eventItems();
  }
  if (context.kind === 'attribute') {
    return attributeItems(context.tag);
  }
  if (context.kind === 'typeAnnotation') {
    return typeItems(types);
  }

  const member = memberAt(text, offset);

  if (member) {
    return memberItems(
      nameType(text, member.receiver, offset, types ? types.globals : undefined),
      types
    );
  }

  const items = [];
  if (context.kind === 'script') {
    items.push(...keywordItems());
  }
  items.push(...engineItems());
  items.push(...declarationItems(text, types));
  for (const variable of scopeAt(text, offset)) {
    items.push(loopItem(variable, text, offset, types));
  }

  return unique(items);
}

/// Type names offered after `let name: ` in a script block.
///
/// The template's own `interface` / `type` declarations come first, followed
/// by the built-in primitives. `.d.ts` declarations are part of `types` too,
/// so a workspace can share a shape between templates.
function typeItems(types) {
  const items = [];

  if (types) {
    for (const [name, members] of types.interfaces) {
      const fields = members
        .map((member) => '* `' + member.name + '`: `' + member.type + '`')
        .join('\n');
      const documentation = fields
        ? 'Declared in the template:\n\n' + fields
        : 'Declared in the template.';

      items.push({ label: name, kind: 'class', detail: 'declared type', documentation: documentation });
      items.push({
        label: name + '[]',
        kind: 'class',
        detail: 'array of ' + name,
        documentation: documentation,
      });
    }

    for (const [name, type] of types.aliases) {
      items.push({
        label: name,
        kind: 'class',
        detail: 'type alias',
        documentation: '`' + name + ' = ' + type + '`',
      });
    }
  }

  for (const name of COMMON_TYPES) {
    items.push({ label: name, kind: 'keyword', detail: 'built-in type' });
  }

  return unique(items);
}

/// `@` at the start of a line, or a bare `if` when `bare` is true.
///
/// A block opener expands to the whole `… @end` pair; `bare` adds the leading
/// `@` that the user did not type.
function directiveItems(bare) {
  return DIRECTIVE_COMPLETIONS.map((directive) => ({
    label: directive.label,
    insertText: (bare ? '@' : '') + directive.insertText,
    snippet: Boolean(directive.snippet),
    kind: 'keyword',
    detail: 'rustplate directive',
    documentation: directive.summary,
  }));
}

/// Event attribute names for `@<event>="handler"` inside a tag.
///
/// Each item inserts the whole attribute as a snippet: the engine requires
/// `="handler"`, so completing only the name would leave invalid syntax.
function eventItems() {
  return Object.keys(EVENTS).map((name) => ({
    label: name,
    insertText: name + '="${1:handler}"',
    snippet: true,
    kind: 'event',
    detail: 'event attribute',
    documentation: EVENTS[name],
  }));
}

/// HTML attribute names in attribute position inside a tag (`<button cl…`).
///
/// The names and documentation come from `htmlData`, which reads
/// `vscode-html-languageservice` (`provideAttributes(tag)` — the tag's own
/// attributes plus the global ones). Boolean attributes insert their bare
/// name; the rest insert `name=""` with the cursor in the quotes. In
/// `.html`, VS Code's own provider lists the same attributes with per-tag
/// value hints, and this context stays off (`options.attributes` is set
/// for `.rpl` only).
function attributeItems(tag) {
  return attributesForTag(tag).map((attribute) => ({
    label: attribute.name,
    insertText: attribute.boolean ? attribute.name : attribute.name + '="${1}"',
    snippet: !attribute.boolean,
    kind: 'property',
    detail: 'html attribute',
    documentation: attribute.summary,
  }));
}

function keywordItems() {
  return SCRIPT_KEYWORDS.map((keyword) => ({
    label: keyword,
    kind: 'keyword',
    detail: 'script keyword',
  }));
}

function engineItems() {
  return ENGINE_FUNCTIONS.map((fn) => ({
    label: fn.name,
    insertText: fn.name + '()',
    kind: 'function',
    detail: fn.signature,
    documentation: fn.summary,
  }));
}

/// Names from `<script>`, with their declared type when there is one.
function declarationItems(text, types) {
  return declarations(text).map((declared) => {
    const isFunction = declared.keyword === 'fn' || declared.keyword === 'function';

    if (isFunction) {
      // A function completes with its declared signature, so the return type
      // is visible before the user inserts it: `fn label(n: number): string`.
      const signature = fnSignature(declared);
      let documentation = '`' + declared.name + '` — `' + signature + '`';
      if (declared.params && declared.params.length > 0) {
        documentation +=
          '\n\n' +
          declared.params
            .map((param) => '- `' + param.name + '`' + (param.type ? ': `' + param.type + '`' : ''))
            .join('\n');
      }
      if (declared.returnType) {
        documentation += '\n\nReturns `' + declared.returnType + '`.';
      }
      return {
        label: declared.name,
        kind: 'function',
        detail: signature,
        documentation: documentation,
      };
    }

    const type =
      declared.type || (types ? types.typeOf(declared.name) : undefined) || declared.inferred;

    return {
      label: declared.name,
      kind: 'variable',
      detail: [declared.keyword, type].filter(Boolean).join(' · '),
      documentation: type ? '`' + declared.name + '` — `' + type + '`' : undefined,
    };
  });
}

/// A variable introduced by `@for`.
function loopItem(variable, text, offset, types) {
  const source = lastIdentifier(variable.source);
  const sourceType = nameType(text, source, offset, types ? types.globals : undefined);

  return {
    label: variable.name,
    kind: 'variable',
    detail: variable.isIndex
      ? 'index · number'
      : 'item' + (sourceType ? ' · ' + elementLabel(sourceType) : ''),
    documentation: '`' + variable.name + '` from `' + variable.header.replace(/^@/, '') + '`',
  };
}

function elementLabel(typeText) {
  return typeText.endsWith('[]') ? typeText.slice(0, -2) : typeText;
}

/// Fields of the receiver's declared type, or the portable method table.
function memberItems(typeText, types) {
  if (types && typeText) {
    const members = types.membersOf(typeText);
    if (members.length > 0) {
      return members.map((member) => ({
        label: member.kind === 'method' ? member.name + '(' + member.params + ')' : member.name,
        insertText: member.kind === 'method' ? member.name + '()' : member.name,
        kind: member.kind === 'method' ? 'method' : 'field',
        detail: member.type + (member.optional ? ' | undefined' : ''),
        documentation: '`' + member.name + '` on `' + types.resolve(typeText) + '`',
      }));
    }
  }

  // With no index, primitive kinds still work: they need only the type
  // string (`let count = 0` → `number` → `to_string()`).
  const kind = types ? types.kindOf(typeText) : primitiveKind(typeText) || 'unknown';
  return methodsFor(kind);
}

/// Drop repeats: a loop variable shadows a script name with the same label.
function unique(items) {
  const seen = new Set();
  return items.filter((item) => {
    const key = item.kind + ':' + item.label;
    if (seen.has(key)) {
      return false;
    }
    seen.add(key);
    return true;
  });
}

module.exports = { completionsFor, directiveItems, memberItems };
