'use strict';

// Checks for the extension's pure core. They run with
// `node --test editors/vscode/test` and need neither VS Code nor a build step.

const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const { completionsFor } = require('../src/completions');
const {
  contextAt,
  declarations,
  findSymbol,
  inferType,
  inInterfaceAt,
  memberAt,
  nameType,
  resolveMember,
  scriptForBlocks,
  scopeAt,
} = require('../src/document');
const { TypeIndex } = require('../src/types');

// The fixtures live with the extension: the checks must not depend on any other
// project being checked out.
const COUNTER = [
  '<script>',
  '  // Functions and the template are rendered by the script engine and by',
  '  // generated JavaScript in the browser.',
  '  fn label(n) {',
  '    "Clicked " + n + " times"',
  '  }',
  '',
  '  let count = 0',
  '</script>',
  '',
  '<template>',
  '  <button @click="count++">{{ label(count) }}</button>',
  '</template>',
].join('\n');

const DECLARATIONS = fs.readFileSync(path.join(__dirname, '..', 'examples', 'rustplate.d.ts'), 'utf8');

const PRODUCTS = [
  '<script>',
  '  interface Product {',
  '    name: string',
  '    price: number',
  '  }',
  '',
  '  let products: Product[] = ref([])',
  '</script>',
  '',
  '<template>',
  '  @for (product, i) in products',
  '    {{ product. }}',
  '    {{ i. }}',
  '  @end',
  '</template>',
].join('\n');

const offsetAfter = (text, needle) => text.indexOf(needle) + needle.length;
const labels = (items) => items.map((item) => item.label);

/// The same merge the extension performs: inline declarations plus typed
/// `let` lines. Tests use this so completion resolution stays one pure call.
/// Inferred types (`let count = 0` → `number`) only fill names that have no
/// annotation or `.d.ts` declaration, exactly as `typeIndexFor` does.
function inlineTypes(text) {
  const types = TypeIndex.parse(text);
  for (const declared of declarations(text)) {
    if (declared.type) {
      types.globals.set(declared.name, declared.type);
    } else if (declared.inferred && !types.globals.has(declared.name)) {
      types.globals.set(declared.name, declared.inferred);
    }
  }
  return types;
}

test('directives complete at the start of a line', () => {
  const text = '<template>\n  @\n</template>';
  const offset = '<template>\n  @'.length;
  assert.strictEqual(contextAt(text, offset).kind, 'directive');

  const items = completionsFor(text, offset);
  assert.deepStrictEqual(labels(items).slice(0, 3), ['if', 'else if', 'else']);
  assert.ok(labels(items).includes('for'));

  const opener = items.find((item) => item.label === 'if');
  assert.strictEqual(opener.insertText, 'if ${1:condition}\n$0\n@end');
  assert.strictEqual(opener.snippet, true);
});

test('a bare block keyword completes the whole @if … @end block', () => {
  assert.strictEqual(contextAt('if', 2).kind, 'none');

  const items = completionsFor('if', 2, { bareDirectives: true });
  const opener = items.find((item) => item.label === 'if');
  assert.strictEqual(opener.insertText, '@if ${1:condition}\n$0\n@end');
  assert.strictEqual(opener.snippet, true);

  const loop = items.find((item) => item.label === 'for');
  assert.strictEqual(loop.insertText, '@for ${1:item} in ${2:items}\n$0\n@end');
});

test('expressions complete script names, functions and engine helpers', () => {
  const offset = offsetAfter(COUNTER, '{{ ');
  const found = labels(completionsFor(COUNTER, offset));

  assert.ok(found.includes('count'), 'let count');
  assert.ok(found.includes('label'), 'fn label');
  assert.ok(found.includes('ref'), 'engine function');
  assert.ok(!found.includes('for'), 'script keywords stay in the script block');
});

test('event attributes are expressions, not HTML', () => {
  const text = '<template>\n  <button @click="count + 1">x</button>\n</template>';
  assert.strictEqual(contextAt(text, offsetAfter(text, '@click="count')).kind, 'expression');
});

