//! Searching the workspace's Markdown files with `rg`, or `grep` where rg
//! is not installed, or by reading them here where neither is (Windows,
//! often). The text is matched as typed (no patterns), ignoring case
//! unless it has capitals.

use std::path::{Path, PathBuf};

/// The most matches shown.
pub const LIMIT: usize = 200;

/// A matching line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// Relative to the workspace.
    pub path: PathBuf,
    /// From 1.
    pub line: usize,
    pub text: String,
}

fn has_program(name: &str) -> bool {
    crate::platform::which(name).is_some()
}

/// The lines under `root` that hold `query`.
pub fn search(root: &Path, query: &str) -> Result<Vec<Hit>, String> {
    let tool = if has_program("rg") {
        Tool::Rg
    } else if has_program("grep") {
        Tool::Grep
    } else {
        Tool::Here
    };
    search_with(tool, root, query)
}

/// What searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Rg,
    Grep,
    Here,
}

fn search_with(tool: Tool, root: &Path, query: &str) -> Result<Vec<Hit>, String> {
    let mut command = if tool == Tool::Rg {
        let mut c = crate::platform::command("rg");
        c.args(["--null", "--line-number", "--no-heading", "--color", "never", "--fixed-strings", "--smart-case"]);
        c.args(["--max-count", "20", "--max-columns", "400"]);
        for ext in super::MARKDOWN_EXTENSIONS {
            c.arg("--glob").arg(format!("*.{ext}"));
        }
        c
    } else if tool == Tool::Grep {
        let mut c = crate::platform::command("grep");
        // `.?*`, not `.*`: GNU grep 3.8 and later match the pattern against
        // the `.` searched too, and would skip everything. `--null`, not
        // `-Z`, which is "decompress" to macOS's grep.
        c.args(["-r", "-n", "-I", "--null", "-F", "-m", "20", "--exclude-dir=.?*", "--exclude-dir=node_modules", "--exclude-dir=target"]);
        if !query.chars().any(char::is_uppercase) {
            c.arg("-i");
        }
        for ext in super::MARKDOWN_EXTENSIONS {
            c.arg(format!("--include=*.{ext}"));
        }
        c
    } else {
        return Ok(search_here(root, query));
    };
    let output = command.arg("--").arg(query).arg(".").current_dir(root).output().map_err(|e| e.to_string())?;
    // Both end with 1 when nothing matched.
    if !output.status.success() && output.status.code() != Some(1) {
        let message = String::from_utf8_lossy(&output.stderr);
        return Err(message.lines().next().unwrap_or("the search failed").to_owned());
    }
    Ok(parse(&String::from_utf8_lossy(&output.stdout)))
}

/// Reads `path\0line:text` lines.
/// The search without a program: each Markdown file read in turn.
fn search_here(root: &Path, query: &str) -> Vec<Hit> {
    let fold = !query.chars().any(char::is_uppercase);
    let query = if fold { query.to_lowercase() } else { query.to_owned() };
    let mut hits = Vec::new();
    for path in super::list_files(root) {
        let Ok(text) = std::fs::read_to_string(root.join(&path)) else { continue };
        let found = text.lines().enumerate().filter(|(_, line)| {
            if fold { line.to_lowercase().contains(&query) } else { line.contains(&query) }
        });
        for (i, line) in found.take(20) {
            hits.push(Hit { path: path.clone(), line: i + 1, text: line.trim().chars().take(400).collect() });
            if hits.len() == LIMIT {
                return hits;
            }
        }
    }
    hits
}

fn parse(output: &str) -> Vec<Hit> {
    output
        .lines()
        .filter_map(|line| {
            let (path, rest) = line.split_once('\0')?;
            let (number, text) = rest.split_once(':')?;
            let path = Path::new(path);
            Some(Hit {
                path: path.strip_prefix(".").unwrap_or(path).to_path_buf(),
                line: number.parse().ok()?,
                text: text.trim().to_owned(),
            })
        })
        .take(LIMIT)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_matches_with_colons_in_names_and_text() {
        let hits = parse("./a:b.md\u{0}3:  key: value\nnotes/c.md\u{0}10:x\n");
        assert_eq!(
            hits,
            vec![
                Hit { path: PathBuf::from("a:b.md"), line: 3, text: "key: value".into() },
                Hit { path: PathBuf::from("notes/c.md"), line: 10, text: "x".into() },
            ]
        );
    }

    #[test]
    fn finds_lines_in_markdown_files_only() {
        let dir = std::env::temp_dir().join(format!("marknext-search-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        std::fs::write(dir.join("a.md"), "one\nNeedle here\n").unwrap();
        std::fs::write(dir.join("sub/b.md"), "a needle\n").unwrap();
        std::fs::write(dir.join("c.txt"), "needle\n").unwrap();
        std::fs::write(dir.join(".hidden/d.md"), "needle\n").unwrap();
        // Every tool installed here, and the one that needs none.
        let tools = [(Tool::Rg, "rg"), (Tool::Grep, "grep"), (Tool::Here, "")];
        for (tool, _) in tools.into_iter().filter(|(_, program)| program.is_empty() || has_program(program)) {
            let mut hits = search_with(tool, &dir, "needle").unwrap();
            hits.sort_by(|a, b| a.path.cmp(&b.path));
            assert_eq!(hits.len(), 2, "{tool:?}: {hits:?}");
            assert_eq!((hits[0].path.to_str(), hits[0].line, hits[0].text.as_str()), (Some("a.md"), 2, "Needle here"), "{tool:?}");
            assert_eq!(hits[1].path, Path::new("sub").join("b.md"), "{tool:?}");
            // Capitals make it match case.
            assert_eq!(search_with(tool, &dir, "Needle").unwrap().len(), 1, "{tool:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
