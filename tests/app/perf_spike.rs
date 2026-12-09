//! Milestone 0 spike: costs of a 6,000-line document.
//!
//! Times parsing and serializing with Marknext's format, then opens the
//! document in the headless engine and times single keystrokes from input
//! to a settled frame. Headless numbers leave out GTK drawing, so they are a
//! floor for what a window shows. Run by hand:
//!
//! ```sh
//! cargo test --release --test app a_six_thousand_line_document -- --ignored --nocapture
//! ```

use std::time::{Duration, Instant};

use nsh_app_marknext::{doc::Document, startup};

use crate::{TempDir, start_headless};

/// 6,000 lines of mixed blocks.
fn sample() -> String {
    let mut text = String::new();
    for i in 0..500 {
        text.push_str(&format!("## Section {i}\n\n"));
        text.push_str("Some *emphasis*, some **strong** text, `code` and a [link](https://example.com).\n\n");
        text.push_str("- first item\n- second item\n- third item\n\n");
        text.push_str("```rust\nfn main() {}\n```\n\n");
    }
    text
}

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort();
    samples[samples.len() / 2]
}

#[test]
#[ignore = "measures; run by hand"]
fn a_six_thousand_line_document() {
    let text = sample();
    println!("lines: {}, bytes: {}", text.lines().count(), text.len());

    let started = Instant::now();
    let doc = Document::from_markdown(None, &text).unwrap();
    println!("parse into an editor session: {:?}", started.elapsed());
    let started = Instant::now();
    let out = doc.markdown();
    println!("serialize: {:?} ({} bytes, identical: {})", started.elapsed(), out.len(), out == text);

    let dir = TempDir::new("perf");
    let path = dir.path().join("long.md");
    std::fs::write(&path, &text).unwrap();

    let started = Instant::now();
    let mut app = start_headless(startup::Args { file: Some(path), help: false, config_dir: None }, dir.path().join("data"), false);
    app.wait_for("Section 0").unwrap();
    println!("headless start to first screen: {:?}", started.elapsed());

    app.type_text("label:Document", "").unwrap();
    let mut keys = Vec::new();
    for _ in 0..50 {
        let started = Instant::now();
        app.type_text("label:Document", "x").unwrap();
        app.settle();
        keys.push(started.elapsed());
    }
    let worst = *keys.iter().max().unwrap();
    println!("keystroke to settled, near the top: median {:?}, worst {worst:?}", median(keys));

    app.press_key("ctrl+end").unwrap();
    app.settle();
    let mut keys = Vec::new();
    for _ in 0..50 {
        let started = Instant::now();
        app.type_text("label:Document", "y").unwrap();
        app.settle();
        keys.push(started.elapsed());
    }
    let worst = *keys.iter().max().unwrap();
    println!("keystroke to settled, at the end: median {:?}, worst {worst:?}", median(keys));
}