test('event names complete inside a tag', () => {
  const text = '<template>\n  <button @cl';
  const offset = text.length;
  assert.strictEqual(contextAt(text, offset).kind, 'eventAttribute');

  const items = completionsFor(text, offset);
  assert.strictEqual(items[0].label, 'click');
  assert.strictEqual(items[0].insertText, 'click="${1:handler}"');
  assert.strictEqual(items[0].snippet, true);

  const found = labels(items);
  assert.ok(found.includes('input'), found.join(', '));
  assert.ok(found.includes('change'), found.join(', '));
  assert.ok(found.includes('submit'), found.join(', '));
});

test('event names complete on a continuation line of a tag', () => {
  const text = '<template>\n  <button\n    @cl';
  const offset = text.length;
  assert.strictEqual(contextAt(text, offset).kind, 'eventAttribute');
  // A multi-line tag is not a directive line: block directives stay away.
  assert.ok(!labels(completionsFor(text, offset)).includes('if'));
});

test('a line-start @ still completes block directives, not events', () => {
  const text = '<template>\n  @cl\n</template>';
  const offset = '<template>\n  @cl'.length;
  assert.strictEqual(contextAt(text, offset).kind, 'directive');
  assert.ok(!labels(completionsFor(text, offset)).includes('click'));
});

test('a closed tag does not make an @ an event attribute', () => {
  const text = '<p>hi</p>\n  @cl';
  const offset = text.length;
  assert.strictEqual(contextAt(text, offset).kind, 'directive');
});

test('event names carry a summary for hover and completion', () => {
  const builtins = require('../src/builtins');
  for (const [name, summary] of Object.entries(builtins.EVENTS)) {
    assert.ok(summary, 'event ' + name + ' has a summary');
  }
  assert.ok(builtins.EVENTS.click.includes('clicked'));
});

test('event attributes resolve to an event symbol for hover', () => {
  const builtins = require('../src/builtins');
  const text = '<template>\n  <button @click="count++">x</button>\n</template>';
  const found = findSymbol(text, offsetAfter(text, '@click') - 2);
  assert.ok(found && found.kind === 'event');
  assert.strictEqual(found.summary, builtins.EVENTS.click);
});

test('attribute names complete inside a tag', () => {
  const htmlData = require('../src/htmlData');
  if (!htmlData.available()) {
    return;
  }
  const text = '<template>\n  <button cl';
  const offset = text.length;
  assert.strictEqual(contextAt(text, offset, { attributes: true }).kind, 'attribute');

  const items = completionsFor(text, offset, { attributes: true });
  const found = labels(items);
  assert.ok(found.includes('class'), found.join(', '));
  assert.ok(found.includes('id'), found.join(', '));
  assert.ok(found.includes('type'), found.join(', '));
  // `href` belongs to `<a>`, not `<button>`.
  assert.ok(!found.includes('href'), found.join(', '));

  const first = items.find((item) => item.label === 'class');
  assert.strictEqual(first.insertText, 'class="${1}"');
  assert.strictEqual(first.snippet, true);

  const disabled = items.find((item) => item.label === 'disabled');
  assert.strictEqual(disabled.insertText, 'disabled', 'boolean attributes insert the bare name');
  assert.strictEqual(disabled.snippet, false);
});

test('attribute names are taken per tag from the HTML data', () => {
  const htmlData = require('../src/htmlData');
  if (!htmlData.available()) {
    return;
  }
  const names = (tag) => htmlData.attributesForTag(tag).map((attribute) => attribute.name);
  const anchors = names('a');
  const divs = names('div');
  assert.ok(anchors.includes('href'), anchors.join(', '));
  assert.ok(!divs.includes('href'), divs.join(', '));
  // Global attributes are shared by every tag.
  assert.ok(anchors.includes('class') && divs.includes('class'));
  // Inline event attributes are never offered: Rustplate binds `@click`.
  const button = names('button');
  assert.ok(
    !button.some((name) => name.startsWith('on')),
    'on* attributes must be filtered: ' + button.join(', ')
  );
});

test('the attribute context carries the tag name', () => {
  const text = '<template>\n  <a h';
  const offset = text.length;
  const context = contextAt(text, offset, { attributes: true });
  assert.strictEqual(context.kind, 'attribute');
  assert.strictEqual(context.tag, 'a');
});

