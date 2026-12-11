//! Searching the workspace's Markdown files. The lines that hold the text
//! as typed (no patterns), ignoring case unless it has capitals, come first:
//! from `rg`, or by reading the files here where rg is not installed. When
//! that leaves room, the files are read for the lines that match less
//! closely ([`crate::matching`]): by how they are typed on a keyboard, with
//! the words in another order, and, when there is nothing else, misspelled.
//!
//! There is no `grep` step between the two: GNU and BSD grep disagree on
//! what `--exclude-dir` matches, and the files read here are the ones the
//! workspace lists anyway (git's, or a walk that skips hidden folders).

use std::path::{Path, PathBuf};

use crate::matching::{Closeness, Match, Query, is_japanese};

/// The most matches shown.
pub const LIMIT: usize = 200;

/// The most matches of one closeness in one file.
const PER_FILE: usize = 20;

/// The most characters of a line shown, and how many of them come before the
/// match when it is too far along to be seen.
const SHOWN: usize = 400;
const BEFORE: usize = 12;
const FAR: usize = 40;

/// A matching line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// Relative to the workspace.
    pub path: PathBuf,
    /// From 1.
    pub line: usize,
    /// The line, or the part of a long one around the match.
    pub text: String,
    /// What matched, as it is in the file.
    pub found: String,
}

impl Hit {
    /// Line `index` (from 0) of the file at `path`, matched at `span`.
    fn new(path: &Path, index: usize, line: &[char], (from, to): (usize, usize)) -> Hit {
        let start = if from > FAR { from - BEFORE } else { 0 };
        let shown: String = line[start..].iter().take(SHOWN).collect();
        let text = if start > 0 { format!("…{}", shown.trim()) } else { shown.trim().to_owned() };
        Hit { path: path.to_path_buf(), line: index + 1, text, found: line[from..to].iter().collect() }
    }
}

fn has_program(name: &str) -> bool {
    crate::platform::which(name).is_some()
}

/// The lines under `root` that match `query`, the closest first.
pub fn search(root: &Path, query: &str) -> Result<Vec<Hit>, String> {
    let tool = if has_program("rg") { Tool::Rg } else { Tool::Here };
    search_with(tool, root, query)
}

/// What looks for the text as typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Rg,
    Here,
}

fn search_with(tool: Tool, root: &Path, query: &str) -> Result<Vec<Hit>, String> {
    let prepared = Query::new(query.trim());
    if prepared.is_empty() {
        return Ok(Vec::new());
    }
    let mut hits = match tool {
        Tool::Rg => search_rg(root, query.trim(), &prepared)?,
        Tool::Here => Vec::new(),
    };
    if hits.len() < LIMIT {
        let more = search_here(root, &prepared, tool == Tool::Here, hits.is_empty());
        hits.extend(more);
        hits.truncate(LIMIT);
    }
    Ok(hits)
}

/// The lines that hold `query` as typed, by `rg`.
fn search_rg(root: &Path, query: &str, prepared: &Query) -> Result<Vec<Hit>, String> {
    let mut command = crate::platform::command("rg");
    command.args(["--null", "--line-number", "--no-heading", "--color", "never", "--fixed-strings", "--smart-case"]);
    command.arg("--max-count").arg(PER_FILE.to_string());
    for ext in super::MARKDOWN_EXTENSIONS {
        command.arg("--glob").arg(format!("*.{ext}"));
    }
    let output = command.arg("--").arg(query).arg(".").current_dir(root).output().map_err(|e| e.to_string())?;
    // It ends with 1 when nothing matched.
    if !output.status.success() && output.status.code() != Some(1) {
        let message = String::from_utf8_lossy(&output.stderr);
        return Err(message.lines().next().unwrap_or("the search failed").to_owned());
    }
    Ok(parse(&String::from_utf8_lossy(&output.stdout), prepared))
}

/// How a line matches: by what, whether its words are apart, and where.
type Ranked = (Closeness, bool, Hit);

/// Reads the Markdown files, some on each core: for the lines that hold
/// `query` as typed only when `literal`, and the misspelled ones only when
/// nothing closer is found, here or before (`none_yet`).
fn search_here(root: &Path, query: &Query, literal: bool, none_yet: bool) -> Vec<Hit> {
    let files = super::list_files(root);
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let share = files.len().div_ceil(cores).max(32);
    let mut found: Vec<Ranked> = std::thread::scope(|scope| {
        let readers: Vec<_> = files.chunks(share).map(|files| scope.spawn(move || read_files(root, files, query, literal, none_yet))).collect();
        readers.into_iter().flat_map(|reader| reader.join().unwrap_or_default()).collect()
    });
    if !none_yet || found.iter().any(|(how, ..)| *how < Closeness::Near) {
        found.retain(|(how, ..)| *how < Closeness::Near);
    }
    // Stable: the files and their lines stay in order.
    found.sort_by_key(|&(how, scattered, _)| (how, scattered));
    found.into_iter().map(|(.., hit)| hit).take(LIMIT).collect()
}

