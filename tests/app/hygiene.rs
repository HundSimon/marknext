//! Build, dependency, and test-layout guardrails.
//!
//! Keeps compile times, link memory, and `target/` size bounded so heavy
//! unused features or extra integration test binaries cannot silently creep
//! back in.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Returns the trimmed non-comment lines inside `[section]` of a TOML file.
fn toml_section<'a>(text: &'a str, header: &str) -> Vec<&'a str> {
    let mut in_section = false;
    let mut lines = Vec::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_section = line == header;
            continue;
        }
        if in_section {
            lines.push(line);
        }
    }
    lines
}

#[test]
fn single_integration_test_binary() {
    let tests_dir = root().join("tests");
    let mut entries = Vec::new();
    for entry in fs::read_dir(&tests_dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_file() && path.extension().is_some_and(|e| e == "rs") {
            entries.push(name);
        } else if path.is_dir() && path.join("main.rs").is_file() {
            entries.push(format!("{name}/main.rs"));
        }
    }
    entries.sort();
    assert_eq!(
        entries,
        vec!["app/main.rs".to_owned()],
        "keep all integration tests as modules inside `tests/app/` so Cargo links only one integration test binary (found: {entries:?})"
    );
}

#[test]
fn cargo_manifest_keeps_build_and_feature_budget() {
    let text = fs::read_to_string(root().join("Cargo.toml")).unwrap();

    // Every optional-feature nsh crate must disable default features so
    // QuickJS, wgpu, updater, sound, and network stacks stay out of the graph.
    let must_disable_defaults = [
        "nsh-base",
        "nsh-engine",
        "nsh-testing",
        "nsh-platform-linux",
        "nsh-platform-macos",
        "nsh-platform-windows",
    ];
    for crate_name in must_disable_defaults {
        let matched: Vec<&str> = text
            .lines()
            .map(|l| l.split('#').next().unwrap_or("").trim())
            .filter(|l| l.starts_with(&format!("{crate_name} =")) || l.starts_with(&format!("{crate_name}=")))
            .collect();
        assert!(!matched.is_empty(), "{crate_name} missing from Cargo.toml");
        for line in matched {
            assert!(
                line.contains("default-features = false"),
                "{crate_name} must set `default-features = false` in Cargo.toml, found: {line}"
            );
        }
    }

    let lib_section = toml_section(&text, "[lib]");
    assert!(
        lib_section.contains(&"doctest = false"),
        "[lib] must keep `doctest = false` unless real Rust doctests are added"
    );

    let bin_section = toml_section(&text, "[[bin]]");
    assert!(
        bin_section.contains(&"test = false"),
        "[[bin]] must keep `test = false` so `cargo test` does not link a duplicate bin test binary"
    );

    let dev_deps_profile = toml_section(&text, r#"[profile.dev.package."*"]"#);
    assert!(
        dev_deps_profile.iter().any(|l| *l == "debug = false" || *l == "debug = 0"),
        r#"[profile.dev.package."*"] must disable debuginfo to prevent multi-hundred-MB debug binaries and linker OOM/swap thrashing"#
    );
}

#[test]
fn lockfile_stays_within_dependency_budget() {
    let text = fs::read_to_string(root().join("Cargo.lock")).unwrap();
    let mut packages = BTreeSet::new();
    let mut total_entries = 0usize;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("name = \"")
            && let Some(name) = rest.strip_suffix('"')
        {
            packages.insert(name);
            total_entries += 1;
        }
    }

    let forbidden = [
        "nsh-js",
        "quickjs-jit",
        "quickjs-jit-sys",
        "quickjs-jit-stdlib",
        "wgpu",
        "nsh-updater",
        "nsh-package",
        "ed25519-dalek",
        "oxc_sourcemap",
    ];
    let present: Vec<&str> = forbidden.into_iter().filter(|c| packages.contains(c)).collect();
    assert!(
        present.is_empty(),
        "forbidden heavy crates crept into Cargo.lock: {present:?} (check `default-features = false` on nsh-* deps)"
    );

    // Current resolved lockfile across all targets is 429 entries. Keep a
    // tight ceiling so accidental feature creep fails immediately.
    const MAX_LOCKFILE_PACKAGES: usize = 450;
    assert!(
        total_entries <= MAX_LOCKFILE_PACKAGES,
        "Cargo.lock grew to {total_entries} packages (budget: {MAX_LOCKFILE_PACKAGES}); audit new dependencies before raising the budget"
    );
}

#[test]
fn gitignore_blocks_worktrees_and_profiling_junk() {
    let text = fs::read_to_string(Path::new(&root()).join(".gitignore")).unwrap();
    for pattern in ["/target", "/.claude/worktrees/", "/cargo-timing*.html"] {
        assert!(
            text.lines().any(|l| l.trim() == pattern),
            ".gitignore should keep `{pattern}` ignored"
        );
    }
}
