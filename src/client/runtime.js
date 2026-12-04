// rustplate client runtime: signals, effects, and direct DOM helpers.
//
// It stays small and ES5-ish. It is deliberately a classic script: generated
// code uses `with ($rp_state)` for state resolution, which modules and strict
// mode forbid.
//
// Every helper below is a top-level `var`/`function`, so serving this file on
// its own (`rustplate::RUNTIME_JS`) makes them globals that a later per-page
// script can reuse — the browser caches one copy for the whole site.

var $rp_data = {};
var $rp_subs = Object.create(null);
var $rp_pending = [];
var $rp_current = null;
var $rp_queued = false;
var $rp_ready = false;
var $rp_mounted = false;
var $rp_root = null;
var $rp_max_iterations = 10000;

// ---- values -----------------------------------------------------------

function $rp_truthy(value) {
  if (value === null || value === undefined || value === false) return false;
  if (typeof value === "number") return value !== 0 && !Number.isNaN(value);
  if (typeof value === "string") return value.length > 0;
  if (Array.isArray(value)) return value.length > 0;
  if (typeof value === "object") return Object.keys(value).length > 0;
  return true;
}

function $rp_str(value) {
  if (value === null || value === undefined) return "";
  if (typeof value === "string") return value;
  if (typeof value === "boolean") return value ? "true" : "false";
  if (typeof value === "number") return String(value);
  try { return JSON.stringify(value); } catch (_) { return String(value); }
}

function $rp_iter(value) {
  if (value === null || value === undefined) return [];
  return Array.isArray(value) ? value : [];
}

// Block loops accept arrays and plain objects, like Rhai's own iteration.
// Objects keep their keys as the optional index.
function $rp_each(value) {
  if (value === null || value === undefined) return [];
  return value;
}

function ref(value) {
  return value;
}

// ---- signals ----------------------------------------------------------
//
// Reading a state key while an effect runs registers that effect as a
// subscriber of the key. Writing the key queues only those effects.

function $rp_state_proxy() {
  return new Proxy($rp_data, {
    get: function(target, key) {
      // Functions are script helpers, not reactive data.
      if (typeof key === "string" && typeof target[key] !== "function") $rp_track(key);
      return target[key];
    },
    set: function(target, key, value) {
      if (target[key] === value) return true;
      target[key] = value;
      $rp_notify(key);
      $rp_schedule();
      return true;
    },
    deleteProperty: function(target, key) {
      delete target[key];
      $rp_notify(key);
      $rp_schedule();
      return true;
    }
  });
}

function $rp_track(key) {
  if (!$rp_current) return;
  var subs = $rp_subs[key] || ($rp_subs[key] = []);
  if (subs.indexOf($rp_current) < 0) {
    subs.push($rp_current);
    $rp_current.keys.push(key);
  }
}

function $rp_notify(key) {
  var subs = $rp_subs[key];
  if (!subs) return;
  var list = subs.slice();
  for (var i = 0; i < list.length; i++) $rp_queue(list[i]);
}

function $rp_queue(effect) {
  if (effect.dead || effect.queued) return;
  effect.queued = true;
  $rp_pending.push(effect);
}

function $rp_effect(fn, owned) {
  var effect = { isEffect: true, fn: fn, keys: [], dead: false, queued: true };
  if (owned) owned.push(effect);
  $rp_pending.push(effect);
  return effect;
}

function $rp_run(effect) {
  if (effect.dead) return;

  // Drop the previous subscriptions first so branches that are no longer
  // rendered stop waking this effect.
  var keys = effect.keys;
  for (var i = 0; i < keys.length; i++) {
    var subs = $rp_subs[keys[i]];
    if (!subs) continue;
    var at = subs.indexOf(effect);
    if (at >= 0) subs.splice(at, 1);
  }
  keys.length = 0;

  var previous = $rp_current;
  $rp_current = effect;
  try {
    effect.fn();
  } finally {
    $rp_current = previous;
  }
}

