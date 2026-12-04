use rustplate::Template;
use serde_json::json;
use std::io::Write;
use std::process::{Command, Stdio};

const COUNTER: &str = r#"<script>
  fn label(n) { "Clicked " + n + " times" }
  let count = 0
</script>
<template>
  <button @click="count = count + 1">{{ label(count) }}</button>
</template>"#;

const LOOP: &str = r#"<script>
  let items = [#{name: "A"}, #{name: "B"}]
  function removeAt(i) {
    let result = []
    let index = 0
    for item in items {
      if index != i { result.push(item) }
      index += 1
    }
    items = result
  }
</script>
<template>
@for (item, i) in items
<button @click="removeAt(i)">{{ item.name }}</button>
@end
</template>"#;

const BRANCH: &str = r#"<script>
  let loading = true
  let name = "Ben"
</script>
<template>
@if loading
<p>Loading</p>
@else
<p>{{ name }}</p>
@end
</template>"#;

const ATTRS: &str = r#"<script>
  let kind = "on"
</script>
<template>
<div class="{{ kind }}" title="static">{{ kind }}</div>
</template>"#;

/// A tiny DOM: just enough of the browser API for the generated code.
const DOM_STUB: &str = r#"
class RPNode {
  constructor(nodeType) {
    this.nodeType = nodeType;
    this.parentNode = null;
    this.childNodes = [];
    this.attrs = Object.create(null);
    this.listeners = Object.create(null);
    this.$value = "";
  }
  get nodeValue() { return this.$value; }
  set nodeValue(value) {
    this.$value = String(value);
    if (globalThis.__countWrites) globalThis.__writes += 1;
  }
  get firstChild() {
    return this.childNodes.length ? this.childNodes[0] : null;
  }
  get nextSibling() {
    if (!this.parentNode) return null;
    const index = this.parentNode.childNodes.indexOf(this);
    const siblings = this.parentNode.childNodes;
    return index >= 0 && index + 1 < siblings.length ? siblings[index + 1] : null;
  }
  hasAttribute(name) { return name in this.attrs; }
  getAttribute(name) { return name in this.attrs ? this.attrs[name] : null; }
  setAttribute(name, value) { this.attrs[name] = String(value); }
  removeAttribute(name) { delete this.attrs[name]; }
  addEventListener(name, handler) {
    (this.listeners[name] || (this.listeners[name] = [])).push(handler);
  }
  appendChild(child) { return this.insertBefore(child, null); }
  insertBefore(child, reference) {
    if (child.parentNode) child.parentNode.removeChild(child);
    const index = reference ? this.childNodes.indexOf(reference) : this.childNodes.length;
    this.childNodes.splice(index, 0, child);
    child.parentNode = this;
    return child;
  }
  removeChild(child) {
    const index = this.childNodes.indexOf(child);
    if (index >= 0) this.childNodes.splice(index, 1);
    child.parentNode = null;
    return child;
  }
}

class RPText extends RPNode {
  constructor(value) { super(3); this.$value = String(value); }
}

class RPComment extends RPNode {
  constructor(value) { super(8); this.$value = String(value); }
}

class RPElement extends RPNode {
  constructor(tag) { super(1); this.tagName = tag; }
}

globalThis.document = {
  currentScript: null,
  createElement(tag) { return new RPElement(tag); },
  createTextNode(value) { return new RPText(value); },
  createComment(value) { return new RPComment(value); }
};

function rpHost() {
  const body = new RPElement("body");
  const host = new RPElement("div");
  body.appendChild(host);
  const script = new RPElement("script");
  body.appendChild(script);
  script.previousElementSibling = host;
  document.currentScript = script;
  return host;
}

function rpSerialize(node) {
  if (node.nodeType === 3) return node.nodeValue;
  if (node.nodeType === 8) return "";
  let html = "<" + node.tagName;
  for (const name of Object.keys(node.attrs)) html += " " + name + "=\"" + node.attrs[name] + "\"";
  html += ">";
  for (const child of node.childNodes) html += rpSerialize(child);
  return html + "</" + node.tagName + ">";
}

function rpElements(host) {
  return host.childNodes.filter((node) => node.nodeType === 1);
}

const host = rpHost();
"#;

fn hydrate(source: &str) -> rustplate::Hydrated {
    Template::parse(source)
        .unwrap()
        .hydrate(&json!({}))
        .unwrap()
}

#[test]
fn server_markup_has_no_client_markers() {
    let counter = hydrate(COUNTER);
    assert!(counter.html.contains("Clicked 0 times"));
    assert!(counter.html.starts_with("<div>"));
    assert!(!counter.html.contains("data-rp"));
    assert!(!counter.html.contains("@click"));
    assert_eq!(counter.state["count"], json!(0));

    let list = hydrate(LOOP);
    assert!(list.html.contains("<button>A</button>"));
    assert!(!list.html.contains("data-rp"));
    assert!(!list.html.contains("@click"));
}

#[test]
fn generated_javascript_builds_the_dom_itself() {
    let hydrated = hydrate(COUNTER);
    let js = &hydrated.js;

    assert!(js.contains("document.createElement(\"button\")"));
    assert!(js.contains("document.createTextNode"));
    assert!(js.contains("addEventListener(\"click\""));
    assert!(js.contains("with ($rp_state)"));

    // References are kept in the closure and updated in place.
    assert!(js.contains("_el0"));
    assert!(js.contains(".nodeValue = $rp_str("));
    assert!(js.contains("$rp_effect(function() {"));
    assert!(js.contains("dispose: function() { $rp_dispose(_owned); }"));

    // No string rendering, no marker attributes, no delegated lookup.
    assert!(!js.contains("$rp_out"));
    assert!(!js.contains("data-rp"));
    assert!(!js.contains("querySelector"));
}

#[test]
fn pages_can_share_one_cached_runtime() {
    let hydrated = hydrate(COUNTER);

    // The program is the page-specific half; the runtime is downloadable once.
    assert!(rustplate::RUNTIME_JS.contains("function $rp_effect"));
    assert!(hydrated.js.starts_with(rustplate::RUNTIME_JS));
    assert!(!hydrated.program.contains("function $rp_effect"));
    assert!(hydrated.program.contains("$rp_effect(function() {"));

    let page = hydrated.page_with_runtime("/rustplate-runtime.js");
    let runtime_at = page
        .find("<script src=\"/rustplate-runtime.js\"></script>")
        .expect("runtime script tag");
    let host_at = page.find(&hydrated.html).expect("host markup");
    let program_at = page.find(&hydrated.program).expect("program script");

    // Runtime, then host, then program: the program finds the host as the
    // previous element of its own <script>.
    assert!(runtime_at < host_at, "{page}");
    assert!(host_at < program_at, "{page}");
}

#[test]
fn unrelated_state_changes_do_not_rerun_bindings() {
    if !node_available() {
        eprintln!("skipping: node is not installed");
        return;
    }

    // Only the binding that read `b` may write to the DOM; the `<p>` bound to
    // `a` must not re-evaluate at all.
    let source = r#"<script>
    let a = 1
    let b = 2
    </script>
    <template>
<p>{{ a }}</p>
<p>{{ b }}</p>
</template>"#;

    let hydrated = hydrate(source);
    let tail = r#"
globalThis.__writes = 0;
globalThis.__countWrites = true;
globalThis.__rustplate.state.b = 3;
Promise.resolve().then(function() {
  process.stdout.write(rpSerialize(host) + "\n" + JSON.stringify({
    writes: globalThis.__writes
  }));
});
"#;

    let result = run_node(&format!("{DOM_STUB}{}{tail}", hydrated.js));
    assert!(
        result.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );

    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        stdout.contains("<div>\n<p>1</p>\n<p>3</p>\n</div>"),
        "unexpected DOM: {stdout}"
    );
    assert!(
        stdout.contains(r#""writes":1"#),
        "unexpected updates: {stdout}"
    );
}

#[test]
fn typescript_annotations_are_stripped_by_the_client() {
    let source = r#"<script>
  interface Item { name: string }
  let items: Item[] = [#{name: "A"}]
  fn label(item: Item): string {
    item.name
  }
</script>
<template>
  <p>{{ label(items[0]) }}</p>
</template>"#;

    let hydrated = hydrate(source);
    assert!(!hydrated.js.contains("interface"));
    assert!(!hydrated.js.contains("Item[]"));
    assert!(hydrated.js.contains("function label(item)"));
    assert!(hydrated.js.contains("item.name"));
}

#[test]
fn if_and_for_use_dedicated_blocks() {
    let branch = hydrate(BRANCH);
    assert!(branch.js.contains("$rp_if("));
    assert!(branch.js.contains("$rp_truthy(loading) ? 0 : 1"));

    let list = hydrate(LOOP);
    assert!(list.js.contains("$rp_for("));
    assert!(list.js.contains("function _r"));
}

#[test]
fn click_updates_the_text_node_in_place() {
    if !node_available() {
        eprintln!("skipping: node is not installed");
        return;
    }

    let hydrated = hydrate(COUNTER);
    let tail = r#"
const button = rpElements(host)[0];
const text = button.childNodes[0];
button.listeners.click[0]({ target: button });
Promise.resolve().then(function() {
  process.stdout.write(rpSerialize(host) + "\n" + JSON.stringify({
    sameButton: rpElements(host)[0] === button,
    sameText: button.childNodes[0] === text
  }));
});
"#;

    let result = run_node(&format!("{DOM_STUB}{}{tail}", hydrated.js));
    assert!(
        result.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );

    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        stdout.contains("<div>\n  <button>Clicked 1 times</button>\n</div>"),
        "unexpected DOM: {stdout}"
    );
    assert!(stdout.contains(r#""sameButton":true"#), "{stdout}");
    assert!(stdout.contains(r#""sameText":true"#), "{stdout}");
}

#[test]
fn loop_items_keep_their_dom_when_another_item_is_removed() {
    if !node_available() {
        eprintln!("skipping: node is not installed");
        return;
    }

    let hydrated = hydrate(LOOP);
    let tail = r#"
const before = rpElements(host);
before[1].listeners.click[0]({ target: before[1] });
Promise.resolve().then(function() {
  const after = rpElements(host);
  process.stdout.write(rpSerialize(host) + "\n" + JSON.stringify({
    count: after.length,
    keptFirst: after[0] === before[0]
  }));
});
"#;

    let result = run_node(&format!("{DOM_STUB}{}{tail}", hydrated.js));
    assert!(
        result.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );

    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        stdout.contains("<div>\n<button>A</button>\n</div>"),
        "unexpected DOM: {stdout}"
    );
    assert!(stdout.contains(r#""count":1"#), "{stdout}");
    assert!(stdout.contains(r#""keptFirst":true"#), "{stdout}");
}

#[test]
fn branches_swap_only_the_selected_block() {
    if !node_available() {
        eprintln!("skipping: node is not installed");
        return;
    }

    let hydrated = hydrate(BRANCH);
    let tail = r#"
const loading = rpElements(host)[0];
globalThis.__rustplate.state.loading = false;
Promise.resolve().then(function() {
  const after = rpElements(host);
  process.stdout.write(rpSerialize(host) + "\n" + JSON.stringify({
    count: after.length,
    replaced: after[0] !== loading
  }));
});
"#;

    let result = run_node(&format!("{DOM_STUB}{}{tail}", hydrated.js));
    assert!(
        result.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );

    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        stdout.contains("<div>\n<p>Ben</p>\n</div>"),
        "unexpected DOM: {stdout}"
    );
    assert!(stdout.contains(r#""count":1"#), "{stdout}");
    assert!(stdout.contains(r#""replaced":true"#), "{stdout}");
}

#[test]
fn dynamic_attributes_are_updated_in_place() {
    if !node_available() {
        eprintln!("skipping: node is not installed");
        return;
    }

    let hydrated = hydrate(ATTRS);
    assert!(!hydrated.html.contains("{{"));

    let tail = r#"
const element = rpElements(host)[0];
const before = element;
globalThis.__rustplate.state.kind = "off";
Promise.resolve().then(function() {
  process.stdout.write(rpSerialize(host) + "\n" + JSON.stringify({
    sameElement: rpElements(host)[0] === before
  }));
});
"#;

    let result = run_node(&format!("{DOM_STUB}{}{tail}", hydrated.js));
    assert!(
        result.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );

    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        stdout.contains("<div>\n<div title=\"static\" class=\"off\">off</div>\n</div>"),
        "unexpected DOM: {stdout}"
    );
    assert!(stdout.contains(r#""sameElement":true"#), "{stdout}");
}

#[test]
fn nested_blocks_render_inside_their_parent_element() {
    if !node_available() {
        eprintln!("skipping: node is not installed");
        return;
    }

    let source = r#"<script>
    let items = [#{name: "A"}, #{name: "B"}]
    let show = true
    </script>
    <template>
    <ul>
    @if show
    @for item in items
    <li>{{ item.name }}</li>
    @end
    @end
    </ul>
    </template>"#;

    let hydrated = hydrate(source);
    assert!(hydrated.html.contains("<li>A</li>"));

    let tail = r#"
const list = host.childNodes.filter((node) => node.nodeType === 1 && node.tagName === "ul")[0];
process.stdout.write(JSON.stringify({
  html: rpSerialize(host).replace(/\s+/g, ""),
  items: list ? list.childNodes.filter((node) => node.nodeType === 1).length : -1
}));
"#;

    let result = run_node(&format!("{DOM_STUB}{}{tail}", hydrated.js));
    assert!(
        result.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );

    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        stdout.contains(r#""html":"<div><ul><li>A</li><li>B</li></ul></div>"#),
        "unexpected DOM: {stdout}"
    );
    assert!(stdout.contains(r#""items":2"#), "{stdout}");
}

#[test]
fn generated_javascript_is_syntactically_valid() {
    if !node_available() {
        eprintln!("skipping: node is not installed");
        return;
    }

    let source = r#"<script>
    fn total(items) {
      let sum = 0
      for item in items { sum += item.price }
      sum
    }
    let products = [#{name: "A", price: 10}, #{name: "B", price: 20}]
    </script>
    <template>@for product in products
    <button @click="products.push({name: 'C', price: 30})">{{ product.name }}</button>
    @end
    <p>Total: {{ total(products) }}</p></template>"#;

    let hydrated = hydrate(source);

    let output = Command::new("node")
        .args(["--check", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(hydrated.js.as_bytes())?;
            child.wait_with_output()
        })
        .expect("node should run");

    assert!(
        output.status.success(),
        "node --check failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn node_available() -> bool {
    Command::new("node")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn run_node(source: &str) -> std::process::Output {
    let mut child = Command::new("node")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("node should run");

    child
        .stdin
        .take()
        .unwrap()
        .write_all(source.as_bytes())
        .expect("write js");

    child.wait_with_output().expect("node should finish")
}

#[test]
fn client_renders_switch_empty_and_false_while() {
    if !node_available() {
        eprintln!("skipping: node is not installed");
        return;
    }

    let source = r#"<script>
let items = []
let kind = "b"
</script>
<template>
<ul>
@for item in items
<li>{{ item }}</li>
@empty
<li>empty</li>
@end
</ul>
@switch kind
@case "a"
<p>A</p>
@case "b"
<p>B</p>
@default
<p>D</p>
@end
@while false
<p>never</p>
@end
</template>"#;

    let hydrated = hydrate(source);
    assert!(hydrated.js.contains("$rp_switch("));
    assert!(hydrated.js.contains("$rp_while("));

    let tail = r#"
process.stdout.write(rpSerialize(host));
"#;
    let result = run_node(&format!("{DOM_STUB}{}{tail}", hydrated.js));
    assert!(
        result.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );

    let stdout = String::from_utf8_lossy(&result.stdout);
    let compact = stdout.split_whitespace().collect::<String>();
    assert!(
        compact.contains("<div><ul><li>empty</li></ul><p>B</p></div>"),
        "unexpected DOM: {stdout}"
    );
}

#[test]
fn event_modifiers_run_before_the_handler() {
    if !node_available() {
        eprintln!("skipping: node is not installed");
        return;
    }

    let source = r#"<script>
let count = 0
</script>
<template>
<button @click.self.stop.prevent.once="count = count + 1">{{ count }}</button>
</template>"#;

    let hydrated = hydrate(source);
    assert!(hydrated.js.contains("event.target !== event.currentTarget"));
    assert!(hydrated.js.contains("event.stopPropagation();"));
    assert!(hydrated.js.contains("event.preventDefault();"));
    assert!(hydrated.js.contains("once: true"));

    let tail = r#"
const button = rpElements(host)[0];
let stopped = false;
let prevented = false;
const event = {
  target: button,
  currentTarget: button,
  stopPropagation: function() { stopped = true; },
  preventDefault: function() { prevented = true; }
};
button.listeners.click[0](event);
Promise.resolve().then(function() {
  process.stdout.write(rpSerialize(host) + "\n" + JSON.stringify({
    stopped: stopped,
    prevented: prevented
  }));
});
"#;
    let result = run_node(&format!("{DOM_STUB}{}{tail}", hydrated.js));
    assert!(
        result.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );

    let stdout = String::from_utf8_lossy(&result.stdout);
    let compact = stdout.replace(['\n', ' ', '\t'], "");
    assert!(
        compact.contains("<div><button>1</button></div>"),
        "{stdout}"
    );
    assert!(stdout.contains(r#""stopped":true"#), "{stdout}");
    assert!(stdout.contains(r#""prevented":true"#), "{stdout}");
}

#[test]
fn client_while_throws_instead_of_freezing() {
    if !node_available() {
        eprintln!("skipping: node is not installed");
        return;
    }

    // SSR must succeed, so render a loop that is false on the server and
    // then force the generated client into the guarded path.
    let source = "<template>@while false\nx\n@end\n</template>";
    let hydrated = hydrate(source);
    let js = hydrated
        .js
        .replace("$rp_max_iterations = 10000;", "$rp_max_iterations = 3;")
        .replace("$rp_truthy(false)", "$rp_truthy(true)");

    let script = format!(
        "{DOM_STUB}\ntry {{\n{js}\nprocess.stdout.write(\"no-error\");\n}} catch (error) {{\nprocess.stdout.write(String(error.message));\n}}"
    );
    let result = run_node(&script);
    assert!(
        result.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );

    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        stdout.contains("`@while` exceeded the loop limit of 3"),
        "{stdout}"
    );
}

#[test]
fn client_destructures_map_items() {
    if !node_available() {
        eprintln!("skipping: node is not installed");
        return;
    }

    let source = r#"<script>
let items = [#{ name: "A" }]
</script><template>@for { name } in items
<p>{{ name }}</p>
@end</template>"#;
    let hydrated = hydrate(source);
    assert!(hydrated.html.contains("<p>A</p>"));

    let tail = r#"
globalThis.__rustplate.state.items = [{ name: "B" }, { name: "C" }];
globalThis.__rustplate.flush();
process.stdout.write(rpSerialize(host));
"#;
    let result = run_node(&format!("{DOM_STUB}{}{tail}", hydrated.js));
    assert!(
        result.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );

    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(stdout.contains("<p>B</p>"), "unexpected DOM: {stdout}");
    assert!(stdout.contains("<p>C</p>"), "unexpected DOM: {stdout}");
}
