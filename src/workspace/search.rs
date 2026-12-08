//! Searching the workspace's Markdown files with `rg`, or `grep` where rg
//! is not installed. The text is matched as typed (no patterns), ignoring
//! case unless it has capitals.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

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
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
}

/// The lines under `root` that hold `query`.
pub fn search(root: &Path, query: &str) -> Result<Vec<Hit>, String> {
    let mut command = if has_program("rg") {
        let mut c = Command::new("rg");
        c.args(["--null", "--line-number", "--no-heading", "--color", "never", "--fixed-strings", "--smart-case"]);
        c.args(["--max-count", "20", "--max-columns", "400"]);
        for ext in super::MARKDOWN_EXTENSIONS {
            c.arg("--glob").arg(format!("*.{ext}"));
        }
        c
    } else if has_program("grep") {
        let mut c = Command::new("grep");
        c.args(["-r", "-n", "-I", "-Z", "-F", "-m", "20", "--exclude-dir=.*", "--exclude-dir=node_modules", "--exclude-dir=target"]);
        if !query.chars().any(char::is_uppercase) {
            c.arg("-i");
        }
        for ext in super::MARKDOWN_EXTENSIONS {
            c.arg(format!("--include=*.{ext}"));
        }
        c
    } else {
        return Err("Searching needs rg or grep on PATH".to_owned());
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
        std::fs::write(dir.join("a.md"), "one\nNeedle here\n").unwrap();
        std::fs::write(dir.join("sub/b.md"), "a needle\n").unwrap();
        std::fs::write(dir.join("c.txt"), "needle\n").unwrap();
        let mut hits = search(&dir, "needle").unwrap();
        hits.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert_eq!((hits[0].path.to_str(), hits[0].line), (Some("a.md"), 2));
        // Capitals make it match case.
        assert_eq!(search(&dir, "Needle").unwrap().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