function $rp_flush() {
  var guard = 0;
  while ($rp_pending.length > 0) {
    if (guard++ > 10000) { $rp_pending.length = 0; break; }
    var effect = $rp_pending.shift();
    effect.queued = false;
    $rp_run(effect);
  }
}

function $rp_schedule() {
  if (!$rp_ready || !$rp_mounted || $rp_queued) return;
  $rp_queued = true;
  Promise.resolve().then(function() {
    $rp_queued = false;
    $rp_flush();
  });
}

function $rp_dispose(owned) {
  for (var i = 0; i < owned.length; i++) {
    var entry = owned[i];
    if (entry.isEffect) {
      entry.dead = true;
      var keys = entry.keys;
      for (var k = 0; k < keys.length; k++) {
        var subs = $rp_subs[keys[k]];
        if (!subs) continue;
        var at = subs.indexOf(entry);
        if (at >= 0) subs.splice(at, 1);
      }
      keys.length = 0;
    } else if (entry.dispose) {
      entry.dispose();
    }
  }
}

// ---- blocks -----------------------------------------------------------

var $rp_nothing = { nodes: [], dispose: function() {} };

function $rp_if(anchor, pick, builders, owned) {
  var branch = -1;
  var child = $rp_nothing;

  var handle = {
    dispose: function() {
      child.dispose();
      child = $rp_nothing;
    }
  };
  if (owned) owned.push(handle);

  $rp_effect(function() {
    var next = pick();
    if (next === branch) return;
    branch = next;
    $rp_remove(child.nodes);
    child.dispose();
    child = next < builders.length ? builders[next]() : $rp_nothing;
    $rp_insert(anchor, child.nodes);
  }, owned);

  return handle;
}

function $rp_for(anchor, items, build, emptyBuild, usesIndex, owned) {
  var entries = [];
  var empty = null;

  var handle = {
    dispose: function() {
      if (empty) {
        $rp_remove(empty.nodes);
        empty.dispose();
        empty = null;
      }
      for (var i = 0; i < entries.length; i++) entries[i].handle.dispose();
      entries = [];
    }
  };
  if (owned) owned.push(handle);

  function clearEntries() {
    for (var i = 0; i < entries.length; i++) {
      $rp_remove(entries[i].handle.nodes);
      entries[i].handle.dispose();
    }
    entries = [];
  }

  function clearEmpty() {
    if (!empty) return;
    $rp_remove(empty.nodes);
    empty.dispose();
    empty = null;
  }

  $rp_effect(function() {
    var source = items();
    var keys = null;
    var list = source;
    if (!Array.isArray(source)) {
      if (source === null || source === undefined) {
        list = [];
      } else if (typeof source === "object") {
        keys = Object.keys(source);
        list = new Array(keys.length);
        for (var key = 0; key < keys.length; key++) list[key] = source[keys[key]];
      } else {
        throw new Error("rustplate: `@for` expects an array or map");
      }
    }
    if (list.length > $rp_max_iterations) {
      throw new Error("rustplate: `@for` exceeded the loop limit of " + $rp_max_iterations + " iterations");
    }

    if (list.length === 0) {
      clearEntries();
      clearEmpty();
      if (emptyBuild) {
        empty = emptyBuild();
        $rp_insert(anchor, empty.nodes);
      }
      return;
    }

    clearEmpty();
    var next = [];
    var index = 0;
    for (index = 0; index < list.length; index++) {
      var indexValue = keys ? keys[index] : index;
      var previous = entries[index];
      if (previous && previous.item === list[index] && (!usesIndex || previous.index === indexValue)) {
        next.push(previous);
        continue;
      }
      if (previous) {
        $rp_remove(previous.handle.nodes);
        previous.handle.dispose();
      }
      next.push({ item: list[index], index: indexValue, handle: build(list[index], indexValue) });
    }
    for (index = next.length; index < entries.length; index++) {
      $rp_remove(entries[index].handle.nodes);
      entries[index].handle.dispose();
    }
    entries = next;
    $rp_place(anchor, entries);
  }, owned);

  return handle;
}

