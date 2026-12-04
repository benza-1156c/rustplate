use rustplate::{Fetcher, Limits, Renderer, Template};
use serde_json::{json, Value};
use std::sync::Arc;

struct MockFetcher;

impl Fetcher for MockFetcher {
    fn fetch(&self, url: &str) -> Result<Value, String> {
        if url == "https://api.test/products" {
            Ok(json!([
                {"name": "A", "price": 100},
                {"name": "B", "price": 200}
            ]))
        } else {
            Err(format!("unexpected URL: {url}"))
        }
    }
}

#[test]
fn renders_text_and_escapes_interpolation() {
    let source = "<template>Hello, {{ name }}! {{ html }}|{{{ html }}}</template>";
    let data = json!({
        "name": "Ben",
        "html": "<b>\"x\" & 'y'</b>"
    });

    assert_eq!(
        rustplate::render(source, &data).unwrap(),
        "Hello, Ben! &lt;b&gt;&quot;x&quot; &amp; &#39;y&#39;&lt;/b&gt;|<b>\"x\" & 'y'</b>"
    );
}

#[test]
fn supports_if_else_if_else() {
    let source = "<template>@if n == 1\none\n@else if n == 2\ntwo\n@else\nmany\n@end</template>";

    assert_eq!(
        rustplate::render(source, &json!({"n": 1})).unwrap(),
        "one\n"
    );
    assert_eq!(
        rustplate::render(source, &json!({"n": 2})).unwrap(),
        "two\n"
    );
    assert_eq!(
        rustplate::render(source, &json!({"n": 9})).unwrap(),
        "many\n"
    );
}

#[test]
fn supports_for_item_and_index() {
    let source = "<template>@for (product, i) in products\n{{ i }}:{{ product.name }}:{{ products.length }}\n@end</template>";
    let data = json!({
        "products": [
            {"name": "A"},
            {"name": "B"}
        ]
    });

    assert_eq!(rustplate::render(source, &data).unwrap(), "0:A:2\n1:B:2\n");
}

#[test]
fn supports_nested_loops_and_scope_shadowing() {
    let source = "<template>@for group in groups\n{{ group.name }}:\n@for item in group.items\n{{ item }};\n@end\n@end</template>";
    let data = json!({
        "groups": [
            {"name": "one", "items": [1, 2]},
            {"name": "two", "items": [3]}
        ]
    });

    assert_eq!(
        rustplate::render(source, &data).unwrap(),
        "one:\n1;\n2;\ntwo:\n3;\n"
    );
}

#[test]
fn loops_over_null_render_nothing() {
    let source = "<template>before\n@for item in items\n{{ item }}\n@end\nafter</template>";
    assert_eq!(
        rustplate::render(source, &json!({"items": null})).unwrap(),
        "before\nafter"
    );
}

#[test]
fn empty_collections_are_falsy() {
    let source = "<template>@if value\ntrue\n@else\nfalse\n@end</template>";

    for (value, expected) in [
        (json!(null), "false\n"),
        (json!(false), "false\n"),
        (json!(0), "false\n"),
        (json!(0.0), "false\n"),
        (json!(""), "false\n"),
        (json!([]), "false\n"),
        (json!({}), "false\n"),
        (json!(1), "true\n"),
        (json!("x"), "true\n"),
        (json!([1]), "true\n"),
        (json!({"a": 1}), "true\n"),
    ] {
        assert_eq!(
            rustplate::render(source, &json!({ "value": value })).unwrap(),
            expected,
        );
    }
}

#[test]
fn script_ref_fetch_assignment_and_optional_semicolons() {
    let source = r#"<script>
let products = ref([])
let loading = ref(true)
let response = fetch("https://api.test/products")
products = response.data
loading = false
</script><template>@if loading
LOADING
@else
@for product in products
{{ product.name }}:{{ product.price }}:{{ products.length }}
@end
@end</template>"#;

    let renderer = Renderer::builder().fetcher(Arc::new(MockFetcher)).build();

    assert_eq!(
        renderer
            .render(&Template::parse(source).unwrap(), &json!({}))
            .unwrap(),
        "A:100:2\nB:200:2\n"
    );
}

