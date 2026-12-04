//! Emit the client program from the DOM tree.
//!
//! Every dynamic value becomes one effect:
//!
//! ```js
//! $rp_effect(function() { _tx0.nodeValue = $rp_str(label(count)); }, _owned);
//! ```
//!
//! and the runtime only re-runs the effects whose state keys changed.
//!
//! Generation happens in two steps. [`program`] builds the program for a
//! template and leaves [`merge`]'s marker where the state snapshot goes;
//! [`merge`] fills that marker in. Both are pure functions of the template,
//! so `Renderer` keeps the program and only pays for it on the first render.

use crate::ast::{EventBinding, Template};
use crate::dom::{self, Attr, Dom, Part};
use serde_json::Value;
use std::fmt::Write;

use super::emit::Emitter;
use super::js::{js_string_literal, json_for_script};
use super::transpile::{
    add_return, expr_uses_identifier, extract_functions, js_expr, rewrite_methods,
    strip_param_types, transpile_conditions, transpile_for_loops,
};

const RUNTIME: &str = include_str!("runtime.js");

/// Where the state snapshot goes in a program.
const STATE_MARKER: &str = "\u{0}";

/// Generated JavaScript for one template.
pub(crate) struct Generated {
    /// Runtime plus program: one standalone script.
    pub(crate) js: String,
    /// Program only, for pages that load the runtime from a cached file.
    /// It expects the runtime's top-level declarations to be global.
    pub(crate) program: String,
}

/// Build a program without the state snapshot.
pub(crate) fn program(
    template: &Template,
    max_iterations: usize,
) -> Result<String, crate::RenderError> {
    let tree = dom::build(&template.nodes);
    let mut generator = Generator::new(&template.events);
    let root = generator.region(&tree, &[]);

    let mut program = String::with_capacity(2048);
    program.push_str("(function(){\n");

    let _ = writeln!(program, "$rp_max_iterations = {max_iterations};");
    let _ = writeln!(program, "$rp_data = {STATE_MARKER};");
    program.push_str("const $rp_state = $rp_state_proxy();\n");

    // Functions declared in the script run in the browser too. Top-level state
    // is not re-executed: the JSON snapshot already contains the SSR result, so
    // a `fetch()` is never repeated during start-up.
    if let Some(script) = &template.script {
        let code = crate::script::strip_types(&script.code);
        for function in extract_functions(&code) {
            let params = strip_param_types(&function.params);
            let body = transpile_conditions(&transpile_for_loops(&function.body));
            let body = rewrite_methods(&body);
            let body = add_return(&body);
            program.push_str("with ($rp_state) {\n");
            let _ = writeln!(
                program,
                "$rp_state.{} = function {}({}) {{ {} }};",
                function.name, function.name, params, body
            );
            program.push_str("}\n");
        }
    }

    program.push_str(&generator.functions.join(""));

    let mut emitter = Emitter::new();
    emitter.block("if (typeof document !== \"undefined\")", |emitter| {
        emitter.line(&format!("$rp_root = {root}();"));
        emitter.line("var $rp_host = $rp_host_element();");
        emitter.block("if ($rp_host)", |emitter| {
            emitter.line("$rp_mount($rp_host, $rp_root.nodes);");
            emitter.line("$rp_mounted = true;");
            emitter.line("$rp_ready = true;");
            emitter.line("$rp_flush();");
        });
    });
    emitter.block("if (typeof globalThis !== \"undefined\")", |emitter| {
        emitter.open("globalThis.__rustplate =");
        emitter.line("state: $rp_state,");
        emitter.line("root: $rp_root,");
        emitter.open("mount: function(host)");
        emitter.line("if (!$rp_root || !host) return;");
        emitter.line("$rp_mount(host, $rp_root.nodes);");
        emitter.line("$rp_mounted = true;");
        emitter.line("$rp_ready = true;");
        emitter.line("$rp_flush();");
        emitter.close(",");
        emitter.line("flush: function() { $rp_flush(); }");
        emitter.close(";");
    });

    program.push('\n');
    program.push_str(&emitter.into_string());
    program.push_str("})();\n");

    Ok(program)
}

