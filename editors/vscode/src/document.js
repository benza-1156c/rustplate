'use strict';

// Pure scanning of a rustplate template. Given the file text and an offset it
// answers: where is the cursor, which names are in scope, and where does a name
// come from. Nothing here imports `vscode`, so `node --test` exercises all of
// it directly.

const { DIRECTIVE_COMPLETIONS, DIRECTIVES, EVENTS } = require('./builtins');

/// Words a template expression can contain; mirrors
/// `language-configuration.json`'s `wordPattern`.
const WORD = /[A-Za-z_$][A-Za-z0-9_$]*/g;

/// A directive or continuation line: `  @if count > 0`.
const DIRECTIVE_LINE = /^(\s*)@([A-Za-z_][A-Za-z0-9_]*)\b(.*)$/;

/// `<script>` declarations: `let count = 0`, `const items = []`, `fn label(x) {}`.
const DECLARATION = /(^|[\s;{}])(let|const|var|fn|function)\s+([A-Za-z_$][A-Za-z0-9_$]*)/g;

/// The annotation after a script variable: `let products: Product[] = []`.
const DECLARATION_TYPE = /^\s*:\s*([^=\n;]+)/;

/// The head of a script function after its name: `(n: number): string`.
const FN_HEAD = /^\s*\(\s*([^)]*)\)\s*(?::\s*([^={;\n]+))?/;

/// One parameter inside a `fn` head: `n: number` or bare `n`.
const FN_PARAM = /^\s*([A-Za-z_$][A-Za-z0-9_$]*)\s*(?::\s*(.+?))?\s*$/;

/// Render a `fn` declaration back as `fn label(n: number): string`.
///
/// Used by function completion details and hover, so the editor tells the
/// user the declared return type instead of a bare `fn`.
function fnSignature(declared) {
  const params = (declared.params || [])
    .map((param) => param.name + (param.type ? ': ' + param.type : ''))
    .join(', ');
  let signature = declared.keyword + ' ' + declared.name + '(' + params + ')';
  if (declared.returnType) {
    signature += ': ' + declared.returnType;
  }
  return signature;
}

/// Is `offset` inside a `<...>` tag, not inside a quoted attribute value?
///
/// The engine only rewrites `@kind="handler"` inside tags, so the editor
/// uses the same rule for event-attribute completion: an unmatched `<`
/// before the cursor, with quotes respected (`>` inside a quoted value does
/// not close the tag).
function insideTag(text, offset) {
  const head = text.slice(0, offset);
  const open = head.lastIndexOf('<');
  if (open < 0) {
    return false;
  }

  let quote = null;
  for (let index = open; index < head.length; index += 1) {
    const character = head[index];
    if (quote) {
      if (character === quote) {
        quote = null;
      }
      continue;
    }
    if (character === '"' || character === "'") {
      quote = character;
      continue;
    }
    if (character === '>') {
      return false;
    }
  }

  // Still inside the tag at the cursor (and not inside a quoted value).
  return quote === null;
}

/// The name of the tag the cursor is inside, for per-tag attribute
/// completion (`<a h…` needs `href`, `<div h…` must not offer it).
/// `undefined` when the tag name cannot be read (for example a closing
/// tag), in which case only the global attributes apply.
function tagNameAt(text, offset) {
  const head = text.slice(0, offset);
  const open = head.lastIndexOf('<');
  if (open < 0) {
    return undefined;
  }
  const rest = head.slice(open + 1);
  const match = /^\s*([A-Za-z][A-Za-z0-9-]*)/.exec(rest);
  if (!match) {
    return undefined;
  }
  return match[1].toLowerCase();
}

/// Is this document a rustplate template?
///
/// `.rpl` files always are. Ordinary `.html` files only when they look like a
/// template, so the extension never answers for a random web page.
function isTemplate(document) {
  if (document.languageId === 'rustplate') {
    return true;
  }
  if (document.languageId !== 'html') {
    return false;
  }

  const text = document.getText();
  const hasScript = /<script\b/i.test(text);
  if (!hasScript) {
    return false;
  }

  return /<template\b/i.test(text) || /\{\{/.test(text) || /^\s*@[A-Za-z_]/m.test(text);
}

/// The word at `offset`, or `undefined` when the cursor is not on one.
function symbolAt(text, offset) {
  WORD.lastIndex = 0;

  let match = WORD.exec(text);
  while (match) {
    const start = match.index;
    const end = start + match[0].length;
    if (offset >= start && offset < end) {
      return { name: match[0], start: start, end: end };
    }
    if (start > offset) {
      break;
    }
    match = WORD.exec(text);
  }

  return undefined;
}

/// Split the source into lines, keeping the byte offset of each line start.
function splitLines(text) {
  const lines = [];
  let offset = 0;

  for (const raw of text.split('\n')) {
    const body = raw.endsWith('\r') ? raw.slice(0, -1) : raw;
    lines.push({ offset: offset, text: body });
    offset += raw.length + 1;
  }

  return lines;
}

/// The line containing `offset`.
function lineAt(text, offset) {
  for (const line of splitLines(text)) {
    if (offset >= line.offset && offset <= line.offset + line.text.length) {
      return line;
    }
  }

  return undefined;
}

/// The `<script>` section bodies with the offset of the first character of
/// each body.
function scripts(text) {
  const found = [];
  const open = /<script\b[^>]*>/gi;

  let match = open.exec(text);
  while (match) {
    const start = match.index + match[0].length;
    const close = /<\/script\s*>/gi;
    close.lastIndex = start;

    const endMatch = close.exec(text);
    const end = endMatch ? endMatch.index : text.length;
    found.push({ start: start, end: end, code: text.slice(start, end) });

    open.lastIndex = endMatch ? close.lastIndex : text.length;
    match = open.exec(text);
  }

  return found;
}

/// Replace string and comment contents with spaces, keeping length and
/// newlines, so scanning for `for`, braces and `interface` is not fooled by
/// braces or keywords inside a string or a comment.
function maskCode(code) {
  const chars = code.split('');
  let position = 0;

  while (position < code.length) {
    const character = code[position];
    const next = code[position + 1] || '';

    if (character === '/' && next === '/') {
      chars[position] = ' ';
      chars[position + 1] = ' ';
      position += 2;
      while (position < code.length && code[position] !== '\n') {
        chars[position] = ' ';
        position += 1;
      }
      continue;
    }
    if (character === '/' && next === '*') {
      chars[position] = ' ';
      chars[position + 1] = ' ';
      position += 2;
      while (position < code.length && !(code[position] === '*' && code[position + 1] === '/')) {
        if (code[position] !== '\n') {
          chars[position] = ' ';
        }
        position += 1;
      }
      if (position < code.length) {
        chars[position] = ' ';
        chars[position + 1] = ' ';
        position += 2;
      }
      continue;
    }
    if (character === '"' || character === "'" || character === '`') {
      const quote = character;
      chars[position] = ' ';
      position += 1;
      while (position < code.length) {
        const inner = code[position];
        if (inner === '\\') {
          chars[position] = ' ';
          if (position + 1 < code.length && code[position + 1] !== '\n') {
            chars[position + 1] = ' ';
          }
          position += 2;
          continue;
        }
        if (inner !== '\n') {
          chars[position] = ' ';
        }
        position += 1;
        if (inner === quote) {
          break;
        }
      }
      continue;
    }
    position += 1;
  }

  return chars.join('');
}

/// Offset of the `}` matching the `{` at `open` in masked code, or -1.
function matchingBraceIn(code, open) {
  let depth = 0;

  for (let position = open; position < code.length; position += 1) {
    if (code[position] === '{') {
      depth += 1;
    } else if (code[position] === '}') {
      depth -= 1;
      if (depth === 0) {
        return position;
      }
    }
  }

  return -1;
}

/// First whitespace-skipping helper for script scanning.
function skipWhitespace(code, position) {
  while (position < code.length && /\s/.test(code[position])) {
    position += 1;
  }
  return position;
}

/// Type inferred from a declaration initializer: `let count = 0` is a
/// `number`, `let error = ""` a `string`, `let items = []` an array.
/// `ref(...)` is unwrapped. Anything else (a call, another variable, a map)
/// has no inferred type and is left to annotations and `.d.ts` declarations.
function inferType(initializer) {
  let expression = String(initializer || '').trim();

  while (/^ref\s*\(/.test(expression)) {
    const open = expression.indexOf('(');
    let depth = 0;
    let close = -1;
    for (let position = open; position < expression.length; position += 1) {
      if (expression[position] === '(') {
        depth += 1;
      } else if (expression[position] === ')') {
        depth -= 1;
        if (depth === 0) {
          close = position;
          break;
        }
      }
    }
    if (close < 0) {
      break;
    }
    expression = expression.slice(open + 1, close).trim();
  }

  if (!expression) {
    return undefined;
  }

  // `fetch(url)` is an engine function with a known response shape, so a
  // variable bound to it is a `FetchResponse` (see `types.js`): `res.data`
  // and `res.status` complete like any interface field.
  if (/^fetch\s*\(/.test(expression)) {
    return 'FetchResponse';
  }

  const first = expression[0];
  if (first === '"' || first === "'" || first === '`') {
    return 'string';
  }
  if (/^-?\d/.test(expression)) {
    return 'number';
  }
  if (/^(true|false)\b/.test(expression)) {
    return 'boolean';
  }
  if (first === '[') {
    return 'any[]';
  }
  if (first === '{' || expression.startsWith('#{')) {
    return 'any';
  }
  return undefined;
}

/// `for` loops written in `<script>`: `for item in items { … }` and
/// `for (item, index) in items { … }`.
///
/// The template `@for` blocks come from `blocks()`; script loops live inside
/// a `<script>` body and need brace matching, so they are scanned separately.
/// Strings and comments are masked first, and the block ends at the matching
/// `}` (or at the end of the script when the braces are unbalanced).
function scriptForBlocks(text) {
  const found = [];

  for (const script of scripts(text)) {
    const masked = maskCode(script.code);
    const loopPattern = /\bfor\b/g;
    let match = loopPattern.exec(masked);

    while (match) {
      const start = match.index;
      const afterFor = skipWhitespace(masked, start + 3);
      const namesStart = afterFor;
      const inPattern = /\bin\b/g;
      inPattern.lastIndex = afterFor;
      const inMatch = inPattern.exec(masked);

      if (!inMatch) {
        loopPattern.lastIndex = start + 3;
        match = loopPattern.exec(masked);
        continue;
      }

      const namesArea = masked.slice(namesStart, inMatch.index);
      const names = [];
      const wordPattern = /[A-Za-z_$][A-Za-z0-9_$]*/g;
      let wordMatch = wordPattern.exec(namesArea);
      while (wordMatch) {
        names.push({ name: wordMatch[0], at: namesStart + wordMatch.index });
        wordMatch = wordPattern.exec(namesArea);
      }

      // The names area is `item` or `(item, index)`; anything else after
      // `for` (a C-style `for (let i = 0; …)`) is not a rustplate loop.
      const namesText = namesArea.trim().replace(/^\(/, '').replace(/\)$/, '').trim();
      const expected = namesText.split(',').map((part) => part.trim()).filter(Boolean);
      const shapeOk =
        expected.length >= 1 &&
        expected.length <= 2 &&
        expected.every((name, index) => names[index] && names[index].name === name);

      if (!shapeOk) {
        loopPattern.lastIndex = start + 3;
        match = loopPattern.exec(masked);
        continue;
      }

      const brace = masked.indexOf('{', inMatch.index + 2);
      if (brace < 0) {
        loopPattern.lastIndex = start + 3;
        match = loopPattern.exec(masked);
        continue;
      }

      const source = script.code.slice(inMatch.index + 2, brace).trim();
      const close = matchingBraceIn(masked, brace);
      const header = script.code.slice(start, brace + 1).trim().replace(/\s+/g, ' ');
      const variables = names.map((entry, index) => ({
        name: entry.name,
        offset: script.start + entry.at,
        header: header,
        source: source,
        isIndex: names.length === 2 && index === 1,
        isItem: index === 0,
      }));

      found.push({
        keyword: 'for',
        start: script.start + start,
        end: close >= 0 ? script.start + close : script.end,
        variables: variables,
        script: true,
      });

      loopPattern.lastIndex = brace + 1;
      match = loopPattern.exec(masked);
    }
  }

  return found;
}

/// Is `offset` inside an `interface … { … }` body in a `<script>` block?
///
/// That distinguishes a field type (`name: string` inside an interface,
/// where completion should offer type names) from an object literal value
/// (`{ name: count }`, where it should offer variables).
function inInterfaceAt(text, offset) {
  for (const script of scripts(text)) {
    const local = offset - script.start;
    if (local < 0 || local > script.code.length) {
      continue;
    }
    const masked = maskCode(script.code);
    const pattern = /\binterface\s+[A-Za-z_$][A-Za-z0-9_$]*\s*\{/g;
    let match = pattern.exec(masked);
    while (match) {
      const open = match.index + match[0].length - 1;
      const close = matchingBraceIn(masked, open);
      if (close >= 0 && local > open && local < close) {
        return true;
      }
      pattern.lastIndex = open + 1;
      match = pattern.exec(masked);
    }
  }
  return false;
}

/// Variables introduced by one `@for` header.
///
/// `@for item in items` introduces the item; `@for (item, index) in items`
/// introduces both, and the second name is the position.
function forVariables(header, headerOffset, lineText) {
  const inMatch = /\bin\b/.exec(header);
  if (!inMatch) {
    return [];
  }

  const names = header
    .slice(0, inMatch.index)
    .trim()
    .replace(/^\(/, '')
    .replace(/\)$/, '')
    .split(',')
    .map((part) => part.trim())
    .filter(Boolean);
  if (names.length === 0) {
    return [];
  }

  const source = header.slice(inMatch.index + 2).trim();
  const label = lineText.trim();
  const variables = [];
  let cursor = 0;

  names.forEach((name, index) => {
    const at = header.indexOf(name, cursor);
    if (at >= 0) {
      cursor = at + name.length;
    }
    variables.push({
      name: name,
      offset: headerOffset + (at >= 0 ? at : 0),
      header: label,
      source: source,
      // The second name of a pair is the position, not the item.
      isIndex: names.length === 2 && index === 1,
      isItem: index === 0,
    });
  });

  return variables;
}

/// `@if` / `@for` blocks with their extent and the loop variables in scope.
///
/// Directives only count at the start of a line, which is also the parser's
/// rule. `@end` closes whatever block is innermost, so a stack is enough;
/// `@else` does not open or close anything.
function blocks(lines) {
  const open = [];
  const found = [];

  for (const line of lines) {
    const match = DIRECTIVE_LINE.exec(line.text);
    if (!match) {
      continue;
    }

    const keyword = match[2];
    const headerStart = line.offset + match[1].length + 1 + keyword.length;
    const header = match[3];

    if (keyword === 'if' || keyword === 'for') {
      const block = {
        keyword: keyword,
        start: line.offset,
        end: Infinity,
        variables: keyword === 'for' ? forVariables(header, headerStart, line.text) : [],
      };
      open.push(block);
      found.push(block);
    } else if (keyword === 'end' || keyword === 'endif' || keyword === 'endfor') {
      const block = open.pop();
      if (block) {
        block.end = line.offset + line.text.length;
      }
    }
  }

  return found;
}

/// Names declared in `<script>` blocks, with the offset of the name itself.
///
/// `type` is the TypeScript annotation after the name, when the declaration
/// has one. `inferred` is the type of the initializer (`let count = 0` is a
/// `number`). The engine strips annotations; the editor uses them to resolve a
/// loop variable such as `product` in `@for product in products`.
function declarations(text) {
  const found = [];

  for (const script of scripts(text)) {
    DECLARATION.lastIndex = 0;

    let match = DECLARATION.exec(script.code);
    while (match) {
      const name = match[3];
      const at = match.index + match[0].lastIndexOf(name);
      const afterName = script.code.slice(match.index + match[0].length);
      const annotation = DECLARATION_TYPE.exec(afterName);
      const typed = match[2] === 'let' || match[2] === 'const' || match[2] === 'var';

      let inferred;
      if (typed) {
        const rest = annotation ? afterName.slice(annotation[0].length) : afterName;
        const equals = rest.indexOf('=');
        if (equals >= 0) {
          inferred = inferType(rest.slice(equals + 1));
        }
      }

      // The `fn` head carries the declared return type: `fn label(n: number): string`.
      let params = [];
      let returnType;
      if (match[2] === 'fn' || match[2] === 'function') {
        const head = FN_HEAD.exec(afterName);
        if (head) {
          params = head[1]
            .split(',')
            .map((part) => FN_PARAM.exec(part))
            .filter(Boolean)
            .map((param) => ({
              name: param[1],
              type: param[2] ? param[2].trim() : undefined,
            }));
          returnType = head[2] ? head[2].trim() : undefined;
        }
      }

      found.push({
        name: name,
        offset: script.start + at,
        keyword: match[2],
        type: typed && annotation ? annotation[1].trim() : undefined,
        inferred: inferred,
        params: params,
        returnType: returnType,
      });
      match = DECLARATION.exec(script.code);
    }
  }

  return found;
}

/// Where the cursor is, so completion knows what to offer.
///
/// One of `script`, `typeAnnotation`, `directive`, `bareDirective`,
/// `expression` or `none`. Ordinary HTML text is `none`, which is what keeps
/// the extension out of the way of the built-in HTML features.
function contextAt(text, offset, options) {
  const line = lineAt(text, offset);
  const before = line ? line.text.slice(0, offset - line.offset) : '';
  const inScript = scripts(text).some(
    (script) => offset >= script.start && offset <= script.end
  );

  // `let products: Pro…`: the annotation side completes declared type names.
  if (
    inScript &&
    /^\s*(?:let|const|var)\s+[A-Za-z_$][A-Za-z0-9_$]*\s*:\s*[^=;\n]*$/.test(before)
  ) {
    return { kind: 'typeAnnotation' };
  }

  // `type Product = Pro…`: the right-hand side completes type names.
  if (
    inScript &&
    /^\s*(?:export\s+)?type\s+[A-Za-z_$][A-Za-z0-9_$]*\s*=\s*[^=\n;]*$/.test(before)
  ) {
    return { kind: 'typeAnnotation' };
  }

  // `  name: str…` inside an `interface` body: a field type.
  if (
    inScript &&
    /^\s*[A-Za-z_$][A-Za-z0-9_$]*\??\s*:\s*[^=\n;{}]*$/.test(before) &&
    inInterfaceAt(text, offset)
  ) {
    return { kind: 'typeAnnotation' };
  }

  // `fn label(count: nu…` and `fn label(...): str…`: parameter/return types.
  if (
    inScript &&
    /\bfn\s+[A-Za-z_$][A-Za-z0-9_$]*\s*\([^)]*:\s*[^,)=;\n]*$/.test(before)
  ) {
    return { kind: 'typeAnnotation' };
  }
  if (
    inScript &&
    /\bfn\s+[A-Za-z_$][A-Za-z0-9_$]*\s*\([^)]*\)\s*:\s*[^=\n{;]*$/.test(before)
  ) {
    return { kind: 'typeAnnotation' };
  }

  if (inScript) {
    return { kind: 'script' };
  }

  // `@click="count++"`: the attribute value is an expression.
  if (/@[A-Za-z_][A-Za-z0-9_:-]*\s*=\s*("[^"]*|'[^']*)$/.test(before)) {
    return { kind: 'expression' };
  }

  // `@click` inside a `<...>` tag: the event name itself is being typed.
  // Checked before the line-start directive, so a multi-line tag
  // (`<button\n  @cl`) offers event names, not block directives.
  const head = text.slice(0, offset);
  if (insideTag(text, offset) && /@[A-Za-z0-9_]*$/.test(head)) {
    return { kind: 'eventAttribute' };
  }

  // Inside a tag, in attribute-name position: `<button cl…`. The preceding
  // whitespace keeps this out of the tag name itself (`<button` must not
  // offer to replace `button` with an attribute). Offered only when the
  // caller says so: in `.html`, VS Code's own provider lists attributes
  // with per-tag value hints (`options.attributes` is set for `.rpl` only).
  // The tag name rides along so the data is taken per tag.
  if (options && options.attributes && insideTag(text, offset) && /\s[A-Za-z0-9_:-]*$/.test(head)) {
    return { kind: 'attribute', tag: tagNameAt(text, offset) };
  }

  // `@` at the start of a line: the directive name itself.
  if (/^\s*@[A-Za-z0-9_]*$/.test(before)) {
    return { kind: 'directive' };
  }

  // `if` at the start of a line: offer the whole `@if … @end` block. This is
  // opt-in so ordinary text in an HTML file is left alone.
  if (options && options.bareDirectives) {
    const word = /^\s*([A-Za-z_][A-Za-z0-9_]*)$/.exec(before);
    if (
      word &&
      DIRECTIVE_COMPLETIONS.some((directive) => directive.label.startsWith(word[1]))
    ) {
      return { kind: 'bareDirective' };
    }
  }

  if (line) {
    const match = DIRECTIVE_LINE.exec(line.text);
    if (match) {
      const headerStart = line.offset + match[1].length + 1 + match[2].length;
      if (offset >= headerStart) {
        return { kind: 'expression' };
      }
    }
  }

  // `{{ … }}` and `{{{ … }}}`.
  const openIndex = text.lastIndexOf('{{', Math.max(0, offset - 1));
  if (openIndex >= 0) {
    const closeIndex = text.indexOf('}}', openIndex + 2);
    if (closeIndex < 0 || closeIndex >= offset) {
      return { kind: 'expression' };
    }
  }

  return { kind: 'none' };
}

/// The member access under the cursor: `products.` or `product.pr`.
function memberAt(text, offset) {
  const before = text.slice(0, offset);
  const match = /([A-Za-z_$][A-Za-z0-9_$]*)\s*\.\s*([A-Za-z_$][A-Za-z0-9_$]*)?$/.exec(before);
  if (!match) {
    return undefined;
  }

  return {
    receiver: match[1],
    prefix: match[2] || '',
    start: offset - (match[2] || '').length,
  };
}

/// The `receiver.member` with the cursor on `member`, for field hover.
///
/// `undefined` when the cursor is not on a member word: straight after the
/// dot, or not after a dot at all. Hovering a receiver (`product`,
/// `count`, …) must keep resolving to the receiver itself, never here.
function resolveMember(text, offset) {
  const member = memberAt(text, offset);
  if (!member || !member.prefix) {
    return undefined;
  }
  // The full member word when the cursor is inside it; the typed prefix
  // when it sits at the word's end.
  const word = symbolAt(text, offset);
  return {
    receiver: member.receiver,
    name: word ? word.name : member.prefix,
    start: word ? word.start : member.start,
    end: word ? word.end : offset,
  };
}

/// All loop blocks (template `@for` and script `for`) containing `offset`,
/// innermost first (later blocks are nested inside earlier ones only when
/// they start inside them, so sorting by start descending puts the
/// innermost block first).
function loopBlocksAt(text, offset) {
  const found = [];

  for (const block of [...blocks(splitLines(text)), ...scriptForBlocks(text)]) {
    if (offset < block.start || offset > block.end) {
      continue;
    }
    found.push(block);
  }

  found.sort((a, b) => b.start - a.start);
  return found;
}

/// Loop variables whose block contains `offset`.
function scopeAt(text, offset) {
  const variables = [];

  for (const block of loopBlocksAt(text, offset)) {
    variables.push(...block.variables);
  }

  return variables;
}

/// Last identifier of an expression, used to follow `@for … in items`.
function lastIdentifier(expression) {
  const matches = String(expression || '').match(WORD);
  return matches && matches.length > 0 ? matches[matches.length - 1] : undefined;
}

/// Look a name up in a `Map` that may be missing.
function declaredType(map, name) {
  return map && typeof map.get === 'function' ? map.get(name) : undefined;
}

/// The type of a script declaration itself: its annotation, or the type
/// inferred from its initializer (`let count = 0` → `number`).
///
/// `declared` (the merged `.d.ts` + annotation map from the extension) wins;
/// inference is the fallback for direct calls without a type index.
function declarationType(text, name, declared) {
  const fromMap = declaredType(declared, name);
  if (fromMap) {
    return fromMap;
  }
  const found = declarations(text).find((candidate) => candidate.name === name);
  if (!found) {
    return undefined;
  }
  return found.type || found.inferred;
}

/// The declared type of `name` at `offset`, from a typed script declaration
/// (`let products: Product[]`), a `declare const name: Type` in a `.d.ts`, or
/// from the `@for` header that introduced it.
///
/// A loop variable takes the element type of its source: with
/// `let products: Product[]` and `@for product in products`, `product` is a
/// `Product`.
function nameType(text, name, offset, declared) {
  for (const block of loopBlocksAt(text, offset)) {
    const variable = block.variables.find((candidate) => candidate.name === name);
    if (!variable) {
      continue;
    }
    if (variable.isIndex) {
      return 'number';
    }

    const source = lastIdentifier(variable.source);
    const sourceType = declarationType(text, source, declared);
    if (sourceType && sourceType.endsWith('[]')) {
      return sourceType.slice(0, -2).trim();
    }
    return sourceType;
  }

  return declarationType(text, name, declared);
}

/// Resolve the word at `offset` to its origin.
///
/// Returns one of:
///
/// - `{ kind: 'directive', directive: { file, symbol } }`,
/// - `{ kind: 'loop', offset, header }` — a variable introduced by `@for`,
/// - `{ kind: 'script', offset, keyword }` — a `<script>` declaration.
///
/// Loop variables win over script names, and the innermost loop wins over an
/// outer one, which is the scoping the renderer uses.
function findSymbol(text, offset) {
  const symbol = symbolAt(text, offset);
  if (!symbol) {
    return undefined;
  }

  const startsAt = symbol.start;
  const after = text.slice(startsAt - 1, startsAt);

  if (after === '@') {
    const directive = DIRECTIVES[symbol.name];
    if (directive) {
      return {
        kind: 'directive',
        name: symbol.name,
        directive: directive,
        start: symbol.start,
        end: symbol.end,
      };
    }

    const summary = EVENTS[symbol.name];
    if (summary) {
      return {
        kind: 'event',
        name: symbol.name,
        summary: summary,
        start: symbol.start,
        end: symbol.end,
      };
    }

    return undefined;
  }

  for (const block of loopBlocksAt(text, startsAt)) {
    for (const variable of block.variables) {
      if (variable.name === symbol.name) {
        return {
          kind: 'loop',
          name: variable.name,
          offset: variable.offset,
          header: variable.header,
          start: symbol.start,
          end: symbol.end,
        };
      }
    }
  }

  for (const declared of declarations(text)) {
    if (declared.name === symbol.name) {
      return {
        kind: 'script',
        name: declared.name,
        offset: declared.offset,
        keyword: declared.keyword,
        start: symbol.start,
        end: symbol.end,
      };
    }
  }

  return undefined;
}

module.exports = {
  isTemplate,
  symbolAt,
  splitLines,
  lineAt,
  scripts,
  maskCode,
  inferType,
  fnSignature,
  scriptForBlocks,
  inInterfaceAt,
  forVariables,
  blocks,
  declarations,
  insideTag,
  tagNameAt,
  contextAt,
  memberAt,
  resolveMember,
  scopeAt,
  lastIdentifier,
  nameType,
  findSymbol,
};