#[test]
fn len_in_a_directive_condition_and_fetch_into_an_assigned_result() {
    // `products.len()` is ordinary Rhai on an array, and `res = fetch(...)`
    // binds the axios-like response: `res.data` is the fetched array, which
    // chains into `len()` exactly like `products` does.
    let source = r#"<script>
let products: Product[] = []
let res = fetch("https://api.test/products")
products = res.data
</script>
<template>
@if products.len() == 0
EMPTY
@else
COUNT:{{ products.len() }}
@end
@if res.status == 200
STATUS-OK
@end
@if products.length == 2
LENGTH-OK
@end
</template>"#;

    let renderer = Renderer::builder().fetcher(Arc::new(MockFetcher)).build();
    let rendered = renderer
        .render(&Template::parse(source).unwrap(), &json!({}))
        .unwrap();
    assert!(rendered.contains("COUNT:2"), "{rendered}");
    assert!(rendered.contains("LENGTH-OK"), "{rendered}");
    assert!(rendered.contains("STATUS-OK"), "{rendered}");
    assert!(!rendered.contains("EMPTY"), "{rendered}");

    // The empty case takes the `@if` branch.
    let empty = r#"<script>
let products: Product[] = []
</script>
<template>
@if products.len() == 0
EMPTY
@else
FULL
@end
</template>"#;
    let rendered = renderer
        .render(&Template::parse(empty).unwrap(), &json!({}))
        .unwrap();
    assert!(rendered.contains("EMPTY"), "{rendered}");
}

#[test]
fn array_join_matches_the_method_table() {
    // The editor offers `join()` after every array; it must run on the
    // server exactly as it runs in the browser (`tags.join(", ")`).
    let rendered =
        rustplate::render("{{ tags.join(\"-\") }}", &json!({ "tags": ["a", 1, "b"] })).unwrap();
    assert_eq!(rendered, "a-1-b");
}