/// Fill the state snapshot into a program built by [`program`].
pub(crate) fn merge(program: &str, state: &Value) -> Generated {
    let program = program.replace(STATE_MARKER, &json_for_script(state));
    let mut js = String::with_capacity(RUNTIME.len() + program.len() + 1);
    js.push_str(RUNTIME);
    js.push('\n');
    js.push_str(&program);
    Generated { js, program }
}
/// Names of the generated closure variables.
///
/// One counter per kind keeps the output readable: `_el0`, `_tx1`, `_cm2`,
/// `_on3`, ... exactly the bookkeeping a hand-written Solid-style renderer
/// would use.
#[derive(Default)]
struct Names {
    element: usize,
    text: usize,
    comment: usize,
    listener: usize,
    region: usize,
}
struct Generator<'a> {
    events: &'a [EventBinding],
    names: Names,
    functions: Vec<String>,
}

/// Code for one rebuildable region (the root, an `@if` branch, a loop body).
struct Region {
    code: String,
    /// Variables that make up the nodes this region returns.
    nodes: Vec<String>,
}

impl<'a> Generator<'a> {
    fn new(events: &'a [EventBinding]) -> Self {
        Self {
            events,
            names: Names::default(),
            functions: Vec::new(),
        }
    }
    /// Compile a node list into a region function and return its name.
    ///
    /// The function returns `{ nodes, dispose }` and owns its effects through
    /// `_owned`, so a replaced branch or list item can release them. `params`
    /// carries the loop variables, so a loop item's handlers capture its values
    /// directly.
    fn region(&mut self, nodes: &[Dom], params: &[&str]) -> String {
        let name = self.next_region();
        let mut region = Region {
            code: String::new(),
            nodes: Vec::new(),
        };

        for node in nodes {
            self.emit(node, None, &mut region);
        }

        let mut code = String::new();
        let _ = writeln!(code, "function {name}({}) {{", params.join(", "));
        code.push_str("  with ($rp_state) {\n");
        code.push_str("    const _owned = [];\n");
        code.push_str(&region.code);
        code.push_str("    return {\n");
        let _ = writeln!(code, "      nodes: [{}],", region.nodes.join(", "));
        code.push_str("      dispose: function() { $rp_dispose(_owned); }\n");
        code.push_str("    };\n  }\n}\n");

        self.functions.push(code);
        name
    }