test('attribute names complete after a previous attribute', () => {
  const text = '<template>\n  <input class="big" ty';
  const offset = text.length;
  assert.strictEqual(contextAt(text, offset, { attributes: true }).kind, 'attribute');
  assert.ok(labels(completionsFor(text, offset, { attributes: true })).includes('type'));
});

test('no attribute completion without the option', () => {
  const text = '<template>\n  <button cl';
  const offset = text.length;
  assert.strictEqual(contextAt(text, offset).kind, 'none');
  assert.deepStrictEqual(completionsFor(text, offset), []);
});

test('the tag name itself is not attribute position', () => {
  const text = '<template>\n  <button';
  const offset = text.length;
  assert.strictEqual(contextAt(text, offset, { attributes: true }).kind, 'none');
});

test('an open attribute value is not attribute position', () => {
  const text = '<template>\n  <button class="';
  const offset = text.length;
  assert.strictEqual(contextAt(text, offset, { attributes: true }).kind, 'none');
});

/// VS Code's own documentation in the LS data, so most attributes carry a
/// summary, but a handful (`alt`, `src`, `min`, ...) ship without one. The
/// guarantee is that the well-known names users reach for do.
test('attribute names carry a summary', () => {
  const htmlData = require('../src/htmlData');
  if (!htmlData.available()) {
    return;
  }
  const all = new Map();
  for (const tag of ['a', 'div', 'input', 'button', 'form']) {
    for (const attribute of htmlData.attributesForTag(tag)) {
      all.set(attribute.name, attribute);
    }
  }
  assert.ok(all.size > 100, 'expected the real HTML data, got ' + all.size);
  for (const name of ['class', 'id', 'href', 'type', 'action', 'target', 'disabled']) {
    assert.ok(all.get(name).summary, 'attribute ' + name + ' has a summary');
  }
});

test('plain HTML text is left alone', () => {
  const text = '<p>hello world</p>';
  assert.strictEqual(contextAt(text, 5).kind, 'none');
  assert.deepStrictEqual(completionsFor(text, 5), []);
});

test('typed script declarations are read from the script block', () => {
  const products = declarations(PRODUCTS).find((declared) => declared.name === 'products');
  assert.strictEqual(products.type, 'Product[]');

  const types = TypeIndex.parse(PRODUCTS);
  assert.deepStrictEqual(
    types.membersOf('Product').map((member) => member.name),
    ['name', 'price']
  );
});

test('.d.ts interfaces provide fields and methods', () => {
  const types = TypeIndex.parse(DECLARATIONS);

  assert.deepStrictEqual(
    types.membersOf('Product').map((member) => member.name),
    ['name', 'price', 'tags', 'discount']
  );
  assert.strictEqual(types.kindOf('Product[]'), 'array');
  assert.strictEqual(types.elementOf('Product[]'), 'Product');
  assert.strictEqual(types.kindOf('Product'), 'interface');
  assert.strictEqual(types.resolve('Product'), 'Product');

  const aliases = TypeIndex.parse('type ProductList = Product[]\ntype Product = { name: string }');
  assert.strictEqual(aliases.elementOf('ProductList'), 'Product');
});

test('an annotated array completes interface fields on a loop variable', () => {
  const types = inlineTypes(PRODUCTS);
  const offset = offsetAfter(PRODUCTS, '{{ product.');

  const items = completionsFor(PRODUCTS, offset, { types: types });
  const found = labels(items);

  assert.ok(found.includes('price'), 'field from Product');
  assert.strictEqual(items.find((item) => item.label === 'price').kind, 'field');
});

test('the index of a loop pair is a number', () => {
  const types = inlineTypes(PRODUCTS);
  const found = labels(
    completionsFor(PRODUCTS, offsetAfter(PRODUCTS, '{{ i.'), { types: types })
  );

  assert.deepStrictEqual(found, ['to_string()']);
});

test('an untyped receiver falls back to portable methods', () => {
  const text = '<script>\n  let items = ref([])\n</script>\n{{ items. }}';
  const found = labels(completionsFor(text, offsetAfter(text, '{{ items.')));

  assert.ok(found.includes('len()'));
  assert.ok(!found.includes('contains()'), 'Rhai-only helpers are not suggested');
});

