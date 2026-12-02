'use strict';

// A tiny `.d.ts` reader.
//
// It does not run TypeScript and does not check anything: it reads interfaces
// and aliases out of a declaration file and answers "what does this type have
// on it?" so completion and hover can list fields. Strings are plain text, so
// nothing in a declaration file can affect a rendered template.

/// Remove `//` and `/* */` comments, keeping newlines (member splitting and
/// the `interface` / `type` line anchors rely on them).
function stripComments(text) {
  return text.replace(/\/\*[\s\S]*?\*\/|\/\/[^\n]*/g, (comment) => comment.replace(/[^\n]/g, ' '));
}

/// Byte offset of the `}` matching the `{` at `open`, or -1.
function matchingBrace(text, open) {
  let depth = 0;
  let quote = null;

  for (let position = open; position < text.length; position += 1) {
    const character = text[position];

    if (quote) {
      if (character === quote) {
        quote = null;
      }
      continue;
    }

    if (character === '"' || character === "'" || character === '`') {
      quote = character;
      continue;
    }

    if (character === '{') {
      depth += 1;
    } else if (character === '}') {
      depth -= 1;
      if (depth === 0) {
        return position;
      }
    }
  }

  return -1;
}

/// The kind of a primitive or array type, without an index: `string`,
/// `number`, `boolean` or `array`. Used both by `TypeIndex.kindOf` and by
/// member completion when no type index is available.
function primitiveKind(type) {
  if (!type) {
    return undefined;
  }
  if (type.endsWith('[]')) {
    return 'array';
  }
  if (type === 'string') {
    return 'string';
  }
  if (['number', 'integer', 'float', 'i64', 'f64'].includes(type)) {
    return 'number';
  }
  if (type === 'bool' || type === 'boolean') {
    return 'boolean';
  }
  return undefined;
}

/// Split an interface body into member declarations. Members are separated
/// by newlines, semicolons or commas, but a separator inside parentheses,
/// brackets or braces (method parameters, generics) does not split.
function splitMembers(body) {
  const parts = [];
  let start = 0;
  let depth = 0;
  let quote = null;

  for (let position = 0; position < body.length; position += 1) {
    const character = body[position];
    if (quote) {
      if (character === quote) {
        quote = null;
      }
      continue;
    }
    if (character === '"' || character === "'" || character === '`') {
      quote = character;
      continue;
    }
    if (character === '(' || character === '[' || character === '{') {
      depth += 1;
    } else if (character === ')' || character === ']' || character === '}') {
      depth -= 1;
    } else if (depth === 0 && (character === '\n' || character === ';' || character === ',')) {
      parts.push(body.slice(start, position));
      start = position + 1;
    }
  }
  parts.push(body.slice(start));
  return parts;
}

/// Fields and methods of an interface body.
function parseMembers(body) {
  const members = [];

  for (const raw of splitMembers(body)) {
    const line = raw.trim();
    if (!line) {
      continue;
    }

    const method = /^([A-Za-z_$][A-Za-z0-9_$]*)\s*(\??)\s*\(([^)]*)\)\s*:\s*(.+)$/.exec(line);
    if (method) {
      members.push({
        name: method[1],
        optional: method[2] === '?',
        kind: 'method',
        params: method[3].trim(),
        type: method[4].trim(),
      });
      continue;
    }

    const field = /^([A-Za-z_$][A-Za-z0-9_$]*)\s*(\??)\s*:\s*(.+)$/.exec(line);
    if (field) {
      members.push({
        name: field[1],
        optional: field[2] === '?',
        kind: 'field',
        type: field[3].trim().replace(/,$/, '').trim(),
      });
    }
  }

  return members;
}

class TypeIndex {
  constructor(interfaces, aliases, globals) {
    this.interfaces = interfaces || new Map();
    this.aliases = aliases || new Map();
    /// `declare const name: Type` — types of the template's own variables.
    this.globals = globals || new Map();
  }

  /// Built-in shape of the host-provided `fetch(url)`: an axios-like
  /// response `{ data, status }`. Seeded into every parsed index, so a
  /// template never has to declare it: `let res = fetch(url)` is a
  /// `FetchResponse` and `res.data` / `res.status` complete like any
  /// interface field. `data` keeps its generic `T` — the body type the
  /// template annotates onto its own variable from `res.data`.
  static seedFetchResponse(index) {
    if (!index.interfaces.has('FetchResponse')) {
      index.interfaces.set('FetchResponse', [
        { name: 'data', optional: false, kind: 'field', type: 'T' },
        { name: 'status', optional: false, kind: 'field', type: 'number' },
      ]);
    }
    return index;
  }