    fn emit(&mut self, node: &Dom, parent: Option<&str>, region: &mut Region) {
        match node {
            Dom::Text(text) => {
                if text.is_empty() {
                    return;
                }
                let var = self.next_text();
                line(
                    &mut region.code,
                    2,
                    &format!(
                        "const {var} = document.createTextNode({});",
                        js_string_literal(text)
                    ),
                );
                attach(&mut region.code, parent, &var, &mut region.nodes);
            }

            Dom::Comment(text) => {
                let var = self.next_comment();
                line(
                    &mut region.code,
                    2,
                    &format!(
                        "const {var} = document.createComment({});",
                        js_string_literal(text)
                    ),
                );
                attach(&mut region.code, parent, &var, &mut region.nodes);
            }

            Dom::Expr { source, raw } => {
                if *raw {
                    // Raw HTML cannot be streamed into a text node, so it gets
                    // an anchor and is replaced as nodes.
                    let var = self.next_comment();
                    line(
                        &mut region.code,
                        2,
                        &format!("const {var} = document.createComment(\"\");"),
                    );
                    attach(&mut region.code, parent, &var, &mut region.nodes);
                    line(
                        &mut region.code,
                        2,
                        &format!(
                            "$rp_effect(function() {{ $rp_html({var}, $rp_str({})); }}, _owned);",
                            js_expr(source)
                        ),
                    );
                } else {
                    let var = self.next_text();
                    line(
                        &mut region.code,
                        2,
                        &format!("const {var} = document.createTextNode(\"\");"),
                    );
                    attach(&mut region.code, parent, &var, &mut region.nodes);
                    line(
                        &mut region.code,
                        2,
                        &format!(
                            "$rp_effect(function() {{ {var}.nodeValue = $rp_str({}); }}, _owned);",
                            js_expr(source)
                        ),
                    );
                }
            }

            Dom::Element(element) => {
                let var = self.next_element();
                line(
                    &mut region.code,
                    2,
                    &format!(
                        "const {var} = document.createElement({});",
                        js_string_literal(&element.tag)
                    ),
                );
                self.emit_attributes(element, &var, region);
                for child in &element.children {
                    self.emit(child, Some(&var), region);
                }
                attach(&mut region.code, parent, &var, &mut region.nodes);
            }

            Dom::If { branches } => {
                let anchor = self.next_comment();
                line(
                    &mut region.code,
                    2,
                    &format!("const {anchor} = document.createComment(\"\");"),
                );
                attach(&mut region.code, parent, &anchor, &mut region.nodes);

                let mut builders = Vec::new();
                for branch in branches {
                    builders.push(self.region(&branch.body, &[]));
                }

                let mut pick = String::new();
                let mut has_else = false;
                for (index, branch) in branches.iter().enumerate() {
                    match &branch.condition {
                        Some(condition) => pick.push_str(&format!(
                            "$rp_truthy({}) ? {} : ",
                            js_expr(condition),
                            index
                        )),
                        None => {
                            pick.push_str(&index.to_string());
                            has_else = true;
                        }
                    }
                }
                if !has_else {
                    pick.push_str(&branches.len().to_string());
                }

                line(
                    &mut region.code,
                    2,
                    &format!(
                        "$rp_if({anchor}, function() {{ return {pick}; }}, [{}], _owned);",
                        builders.join(", ")
                    ),
                );
            }

            Dom::For {
                item,
                pattern,
                index,
                iterable,
                body,
                empty,
            } => {
                let anchor = self.next_comment();
                line(
                    &mut region.code,
                    2,
                    &format!("const {anchor} = document.createComment(\"\");"),
                );
                attach(&mut region.code, parent, &anchor, &mut region.nodes);

                let uses_index = index
                    .as_ref()
                    .is_some_and(|name| self.uses_identifier(body, name));
                let destructure = pattern
                    .as_ref()
                    .map(|fields| format!("{{ {} }}", fields.join(", ")));
                let item_param = destructure.as_deref().unwrap_or(item.as_str());
                let params: Vec<&str> = match index {
                    Some(index) => vec![item_param, index.as_str()],
                    None => vec![item_param],
                };
                let build = self.region(body, &params);
                let empty = if empty.is_empty() {
                    "null".to_string()
                } else {
                    self.region(empty, &[])
                };

                line(
                    &mut region.code,
                    2,
                    &format!(
                        "$rp_for({anchor}, function() {{ return $rp_each({}); }}, {build}, {empty}, {uses_index}, _owned);",
                        js_expr(iterable)
                    ),
                );
            }

            Dom::Switch { subject, branches } => {
                let anchor = self.next_comment();
                line(
                    &mut region.code,
                    2,
                    &format!("const {anchor} = document.createComment(\"\");"),
                );
                attach(&mut region.code, parent, &anchor, &mut region.nodes);

                let mut cases = Vec::new();
                let mut builders = Vec::new();
                let mut has_default = false;
                for branch in branches {
                    match &branch.condition {
                        Some(condition) => {
                            cases.push(format!("function() {{ return {}; }}", js_expr(condition)))
                        }
                        None => has_default = true,
                    }
                    builders.push(self.region(&branch.body, &[]));
                }

                line(
                    &mut region.code,
                    2,
                    &format!(
                        "$rp_switch({anchor}, function() {{ return {}; }}, [{}], [{}], {has_default}, _owned);",
                        js_expr(subject),
                        cases.join(", "),
                        builders.join(", ")
                    ),
                );
            }

            Dom::While { condition, body } => {
                let anchor = self.next_comment();
                line(
                    &mut region.code,
                    2,
                    &format!("const {anchor} = document.createComment(\"\");"),
                );
                attach(&mut region.code, parent, &anchor, &mut region.nodes);

                let build = self.region(body, &[]);
                line(
                    &mut region.code,
                    2,
                    &format!(
                        "$rp_while({anchor}, function() {{ return $rp_truthy({}); }}, {build}, _owned);",
                        js_expr(condition)
                    ),
                );
            }
        }
    }

