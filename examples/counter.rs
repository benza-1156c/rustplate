//! Render a complete interactive page:
//!
//! ```text
//! cargo run --example counter > counter.html
//! ```
//!
//! Open `counter.html` in a browser and click the button. The first paint is
//! server-rendered by Rhai; the client builds the same DOM with
//! `createElement` and updates the text node in place when `count` changes.

use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = include_str!("counter.rpl");
    let template = rustplate::Template::parse(source)?;
    let hydrated = template.hydrate(&json!({}))?;

    print!("{}", hydrated.page());
    Ok(())
}