  /// Read `interface Name { … }`, `type Name = …` and `export`/`declare` forms.
  static parse(text) {
    const source = stripComments(String(text || ''));
    const interfaces = new Map();
    const aliases = new Map();

    const globals = new Map();
    const globalPattern = /(?:^|\n)\s*(?:export\s+)?declare\s+(?:const|let|var)\s+([A-Za-z_$][A-Za-z0-9_$]*)\s*:\s*([^\n;]+)/g;
    let globalMatch = globalPattern.exec(source);
    while (globalMatch) {
      globals.set(globalMatch[1], globalMatch[2].trim());
      globalMatch = globalPattern.exec(source);
    }

    const interfacePattern = /(?:^|\n)\s*(?:export\s+|declare\s+)*interface\s+([A-Za-z_$][A-Za-z0-9_$]*)[^{]*\{/g;
    let match = interfacePattern.exec(source);
    while (match) {
      const open = interfacePattern.lastIndex - 1;
      const close = matchingBrace(source, open);
      if (close < 0) {
        break;
      }
      interfaces.set(match[1], parseMembers(source.slice(open + 1, close)));
      interfacePattern.lastIndex = close + 1;
      match = interfacePattern.exec(source);
    }

    const aliasPattern = /(?:^|\n)\s*(?:export\s+|declare\s+)*type\s+([A-Za-z_$][A-Za-z0-9_$]*)\s*=\s*/g;
    match = aliasPattern.exec(source);
    while (match) {
      const name = match[1];
      const valueStart = aliasPattern.lastIndex;
      const first = /\S/.exec(source.slice(valueStart));

      // `type Product = { … }` is an object type: keep its members, exactly
      // like an interface, so `product.` completes fields.
      if (first && source[valueStart + first.index] === '{') {
        const open = valueStart + first.index;
        const close = matchingBrace(source, open);
        if (close > 0) {
          interfaces.set(name, parseMembers(source.slice(open + 1, close)));
          aliasPattern.lastIndex = close + 1;
          match = aliasPattern.exec(source);
          continue;
        }
      }

      const line = /^([^\n;]+)/.exec(source.slice(valueStart));
      if (line) {
        aliases.set(name, line[1].trim());
        aliasPattern.lastIndex = valueStart + line[1].length;
      } else {
        aliasPattern.lastIndex = valueStart + 1;
      }
      match = aliasPattern.exec(source);
    }

    return TypeIndex.seedFetchResponse(new TypeIndex(interfaces, aliases, globals));
  }

  /// Add the declarations of another index, later ones winning.
  extend(other) {
    for (const [name, members] of other.interfaces) {
      this.interfaces.set(name, members);
    }
    for (const [name, type] of other.aliases) {
      this.aliases.set(name, type);
    }
    for (const [name, type] of other.globals) {
      this.globals.set(name, type);
    }
    return this;
  }

  /// The declared type of a template variable, from `declare const`.
  typeOf(name) {
    return this.globals.get(name);
  }

  /// Follow aliases (`type ProductList = Product[]`) a few levels deep.
  resolve(typeText) {
    let type = String(typeText || '')
      .trim()
      .replace(/;$/, '')
      .trim();

    for (let depth = 0; depth < 5 && this.aliases.has(type); depth += 1) {
      type = this.aliases.get(type).replace(/;$/, '').trim();
    }

    return type;
  }

  /// `Product[]` → `Product`; anything else → `undefined`.
  elementOf(typeText) {
    const type = this.resolve(typeText);
    return type.endsWith('[]') ? type.slice(0, -2).trim() : undefined;
  }

  /// Fields and methods of an interface type; empty for arrays and primitives.
  membersOf(typeText) {
    const type = this.resolve(typeText);
    if (!type || type.endsWith('[]')) {
      return [];
    }
    return this.interfaces.get(type) || [];
  }

  /// The method table to offer after a `.` on a value of this type.
  kindOf(typeText) {
    const type = this.resolve(typeText);
    if (!type) {
      return 'unknown';
    }
    const kind = primitiveKind(type);
    if (kind) {
      return kind;
    }
    if (this.interfaces.has(type)) {
      return 'interface';
    }
    return 'unknown';
  }
}

module.exports = { TypeIndex, parseMembers, primitiveKind, splitMembers, matchingBrace, stripComments };