test('member access is detected at the cursor', () => {
  assert.deepStrictEqual(memberAt('{{ products. }}', 13).receiver, 'products');
  assert.strictEqual(memberAt('{{ price + 1 }}', 8), undefined);
});

test('object type aliases declare fields just like interfaces', () => {
  const types = TypeIndex.parse('type Product = {\n  name: string\n  price: number\n}\nlet unused = 0');

  assert.deepStrictEqual(
    types.membersOf('Product').map((member) => member.name),
    ['name', 'price']
  );
  assert.strictEqual(types.kindOf('Product'), 'interface');
});

test('writing an annotation completes the declared type names', () => {
  const text = [
    '<script>',
    '  interface Product { name: string }',
    '  let products: Product[] = ref([])',
    '  let item: ',
    '</script>',
  ].join('\n');
  const offset = text.indexOf('let item: ') + 'let item: '.length;

  assert.strictEqual(contextAt(text, offset).kind, 'typeAnnotation');

  const found = labels(completionsFor(text, offset, { types: inlineTypes(text) }));
  assert.ok(found.includes('Product'));
  assert.ok(found.includes('Product[]'));
  assert.ok(found.includes('string'));
});

test('typed declarations complete fields of loop variables', () => {
  const found = labels(
    completionsFor(PRODUCTS, PRODUCTS.indexOf('{{ product.') + 12, { types: inlineTypes(PRODUCTS) })
  );

  assert.deepStrictEqual(found, ['name', 'price']);
});

test('declare const types a template variable without an annotation', () => {
  const types = TypeIndex.parse(
    'interface Thing { id: number }\ndeclare const things: Thing[]\n'
  );
  assert.strictEqual(types.typeOf('things'), 'Thing[]');

  const text = [
    '<script>',
    '  let things = ref([])',
    '</script>',
    '@for thing in things',
    '  {{ thing. }}',
    '@end',
  ].join('\n');
  const offset = text.indexOf('{{ thing.') + '{{ thing.'.length;

  assert.deepStrictEqual(labels(completionsFor(text, offset, { types: types })), ['id']);
});

test('a declared variable reports its type in the script block', () => {
  const types = TypeIndex.parse('interface Thing { id: number }\ndeclare const things: Thing[]\n');
  const text = '<script>\n  let things = ref([])\n</script>\n{{ things. }}';
  const offset = text.indexOf('{{ things.') + '{{ things.'.length;

  const found = labels(completionsFor(text, offset, { types: types }));
  assert.ok(found.includes('len()'), 'an array still offers its methods');
});

test('loop variables resolve to the element type of their source', () => {
  const types = inlineTypes(PRODUCTS);
  const offset = offsetAfter(PRODUCTS, '{{ product.');

  assert.strictEqual(nameType(PRODUCTS, 'product', offset, types.globals), 'Product');
  assert.strictEqual(nameType(PRODUCTS, 'i', offset, types.globals), 'number');
  assert.strictEqual(nameType(PRODUCTS, 'products', offset, types.globals), 'Product[]');
});

test('initializer types are inferred for member completion', () => {
  assert.strictEqual(inferType('0'), 'number');
  assert.strictEqual(inferType('""'), 'string');
  assert.strictEqual(inferType('true'), 'boolean');
  assert.strictEqual(inferType('[]'), 'any[]');
  assert.strictEqual(inferType('ref([])'), 'any[]');
  assert.strictEqual(inferType('ref(0)'), 'number');
  assert.strictEqual(inferType('fetch("/x")'), 'FetchResponse');
  assert.strictEqual(inferType('count'), undefined);

  // `let count = 0` then `count.` offers the number methods, not array ones.
  const counter = '<script>\n  let count = 0\n  count.\n</script>';
  assert.deepStrictEqual(
    labels(completionsFor(counter, offsetAfter(counter, 'count.'), { types: inlineTypes(counter) })),
    ['to_string()']
  );

  // Without a type index at all, inference still applies.
  assert.deepStrictEqual(
    labels(completionsFor(counter, offsetAfter(counter, 'count.'))),
    ['to_string()']
  );

  const strings = '<script>\n  let error = ""\n  error.\n</script>';
  const found = labels(completionsFor(strings, offsetAfter(strings, 'error.'), { types: inlineTypes(strings) }));
  assert.ok(found.includes('to_string()'));
  assert.ok(found.includes('trim()'));
  assert.ok(!found.includes('push()'), 'a string is not an array');

  const booleans = '<script>\n  let loading = true\n  loading.\n</script>';
  assert.deepStrictEqual(
    labels(completionsFor(booleans, offsetAfter(booleans, 'loading.'), { types: inlineTypes(booleans) })),
    ['to_string()']
  );
});

