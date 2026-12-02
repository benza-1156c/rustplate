//! Golden tests: the complete SSR markup, state and client program for each
//! fixture in `tests/golden/`.
//!
//! Adding coverage is dropping a `<name>.html` file there — no assertion
//! strings are written by hand. After an intentional output change, rewrite
//! the snapshots with:
//!
//! ```bash
//! UPDATE_GOLDEN=1 cargo test --test golden
//! ```
//!
//! The client part starts at the state line, so changing `runtime.js` does not
//! churn every snapshot; the hydration tests cover runtime behaviour.

use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// One fixture as text: SSR markup, state snapshot, and the generated client.
fn snapshot(source: &str) -> String {
    let template = rustplate::Template::parse(source).expect("fixture must parse");
    let hydrated = template.hydrate(&json!({})).expect("fixture must render");

    // Skip the embedded runtime: everything after the state line is the part
    // the fixture actually exercises.
    let client = match hydrated.js.split_once("\n$rp_data = ") {
        Some((_, rest)) => format!("$rp_data = {rest}"),
        None => hydrated.js.clone(),
    };

    format!(
        "== html ==\n{}\n== state ==\n{}\n== client ==\n{}",
        hydrated.html,
        serde_json::to_string_pretty(&hydrated.state).expect("state must serialize"),
        client
    )
}

fn fixtures() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = fs::read_dir(golden_dir())
        .expect("tests/golden must exist")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "html")
                && !path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .ends_with(".expected.html")
        })
        .collect();
    paths.sort();
    paths
}

#[test]
fn fixtures_match_their_snapshots() {
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    let paths = fixtures();
    assert!(
        !paths.is_empty(),
        "no fixtures in {}",
        golden_dir().display()
    );

    let mut compared = 0;
    for path in paths {
        let source = fs::read_to_string(&path).expect("fixture must be readable");
        let actual = snapshot(&source);
        let expected_path = path.with_extension("expected.txt");

        if update {
            fs::write(&expected_path, &actual).expect("snapshot must be writable");
            continue;
        }

        let expected = fs::read_to_string(&expected_path).unwrap_or_else(|_| {
            panic!(
                "missing {}; run `UPDATE_GOLDEN=1 cargo test --test golden`",
                expected_path.display()
            )
        });
        assert_eq!(
            actual,
            expected,
            "output changed for {}; re-bless if intended",
            path.display()
        );
        compared += 1;
    }

    if !update {
        assert!(compared > 0, "no snapshots were compared");
    }
}
