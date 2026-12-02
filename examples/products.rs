//! Renders `products.html` with an in-memory stand-in for an API client.
//!
//! Run with `cargo run --example products`.

use rustplate::{Fetcher, Renderer, Template};
use serde_json::{json, Value};
use std::sync::Arc;

/// In-memory replacement for a real HTTP client. The template cannot tell the
/// difference, which is the point: `fetch` is just a trait, so tests and demos
/// stay deterministic and never touch the network.
struct DemoFetcher;

impl Fetcher for DemoFetcher {
    fn fetch(&self, url: &str) -> Result<Value, String> {
        match url {
            "https://api.example.com/products" => Ok(json!([
                { "name": "Keyboard", "price": 120 },
                { "name": "Mouse", "price": 80 },
                { "name": "Monitor", "price": 450 }
            ])),
            other => Err(format!("unexpected URL: {other}")),
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = include_str!("products.rpl");
    let template = Template::parse(source)?;

    let renderer = Renderer::builder().fetcher(Arc::new(DemoFetcher)).build();

    let body = renderer.render(&template, &json!({}))?;
    let style = template.style.as_deref().unwrap_or("");

    println!(
        r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>rustplate demo</title>
  <style>{style}
  </style>
</head>
<body>
{body}
</body>
</html>"#
    );

    Ok(())
}