test('annotations win over inferred types', () => {
  const text = '<script>\n  interface Thing { id: number }\n  let things: Thing[] = []\n</script>\n{{ things. }}';
  const types = inlineTypes(text);
  assert.strictEqual(types.globals.get('things'), 'Thing[]');
  const offset = text.indexOf('{{ things.') + '{{ things.'.length;
  assert.deepStrictEqual(labels(completionsFor(text, offset, { types: types })), ['len()', 'push()', 'pop()', 'join()', 'sort()', 'reverse()']);
});

test('script for loops introduce typed variables', () => {
  const text = [
    '<script>',
    '  interface Product { name: string, price: number }',
    '  let products: Product[] = []',
    '  for product in products {',
    '    product.',
    '  }',
    '  for (item, i) in products {',
    '    i.',
    '  }',
    '</script>',
  ].join('\n');
  const types = inlineTypes(text);

  const blocks = scriptForBlocks(text);
  assert.strictEqual(blocks.length, 2, 'both script for loops are found');
  assert.deepStrictEqual(blocks[0].variables.map((v) => v.name), ['product']);
  assert.deepStrictEqual(blocks[1].variables.map((v) => v.name), ['item', 'i']);
  assert.strictEqual(blocks[1].variables[1].isIndex, true);

  const productOffset = offsetAfter(text, 'product.');
  assert.deepStrictEqual(
    labels(completionsFor(text, productOffset, { types: types })),
    ['name', 'price']
  );
  assert.strictEqual(nameType(text, 'product', productOffset, types.globals), 'Product');

  const indexOffset = offsetAfter(text, 'i.');
  assert.deepStrictEqual(
    labels(completionsFor(text, indexOffset, { types: types })),
    ['to_string()']
  );

  // The loop variable is in scope for completion inside the block and
  // resolves to its header for go-to-definition / hover.
  const inScope = scopeAt(text, productOffset).map((v) => v.name);
  assert.ok(inScope.includes('product'));
  const symbol = findSymbol(text, text.indexOf('product.') + 3);
  assert.strictEqual(symbol && symbol.kind, 'loop');
  assert.strictEqual(symbol && symbol.name, 'product');

  // Outside the block the variable no longer resolves.
  const outside = text.indexOf('</script>');
  assert.ok(!scopeAt(text, outside).some((v) => v.name === 'product'));
});

test('script for loops ignore strings and comments', () => {
  const text = [
    '<script>',
    '  let s = "for x in y {"',
    '  // for z in w {',
    '  let items = []',
    '  for item in items {',
    '    item.',
    '  }',
    '</script>',
  ].join('\n');
  const blocks = scriptForBlocks(text);
  assert.strictEqual(blocks.length, 1);
  assert.deepStrictEqual(blocks[0].variables.map((v) => v.name), ['item']);
});

test('interface field types complete declared type names', () => {
  const text = [
    '<script>',
    '  interface Product {',
    '    name: ',
    '  }',
    '</script>',
  ].join('\n');
  const offset = text.indexOf('name: ') + 'name: '.length;

  assert.strictEqual(contextAt(text, offset).kind, 'typeAnnotation');
  assert.strictEqual(inInterfaceAt(text, offset), true);

  const found = labels(completionsFor(text, offset, { types: inlineTypes(text) }));
  assert.ok(found.includes('string'));
  assert.ok(found.includes('number'));
  assert.ok(found.includes('Product'));

  // An object literal value is not a type annotation.
  const literal = '<script>\n  let x = { name: \n</script>';
  const literalOffset = literal.indexOf('name: ') + 'name: '.length;
  assert.strictEqual(contextAt(literal, literalOffset).kind, 'script');
  assert.strictEqual(inInterfaceAt(literal, literalOffset), false);
});