fn read_files(root: &Path, files: &[PathBuf], query: &Query, literal: bool, none_yet: bool) -> Vec<Ranked> {
    let mut found = Vec::new();
    let mut limit = if none_yet { Closeness::Near } else { Closeness::Initials };
    let mut as_typed = 0;
    let mut chars: Vec<char> = Vec::new();
    for path in files {
        let Ok(text) = std::fs::read_to_string(root.join(path)) else { continue };
        let japanese = is_japanese(&text);
        // How many of each closeness.
        let mut counts = [0; 4];
        for (i, line) in text.lines().enumerate() {
            chars.clear();
            chars.extend(line.chars());
            let Some(Match { how, scattered, span }) = query.rate(&chars, limit, japanese) else { continue };
            let typed = how == Closeness::Literal && !scattered;
            let count = &mut counts[how as usize];
            if (typed && !literal) || *count == PER_FILE {
                continue;
            }
            *count += 1;
            if how < Closeness::Near {
                limit = Closeness::Initials;
            }
            as_typed += usize::from(typed);
            found.push((how, scattered, Hit::new(path, i, &chars, span)));
            if as_typed == LIMIT {
                return found;
            }
        }
    }
    found
}

/// Reads rg's `path\0line:text` lines.
fn parse(output: &str, query: &Query) -> Vec<Hit> {
    output
        .lines()
        .filter_map(|line| {
            let (path, rest) = line.split_once('\0')?;
            let (number, text) = rest.split_once(':')?;
            let path = Path::new(path);
            let line: usize = number.parse().ok()?;
            let chars: Vec<char> = text.chars().collect();
            let span = query.rate(&chars, Closeness::Literal, false).map_or((0, 0), |m| m.span);
            Some(Hit::new(path.strip_prefix(".").unwrap_or(path), line.checked_sub(1)?, &chars, span))
        })
        .take(LIMIT)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_matches_with_colons_in_names_and_text() {
        let hits = parse("./a:b.md\u{0}3:  key: value\nnotes/c.md\u{0}10:an e\n", &Query::new("e"));
        assert_eq!(
            hits,
            vec![
                Hit { path: PathBuf::from("a:b.md"), line: 3, text: "key: value".into(), found: "e".into() },
                Hit { path: PathBuf::from("notes/c.md"), line: 10, text: "an e".into(), found: "e".into() },
            ]
        );
    }

    /// The lines `query` finds among `files`, with every tool there is.
    fn lines(name: &str, files: &[(&str, &str)], query: &str) -> Vec<(String, String)> {
        let dir = std::env::temp_dir().join(format!("marknext-search-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            std::fs::write(dir.join(file), text).unwrap();
        }
        let with = |tool| search_with(tool, &dir, query).unwrap().into_iter().map(|h| (h.text, h.found)).collect::<Vec<_>>();
        let found = with(Tool::Here);
        if has_program("rg") {
            assert_eq!(with(Tool::Rg), found);
        }
        std::fs::remove_dir_all(dir).unwrap();
        found
    }

    #[test]
    fn closer_lines_come_first_and_guesses_only_alone() {
        let files = [
            ("a.md", "去北京\n背景\nthe needle is\n"),
            ("b.md", "Beijing trip\na trip to 北京\n不见了\n"),
        ];
        let find = |query: &str| lines("order", &files, query).into_iter().map(|(text, _)| text).collect::<Vec<_>>();
        assert_eq!(find("beijing"), ["Beijing trip", "去北京", "背景", "a trip to 北京"]);
        assert_eq!(find("bj"), ["去北京", "背景", "a trip to 北京", "不见了"]);
        assert_eq!(find("trip beijing"), ["Beijing trip", "a trip to 北京"]);
        assert_eq!(find("needel"), ["the needle is"]);
        assert_eq!(lines("order2", &files, "beijing")[1].1, "北京");
        assert!(find("nothing").is_empty());
    }

    #[test]
    fn a_match_far_along_a_line_is_shown() {
        let long = format!("{}北京在这里{}", "字".repeat(600), "字".repeat(600));
        let found = lines("far", &[("a.md", &long)], "beijing");
        assert!(found[0].0.starts_with("…字") && found[0].0.contains("北京在这里"), "{found:?}");
        let found = lines("far2", &[("a.md", &long)], "北京");
        assert!(found[0].0.contains("北京在这里"), "{found:?}");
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
        let tools = [(Tool::Rg, "rg"), (Tool::Here, "")];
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