function $rp_switch(anchor, subject, cases, builders, hasDefault, owned) {
  var current = -1;
  var child = $rp_nothing;

  var handle = {
    dispose: function() {
      $rp_remove(child.nodes);
      child.dispose();
      current = -1;
      child = $rp_nothing;
    }
  };
  if (owned) owned.push(handle);

  $rp_effect(function() {
    var value = subject();
    var next = -1;
    for (var i = 0; i < cases.length; i++) {
      if (value === cases[i]()) {
        next = i;
        break;
      }
    }
    if (next < 0 && hasDefault) next = cases.length;

    if (next === current) return;

    $rp_remove(child.nodes);
    child.dispose();
    current = next;
    child = next < 0 ? $rp_nothing : builders[next]();
    $rp_insert(anchor, child.nodes);
  }, owned);

  return handle;
}

function $rp_while(anchor, condition, build, owned) {
  var entries = [];

  var handle = {
    dispose: function() {
      for (var i = 0; i < entries.length; i++) entries[i].handle.dispose();
      entries = [];
    }
  };
  if (owned) owned.push(handle);

  $rp_effect(function() {
    for (var i = 0; i < entries.length; i++) {
      $rp_remove(entries[i].handle.nodes);
      entries[i].handle.dispose();
    }
    entries = [];

    var iterations = 0;
    while (condition()) {
      if (iterations >= $rp_max_iterations) {
        throw new Error("rustplate: `@while` exceeded the loop limit of " + $rp_max_iterations + " iterations");
      }
      iterations++;
      entries.push({ handle: build() });
    }
    $rp_place(anchor, entries);
  }, owned);

  return handle;
}

// ---- DOM helpers ------------------------------------------------------

function $rp_remove(nodes) {
  for (var i = 0; i < nodes.length; i++) {
    var node = nodes[i];
    if (node.parentNode) node.parentNode.removeChild(node);
  }
}

function $rp_insert(anchor, nodes) {
  var parent = anchor.parentNode;
  if (!parent) return;
  for (var i = 0; i < nodes.length; i++) parent.insertBefore(nodes[i], anchor);
}

function $rp_place(anchor, entries) {
  var parent = anchor.parentNode;
  if (!parent) return;
  var after = anchor;
  for (var entry = entries.length - 1; entry >= 0; entry--) {
    var nodes = entries[entry].handle.nodes;
    for (var index = nodes.length - 1; index >= 0; index--) {
      var node = nodes[index];
      if (node.nextSibling !== after) parent.insertBefore(node, after);
      after = node;
    }
  }
}

function $rp_attr(element, name, value) {
  if (value === null || value === undefined || value === false) {
    if (element.hasAttribute(name)) element.removeAttribute(name);
    return;
  }
  var text = String(value);
  if (element.getAttribute(name) !== text) element.setAttribute(name, text);
}

function $rp_prop(element, name, value) {
  element[name] = value === null || value === undefined ? "" : value;
}

function $rp_html(anchor, html) {
  var parent = anchor.parentNode;
  if (!parent) return;
  $rp_remove(anchor.$rpHtml || []);
  var template = document.createElement("template");
  template.innerHTML = html;
  var fresh = Array.prototype.slice.call(template.content.childNodes);
  for (var i = 0; i < fresh.length; i++) parent.insertBefore(fresh[i], anchor);
  anchor.$rpHtml = fresh;
}

function $rp_mount(host, nodes) {
  while (host.firstChild) host.removeChild(host.firstChild);
  for (var i = 0; i < nodes.length; i++) host.appendChild(nodes[i]);
}

function $rp_host_element() {
  if (typeof document === "undefined" || !document.currentScript) return null;
  var previous = document.currentScript.previousElementSibling;
  return previous && previous.parentNode ? previous : null;
}
