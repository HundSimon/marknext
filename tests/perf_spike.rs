//! Milestone 0 spike: costs of a 6,000-line document.
//!
//! Times parsing and serializing with nsh's `MarkdownFormat`, then opens the
//! document in the headless engine and times single keystrokes from input
//! to a settled frame. Headless numbers leave out GTK drawing, so they are a
//! floor for what a window shows. Run by hand:
//!
//! ```sh
//! cargo test --release --test perf_spike -- --ignored --nocapture
//! ```

use std::time::{Duration, Instant};

use nsh_app_marknext::{App, editor::Document, startup};
use nsh_core::{Size, platform::{Environment, Os}, prelude::px};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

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
    let out = doc.markdown().unwrap();
    println!("serialize: {:?} ({} bytes, identical: {})", started.elapsed(), out.len(), out == text);

    let dir = std::env::temp_dir().join(format!("marknext-perf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("long.md");
    std::fs::write(&path, &text).unwrap();
    startup::set(startup::Args { file: Some(path), help: false });

    let viewport = Size::new(px(1100.0), px(760.0));
    let config = EngineConfig {
        viewport,
        environment: Environment { window: viewport, os: Os::Linux, ..Environment::default() },
        ..EngineConfig::new(Root::of::<App>())
    };
    let started = Instant::now();
    let mut app = Headless::start(config).unwrap();
    app.first_render().unwrap();
    app.wait_for("Section 0").unwrap();
    println!("headless start to first screen: {:?}", started.elapsed());

    app.type_text("id:document", "").unwrap();
    let mut keys = Vec::new();
    for _ in 0..50 {
        let started = Instant::now();
        app.type_text("id:document", "x").unwrap();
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
        app.type_text("id:document", "y").unwrap();
        app.settle();
        keys.push(started.elapsed());
    }
    let worst = *keys.iter().max().unwrap();
    println!("keystroke to settled, at the end: median {:?}, worst {worst:?}", median(keys));
}
