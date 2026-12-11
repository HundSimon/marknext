//! The agent CLIs the app knows: how each starts in the panel, how it
//! answers one prompt, and how it is told which model to use and how hard
//! to think.
//!
//! A command is recognized by its program, so `["codex", "--full-auto"]`
//! from `settings.json` takes a model as plain `codex` does.

use std::{path::Path, process::Stdio};

use serde_json::{Map, Value};

/// A model and an effort; `None` leaves it to the agent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    pub model: Option<String>,
    pub effort: Option<String>,
}

impl Choice {
    /// This choice, with `other`'s where it says nothing.
    pub fn or(&self, other: &Choice) -> Choice {
        Choice { model: self.model.clone().or_else(|| other.model.clone()), effort: self.effort.clone().or_else(|| other.effort.clone()) }
    }
}

/// What a command is started for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Its own screen in the agent panel.
    Panel,
    /// One prompt, its reply printed.
    Ask,
}

/// What a part of a [`Launch`] comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Command,
    Model,
    Effort,
}

/// A command with its choice put in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Launch {
    pub command: Vec<String>,
    pub env: Vec<(String, String)>,
    /// The same as one line to read, part by part.
    pub shown: Vec<(Part, String)>,
}

/// An agent CLI.
#[derive(Debug, PartialEq, Eq)]
pub struct Cli {
    pub name: &'static str,
    program: &'static str,
    /// What follows the program to answer one prompt.
    ask: &'static [&'static str],
    /// How a part of a file is named at its prompt.
    reference: &'static str,
    /// The efforts it takes, the least first; none when it has no such
    /// setting.
    pub efforts: &'static [&'static str],
    /// Whether a model can have efforts of its own besides `efforts`.
    more_efforts: bool,
    /// Whether it takes an effort only together with a model.
    pub effort_needs_model: bool,
    /// Whether its own screen can be started with an effort.
    pub effort_in_panel: bool,
    /// Short model names it has whatever the account.
    models: &'static [&'static str],
    /// The arguments that make it list its models.
    lists: &'static [&'static str],
}

const AT_LINES: &str = "@{file} lines {start}-{end} ";
const TO_MAX: &[&str] = &["low", "medium", "high", "xhigh", "max"];

/// An agent with neither efforts nor a list of models.
const PLAIN: Cli = Cli {
    name: "",
    program: "",
    ask: &[],
    reference: AT_LINES,
    efforts: &[],
    more_efforts: false,
    effort_needs_model: false,
    effort_in_panel: true,
    models: &[],
    lists: &[],
};

/// Every known agent, in the order Ask AI looks for one.
pub const KNOWN: &[Cli] = &[
    Cli {
        name: "Claude Code",
        program: "claude",
        ask: &["-p"],
        reference: "@{file}#L{start}-{end} ",
        efforts: TO_MAX,
        models: &["opus", "sonnet", "haiku", "fable"],
        ..PLAIN
    },
    Cli {
        name: "Codex",
        program: "codex",
        ask: &["exec", "--skip-git-repo-check", "--color", "never"],
        reference: "{file}:{start}-{end} ",
        efforts: &["low", "medium", "high", "xhigh", "max", "ultra"],
        lists: &["debug", "models"],
        ..PLAIN
    },
    Cli {
        name: "opencode",
        program: "opencode",
        ask: &["run", "{prompt}"],
        efforts: TO_MAX,
        more_efforts: true,
        effort_needs_model: true,
        lists: &["--standalone", "models"],
        ..PLAIN
    },
    Cli {
        name: "pi",
        program: "pi",
        // It runs its tools without asking, so here it gets only the ones
        // that read.
        ask: &["-p", "--tools", "read,grep,find,ls"],
        efforts: &["off", "minimal", "low", "medium", "high", "xhigh", "max"],
        lists: &["--offline", "--list-models"],
        ..PLAIN
    },
    Cli { name: "Gemini CLI", program: "gemini", models: &["auto", "pro", "flash", "flash-lite"], ..PLAIN },
    Cli { name: "GitHub Copilot", program: "copilot", ask: &["-s", "--prompt={prompt}"], efforts: TO_MAX, ..PLAIN },
    Cli { name: "Cursor", program: "cursor-agent", ask: &["-p", "--output-format", "text", "{prompt}"], ..PLAIN },
    Cli {
        name: "Amp",
        program: "amp",
        ask: &["-x"],
        efforts: &["none", "minimal", "low", "medium", "high", "xhigh", "max"],
        effort_needs_model: true,
        ..PLAIN
    },
    Cli {
        name: "Droid",
        program: "droid",
        ask: &["exec"],
        efforts: &["off", "minimal", "low", "medium", "high", "xhigh", "max"],
        more_efforts: true,
        effort_in_panel: false,
        ..PLAIN
    },
];

fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| (*s).to_owned()).collect()
}

/// Whether `args` already hold one of `flags` (`-m x`, `--model x` or
/// `--model=x`), which the user's own command then decides.
fn has(args: &[String], flags: &[&str]) -> bool {
    args.iter().any(|a| flags.iter().any(|f| a == f || a.strip_prefix(f).is_some_and(|rest| rest.starts_with('='))))
}

/// `arg` as a shell would need it, to read and to copy.
fn quoted(arg: &str) -> String {
    if arg.is_empty() || arg.contains([' ', '\n', '"', '\'', '\\', '$', '`', '#', ';', '&', '|', '<', '>', '*', '?']) {
        format!("'{}'", arg.replace('\'', r"'\''"))
    } else {
        arg.to_owned()
    }
}

/// `OPENCODE_CONFIG_CONTENT` with `model` in it, keeping what the app was
/// itself started with.
fn opencode_config(model: &str, inherited: Option<&str>) -> String {
    let mut config = inherited.and_then(|t| serde_json::from_str::<Map<String, Value>>(t).ok()).unwrap_or_default();
    config.insert("model".to_owned(), Value::from(model));
    Value::Object(config).to_string()
}

impl Cli {
    /// The agent `command` runs, if it is a known one.
    pub fn of(command: &[String]) -> Option<&'static Cli> {
        let program = Path::new(command.first()?);
        let name = program.file_name()?.to_str()?.to_lowercase();
        let name = [".exe", ".cmd", ".bat"].iter().find_map(|e| name.strip_suffix(e)).unwrap_or(&name);
        KNOWN.iter().find(|c| c.program == name)
    }

    /// Its screen in the panel.
    pub fn panel_command(&self) -> Vec<String> {
        strings(&[self.program])
    }

    /// Answering one prompt.
    pub fn ask_command(&self) -> Vec<String> {
        let mut command = self.panel_command();
        command.extend(strings(self.ask));
        command
    }

    pub fn reference(&self) -> &'static str {
        self.reference
    }

    /// Whether `effort` is one it can be given.
    pub fn takes_effort(&self, effort: &str) -> bool {
        self.efforts.contains(&effort) || (self.more_efforts && !effort.is_empty() && !effort.contains(char::is_whitespace))
    }

    /// Its efforts in words: "low, medium or high".
    pub fn efforts_in_words(&self) -> String {
        match self.efforts.split_last() {
            None => String::new(),
            Some((last, [])) => (*last).to_owned(),
            Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        }
    }

    /// Why it has no effort `effort`, for `settings.json` and the Settings
    /// page.
    pub fn no_such_effort(&self, effort: &str) -> String {
        if self.efforts.is_empty() {
            format!("{} has no effort setting", self.name)
        } else {
            format!("{} has no effort called “{effort}”. Use {}", self.name, self.efforts_in_words())
        }
    }

    /// The flags that set `choice`, each an argument's pieces.
    fn flags(&self, args: &[String], choice: &Choice, place: Place) -> Vec<Vec<(Part, String)>> {
        let model_flags: &[&str] = &["-m", "--model"];
        let effort_flags: &[&str] = match self.program {
            "pi" => &["--thinking"],
            "droid" => &["-r", "--reasoning-effort"],
            "codex" => &[],
            _ => &["--effort", "--reasoning-effort"],
        };
        let own = |key: &str| self.program == "codex" && args.iter().any(|a| a.trim_start_matches("--config=").starts_with(&format!("{key}=")));
        let own_model = has(args, model_flags) || own("model");
        let model = choice.model.as_deref().filter(|_| !own_model);
        let effort = choice
            .effort
            .as_deref()
            .filter(|e| self.takes_effort(e) && !has(args, effort_flags) && !own("model_reasoning_effort"))
            .filter(|_| place == Place::Ask || self.effort_in_panel)
            .filter(|_| !self.effort_needs_model || model.is_some() || (own_model && self.program != "opencode"));
        let word = |part: Part, text: &str| vec![(part, text.to_owned())];
        let mut flags = Vec::new();
        if let Some(model) = model {
            match (self.program, place) {
                // Its screen has no such flag: `launch` sets its environment.
                ("opencode", Place::Panel) => {}
                ("opencode", Place::Ask) => {
                    let mut both = word(Part::Model, model);
                    if let Some(effort) = effort
                        && !model.contains('#')
                    {
                        both.push((Part::Effort, format!("#{effort}")));
                    }
                    flags.extend([word(Part::Model, "-m"), both]);
                }
                ("codex" | "gemini" | "droid", _) => flags.extend([word(Part::Model, "-m"), word(Part::Model, model)]),
                _ => flags.extend([word(Part::Model, "--model"), word(Part::Model, model)]),
            }
        }
        if let Some(effort) = effort {
            match self.program {
                "opencode" => {}
                "codex" => flags.extend([word(Part::Effort, "-c"), word(Part::Effort, &format!("model_reasoning_effort={effort}"))]),
                "pi" => flags.extend([word(Part::Effort, "--thinking"), word(Part::Effort, effort)]),
                "droid" => flags.extend([word(Part::Effort, "-r"), word(Part::Effort, effort)]),
                _ => flags.extend([word(Part::Effort, "--effort"), word(Part::Effort, effort)]),
            }
        }
        flags
    }

    /// The models to offer before (or without) asking it.
    pub fn known_models(&self) -> Vec<String> {
        strings(self.models)
    }

    /// Asks `command`'s program which models it has. It reads the program's
    /// own list and sends no prompt; nothing comes back when it takes too
    /// long or has no list. Blocks: call it off the UI thread.
    pub fn list_models(&self, command: &[String]) -> Vec<String> {
        const PATIENCE: std::time::Duration = std::time::Duration::from_secs(15);
        let (Some(program), false) = (command.first(), self.lists.is_empty()) else { return Vec::new() };
        let Some(program) = crate::platform::which(program) else { return Vec::new() };
        let child = crate::platform::command(program)
            .args(self.lists)
            .env("NO_COLOR", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else { return Vec::new() };
        let Some(mut stdout) = child.stdout.take() else { return Vec::new() };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = std::io::Read::read_to_string(&mut stdout, &mut text);
            let _ = tx.send(text);
        });
        let text = rx.recv_timeout(PATIENCE).unwrap_or_default();
        let _ = child.kill();
        let _ = child.wait();
        self.models_in(&text)
    }

    /// The models in what its list printed.
    fn models_in(&self, text: &str) -> Vec<String> {
        match self.program {
            "codex" => {
                let Ok(value) = serde_json::from_str::<Value>(text) else { return Vec::new() };
                let models = value.get("models").and_then(Value::as_array).cloned().unwrap_or_default();
                models
                    .iter()
                    .filter(|m| m.get("visibility").and_then(Value::as_str) != Some("hide"))
                    .filter_map(|m| m.get("slug").and_then(Value::as_str).map(str::to_owned))
                    .collect()
            }
            // A table: provider, model, and what it can do.
            "pi" => text
                .lines()
                .skip_while(|l| !l.starts_with("provider"))
                .skip(1)
                .filter_map(|l| l.split_whitespace().nth(1))
                .map(str::to_owned)
                .collect(),
            _ => text.lines().map(str::trim).filter(|l| l.contains('/') && !l.contains(char::is_whitespace)).map(str::to_owned).collect(),
        }
    }
}

