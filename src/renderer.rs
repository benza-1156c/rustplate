//! Rhai-backed renderer.

use crate::ast::{Expr, Node, Script, Template};
use crate::client::{self, Hydrated};
use crate::error::RenderError;
use crate::script;
use crate::value::{
    dynamic_to_json, dynamic_to_string, escape_html_into, is_truthy, is_valid_identifier,
    json_to_dynamic,
};
use rhai::{Array, Dynamic, Engine, EvalAltResult, ImmutableString, Position, Scope, AST};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// Compiled expressions for one render.
///
/// Template expressions are compiled lazily and reused across loop iterations.
/// The cache is local to a render so the renderer stays `Sync` and one request
/// can never observe another request's compiled code.
type ExprCache = HashMap<String, AST>;

/// Loads data for a template that calls `fetch("...")` in its `<script>` block.
///
/// Fetching is intentionally opt-in. Server-side rendering should normally
/// receive data from the application (database, API client, cache, etc.) and
/// pass it to [`Renderer::render`]. A `Fetcher` is useful for prototypes and
/// static-site generation, but it is a blocking network call.
///
/// The template sees an axios-like response envelope: `res.data` is the
/// parsed JSON body and `res.status` the HTTP status (`200` unless the
/// implementation reports one). Failures still fail the render.
pub trait Fetcher: Send + Sync {
    /// Fetch a URL and return parsed JSON.
    fn fetch(&self, url: &str) -> Result<Value, String>;

    /// Fetch a URL and return the parsed JSON with the HTTP status that
    /// accompanied it. Hosts that know the status ([`crate::HttpFetcher`])
    /// override this; the default reports `200` because a successful `fetch`
    /// did complete.
    fn fetch_with_status(&self, url: &str) -> Result<(Value, u16), String> {
        Ok((self.fetch(url)?, 200))
    }
}

/// Resource limits applied to the Rhai engine.
///
/// These prevent a template from running forever or allocating unbounded
/// amounts of memory. Tune them if your templates legitimately need more.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Maximum number of Rhai operations per render.
    pub max_operations: u64,
    /// Maximum function-call depth.
    pub max_call_levels: usize,
    /// `(maximum expression depth, maximum statement depth)`.
    pub max_expr_depths: (usize, usize),
    /// Maximum size of a single string.
    pub max_string_size: usize,
    /// Maximum number of elements in an array.
    pub max_array_size: usize,
    /// Maximum number of entries in a map.
    pub max_map_size: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_operations: 200_000,
            max_call_levels: 64,
            max_expr_depths: (64, 32),
            max_string_size: 512 * 1024,
            max_array_size: 10_000,
            max_map_size: 10_000,
        }
    }
}

type EngineSetup = Box<dyn FnOnce(&mut Engine)>;

/// Builder for [`Renderer`].
pub struct RendererBuilder {
    limits: Limits,
    fetcher: Option<Arc<dyn Fetcher>>,
    configure: Option<EngineSetup>,
}

impl Default for RendererBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl RendererBuilder {
    /// Create a builder with default limits and no `fetch` support.
    pub fn new() -> Self {
        Self {
            limits: Limits::default(),
            fetcher: None,
            configure: None,
        }
    }

    /// Override the Rhai resource limits.
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Enable `fetch(...)` using the supplied loader.
    pub fn fetcher(mut self, fetcher: Arc<dyn Fetcher>) -> Self {
        self.fetcher = Some(fetcher);
        self
    }

    /// Customize the Rhai engine before it is finalized.
    ///
    /// This is the escape hatch for registering native helper functions,
    /// custom types, or plugins. It runs after the built-in `ref`, `fetch`,
    /// and `.length` registrations, so it can also override them.
    ///
    /// ```no_run
    /// use rustplate::Renderer;
    ///
    /// let renderer = Renderer::builder()
    ///     .configure_engine(|engine| {
    ///         engine.register_fn("money", |cents: i64| format!("${}.{:02}", cents / 100, cents % 100));
    ///     })
    ///     .build();
    /// ```
    pub fn configure_engine(mut self, configure: impl FnOnce(&mut Engine) + 'static) -> Self {
        self.configure = Some(Box::new(configure));
        self
    }

