//! Rhai-backed renderer.

use crate::ast::{Expr, Node, Script, Template};
use crate::client::{self, Hydrated};
use crate::error::RenderError;
use crate::script;
use crate::value::{
    dynamic_to_json, dynamic_to_string, escape_html_into, is_truthy, is_valid_identifier,
    json_to_dynamic,
};
use rhai::grain::{Compiler, Program, Vm};
use rhai::{Array, Dynamic, Engine, EvalAltResult, ImmutableString, Map, Position, Scope, AST};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Compiled expressions keyed by source.
///
/// Every `{{ expr }}`, `@if` condition and `@for` iterable is compiled once
/// per renderer. Entries are shared through an `Arc`, so evaluation never
/// holds the cache lock; a script's merged copies live with its
/// [`CompiledScript`] instead.
type ExprCache = HashMap<String, Arc<AST>>;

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
    /// Maximum iterations of one `@for` / `@while` block per render.
    ///
    /// This is a hard stop, not a sandbox suggestion: an infinite loop in a
    /// template returns a [`RenderError`] instead of hanging the request. The
    /// same value is embedded in the generated client program so SSR and
    /// hydration stop at the same point.
    pub max_iterations: usize,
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
            max_iterations: 10_000,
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
                        let (value, status) =
                            fetcher.fetch_with_status(&url).map_err(|message| {
                                runtime_error(format!("fetch(`{url}`) failed: {message}"))
                            })?;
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

        Renderer {
            engine,
            expressions: Mutex::new(HashMap::new()),
            scripts: Mutex::new(HashMap::new()),
            hydrations: Mutex::new(Vec::new()),
            max_iterations: self.limits.max_iterations,
        }
    }
}

/// Reusable template renderer.
///
/// Build one renderer and reuse it for many requests. Parsing templates is
/// separate: parse once with [`Template::parse`](crate::Template::parse), then
/// render with this structure.
pub struct Renderer {
    engine: Engine,
    /// Expressions without script functions, keyed by source. Compiling does
    /// not depend on the template, so this survives across renders.
    expressions: Mutex<ExprCache>,
    /// Compiled `<script>` bodies, keyed by raw source. A script only changes
    /// when the template does, so repeat renders skip normalization and
    /// compilation. Both the AST (for its function definitions) and the
    /// bytecode are kept.
    scripts: Mutex<HashMap<String, Arc<CompiledScript>>>,
    /// Generated client programs, keyed by template equality. Bounded, because
    /// a server usually renders a handful of templates.
    hydrations: Mutex<Vec<(Template, String)>>,
    /// Iteration cap embedded in generated programs, copied from [`Limits`].
    max_iterations: usize,
}

/// How many compiled scripts, expressions and generated programs a
/// renderer keeps.
const CACHE_LIMIT: usize = 128;

/// A `<script>` body, compiled once per renderer: the AST keeps the function
/// definitions that template expressions are merged with, and the bytecode is
/// what actually runs. Executing only borrows the bytecode, so one copy
/// serves every render. Merged expressions live with it for the same reason.
struct CompiledScript {
    /// Only the function definitions, with statements cleared.
    functions: AST,
    program: Program<'static>,
    /// Expressions from this script's templates, already merged with
    /// `functions`. Merging clones the function library, so it belongs here
    /// rather than in the per-render path.
    expressions: Mutex<ExprCache>,
}

impl CompiledScript {
    /// Keep the `fn` definitions of a script and drop everything that has
    /// side effects, so a template expression can call the helpers without
    /// re-running the script body.
    fn functions_from(ast: &AST) -> AST {
        let mut functions = ast.clone();
        functions.clear_statements();
        functions
    }
}

/// Lower an AST to bytecode for the grain VM.
fn to_program(ast: &AST) -> Program<'static> {
    Compiler::new().compile(ast)
}

