//! The programs the agent panel can start, and how each one is told about
//! a part of the document.
//!
//! The defaults are the shell and the agents of [`cli::KNOWN`]. The `agents`
//! list in `settings.json` adds profiles, replaces a default of the same
//! name, or only says which model and effort one uses (the Settings page
//! writes those):
//!
//! ```json
//! { "agents": [
//!     { "name": "aider", "command": ["aider", "--no-pretty"], "reference": "/add {file}" },
//!     { "name": "Codex", "model": "gpt-6-sol", "effort": "high" }
//! ] }
//! ```

use serde_json::Value;

use super::cli::{self, Choice, Cli};

/// How to start an agent and refer it to a part of the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    /// The program and its arguments.
    pub command: Vec<String>,
    /// What "send reference" pastes: `{file}` (relative to the agent's
    /// folder), `{path}` (absolute), `{start}` and `{end}` (lines, from 1).
    pub reference: String,
    /// The model and effort it starts with.
    pub choice: Choice,
}

/// The built-in profiles.
pub fn defaults() -> Vec<Profile> {
    let shell = Profile {
        name: "Shell".to_owned(),
        command: vec![crate::platform::default_shell()],
        reference: "{file}:{start}-{end}".to_owned(),
        choice: Choice::default(),
    };
    let known = cli::KNOWN.iter().map(|c| Profile {
        name: c.name.to_owned(),
        command: c.panel_command(),
        reference: c.reference().to_owned(),
        choice: Choice::default(),
    });
    std::iter::once(shell).chain(known).collect()
}

/// The keys of a choice, in an entry of `agents` and in `ai`.
pub const CHOICE_KEYS: [&str; 2] = ["model", "effort"];

/// The `model` and `effort` of `entry`, for the agent `cli` that it calls
/// `name`, and what was wrong with them.
pub fn read_choice(entry: &Value, cli: Option<&Cli>, name: &str) -> (Choice, Vec<String>) {
    let mut problems = Vec::new();
    let mut word = |key: &str| {
        let value = entry.get(key)?;
        match value.as_str().map(str::trim) {
            Some("") => None,
            Some(_) if cli.is_none() => {
                problems.push(format!("settings.json: \"{key}\" does nothing for {name}; put it in its \"command\""));
                None
            }
            Some(word) => Some(word.to_owned()),
            None => {
                problems.push(format!("settings.json: the \"{key}\" of {name} should be text, not {value}"));
                None
            }
        }
    };
    let [model, effort] = CHOICE_KEYS.map(&mut word);
    let effort = effort.filter(|effort| {
        let wrong = cli.filter(|c| !c.takes_effort(effort)).map(|c| format!("settings.json: {}", c.no_such_effort(effort)));
        let fine = wrong.is_none();
        problems.extend(wrong);
        fine
    });
    (Choice { model, effort }, problems)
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
        let known = name.and_then(|name| profiles.iter().position(|p| p.name == name));
        let at = match (name, command, known) {
            (Some(name), Some(command), known) => {
                let reference = entry.get("reference").and_then(Value::as_str).unwrap_or("{file}:{start}-{end} ").to_owned();
                let choice = known.map(|at| profiles[at].choice.clone()).unwrap_or_default();
                let new = Profile { name: name.to_owned(), command, reference, choice };
                match known {
                    Some(at) => {
                        profiles[at] = new;
                        at
                    }
                    None => {
                        profiles.push(new);
                        profiles.len() - 1
                    }
                }
            }
            // Only a model or an effort for one there is already.
            (Some(_), None, Some(at)) if entry.get("command").is_none() && CHOICE_KEYS.iter().any(|k| entry.get(k).is_some()) => at,
            _ => {
                problems.push(format!("settings.json: agent {i} needs \"name\" and a non-empty \"command\" list"));
                continue;
            }
        };
        let cli = Cli::of(&profiles[at].command);
        let (choice, wrong) = read_choice(entry, cli, &profiles[at].name);
        profiles[at].choice = choice.or(&profiles[at].choice);
        problems.extend(wrong);
    }
    (profiles, problems)
}

