//! The programs the agent panel can start, and how each one is told about
//! a part of the document.
//!
//! The defaults are the shell, Claude Code, Codex and opencode. The
//! `agents` list in `settings.json` adds profiles or replaces a default of
//! the same name:
//!
//! ```json
//! { "agents": [ { "name": "aider", "command": ["aider", "--no-pretty"], "reference": "/add {file}" } ] }
//! ```

use serde_json::Value;

/// How to start an agent and refer it to a part of the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    /// The program and its arguments.
    pub command: Vec<String>,
    /// What "send reference" pastes: `{file}` (relative to the agent's
    /// folder), `{path}` (absolute), `{start}` and `{end}` (lines, from 1).
    pub reference: String,
}

fn profile(name: &str, command: &[&str], reference: &str) -> Profile {
    Profile { name: name.to_owned(), command: command.iter().map(|s| (*s).to_owned()).collect(), reference: reference.to_owned() }
}

/// The built-in profiles.
pub fn defaults() -> Vec<Profile> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_owned());
    vec![
        profile("Shell", &[&shell], "{file}:{start}-{end}"),
        profile("Claude Code", &["claude"], "@{file}#L{start}-{end} "),
        profile("Codex", &["codex"], "{file}:{start}-{end} "),
        profile("opencode", &["opencode"], "@{file} lines {start}-{end} "),
    ]
}

/// The defaults with `settings`' `agents` over them. Problems are
/// returned and skipped.
pub fn load(settings: Option<&Value>) -> (Vec<Profile>, Vec<String>) {
    let mut profiles = defaults();
    let mut problems = Vec::new();
    let Some(list) = settings.and_then(|s| s.get("agents")) else { return (profiles, problems) };
    let Some(list) = list.as_array() else {
        return (profiles, vec!["settings.json: \"agents\" should be a list".into()]);
    };
    for (i, entry) in list.iter().enumerate() {
        let name = entry.get("name").and_then(Value::as_str);
        let command: Option<Vec<String>> = entry
            .get("command")
            .and_then(Value::as_array)
            .map(|c| c.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .filter(|c: &Vec<String>| !c.is_empty());
        let (Some(name), Some(command)) = (name, command) else {
            problems.push(format!("settings.json: agent {i} needs \"name\" and a non-empty \"command\" list"));
            continue;
        };
        let reference = entry.get("reference").and_then(Value::as_str).unwrap_or("{file}:{start}-{end} ").to_owned();
        let new = Profile { name: name.to_owned(), command, reference };
        match profiles.iter_mut().find(|p| p.name == new.name) {
            Some(existing) => *existing = new,
            None => profiles.push(new),
        }
    }
    (profiles, problems)
}

impl Profile {
    /// Whether its program can be found.
    pub fn available(&self) -> bool {
        let program = std::path::Path::new(&self.command[0]);
        if program.components().count() > 1 {
            return program.is_file();
        }
        std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
    }

    /// The reference text for lines `start..=end` of `file`.
    pub fn reference_to(&self, file: &str, path: &str, start: usize, end: usize) -> String {
        self.reference
            .replace("{file}", file)
            .replace("{path}", path)
            .replace("{start}", &start.to_string())
            .replace("{end}", &end.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_add_and_replace_profiles() {
        let settings: Value = serde_json::from_str(
            r#"{ "agents": [
                { "name": "aider", "command": ["aider", "--no-pretty"], "reference": "/add {file}" },
                { "name": "Codex", "command": ["codex", "--full-auto"] },
                { "name": "broken" }
            ] }"#,
        )
        .unwrap();
        let (profiles, problems) = load(Some(&settings));
        assert_eq!(problems.len(), 1);
        let codex = profiles.iter().find(|p| p.name == "Codex").unwrap();
        assert_eq!(codex.command, ["codex", "--full-auto"]);
        let aider = profiles.last().unwrap();
        assert_eq!(aider.reference_to("notes/a.md", "/w/notes/a.md", 3, 9), "/add notes/a.md");
        assert_eq!(profiles.len(), 5);
    }

    #[test]
    fn references_fill_in_lines() {
        let claude = defaults().into_iter().find(|p| p.name == "Claude Code").unwrap();
        assert_eq!(claude.reference_to("README.md", "/x/README.md", 4, 12), "@README.md#L4-12 ");
    }
}
