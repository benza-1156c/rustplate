//! Throughput smoke benchmark for template rendering.
//!
//! Kept deliberately outside `src/`: it is a load test, not engine code.
//!
//! Run with:
//!
//! ```text
//! cargo run --release --example bench [-- iterations]   # default 100_000
//! ```
//!
//! Parsing is done once; the timer covers rendering (and, second, hydration),
//! so the numbers show the per-request cost. No network: the template
//! builds its data in the script the way products.rpl does without fetch.

// cargo run --release --example bench -- 100000

use rustplate::{Renderer, Template};
use serde_json::json;
use std::time::Instant;

/// A realistic product-list template: a script that builds and totals the
/// data, a length guard, and an interpolated loop body.
const TEMPLATE: &str = r#"<script>
  interface Product {
    name: string
    price: number
    tags?: string[]
  }

  let products = [
    #{ "name": "Keyboard", "price": 120, "tags": ["office", "wired"] },
    #{ "name": "Mouse",    "price": 80,  "tags": ["office"] },
    #{ "name": "Monitor",  "price": 450, "tags": ["large"] },
    #{ "name": "Desk",     "price": 300, "tags": ["office"] },
    #{ "name": "Chair",    "price": 200, "tags": [] },
  ]

  let total = 0
  for product in products {
    total += product.price
  }
</script>

<template>
  <h1>Products</h1>
  @if products.len() == 0
  <p>No products yet.</p>
  @else
  <ul>
    @for (product, i) in products
    <li>
      <span>{{ i + 1 }}.</span>
      <strong>{{ product.name }}</strong>
      <span>${{ product.price }}</span>
      @if product.tags.len() > 0
      <em>{{ product.tags.join(", ") }}</em>
      @end
    </li>
    @end
  </ul>
  <p>Total: ${{ total }}</p>
  @end
</template>
"#;

fn iterations() -> u64 {
    std::env::args()
        .nth(1)
        .and_then(|text| text.parse().ok())
        .unwrap_or(100_000)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let iterations = iterations();
    let template = Template::parse(TEMPLATE)?;
    let renderer = Renderer::builder().build();
    let data = json!({});

    // Warm-up: first renders pay for Rhai compilation caches.
    for _ in 0..100 {
        std::hint::black_box(renderer.render(&template, &data)?);
    }

    let start = Instant::now();
    for _ in 0..iterations {
        std::hint::black_box(renderer.render(&template, &data)?);
    }
    let render = start.elapsed();

    let start = Instant::now();
    for _ in 0..iterations {
        std::hint::black_box(renderer.render_hydrated(&template, &data)?);
    }
    let hydrated = start.elapsed();

    let renders_per_sec = iterations as f64 / render.as_secs_f64();
    let hydrated_per_sec = iterations as f64 / hydrated.as_secs_f64();
    let bytes = renderer.render(&template, &data)?.len();

    println!("{iterations} renders of a {bytes}-byte page");
    println!(
        "  render:   {:.2} µs/op  ({renders_per_sec:.0} renders/s)",
        render.as_secs_f64() * 1e6 / iterations as f64
    );
    println!(
        "  hydrate:  {:.2} µs/op  ({hydrated_per_sec:.0} renders/s)",
        hydrated.as_secs_f64() * 1e6 / iterations as f64
    );

    Ok(())
}