impl Profile {
    /// Whether its program can be found.
    pub fn available(&self) -> bool {
        crate::platform::which(&self.command[0]).is_some()
    }

    /// The reference text for lines `start..=end` of `file`.
    pub fn reference_to(&self, file: &str, path: &str, start: usize, end: usize) -> String {
        self.reference
            .replace("{file}", file)
            .replace("{path}", path)
            .replace("{start}", &start.to_string())
            .replace("{end}", &end.to_string())
    }

    /// The reference text for the whole of `file`, which has `lines` lines:
    /// the same without the lines that follow the name (`@a.md ` for
    /// `@{file}#L{start}-{end} `).
    pub fn reference_to_file(&self, file: &str, path: &str, lines: usize) -> String {
        let named = ["{file}", "{path}"].iter().filter_map(|n| self.reference.rfind(n).map(|at| at + n.len())).max();
        let last = ["{start}", "{end}"].iter().filter_map(|n| self.reference.rfind(n).map(|at| at + n.len())).max();
        let first = ["{start}", "{end}"].iter().filter_map(|n| self.reference.find(n)).min();
        match (named, first, last) {
            (Some(name), Some(first), Some(last)) if first >= name => {
                let reference = format!("{}{}", &self.reference[..name], &self.reference[last..]);
                reference.replace("{file}", file).replace("{path}", path)
            }
            // The lines come first, in words: all of them.
            _ => self.reference_to(file, path, 1, lines.max(1)),
        }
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
        assert_eq!(profiles.len(), defaults().len() + 1);
    }

    #[test]
    fn an_agent_can_have_a_model_and_an_effort() {
        let settings = serde_json::json!({ "agents": [
            { "name": "Codex", "model": "gpt-6-sol", "effort": "high" },
            { "name": "pi", "effort": "hgih" },
            { "name": "my claude", "command": ["claude", "--verbose"], "model": "opus" },
            { "name": "aider", "command": ["aider"], "model": "x" },
            { "name": "nobody", "model": "x" },
            { "name": "Amp", "model": 5 }
        ] });
        let (profiles, problems) = load(Some(&settings));
        let of = |name: &str| profiles.iter().find(|p| p.name == name).unwrap();
        assert_eq!(of("Codex").command, ["codex"], "the command stays");
        assert_eq!(of("Codex").choice, Choice { model: Some("gpt-6-sol".into()), effort: Some("high".into()) });
        assert_eq!(of("my claude").choice.model.as_deref(), Some("opus"));
        for name in ["pi", "aider", "Amp"] {
            assert_eq!(of(name).choice, Choice::default(), "{name}");
        }
        assert_eq!(problems.len(), 4, "{problems:?}");
        assert!(problems[0].contains("pi has no effort called “hgih”"), "{problems:?}");
        assert!(problems[1].contains("aider"), "{problems:?}");
    }

    #[test]
    fn references_fill_in_lines() {
        let claude = defaults().into_iter().find(|p| p.name == "Claude Code").unwrap();
        assert_eq!(claude.reference_to("README.md", "/x/README.md", 4, 12), "@README.md#L4-12 ");
    }

    #[test]
    fn a_whole_file_is_referred_to_without_lines() {
        let of = |reference: &str| {
            let mut profile = defaults().remove(0);
            profile.reference = reference.to_owned();
            profile.reference_to_file("notes/a.md", "/w/notes/a.md", 40)
        };
        assert_eq!(of("@{file}#L{start}-{end} "), "@notes/a.md ");
        assert_eq!(of("{file}:{start}-{end}"), "notes/a.md");
        assert_eq!(of("/add {path}"), "/add /w/notes/a.md");
        assert_eq!(of("lines {start} to {end} of {file}"), "lines 1 to 40 of notes/a.md");
    }
}