#[test]
fn typescript_type_syntax_is_ignored_by_the_engine() {
    let source = r#"<script>
interface Product {
  name: string
  price: number
}

type Total = number

let products: Product[] = [#{name: "A", price: 100}]
let total: Total = products[0].price

fn label(product: Product): string {
  product.name
}
</script><template>{{ label(products[0]) }}:{{ total }}</template>"#;

    assert_eq!(rustplate::render(source, &json!({})).unwrap(), "A:100");
}

#[test]
fn const_and_var_are_normalized() {
    let source =
        "<script>const a = 1\nvar b = 2\nlet c = a + b</script><template>{{ c }}</template>";
    assert_eq!(rustplate::render(source, &json!({})).unwrap(), "3");
}

#[test]
fn data_object_is_available_as_data_and_as_variables() {
    let source = "<template>{{ name }}|{{ data.name }}|{{ data[\"weird-key\"] }}</template>";
    let data = json!({
        "name": "Ben",
        "weird-key": "works"
    });
    assert_eq!(rustplate::render(source, &data).unwrap(), "Ben|Ben|works");
}

#[test]
fn a_top_level_data_key_named_data_does_not_hide_the_object() {
    let source = "<template>{{ data.data }}</template>";
    assert_eq!(rustplate::render(source, &json!({"data": 5})).unwrap(), "5");
}

#[test]
fn strings_are_safe_while_expressions_are_fully_parsed() {
    let source = r#"<template>{{ "a}}b" }}|{{ "x@if y" }}</template>"#;
    assert_eq!(
        rustplate::render(source, &json!({})).unwrap(),
        "a}}b|x@if y"
    );
}

#[test]
fn directives_must_be_at_the_start_of_a_line() {
    let source = "<template>email: foo@if.com\n@if true\nYES\n@end</template>";
    assert_eq!(
        rustplate::render(source, &json!({})).unwrap(),
        "email: foo@if.com\nYES\n"
    );
}

#[test]
fn template_and_line_comments_are_removed() {
    let source = "<template>a{{! hidden }}b\n@# whole line\nc</template>";
    assert_eq!(rustplate::render(source, &json!({})).unwrap(), "ab\nc");
}

#[test]
fn double_at_escapes_a_literal_directive_at_line_start() {
    let source = "<template>@@if\n</template>";
    assert_eq!(rustplate::render(source, &json!({})).unwrap(), "@if\n");
}

#[test]
fn crlf_is_preserved() {
    let source = "<template>@if true\r\nYES\r\n@end\r\n</template>";
    assert_eq!(rustplate::render(source, &json!({})).unwrap(), "YES\r\n");
}

#[test]
fn a_file_without_template_tags_is_a_template() {
    assert_eq!(
        rustplate::render("Hello {{ name }}", &json!({"name": "Ben"})).unwrap(),
        "Hello Ben"
    );
}

#[test]
fn style_and_script_are_extracted() {
    let source =
        "<script>let x = 1</script><template>{{ x }}</template><style>.a{color:red}</style>";
    let template = Template::parse(source).unwrap();
    assert_eq!(template.style.as_deref(), Some(".a{color:red}"));
    assert!(template.script.is_some());
    assert_eq!(template.render(&json!({})).unwrap(), "1");
}

#[test]
fn fetch_is_disabled_by_default() {
    let source = "<script>let value = fetch(\"https://api.test/products\")</script><template>{{ value }}</template>";
    let error = rustplate::render(source, &json!({})).unwrap_err();
    let message = error.to_string();
    assert!(message.contains("fetch"), "{message}");
    assert!(message.contains("disabled"), "{message}");
}

#[test]
fn script_errors_report_the_original_template_line() {
    let source = "<script>\nlet x = nope\n</script><template>{{ x }}</template>";
    let error = rustplate::render(source, &json!({})).unwrap_err();
    assert_eq!(error.span().map(|span| span.line), Some(2));
    assert!(error.to_string().contains("nope"), "{error}");
}

#[test]
fn render_errors_report_the_expression_location() {
    let source = "<template>line one\n{{ missing + 1 }}</template>";
    let template = Template::parse(source).unwrap();
    let error = template.render(&json!({})).unwrap_err();
    assert_eq!(error.expression(), Some("missing + 1"));
    assert_eq!(error.span().map(|span| span.line), Some(2));
}

#[test]
fn non_iterable_values_produce_a_clear_error() {
    let source = "<template>@for item in items\n{{ item }}\n@end</template>";
    let error = rustplate::render(source, &json!({"items": 5})).unwrap_err();
    let message = error.to_string();
    assert!(message.contains("expected an array"), "{message}");
    assert!(message.contains("items"), "{message}");
}

#[test]
fn section_tags_may_have_attributes() {
    let source = "<script setup>let n = 2</script>\n<template lang=\"html\">{{ n }}</template>\n<style scoped>.a{color:red}</style>";
    let template = Template::parse(source).unwrap();

    assert_eq!(template.style.as_deref(), Some(".a{color:red}"));
    assert_eq!(template.render(&json!({})).unwrap(), "2");
}

#[test]
fn length_works_on_nested_arrays_and_thai_strings() {
    let source =
        "<template>{{ groups[0].items.length }}|{{ groups[0].name.length }}|{{ title.length }}</template>";
    let data = json!({
        "groups": [
            {"name": "hello", "items": [1, 2, 3]},
            {"name": "", "items": []}
        ],
        "title": "ไทย"
    });

    assert_eq!(rustplate::render(source, &data).unwrap(), "3|5|3");
}

#[test]
fn native_helpers_can_be_registered_on_the_engine() {
    let source = "<template>{{ money(cents) }}</template>";
    let renderer = Renderer::builder()
        .configure_engine(|engine| {
            engine.register_fn("money", |cents: i64| {
                format!("${}.{:02}", cents / 100, cents % 100)
            });
        })
        .build();

    assert_eq!(
        renderer
            .render(&Template::parse(source).unwrap(), &json!({"cents": 1234}))
            .unwrap(),
        "$12.34"
    );
}

#[test]
fn renderer_can_be_shared_between_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Renderer>();
}

#[test]
fn each_render_starts_with_a_fresh_scope() {
    let source =
        "<script>let greeting = ref(\"hi\")</script><template>{{ greeting }} {{ name }}</template>";
    let template = Template::parse(source).unwrap();

    assert_eq!(template.render(&json!({"name": "A"})).unwrap(), "hi A");
    assert_eq!(template.render(&json!({"name": "B"})).unwrap(), "hi B");
}

