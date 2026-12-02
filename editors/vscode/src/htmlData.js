'use strict';

// HTML attribute data from `vscode-html-languageservice` — the same data
// VS Code's own HTML language service ships.
//
// The table is not hand-written: `provideAttributes(tag)` returns the real
// attributes for a tag (its own plus the global ones — `class`, `id`,
// `style`, ...), each with documentation, so `<a h…` offers `href` and
// `<button h…` does not. Only `.rpl` uses this: in `.html`, VS Code's
// provider offers the same data natively.
//
// Two things the data does not give us:
//
// - Boolean attributes: `provideValues` is empty for `disabled` and for
//   `class` alike, so the fixed HTML-spec set is kept below (it decides
//   whether the completion inserts the bare name).
// - Inline event attributes (`onclick`, `oninput`, ...): Rustplate binds
//   events with `@click="handler"`, and an `onclick=""` content attribute
//   cannot capture template state, so they are filtered out.

const BOOLEAN_ATTRIBUTES = new Set([
  'async',
  'autofocus',
  'checked',
  'controls',
  'default',
  'defer',
  'disabled',
  'formnovalidate',
  'hidden',
  'inert',
  'ismap',
  'itemscope',
  'loop',
  'multiple',
  'muted',
  'novalidate',
  'open',
  'playsinline',
  'readonly',
  'required',
  'reversed',
  'selected',
]);

let provider;
let providerTried = false;

function loadProvider() {
  if (providerTried) {
    return provider;
  }
  providerTried = true;
  try {
    // A packaging mishap must not take the whole extension down, so the
    // provider is loaded defensively: without it, attribute completion is
    // simply empty.
    provider = require('vscode-html-languageservice').getDefaultHTMLDataProvider();
  } catch (_) {
    provider = undefined;
  }
  return provider;
}

// Whether the language service is present. Tests skip the attribute suite
// without it, mirroring how grammar.test.js skips without vscode-textmate.
function available() {
  return Boolean(loadProvider());
}

// `on*` names in HTML data are all inline event content attributes.
function isInlineEventAttribute(name) {
  return /^on[a-z]+$/.test(name);
}

function toSummary(description) {
  if (!description) {
    return '';
  }
  const text = typeof description === 'string' ? description : description.value || '';
  return text.split('\n')[0].trim();
}

const cache = new Map();

// Attributes for one tag (its own plus the global ones), as
// `{ name, summary, boolean }`. An unknown tag gets the global attributes.
// Tag attributes come first in the provider output, so when an attribute
// exists on both the tag and the global list the tag-specific
// documentation wins. Cached per tag.
function attributesForTag(tag) {
  const dataProvider = loadProvider();
  if (!dataProvider) {
    return [];
  }
  const key = (tag || '').toLowerCase() || '*';
  if (cache.has(key)) {
    return cache.get(key);
  }
  const seen = new Set();
  const list = [];
  for (const attribute of dataProvider.provideAttributes(key)) {
    if (isInlineEventAttribute(attribute.name)) {
      continue;
    }
    const name = attribute.name.toLowerCase();
    if (seen.has(name)) {
      continue;
    }
    seen.add(name);
    list.push({
      name,
      summary: toSummary(attribute.description),
      boolean: BOOLEAN_ATTRIBUTES.has(name),
    });
  }
  list.sort((a, b) => a.name.localeCompare(b.name));
  cache.set(key, list);
  return list;
}

module.exports = {
  BOOLEAN_ATTRIBUTES,
  available,
  attributesForTag,
  isInlineEventAttribute,
  toSummary,
};