    /// Build the renderer.
    pub fn build(self) -> Renderer {
        let mut engine = Engine::new();
        engine.set_max_operations(self.limits.max_operations);
        engine.set_max_call_levels(self.limits.max_call_levels);
        engine.set_max_expr_depths(self.limits.max_expr_depths.0, self.limits.max_expr_depths.1);
        engine.set_max_string_size(self.limits.max_string_size);
        engine.set_max_array_size(self.limits.max_array_size);
        engine.set_max_map_size(self.limits.max_map_size);

        // `eval` would let a template build and execute new code at runtime.
        // Templates are already code, so this is not needed.
        engine.disable_symbol("eval");

        // SSR has no client-side reactivity. `ref(x)` is therefore an identity
        // function: it keeps the Vue-like syntax, but the value is just `x`.
        // This is what makes `let products = ref([])` followed by
        // `products = fetch(...)` work naturally.
        engine.register_fn("ref", |value: Dynamic| value);

        // JavaScript/Vue property names that Rhai does not provide by default.
        engine.register_get("length", |array: &mut Array| array.len() as i64);
        engine.register_get("length", |text: &mut ImmutableString| {
            text.chars().count() as i64
        });

        // `array.join(sep)` is valid JavaScript and the editor suggests it
        // after every array; Rhai does not have it, so provide it here.
        engine.register_fn("join", |array: &mut Array, separator: String| {
            array
                .iter()
                .map(|item| item.to_string())
                .collect::<Vec<_>>()
                .join(&separator)
        });

        match self.fetcher {
            Some(fetcher) => {
                engine.register_fn(
                    "fetch",
                    move |url: String| -> Result<Dynamic, Box<EvalAltResult>> {
                        // An axios-like response envelope: `res.data` is the
                        // parsed JSON body, `res.status` the HTTP status.
                        // Failures still fail the render, so a template that
                        // runs has a usable body or says why not.
                        let (value, status) = fetcher
                            .fetch_with_status(&url)
                            .map_err(|message| runtime_error(format!("fetch(`{url}`) failed: {message}")))?;
                        Ok(json_to_dynamic(&json!({ "data": value, "status": status })))
                    },
                );
            }
            None => {
                engine.register_fn(
                    "fetch",
                    |url: String| -> Result<Dynamic, Box<EvalAltResult>> {
                        Err(runtime_error(format!(
                            "fetch(`{url}`) is disabled; build the Renderer with a Fetcher"
                        )))
                    },
                );
            }
        }

        if let Some(configure) = self.configure {
            configure(&mut engine);
        }

        Renderer { engine }
    }
}