test('type alias and function annotations complete type names', () => {
  const alias = '<script>\n  interface Product { name: string }\n  type Item = \n</script>';
  const aliasOffset = alias.indexOf('type Item = ') + 'type Item = '.length;
  assert.strictEqual(contextAt(alias, aliasOffset).kind, 'typeAnnotation');
  assert.ok(labels(completionsFor(alias, aliasOffset, { types: inlineTypes(alias) })).includes('Product'));

  const param = '<script>\n  interface Product { name: string }\n  fn label(item: \n</script>';
  const paramOffset = param.indexOf('item: ') + 'item: '.length;
  assert.strictEqual(contextAt(param, paramOffset).kind, 'typeAnnotation');

  const ret = '<script>\n  interface Product { name: string }\n  fn label(): \n</script>';
  const retOffset = ret.indexOf('): ') + '): '.length;
  assert.strictEqual(contextAt(ret, retOffset).kind, 'typeAnnotation');
});

test('script keywords include the type declaration words', () => {
  const text = '<script>\n  let x = 0\n  \n</script>';
  const offset = text.indexOf('let x = 0\n  ') + 'let x = 0\n  '.length;
  const found = labels(completionsFor(text, offset));
  for (const keyword of ['let', 'for', 'in', 'if', 'interface', 'type', 'declare', 'export']) {
    assert.ok(found.includes(keyword), keyword);
  }
});

test('builtin tables are consistent', () => {
  const builtins = require('../src/builtins');
  for (const [name, directive] of Object.entries(builtins.DIRECTIVES)) {
    assert.ok(directive.summary, 'directive ' + name + ' has a summary');
    assert.ok(directive.insertText, 'directive ' + name + ' has an insert text');
  }
  for (const completion of builtins.DIRECTIVE_COMPLETIONS) {
    assert.ok(completion.label);
    assert.ok(completion.insertText);
  }
  for (const [kind, methods] of Object.entries(builtins.METHODS)) {
    assert.ok(Array.isArray(methods), kind);
    for (const method of methods) {
      assert.match(method.label, /^[a-z_]+\(\)$/);
      assert.ok(method.insertText);
      assert.ok(method.summary);
    }
  }
  // The portable (Rhai + JavaScript) method set: a number, a string and a
  // boolean all offer `to_string()`, which is what `count.` must suggest.
  for (const kind of ['number', 'string', 'boolean']) {
    assert.ok(builtins.methodsFor(kind).some((method) => method.label === 'to_string()'), kind);
  }
  assert.ok(builtins.methodsFor('unknown').some((method) => method.label === 'len()'));
});

test('script functions carry their declared signature and return type', () => {
  const text = [
    '<script>',
    '  fn label(n: number): string {',
    '    "p" + n',
    '  }',
    '  function total(a, b: number) {',
    '    a + b',
    '  }',
    '  lab',
    '</script>',
  ].join('\n');

  const label = declarations(text).find((entry) => entry.name === 'label');
  assert.deepStrictEqual(label.params, [{ name: 'n', type: 'number' }]);
  assert.strictEqual(label.returnType, 'string');

  const total = declarations(text).find((entry) => entry.name === 'total');
  assert.deepStrictEqual(total.params, [
    { name: 'a', type: undefined },
    { name: 'b', type: 'number' },
  ]);
  assert.strictEqual(total.returnType, undefined);

  const offset = offsetAfter(text, '\n  lab\n');
  const items = completionsFor(text, offset, { types: inlineTypes(text) });
  const found = items.find((item) => item.label === 'label');
  assert.ok(found, 'fn completes');
  assert.strictEqual(found.kind, 'function');
  assert.strictEqual(found.detail, 'fn label(n: number): string');
  assert.ok(found.documentation.includes('Returns `string`'), found.documentation);
});