    fn emit_attributes(&mut self, element: &dom::Element, var: &str, region: &mut Region) {
        for attr in &element.attrs {
            match attr {
                Attr::Static { name, value } => {
                    let name = js_string_literal(name);
                    let value = match value {
                        Some(value) => js_string_literal(value),
                        None => "\"\"".to_string(),
                    };
                    line(
                        &mut region.code,
                        2,
                        &format!("{var}.setAttribute({name}, {value});"),
                    );
                }

                Attr::Event { kind, id } => {
                    let event = self.events.iter().find(|event| event.id == *id);
                    let handler = event
                        .map(|event| {
                            let source = transpile_for_loops(event.handler.source.trim());
                            rewrite_methods(&transpile_conditions(&source))
                        })
                        .unwrap_or_default();
                    let modifiers = event
                        .map(|event| event.modifiers.clone())
                        .unwrap_or_default();
                    let listener = self.next_listener();
                    line(
                        &mut region.code,
                        2,
                        &format!("const {listener} = function(event) {{"),
                    );

                    if modifiers.iter().any(|modifier| modifier == "self") {
                        line(
                            &mut region.code,
                            3,
                            "if (event.target !== event.currentTarget) return;",
                        );
                    }
                    if modifiers.iter().any(|modifier| modifier == "stop") {
                        line(&mut region.code, 3, "event.stopPropagation();");
                    }
                    if modifiers.iter().any(|modifier| modifier == "prevent") {
                        line(&mut region.code, 3, "event.preventDefault();");
                    }

                    let keys = key_modifier_values(&modifiers);
                    if !keys.is_empty() {
                        let check = keys
                            .iter()
                            .map(|key| format!("event.key !== {}", js_string_literal(key)))
                            .collect::<Vec<_>>()
                            .join(" && ");
                        line(&mut region.code, 3, &format!("if ({check}) return;"));
                    }

                    if !handler.is_empty() {
                        for handler_line in handler.lines() {
                            line(&mut region.code, 3, handler_line.trim());
                        }
                    }
                    line(&mut region.code, 2, "};");

                    let mut options = Vec::new();
                    if modifiers.iter().any(|modifier| modifier == "capture") {
                        options.push("capture: true");
                    }
                    if modifiers.iter().any(|modifier| modifier == "once") {
                        options.push("once: true");
                    }
                    if modifiers.iter().any(|modifier| modifier == "passive") {
                        options.push("passive: true");
                    }
                    let options = if options.is_empty() {
                        String::new()
                    } else {
                        format!(", {{ {} }}", options.join(", "))
                    };
                    line(
                        &mut region.code,
                        2,
                        &format!(
                            "{var}.addEventListener({}, {listener}{options});",
                            js_string_literal(kind)
                        ),
                    );
                }

                Attr::Dynamic { name, parts } => {
                    let value = parts
                        .iter()
                        .map(|part| match part {
                            Part::Text(text) => js_string_literal(text),
                            Part::Expr { source, .. } => {
                                format!("$rp_str({})", js_expr(source))
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" + ");

                    // `value`/`checked` must be written as properties, or a
                    // user edit would be reverted on the next update pass.
                    let update =
                        if matches!(name.as_str(), "value" | "checked" | "selected" | "disabled") {
                            format!("$rp_prop({var}, {}, {value});", js_string_literal(name))
                        } else {
                            format!("$rp_attr({var}, {}, {value});", js_string_literal(name))
                        };
                    line(
                        &mut region.code,
                        2,
                        &format!("$rp_effect(function() {{ {update} }}, _owned);"),
                    );
                }
            }
        }
    }

    /// Does this subtree read `name`? Used to decide whether a loop item must
    /// be rebuilt when its index changes.
    fn uses_identifier(&self, nodes: &[Dom], name: &str) -> bool {
        nodes.iter().any(|node| match node {
            Dom::Expr { source, .. } => expr_uses_identifier(source, name),
            Dom::Element(element) => {
                element.attrs.iter().any(|attr| match attr {
                    Attr::Dynamic { parts, .. } => parts.iter().any(|part| match part {
                        Part::Expr { source, .. } => expr_uses_identifier(source, name),
                        Part::Text(_) => false,
                    }),
                    Attr::Event { id, .. } => self
                        .events
                        .iter()
                        .find(|event| event.id == *id)
                        .is_some_and(|event| expr_uses_identifier(&event.handler.source, name)),
                    Attr::Static { .. } => false,
                }) || self.uses_identifier(&element.children, name)
            }
            Dom::If { branches } => branches
                .iter()
                .any(|branch| self.uses_identifier(&branch.body, name)),
            Dom::For { body, empty, .. } => {
                self.uses_identifier(body, name) || self.uses_identifier(empty, name)
            }
            Dom::While { condition, body } => {
                expr_uses_identifier(condition, name) || self.uses_identifier(body, name)
            }
            Dom::Switch { subject, branches } => {
                expr_uses_identifier(subject, name)
                    || branches.iter().any(|branch| {
                        branch
                            .condition
                            .as_deref()
                            .is_some_and(|condition| expr_uses_identifier(condition, name))
                            || self.uses_identifier(&branch.body, name)
                    })
            }
            Dom::Text(_) | Dom::Comment(_) => false,
        })
    }

    fn next_element(&mut self) -> String {
        let index = self.names.element;
        self.names.element += 1;
        format!("_el{index}")
    }

    fn next_text(&mut self) -> String {
        let index = self.names.text;
        self.names.text += 1;
        format!("_tx{index}")
    }

    fn next_comment(&mut self) -> String {
        let index = self.names.comment;
        self.names.comment += 1;
        format!("_cm{index}")
    }

    fn next_listener(&mut self) -> String {
        let index = self.names.listener;
        self.names.listener += 1;
        format!("_on{index}")
    }

    fn next_region(&mut self) -> String {
        let index = self.names.region;
        self.names.region += 1;
        format!("_r{index}")
    }
}

fn key_modifier_values(modifiers: &[String]) -> Vec<&'static str> {
    let mut keys = Vec::new();
    for modifier in modifiers {
        match modifier.as_str() {
            "enter" => keys.push("Enter"),
            "esc" | "escape" => keys.push("Escape"),
            "space" => keys.push(" "),
            "tab" => keys.push("Tab"),
            "up" => keys.push("ArrowUp"),
            "down" => keys.push("ArrowDown"),
            "left" => keys.push("ArrowLeft"),
            "right" => keys.push("ArrowRight"),
            "delete" => {
                keys.push("Backspace");
                keys.push("Delete");
            }
            _ => {}
        }
    }
    keys
}

fn line(output: &mut String, indent: usize, text: &str) {
    for _ in 0..indent {
        output.push_str("  ");
    }
    output.push_str(text);
    output.push('\n');
}

fn attach(code: &mut String, parent: Option<&str>, var: &str, nodes: &mut Vec<String>) {
    match parent {
        Some(parent) => line(code, 2, &format!("{parent}.appendChild({var});")),
        None => nodes.push(var.to_string()),
    }
}