/// Reusable template renderer.
///
/// Build one renderer and reuse it for many requests. Parsing templates is
/// separate: parse once with [`Template::parse`](crate::Template::parse), then
/// render with this structure.
pub struct Renderer {
    engine: Engine,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Renderer {
    /// Create a renderer with default limits and `fetch` disabled.
    pub fn new() -> Self {
        Self::builder().build()
    }

    /// Start configuring a renderer.
    pub fn builder() -> RendererBuilder {
        RendererBuilder::new()
    }

    /// Render a parsed template with JSON data.
    ///
    /// Top-level keys of an object become Rhai variables. The whole object is
    /// also available as `data`, including keys that are not valid identifiers.
    pub fn render(&self, template: &Template, data: &Value) -> Result<String, RenderError> {
        self.render_with_state(template, data).map(|(html, _)| html)
    }

    /// Render a template and generate the client runtime that hydrates it.
    ///
    /// The server still evaluates the script and template with Rhai. The
    /// returned [`Hydrated`] contains the rendered HTML, a JSON snapshot of the
    /// final script state, and JavaScript that re-renders the same markup in
    /// the browser when state changes. Handlers declared with `@click="..."`
    /// (and other event names) are bound by that runtime.
    ///
    /// See the `Hydration` section of the crate docs for the supported client
    /// expression subset.
    pub fn render_hydrated(
        &self,
        template: &Template,
        data: &Value,
    ) -> Result<Hydrated, RenderError> {
        let (body, state) = self.render_with_state(template, data)?;
        Ok(client::generate(template, &state, &body))
    }

    fn render_with_state(
        &self,
        template: &Template,
        data: &Value,
    ) -> Result<(String, Value), RenderError> {
        let mut scope = Scope::new();
        inject_data(&mut scope, data)?;

        // Functions declared in the script are evaluated once as part of the
        // script AST. `clear_statements` keeps only those definitions, so each
        // template expression can be merged with them and call user helpers
        // without re-running any script side effects.
        let mut functions = None;
        if let Some(script) = &template.script {
            if let Some(diagnostic) = script::reject_removed_syntax(&script.code) {
                return Err(script_diagnostic(script, diagnostic));
            }

            let normalized = script::normalize(&script.code);
            let ast = self
                .engine
                .compile(&normalized)
                .map_err(|error| script_error(script, error.into()))?;

            self.engine
                .run_ast_with_scope(&mut scope, &ast)
                .map_err(|error| script_error(script, error))?;

            let mut functions_only = ast;
            functions_only.clear_statements();
            functions = Some(functions_only);
        }

        // Snapshot the script scope before rendering. Hydration starts from the
        // same values, so client and server agree on the first paint.
        let state = collect_state(&scope);

        let mut cache = ExprCache::new();
        let mut output = String::new();
        self.render_nodes(&template.nodes, &mut scope, &mut output, functions.as_ref(), &mut cache)?;
        Ok((output, state))
    }

    fn eval(
        &self,
        expr: &Expr,
        scope: &mut Scope,
        functions: Option<&AST>,
        cache: &mut ExprCache,
    ) -> Result<Dynamic, RenderError> {
        let Some(functions) = functions else {
            return self
                .engine
                .eval_expression_with_scope::<Dynamic>(scope, &expr.source)
                .map_err(|error| RenderError::expression_error(expr, error.to_string()));
        };

        if !cache.contains_key(&expr.source) {
            let expression = self
                .engine
                .compile_expression(&expr.source)
                .map_err(|error| RenderError::expression_error(expr, error.to_string()))?;
            cache.insert(expr.source.clone(), functions.merge(&expression));
        }

        let compiled = cache
            .get(&expr.source)
            .expect("expression was inserted above");

        self.engine
            .eval_ast_with_scope::<Dynamic>(scope, compiled)
            .map_err(|error| RenderError::expression_error(expr, error.to_string()))
    }

    fn render_nodes(
        &self,
        nodes: &[Node],
        scope: &mut Scope,
        output: &mut String,
        functions: Option<&AST>,
        cache: &mut ExprCache,
    ) -> Result<(), RenderError> {
        for node in nodes {
            match node {
                // Event attributes are marked internally by the parser so the
                // client generator can attach listeners. They must never reach
                // the browser: the client builds its own DOM and binds events
                // with `addEventListener`.
                Node::Text(text) => {
                    output.push_str(&crate::events::strip_event_attributes(text));
                }

                Node::Interpolation { expr, raw } => {
                    let value = self.eval(expr, scope, functions, cache)?;
                    let text = dynamic_to_string(&value);
                    if *raw {
                        output.push_str(&text);
                    } else {
                        escape_html_into(&text, output);
                    }
                }

                Node::If { branches, .. } => {
                    for branch in branches {
                        let selected = match &branch.condition {
                            Some(condition) => {
                                is_truthy(&self.eval(condition, scope, functions, cache)?)
                            }
                            None => true,
                        };
                        if selected {
                            self.render_nodes(&branch.body, scope, output, functions, cache)?;
                            break;
                        }
                    }
                }

                Node::For {
                    item,
                    index,
                    iterable,
                    body,
                    ..
                } => {
                    let value = self.eval(iterable, scope, functions, cache)?;
                    if value.is_unit() {
                        continue;
                    }
                    if !value.is::<Array>() {
                        return Err(RenderError::not_iterable(iterable, &value));
                    }

                    for (position, item_value) in value.cast::<Array>().into_iter().enumerate() {
                        scope.push(item.as_str(), item_value);
                        if let Some(index_name) = index {
                            scope.push(index_name.as_str(), position as i64);
                        }

                        let result = self.render_nodes(body, scope, output, functions, cache);

                        if index.is_some() {
                            let _ = scope.pop();
                        }
                        let _ = scope.pop();
                        result?;
                    }
                }
            }
        }

        Ok(())
    }
}

fn collect_state(scope: &Scope) -> Value {
    let mut state = serde_json::Map::new();
    for (name, _constant, value) in scope.iter() {
        state.insert(name.to_string(), dynamic_to_json(&value));
    }
    Value::Object(state)
}

fn inject_data(scope: &mut Scope, data: &Value) -> Result<(), RenderError> {
    match data {
        Value::Object(object) => {
            for (key, value) in object {
                if is_valid_identifier(key) {
                    scope.push(key.as_str(), json_to_dynamic(value));
                }
            }
            // Push `data` last so a top-level key literally named "data" does
            // not hide the full object.
            scope.push("data", json_to_dynamic(data));
            Ok(())
        }
        Value::Null => {
            scope.push("data", Dynamic::UNIT);
            Ok(())
        }
        other => Err(RenderError::data(format!(
            "top-level template data must be a JSON object, got {}",
            json_type_name(other)
        ))),
    }
}

fn script_diagnostic(script: &Script, diagnostic: script::ScriptDiagnostic) -> RenderError {
    let line = script.start.line + diagnostic.line.saturating_sub(1);
    let column = if diagnostic.line == 1 {
        script.start.column + diagnostic.column.saturating_sub(1)
    } else {
        diagnostic.column
    };

    RenderError::script(diagnostic.message, crate::ast::Span { line, column })
}

fn script_error(script: &Script, error: Box<EvalAltResult>) -> RenderError {
    let position = error.position();
    let span = if position.is_none() {
        script.start
    } else {
        let line_in_script = position.line().unwrap_or(1);
        let column_in_script = position.position().unwrap_or(1);
        let line = script.start.line + line_in_script.saturating_sub(1);
        let column = if line_in_script == 1 {
            script.start.column + column_in_script.saturating_sub(1)
        } else {
            column_in_script
        };
        crate::ast::Span { line, column }
    };

    RenderError::script(error.to_string(), span)
}

fn runtime_error(message: impl Into<String>) -> Box<EvalAltResult> {
    let message: String = message.into();
    Box::new(EvalAltResult::ErrorRuntime(
        Dynamic::from(message),
        Position::NONE,
    ))
}

fn json_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}