#[test]
fn script_functions_can_be_called_from_template_expressions() {
    let source = r#"<script>
fn double(x) { x * 2 }
fn quad(x) { double(double(x)) }
fn total(items) {
    let sum = 0
    for item in items { sum += item.price }
    sum
}
fn expensive(items) {
    let result = []
    for item in items {
        if item.price > 100 { result.push(item) }
    }
    result
}
</script><template>{{ double(21) }}|{{ quad(3) }}|{{ total(products) }}
@for product in expensive(products)
{{ product.name }}:{{ product.price }}
@end</template>"#;

    let data = json!({
        "products": [
            {"name": "A", "price": 100},
            {"name": "B", "price": 200},
            {"name": "C", "price": 300}
        ]
    });

    assert_eq!(
        rustplate::render(source, &data).unwrap(),
        "42|12|600\nB:200\nC:300\n"
    );
}

#[test]
fn script_functions_see_loop_variables_and_can_be_used_in_conditions() {
    let source = r#"<script>
fn label(product) { product.name + "!" }
</script><template>@for (product, i) in products
@if i == 0
{{ label(product) }}
@else
{{ i }}:{{ label(product) }}
@end
@end</template>"#;

    let data = json!({
        "products": [{"name": "A"}, {"name": "B"}]
    });

    assert_eq!(rustplate::render(source, &data).unwrap(), "A!\n1:B!\n");
}