/// Keep an expression for reuse, evicting the oldest entry when the cache is
/// full. A server renders a handful of templates, so an evicted expression is
/// simply compiled again if it comes back.
fn remember_expression(cache: &mut ExprCache, source: &str, expression: Arc<AST>) {
    if cache.len() >= CACHE_LIMIT {
        if let Some(oldest) = cache.keys().next().cloned() {
            cache.remove(&oldest);
        }
    }
    cache.insert(source.to_owned(), expression);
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
        // Nothing here needs the state snapshot: skip the JSON conversion
        // and drop the scope as soon as the markup is done.
        self.render_body(template, data, false)
            .map(|(html, _)| html)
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
        let (body, state) = self.render_body(template, data, true)?;
        let state = state.expect("hydration keeps the state snapshot");
        let program = self.hydration_program(template)?;

        Ok(client::hydrate(&program, state, &body))
    }

    /// Generated client program for a template, cached across renders.
    ///
    /// Code generation walks the whole AST and builds several kilobytes of
    /// JavaScript. A template is immutable, so the program only changes when
    /// the template does; equality is checked before a cached copy is used.
    fn hydration_program(&self, template: &Template) -> Result<String, RenderError> {
        let cached = self
            .hydrations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .find(|(cached, _)| cached == template)
            .map(|(_, program)| program.clone());
        if let Some(program) = cached {
            return Ok(program);
        }

        let program = client::program(template, self.max_iterations)?;
        let mut cache = self
            .hydrations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if cache.len() >= CACHE_LIMIT {
            cache.remove(0);
        }
        cache.push((template.clone(), program.clone()));
        Ok(program)
    }

    /// Run the script and render the nodes.
    ///
    /// Returns the markup and the script scope after rendering.
    fn render_body(
        &self,
        template: &Template,
        data: &Value,
        keep_state: bool,
    ) -> Result<(String, Option<Value>), RenderError> {
        let mut scope = Scope::new();
        inject_data(&mut scope, data)?;
        // Functions declared in the script are evaluated once as part of the
        // script AST. `clear_statements` keeps only those definitions, so each
        // template expression can be merged with them and call user helpers
        // without re-running any script side effects.
        let mut compiled_script = None;
        if let Some(script) = &template.script {
            // Key on the raw source. Normalizing is a full scan of the script,
            // so doing it just to look the entry up would cost more than the
            // cache saves.
            let source = &script.code;
            // The compiled script is shared: cloning the `Arc` keeps it alive
            // for this render without copying the bytecode or holding the lock
            // while the VM runs.
            let compiled = {
                let mut cache = self
                    .scripts
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                match cache.get(source) {
                    Some(compiled) => Arc::clone(compiled),
                    None => {
                        if let Some(diagnostic) = script::reject_removed_syntax(source) {
                            return Err(script_diagnostic(script, diagnostic));
                        }
                        let normalized = script::normalize(source);
                        let ast = self
                            .engine
                            .compile(&normalized)
                            .map_err(|error| script_error(script, error.into()))?;
                        // Bounded: a server renders a handful of templates,
                        // so an evicted entry is simply compiled again if it
                        // comes back.
                        if cache.len() >= CACHE_LIMIT {
                            if let Some(oldest) = cache.keys().next().cloned() {
                                cache.remove(&oldest);
                            }
                        }
                        let compiled = Arc::new(CompiledScript {
                            functions: CompiledScript::functions_from(&ast),
                            program: to_program(&ast),
                            expressions: Mutex::new(ExprCache::new()),
                        });
                        cache.insert(source.clone(), Arc::clone(&compiled));
                        compiled
                    }
                }
            };

            Vm::new(&self.engine)
                .run_with_scope(&mut scope, &compiled.program)
                .map_err(|error| script_error(script, error))?;

            compiled_script = Some(compiled);
        }

        // Snapshot the script scope before rendering. Hydration starts from
        // the values the markup was rendered with, and an SSR-only render
        // never pays for the JSON conversion.
        let state = if keep_state {
            Some(collect_state(&scope))
        } else {
            None
        };

        let mut output = String::new();
        self.render_nodes(
            &template.nodes,
            &mut scope,
            &mut output,
            compiled_script.as_deref(),
        )?;

        Ok((output, state))
    }

    fn eval(
        &self,
        expr: &Expr,
        scope: &mut Scope,
        script: Option<&CompiledScript>,
    ) -> Result<Dynamic, RenderError> {
        let expression = match script {
            Some(script) => self.script_expression(script, expr)?,
            None => self.expression(expr)?,
        };

        self.engine
            .eval_ast_with_scope::<Dynamic>(scope, &expression)
            .map_err(|error| RenderError::expression_error(expr, error.to_string()))
    }

    /// Compile an expression without script functions, once per renderer.
    fn expression(&self, expr: &Expr) -> Result<Arc<AST>, RenderError> {
        if let Some(expression) = self
            .expressions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&expr.source)
            .cloned()
        {
            return Ok(expression);
        }

        let expression = Arc::new(
            self.engine
                .compile_expression(&expr.source)
                .map_err(|error| RenderError::expression_error(expr, error.to_string()))?,
        );
        let mut shared = self
            .expressions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        remember_expression(&mut shared, &expr.source, Arc::clone(&expression));
        Ok(expression)
    }

    /// An expression already merged with the script's functions. Merging
    /// clones the function library, so it is cached with the compiled script.
    fn script_expression(
        &self,
        script: &CompiledScript,
        expr: &Expr,
    ) -> Result<Arc<AST>, RenderError> {
        if let Some(expression) = script
            .expressions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&expr.source)
            .cloned()
        {
            return Ok(expression);
        }

        let expression = self.expression(expr)?;
        let merged = Arc::new(script.functions.merge(&expression));
        let mut shared = script
            .expressions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        remember_expression(&mut shared, &expr.source, Arc::clone(&merged));
        Ok(merged)
    }

    fn render_nodes(
        &self,
        nodes: &[Node],
        scope: &mut Scope,
        output: &mut String,
        script: Option<&CompiledScript>,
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
                    let value = self.eval(expr, scope, script)?;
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
                            Some(condition) => is_truthy(&self.eval(condition, scope, script)?),
                            None => true,
                        };
                        if selected {
                            self.render_nodes(&branch.body, scope, output, script)?;
                            break;
                        }
                    }
                }

                Node::For {
                    item,
                    pattern,
                    index,
                    iterable,
                    body,
                    empty,
                    span,
                } => {
                    let value = self.eval(iterable, scope, script)?;
                    if value.is_unit() {
                        self.render_nodes(empty, scope, output, script)?;
                        continue;
                    }

                    if value.is::<Array>() {
                        let items = value.cast::<Array>();
                        if items.is_empty() {
                            self.render_nodes(empty, scope, output, script)?;
                            continue;
                        }

                        for (position, item_value) in items.into_iter().enumerate() {
                            if position >= self.max_iterations {
                                return Err(RenderError::loop_limit(
                                    *span,
                                    "for",
                                    self.max_iterations,
                                ));
                            }

                            let pushed = bind_pattern(pattern, item, item_value, iterable, scope)?;
                            if let Some(index_name) = index {
                                scope.push(index_name.as_str(), position as i64);
                            }

                            let result = self.render_nodes(body, scope, output, script);

                            if index.is_some() {
                                let _ = scope.pop();
                            }
                            for _ in 0..pushed {
                                let _ = scope.pop();
                            }
                            result?;
                        }
                    } else if value.is::<Map>() {
                        let entries = value.cast::<Map>();
                        if entries.is_empty() {
                            self.render_nodes(empty, scope, output, script)?;
                            continue;
                        }

                        for (position, (key, item_value)) in entries.into_iter().enumerate() {
                            if position >= self.max_iterations {
                                return Err(RenderError::loop_limit(
                                    *span,
                                    "for",
                                    self.max_iterations,
                                ));
                            }

                            let pushed = bind_pattern(pattern, item, item_value, iterable, scope)?;
                            if let Some(index_name) = index {
                                scope.push(index_name.as_str(), key.to_string());
                            }

                            let result = self.render_nodes(body, scope, output, script);

                            if index.is_some() {
                                let _ = scope.pop();
                            }
                            for _ in 0..pushed {
                                let _ = scope.pop();
                            }
                            result?;
                        }
                    } else {
                        return Err(RenderError::not_iterable(iterable, &value));
                    }
                }

                Node::Switch {
                    subject, branches, ..
                } => {
                    let value = self.eval(subject, scope, script)?;
                    for branch in branches {
                        let selected = match &branch.condition {
                            Some(condition) => {
                                let case = self.eval(condition, scope, script)?;
                                crate::value::dynamic_to_json(&value)
                                    == crate::value::dynamic_to_json(&case)
                            }
                            None => true,
                        };
                        if selected {
                            self.render_nodes(&branch.body, scope, output, script)?;
                            break;
                        }
                    }
                }

                Node::While {
                    condition,
                    body,
                    span,
                } => {
                    let mut iterations = 0usize;
                    while is_truthy(&self.eval(condition, scope, script)?) {
                        if iterations >= self.max_iterations {
                            return Err(RenderError::loop_limit(
                                *span,
                                "while",
                                self.max_iterations,
                            ));
                        }
                        iterations += 1;
                        self.render_nodes(body, scope, output, script)?;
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
            // Convert the object once. The typed variables below are cloned
            // from this map, so no value is converted a second time.
            let full = json_to_dynamic(data).cast::<Map>();
            for key in object.keys() {
                if is_valid_identifier(key) {
                    if let Some(value) = full.get(key.as_str()) {
                        scope.push(key.as_str(), value.clone());
                    }
                }
            }
            // Push `data` last so a top-level key literally named "data" does
            // not hide the full object.
            scope.push("data", full);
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

/// Push a loop binding, destructuring `{ a, b }` patterns from a map. Returns
/// how many names were pushed so the caller can pop exactly those.
fn bind_pattern(
    pattern: &Option<Vec<String>>,
    item: &str,
    value: Dynamic,
    iterable: &Expr,
    scope: &mut Scope,
) -> Result<usize, RenderError> {
    let Some(fields) = pattern else {
        scope.push(item, value);
        return Ok(1);
    };

    if !value.is::<Map>() {
        return Err(RenderError::not_destructure(iterable, &value));
    }
    let map = value.cast::<Map>();
    for field in fields {
        let value = map.get(field.as_str()).cloned().unwrap_or(Dynamic::UNIT);
        scope.push(field.as_str(), value);
    }
    Ok(fields.len())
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