/// `command` started for `place` with `choice` in it. A command the app does
/// not know stays as it is.
pub fn launch(command: &[String], choice: &Choice, place: Place) -> Launch {
    let cli = Cli::of(command);
    let mut made = Launch::default();
    let args = command.get(1..).unwrap_or_default();
    let opencode_model = choice.model.as_deref().filter(|_| place == Place::Panel && cli.is_some_and(|c| c.program == "opencode"));
    if let Some(model) = opencode_model {
        const VARIABLE: &str = "OPENCODE_CONFIG_CONTENT";
        let effort = choice.effort.as_deref().filter(|_| !model.contains('#')).map(|e| format!("#{e}")).unwrap_or_default();
        let config = opencode_config(&format!("{model}{effort}"), std::env::var(VARIABLE).ok().as_deref());
        made.env.push((VARIABLE.to_owned(), config));
        made.shown.push((Part::Model, format!("{VARIABLE}='{{\"model\":\"{model}")));
        if !effort.is_empty() {
            made.shown.push((Part::Effort, effort));
        }
        made.shown.push((Part::Model, "\"}'".to_owned()));
    }
    let add = |made: &mut Launch, pieces: Vec<(Part, String)>| {
        made.command.push(pieces.iter().map(|(_, text)| text.as_str()).collect());
        for (i, (part, text)) in pieces.into_iter().enumerate() {
            let space = if i == 0 && !made.shown.is_empty() { " " } else { "" };
            let text = if part == Part::Command { quoted(&text) } else { text };
            match made.shown.last_mut() {
                Some((last, shown)) if *last == part => {
                    shown.push_str(space);
                    shown.push_str(&text);
                }
                _ => {
                    if !space.is_empty()
                        && let Some((_, shown)) = made.shown.last_mut()
                    {
                        shown.push(' ');
                    }
                    made.shown.push((part, text));
                }
            }
        }
    };
    let word = |text: &String| vec![(Part::Command, text.clone())];
    // After the subcommand, whose flags they are, and before anything that
    // takes the rest as the prompt.
    let after = match args.first().map(String::as_str) {
        Some("exec" | "e" | "run") if cli.is_some() => 2,
        _ => 1,
    };
    for part in command.iter().take(after) {
        add(&mut made, word(part));
    }
    // Its background service reads the variable only as it starts, and would
    // then keep it for every other screen: this one gets a server of its own.
    if opencode_model.is_some() && !has(args, &["--standalone", "--server"]) {
        add(&mut made, word(&"--standalone".to_owned()));
    }
    for pieces in cli.map(|c| c.flags(args, choice, place)).unwrap_or_default() {
        add(&mut made, pieces);
    }
    for part in command.iter().skip(after) {
        add(&mut made, word(part));
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(model: &str, effort: &str) -> Choice {
        let some = |s: &str| (!s.is_empty()).then(|| s.to_owned());
        Choice { model: some(model), effort: some(effort) }
    }

    fn known(name: &str) -> &'static Cli {
        KNOWN.iter().find(|c| c.name == name).unwrap()
    }

    fn line(name: &str, model: &str, effort: &str, place: Place) -> String {
        let cli = known(name);
        let command = if place == Place::Ask { cli.ask_command() } else { cli.panel_command() };
        launch(&command, &choice(model, effort), place).command.join(" ")
    }

    #[test]
    fn each_agent_gets_the_choice_in_its_own_words() {
        use Place::{Ask, Panel};
        for (name, model, effort, place, want) in [
            ("Claude Code", "opus", "high", Panel, "claude --model opus --effort high"),
            ("Claude Code", "haiku", "low", Ask, "claude --model haiku --effort low -p"),
            ("Claude Code", "", "", Ask, "claude -p"),
            ("Codex", "gpt-6-sol", "high", Panel, "codex -m gpt-6-sol -c model_reasoning_effort=high"),
            ("Codex", "", "low", Ask, "codex exec -c model_reasoning_effort=low --skip-git-repo-check --color never"),
            ("opencode", "a/b", "max", Ask, "opencode run -m a/b#max {prompt}"),
            ("opencode", "", "max", Ask, "opencode run {prompt}"),
            ("opencode", "a/b#low", "max", Ask, "opencode run -m a/b#low {prompt}"),
            ("pi", "gpt-6.2-sol", "off", Panel, "pi --model gpt-6.2-sol --thinking off"),
            ("pi", "", "high", Ask, "pi --thinking high -p --tools read,grep,find,ls"),
            ("Gemini CLI", "pro", "high", Ask, "gemini -m pro"),
            ("GitHub Copilot", "gpt-6-astra", "high", Ask, "copilot --model gpt-6-astra --effort high -s --prompt={prompt}"),
            ("Cursor", "gpt-6", "high", Panel, "cursor-agent --model gpt-6"),
            ("Amp", "", "high", Ask, "amp -x"),
            ("Amp", "openai/gpt-6-astra", "high", Ask, "amp --model openai/gpt-6-astra --effort high -x"),
            ("Droid", "opus", "high", Panel, "droid -m opus"),
            ("Droid", "opus", "high", Ask, "droid exec -m opus -r high"),
        ] {
            assert_eq!(line(name, model, effort, place), want, "{name} {place:?}");
        }
    }

    #[test]
    fn opencodes_screen_gets_its_model_from_the_environment() {
        let made = launch(&strings(&["opencode"]), &choice("a/b", "high"), Place::Panel);
        assert_eq!(made.command, ["opencode", "--standalone"], "the background service would not read it");
        assert_eq!(made.env.len(), 1);
        assert_eq!(made.env[0].0, "OPENCODE_CONFIG_CONTENT");
        assert_eq!(serde_json::from_str::<Value>(&made.env[0].1).unwrap()["model"], "a/b#high");
        let shown: String = made.shown.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(shown, r#"OPENCODE_CONFIG_CONTENT='{"model":"a/b#high"}' opencode --standalone"#);
        assert_eq!(made.shown[1], (Part::Effort, "#high".to_owned()));
        let plain = launch(&strings(&["opencode"]), &choice("", "high"), Place::Panel);
        assert_eq!((plain.command, plain.env), (strings(&["opencode"]), Vec::new()));
        let kept: Value = serde_json::from_str(&opencode_config("a/b", Some(r#"{"theme":"x","model":"c/d"}"#))).unwrap();
        assert_eq!(kept, serde_json::json!({ "theme": "x", "model": "a/b" }));
    }

    #[test]
    fn the_shown_line_marks_what_came_from_the_choice() {
        let made = launch(&strings(&["opencode", "run", "{prompt}"]), &choice("a/b", "max"), Place::Ask);
        assert_eq!(
            made.shown,
            [
                (Part::Command, "opencode run ".to_owned()),
                (Part::Model, "-m a/b".to_owned()),
                (Part::Effort, "#max ".to_owned()),
                (Part::Command, "{prompt}".to_owned()),
            ]
        );
        let custom = launch(&strings(&["sh", "-c", "cat"]), &choice("x", "high"), Place::Ask);
        assert_eq!(custom.shown, [(Part::Command, "sh -c cat".to_owned())]);
        assert_eq!(custom.command, ["sh", "-c", "cat"]);
    }

    #[test]
    fn a_command_of_the_users_own_keeps_its_flags() {
        let made = launch(&strings(&["/opt/bin/codex", "-m", "mine", "--full-auto"]), &choice("gpt-6-sol", "high"), Place::Panel);
        assert_eq!(made.command, ["/opt/bin/codex", "-c", "model_reasoning_effort=high", "-m", "mine", "--full-auto"]);
        let made = launch(&strings(&["codex", "-c", "model_reasoning_effort=low"]), &choice("", "high"), Place::Panel);
        assert_eq!(made.command, ["codex", "-c", "model_reasoning_effort=low"]);
        let made = launch(&strings(&["claude", "--model=opus", "-p"]), &choice("haiku", ""), Place::Ask);
        assert_eq!(made.command, ["claude", "--model=opus", "-p"]);
    }

    #[test]
    fn an_effort_it_does_not_have_is_left_out() {
        assert_eq!(line("Codex", "", "hgih", Place::Panel), "codex");
        assert_eq!(
            known("Codex").no_such_effort("hgih"),
            "Codex has no effort called “hgih”. Use low, medium, high, xhigh, max or ultra"
        );
        assert!(known("opencode").takes_effort("thinking-fast"), "a model's own variants");
        assert!(!known("Gemini CLI").takes_effort("high"));
    }

    #[test]
    fn programs_are_known_by_their_file_name() {
        for program in ["claude", "/usr/bin/claude", "claude.cmd", "Claude.EXE"] {
            assert_eq!(Cli::of(&strings(&[program])).map(|c| c.name), Some("Claude Code"), "{program}");
        }
        assert_eq!(Cli::of(&strings(&["sh", "claude"])), None);
        assert_eq!(Cli::of(&[]), None);
    }

    #[test]
    fn model_lists_are_read() {
        let codex = r#"{ "models": [ { "slug": "gpt-6-sol", "visibility": "list" }, { "slug": "old", "visibility": "hide" } ] }"#;
        assert_eq!(known("Codex").models_in(codex), ["gpt-6-sol"]);
        assert_eq!(known("opencode").models_in("a/b\nnot a model\nc/d\n"), ["a/b", "c/d"]);
        let pi = "note\nprovider  model  context\ndeepseek  v4-pro  1M\nopenai  gpt-6  272K\n";
        assert_eq!(known("pi").models_in(pi), ["v4-pro", "gpt-6"]);
        assert!(known("Codex").models_in("oops").is_empty());
    }
}