#[test]
fn template_expressions_do_not_re_run_script_side_effects() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingFetcher {
        calls: Arc<AtomicUsize>,
    }

    impl Fetcher for CountingFetcher {
        fn fetch(&self, _url: &str) -> Result<Value, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(json!([{"name": "A"}]))
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let renderer = Renderer::builder()
        .fetcher(Arc::new(CountingFetcher {
            calls: Arc::clone(&calls),
        }))
        .build();

    let source = r#"<script>
fn shout(name) { name + "!" }
let products = fetch("https://api.test/products").data
</script><template>@for product in products
{{ shout(product.name) }} {{ products.length }}
@end</template>"#;

    assert_eq!(
        renderer
            .render(&Template::parse(source).unwrap(), &json!({}))
            .unwrap(),
        "A! 1\n"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn javascript_style_function_declarations_are_callable() {
    let source = r#"<script>
function money(cents) {
    "$" + (cents / 100).to_string() + "." + (cents % 100).to_string()
}
</script><template>{{ money(120) }}|{{ money(1250) }}</template>"#;

    assert_eq!(
        rustplate::render(source, &json!({})).unwrap(),
        "$1.20|$12.50"
    );
}

#[test]
fn supports_increment_statements_in_scripts() {
    let source = "<script>\nlet count = 0\ncount++\ncount++\ncount--\n</script>\n<template>{{ count }}</template>";

    assert_eq!(rustplate::render(source, &json!({})).unwrap(), "1");
}

#[test]
fn keeps_increments_in_client_handlers() {
    let source = "<script>\nlet count = 0\n</script>\n<template><button @click=\"count++\">{{ count }}</button></template>";
    let template = Template::parse(source).unwrap();
    let hydrated = template.hydrate(&json!({})).unwrap();

    assert!(
        hydrated.js.contains("count++"),
        "client keeps the JS operator"
    );
    assert!(hydrated.html.contains(">0<"));
}

#[test]
fn rejects_increment_inside_an_expression() {
    let source = "<script>\nlet a = count++\n</script>\n<template>{{ a }}</template>";
    let error = rustplate::render(source, &json!({})).unwrap_err();

    assert!(
        error.to_string().contains("whole statement"),
        "unexpected error: {error}"
    );
}
#[test]
fn repeated_renders_are_identical_and_keep_utf8() {
    // The renderer caches parsed expressions and the hydration program across
    // renders; nothing about one request may leak into the next.
    let source = r#"<script>
let count = 0
fn label(step) {
    "ครั้งที่ " + step + " 🎉"
}
</script>
<template>
  <button @click="count = count + 1">{{ label(count) }}</button>
  <p title="{{ name }}">{{ name }} &amp; {{ name }}</p>
</template>"#;
    let template = Template::parse(source).unwrap();
    let renderer = Renderer::new();

    let first = renderer
        .render(&template, &json!({ "name": "<Bee & 'A'>" }))
        .unwrap();
    let second = renderer
        .render(&template, &json!({ "name": "<Bee & 'A'>" }))
        .unwrap();
    let other = renderer
        .render(&template, &json!({ "name": "คนอื่น" }))
        .unwrap();

    assert_eq!(first, second, "a repeated render must match the first one");
    assert!(first.contains("ครั้งที่ 0 🎉"), "unescaped text: {first}");
    assert!(
        first.contains("&lt;Bee &amp; &#39;A&#39;&gt; &amp; &lt;Bee &amp; &#39;A&#39;&gt;"),
        "escaped text: {first}"
    );
    assert!(other.contains("คนอื่น"), "utf-8 text: {other}");

    let hydrated_first = renderer
        .render_hydrated(&template, &json!({ "name": "Bee" }))
        .unwrap();
    let hydrated_second = renderer
        .render_hydrated(&template, &json!({ "name": "Bee" }))
        .unwrap();
    assert_eq!(hydrated_first.js, hydrated_second.js);
    assert_eq!(hydrated_first.html, hydrated_second.html);
}

#[test]
fn hydration_matches_the_server_markup() {
    let source = r#"<script>
let name = "Ada"
let items = ["a", "b"]
</script>
<template>
  <h1 class="{{ name }}">{{ name }}</h1>
  @for item in items
  <li>{{ item }}</li>
  @end
</template>"#;
    let template = Template::parse(source).unwrap();
    let hydrated = Renderer::new()
        .render_hydrated(&template, &json!({}))
        .unwrap();

    assert!(
        hydrated.html.contains("<h1 class=\"Ada\">Ada</h1>"),
        "server markup: {}",
        hydrated.html
    );
    assert!(
        hydrated.html.contains("<li>a</li>") && hydrated.html.contains("<li>b</li>"),
        "loop markup: {}",
        hydrated.html
    );
    assert!(
        !hydrated.html.contains("rustplate-state"),
        "the snapshot comment must not reach the markup: {}",
        hydrated.html
    );
    assert!(
        hydrated.program.contains("$rp_data = "),
        "the program carries the state"
    );
}
#[test]
fn expression_cache_keeps_each_template_functions_separate() {
    // Expressions are cached by source, but script functions are per
    // template. Reusing `{{ label() }}` across two templates must not make
    // the second one call the first template's function.
    let first = Template::parse(
        r#"<script>
fn label() { "first" }
</script><template>{{ label() }}</template>"#,
    )
    .unwrap();
    let second = Template::parse(
        r#"<script>
fn label() { "second" }
</script><template>{{ label() }}</template>"#,
    )
    .unwrap();
    let renderer = Renderer::new();

    assert_eq!(renderer.render(&first, &json!({})).unwrap(), "first");
    assert_eq!(renderer.render(&second, &json!({})).unwrap(), "second");
    assert_eq!(renderer.render(&first, &json!({})).unwrap(), "first");
}

#[test]
fn request_data_is_not_cached_between_renders() {
    let template = Template::parse("<template>{{ name }}</template>").unwrap();
    let renderer = Renderer::new();

    assert_eq!(
        renderer
            .render(&template, &json!({ "name": "first" }))
            .unwrap(),
        "first"
    );
    assert_eq!(
        renderer
            .render(&template, &json!({ "name": "second" }))
            .unwrap(),
        "second"
    );
    assert_eq!(
        renderer
            .render(&template, &json!({ "name": "first" }))
            .unwrap(),
        "first"
    );
}

#[test]
fn fetch_runs_again_for_every_render() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct ChangingFetcher {
        calls: Arc<AtomicUsize>,
    }

    impl Fetcher for ChangingFetcher {
        fn fetch(&self, _url: &str) -> Result<Value, String> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            Ok(json!([{ "name": format!("A{call}") }]))
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let renderer = Renderer::builder()
        .fetcher(Arc::new(ChangingFetcher {
            calls: Arc::clone(&calls),
        }))
        .build();
    let template = Template::parse(
        r#"<script>let products = fetch("https://api.test/products").data</script><template>{{ products[0].name }}</template>"#,
    )
    .unwrap();

    assert_eq!(renderer.render(&template, &json!({})).unwrap(), "A1");
    assert_eq!(renderer.render(&template, &json!({})).unwrap(), "A2");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn hydration_state_is_rebuilt_for_every_render() {
    let template =
        Template::parse("<script>let count = start</script><template>{{ count }}</template>")
            .unwrap();
    let renderer = Renderer::new();

    let first = renderer
        .render_hydrated(&template, &json!({ "start": 1 }))
        .unwrap();
    let second = renderer
        .render_hydrated(&template, &json!({ "start": 2 }))
        .unwrap();

    assert!(first.html.contains('>') && first.html.contains('1'));
    assert!(second.html.contains('>') && second.html.contains('2'));
    assert!(first.program.contains("\"count\":1"));
    assert!(second.program.contains("\"count\":2"));
}

#[test]
fn while_loops_until_the_fetcher_stops_returning_true() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TickFetcher {
        calls: Arc<AtomicUsize>,
    }

    impl Fetcher for TickFetcher {
        fn fetch(&self, _url: &str) -> Result<Value, String> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(json!(call < 2))
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let renderer = Renderer::builder()
        .fetcher(Arc::new(TickFetcher {
            calls: Arc::clone(&calls),
        }))
        .build();
    let template = Template::parse(
        r#"<template>@while fetch("tick").data
x
@end
</template>"#,
    )
    .unwrap();

    assert_eq!(renderer.render(&template, &json!({})).unwrap(), "x\nx\n");
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[test]
fn while_loops_stop_at_the_iteration_limit() {
    let template = Template::parse("<template>@while true\nx\n@end\n</template>").unwrap();
    let renderer = Renderer::builder()
        .limits(Limits {
            max_iterations: 3,
            ..Default::default()
        })
        .build();

    let error = renderer.render(&template, &json!({})).unwrap_err();
    assert!(error.message().contains("`@while` exceeded the loop limit"));
    assert!(error.message().contains("3"));
}

#[test]
fn for_loops_stop_at_the_iteration_limit() {
    let template = Template::parse(
        r#"<template>@for item in items
{{ item }}
@end
</template>"#,
    )
    .unwrap();
    let renderer = Renderer::builder()
        .limits(Limits {
            max_iterations: 2,
            ..Default::default()
        })
        .build();

    let error = renderer
        .render(&template, &json!({ "items": [1, 2, 3] }))
        .unwrap_err();
    assert!(error.message().contains("`@for` exceeded the loop limit"));
}

#[test]
fn for_empty_renders_when_the_array_is_empty() {
    let template = Template::parse(
        r#"<template>@for item in items
{{ item }}
@empty
none
@end
</template>"#,
    )
    .unwrap();
    let renderer = Renderer::new();

    assert_eq!(
        renderer.render(&template, &json!({ "items": [] })).unwrap(),
        "none\n"
    );
    assert_eq!(
        renderer
            .render(&template, &json!({ "items": ["A"] }))
            .unwrap(),
        "A\n"
    );
}

#[test]
fn switch_selects_the_first_matching_case_or_default() {
    let template = Template::parse(
        r#"<template>@switch kind
@case "a"
A
@case "b"
B
@default
other
@end
</template>"#,
    )
    .unwrap();
    let renderer = Renderer::new();

    assert_eq!(
        renderer.render(&template, &json!({ "kind": "a" })).unwrap(),
        "A\n"
    );
    assert_eq!(
        renderer.render(&template, &json!({ "kind": "b" })).unwrap(),
        "B\n"
    );
    assert_eq!(
        renderer.render(&template, &json!({ "kind": "z" })).unwrap(),
        "other\n"
    );
}

#[test]
fn for_loops_over_maps_keep_keys_as_the_index() {
    let template = Template::parse(
        r#"<script>
let scores = #{b: 2, a: 1}
</script><template>@for (score, key) in scores
{{ key }}={{ score }}
@end
</template>"#,
    )
    .unwrap();

    assert_eq!(
        Renderer::new().render(&template, &json!({})).unwrap(),
        "a=1\nb=2\n"
    );
}

#[test]
fn for_destructures_map_items() {
    let template = Template::parse(
        r#"<script>
let items = [#{ name: "a", age: 1 }, #{ name: "b", age: 2 }]
</script><template>@for ( { name }, index ) in items
<p>{{ index }}:{{ name }}</p>
@end
</template>"#,
    )
    .unwrap();

    assert_eq!(
        Renderer::new().render(&template, &json!({})).unwrap(),
        "<p>0:a</p>\n<p>1:b</p>\n"
    );
}

#[test]
fn for_destructuring_rejects_non_map_items() {
    let template = Template::parse(
        r#"<script>
let items = [1]
</script><template>@for { name } in items
<p>{{ name }}</p>
@end
</template>"#,
    )
    .unwrap();

    let error = Renderer::new().render(&template, &json!({})).unwrap_err();
    assert!(
        error.message().contains("pattern expects map items"),
        "{}",
        error.message()
    );
    assert_eq!(error.span().unwrap().line, 3);
}