test('resolveMember finds the member word under the cursor', () => {
  const text = [
    '<script>let products: Product[] = []</script>',
    '<template>',
    '  @for product in products',
    '  {{ product.name }} {{ count.to_string() }}',
    '  @end',
    '</template>',
  ].join('\n');

  // Inside the member word.
  const onName = resolveMember(text, text.indexOf('product.name') + 'product.na'.length);
  assert.strictEqual(onName.receiver, 'product');
  assert.strictEqual(onName.name, 'name');

  // At the very end of the member word.
  const atEnd = resolveMember(text, text.indexOf('product.name') + 'product.name'.length);
  assert.strictEqual(atEnd.receiver, 'product');
  assert.strictEqual(atEnd.name, 'name');

  // Primitive method names resolve too, for hover.
  const onMethod = resolveMember(text, text.indexOf('to_string') + 3);
  assert.strictEqual(onMethod.receiver, 'count');
  assert.strictEqual(onMethod.name, 'to_string');

  // Hovering the receiver itself, or right after the dot, is not a member.
  assert.strictEqual(resolveMember(text, text.indexOf('product.name') + 3), undefined);
  assert.strictEqual(resolveMember(text, text.indexOf('product.') + 'product.'.length), undefined);
});

test('fetch documents its axios-like response envelope', () => {
  const fetchFn = require('../src/builtins').ENGINE_FUNCTIONS.find((entry) => entry.name === 'fetch');
  assert.ok(fetchFn, 'fetch is listed');
  assert.ok(fetchFn.signature.includes('FetchResponse<T>'), fetchFn.signature);
  // The envelope is part of the docs: `res.data` is the body,
  // `res.status` the HTTP status.
  assert.ok(fetchFn.summary.includes('res.data'), fetchFn.summary);
  assert.ok(fetchFn.summary.includes('res.status'), fetchFn.summary);
  // The annotate-to-chain pattern is part of the docs: without a type the
  // editor cannot know the shape of a fetched value.
  assert.ok(fetchFn.summary.includes('Product[]'), fetchFn.summary);
  // The server pattern is stated plainly: synchronous render, so there is
  // nothing like a `loading` state to declare around a fetch.
  assert.ok(fetchFn.summary.includes('synchronous'), fetchFn.summary);
  assert.ok(fetchFn.summary.includes('fails the render'), fetchFn.summary);
});

test('a fetch() binding is a FetchResponse: res. offers data and status', () => {
  const text = [
    '<script>',
    '  let res = fetch("/api/products")',
    '  res.',
    '</script>',
  ].join('\n');
  const types = inlineTypes(text);
  const offset = offsetAfter(text, 'res.');
  assert.strictEqual(nameType(text, 'res', offset, types.globals), 'FetchResponse');

  const items = completionsFor(text, offset, { types: types });
  assert.ok(labels(items).includes('data'), labels(items).join(', '));
  assert.ok(labels(items).includes('status'), labels(items).join(', '));
});

test('hover position on res.data resolves the generic field of FetchResponse', () => {
  const text = '<script>\n  let res = fetch("/api/products")\n  res.data\n</script>';
  const member = resolveMember(text, offsetAfter(text, 'res.data'));
  assert.ok(member);
  assert.strictEqual(member.receiver, 'res');
  assert.strictEqual(member.name, 'data');
});

test('member completion inside @click offers interface fields', () => {
  const text = [
    '<script>',
    '  interface Product {',
    '    name: string',
    '    price: number',
    '    tags: string[]',
    '  }',
    '  let products: Product[] = []',
    '</script>',
    '',
    '<template>',
    '  @for product in products',
    '  <button @click="product.">x</button>',
    '  @end',
    '</template>',
  ].join('\n');
  const offset = offsetAfter(text, '@click="product.');
  assert.strictEqual(contextAt(text, offset).kind, 'expression');

  const found = labels(completionsFor(text, offset, { types: inlineTypes(text), bareDirectives: true }));
  assert.ok(found.includes('name'), found.join(', '));
  assert.ok(found.includes('price'), found.join(', '));
  assert.ok(found.includes('tags'), found.join(', '));
});
