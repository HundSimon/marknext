//! Asking the AI about part of the document: a CLI run once, whose reply
//! goes in place of that part or after it.
//!
//! A runner is a command that reads a prompt and prints Markdown. Where an
//! argument holds `{prompt}` the prompt goes there; otherwise it is written
//! to the program's standard input. The defaults are the agents of
//! [`cli::KNOWN`] (`claude -p`, `codex exec`, …); the first one installed is
//! used. `settings.json` can add runners, pick one, give it a `model` and an
//! `effort` (else it has the ones its agent has in the panel), and add
//! actions: requests kept under a name, in the command palette:
//!
//! ```json
//! { "ai": {
//!     "use": "llm",
//!     "runners": [ { "name": "llm", "command": ["llm", "-m", "gpt-4o"] } ],
//!     "actions": [ { "name": "Make Formal", "instruction": "Rewrite the text in a formal tone.", "mode": "replace" } ]
//! } }
//! ```
//!
//! The app holds no keys and calls no service itself.

use std::{
    cell::{Cell, RefCell},
    io::{Read, Write},
    path::PathBuf,
    process::Stdio,
    rc::Rc,
    time::Duration,
};

#[cfg(target_arch = "wasm32")]
use crate::platform::blocking;
use nsh_core::{element::Spawned, prelude::*};
use serde_json::Value;

use super::{
    cli::{self, Choice, Cli, Launch, Place},
    profiles::read_choice,
};
use crate::term::pty;

/// Where a reply goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// In place of the blocks it was given.
    Replace,
    /// After them.
    Below,
}

/// A request of the user's own; the palette lists it as "AI: …".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub name: String,
    pub instruction: String,
    pub mode: Mode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runner {
    pub name: String,
    pub command: Vec<String>,
}

pub fn default_runners() -> Vec<Runner> {
    cli::KNOWN.iter().map(|c| Runner { name: c.name.to_owned(), command: c.ask_command() }).collect()
}

/// What `settings.json` says about AI actions.
#[derive(Debug, Clone)]
pub struct Config {
    pub actions: Vec<Action>,
    pub runners: Vec<Runner>,
    /// The runner's name from `use`.
    pub chosen: Option<String>,
    /// The model and effort for asking, over the agent's own.
    pub choice: Choice,
}

/// The defaults with `settings`' `ai` over them. Problems are returned and
/// skipped.
pub fn load(settings: Option<&Value>) -> (Config, Vec<String>) {
    let mut config = Config { actions: Vec::new(), runners: default_runners(), chosen: None, choice: Choice::default() };
    let mut problems = Vec::new();
    let Some(ai) = settings.and_then(|s| s.get("ai")) else { return (config, problems) };
    config.chosen = ai.get("use").and_then(Value::as_str).map(str::to_owned);
    let strings = |v: &Value| -> Option<Vec<String>> {
        let list: Vec<String> = v.as_array()?.iter().filter_map(Value::as_str).map(str::to_owned).collect();
        (!list.is_empty()).then_some(list)
    };
    for (i, entry) in ai.get("runners").and_then(Value::as_array).into_iter().flatten().enumerate() {
        match (entry.get("name").and_then(Value::as_str), entry.get("command").and_then(strings)) {
            (Some(name), Some(command)) => {
                let new = Runner { name: name.to_owned(), command };
                match config.runners.iter_mut().find(|r| r.name == new.name) {
                    Some(old) => *old = new,
                    None => config.runners.push(new),
                }
            }
            _ => problems.push(format!("settings.json: ai runner {i} needs \"name\" and a non-empty \"command\" list")),
        }
    }
    for (i, entry) in ai.get("actions").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let mode = match entry.get("mode").and_then(Value::as_str) {
            None | Some("replace") => Some(Mode::Replace),
            Some("below") => Some(Mode::Below),
            Some(_) => None,
        };
        match (entry.get("name").and_then(Value::as_str), entry.get("instruction").and_then(Value::as_str), mode) {
            (Some(name), Some(instruction), Some(mode)) => {
                let new = Action { name: name.to_owned(), instruction: instruction.to_owned(), mode };
                match config.actions.iter_mut().find(|a| a.name == new.name) {
                    Some(old) => *old = new,
                    None => config.actions.push(new),
                }
            }
            _ => problems.push(format!(
                "settings.json: ai action {i} needs \"name\", \"instruction\" and a \"mode\" of \"replace\" or \"below\""
            )),
        }
    }
    if let Some(chosen) = &config.chosen
        && !config.runners.iter().any(|r| &r.name == chosen)
    {
        problems.push(format!("settings.json: ai \"use\" names no runner: {chosen}"));
    } else if let Some(runner) = config.runner().cloned() {
        let (choice, wrong) = read_choice(ai, Cli::of(&runner.command), &runner.name);
        config.choice = choice;
        problems.extend(wrong);
    }
    (config, problems)
}

impl Runner {
    pub fn available(&self) -> bool {
        crate::platform::which(&self.command[0]).is_some()
    }

    /// Its command with `choice` in it.
    pub fn launch(&self, choice: &Choice) -> Launch {
        cli::launch(&self.command, choice, Place::Ask)
    }
}

impl Config {
    /// The runner to use: the one `use` names, else the first installed.
    pub fn runner(&self) -> Option<&Runner> {
        match &self.chosen {
            Some(name) => self.runners.iter().find(|r| &r.name == name),
            None => self.runners.iter().find(|r| r.available()),
        }
    }
}

/// The prompt for `instruction` on `text`, lines `start..=end` of `file`.
/// With no text the reply goes on an empty line after line `end`.
pub fn prompt(instruction: &str, mode: Mode, text: &str, file: Option<(&str, usize, usize)>) -> String {
    const ONLY: &str = "no introduction, no explanation, no code fence around it. Do not change any files.";
    if text.trim().is_empty() {
        let place = match file {
            Some((file, _, 0)) => format!("It goes at the start of {file}."),
            Some((file, _, end)) => format!("It goes on an empty line after line {end} of {file}."),
            None => "It goes in an unsaved Markdown document.".to_owned(),
        };
        return format!("{instruction}\n\nReply with only the new Markdown: {ONLY}\n\n{place}\n");
    }
    let reply = match mode {
        Mode::Replace => "Reply with only the Markdown that replaces the text",
        Mode::Below => "Reply with only the new Markdown that goes after the text",
    };
    let place = match file {
        Some((file, start, end)) => format!("The text is lines {start}-{end} of {file}."),
        None => "The text is part of an unsaved Markdown document.".to_owned(),
    };
    format!(
        "{instruction}\n\n{reply}: {ONLY}\n\n{place}\n\n<text>\n{text}\n</text>\n"
    )
}

/// The reply as Markdown to put in the document: a fence around the whole
/// reply, which models add despite being asked not to, is taken off.
pub fn clean_reply(reply: &str) -> String {
    let trimmed = reply.trim();
    if let Some(rest) = trimmed.strip_prefix("```")
        && let Some((first, body)) = rest.split_once('\n')
        && matches!(first.trim(), "" | "markdown" | "md")
        && let Some(body) = body.strip_suffix("```")
        && !body.contains("\n```")
    {
        return body.trim_end().to_owned();
    }
    trimmed.to_owned()
}

/// Where a run is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunState {
    Running,
    Done,
    /// It failed: why, with the end of what it wrote to stderr.
    Failed(String),
}

/// One run of a runner. Clones share it.
#[derive(Clone)]
pub struct Run {
    pub output: Signal<String>,
    pub state: Signal<RunState>,
    pid: Rc<Cell<Option<u32>>>,
    stopped: Rc<Cell<bool>>,
}

/// The program's arguments with the prompt in place, and whether it goes
/// to standard input instead.
fn arguments(command: &[String], prompt: &str) -> (Vec<String>, bool) {
    let placed = command.iter().any(|a| a.contains("{prompt}"));
    let args = command[1..].iter().map(|a| a.replace("{prompt}", prompt)).collect();
    (args, !placed)
}

/// Reads `reader` to its end on the blocking pool, a chunk at a time.
async fn pump(reader: impl Read + Send + 'static, output: &impl Fn(&[u8])) {
    let mut held = Some((reader, vec![0u8; 16 * 1024]));
    while let Some((mut r, mut b)) = held.take() {
        let Ok((r, b, read)) = blocking(move || {
            let read = r.read(&mut b);
            (r, b, read)
        })
        .await
        else {
            return;
        };
        match read {
            Ok(0) => return,
            Ok(n) => output(&b[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
        held = Some((r, b));
    }
}

impl Run {
    /// Starts `launch` on `prompt` in `cwd`. Call it under an owner that
    /// outlives the run.
    pub fn start(launch: &Launch, prompt: String, cwd: Option<PathBuf>) -> Run {
        let run = Run {
            output: signal(String::new()),
            state: signal(RunState::Running),
            pid: Rc::new(Cell::new(None)),
            stopped: Rc::new(Cell::new(false)),
        };
        let (args, to_stdin) = arguments(&launch.command, &prompt);
        // Found as the agent panel finds it (`claude.cmd` on Windows).
        let program = crate::platform::which(&launch.command[0]).map_or_else(|| launch.command[0].clone().into(), PathBuf::into_os_string);
        let mut command = crate::platform::command(program);
        command
            .args(args)
            .stdin(if to_stdin { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("NO_COLOR", "1")
            .env("MARKNEXT", "1")
            .envs(launch.env.iter().map(|(k, v)| (k, v)));
        // Its own group, so stopping it stops what it started.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => {
                run.state.set(RunState::Failed(format!("could not be started ({}): {e}", launch.command[0])));
                return run;
            }
        };
        run.pid.set(Some(child.id()));
        if let Some(mut stdin) = child.stdin.take() {
            spawn(async move {
                let _ = blocking(move || stdin.write_all(prompt.as_bytes())).await;
            });
        }
        let stderr_text = Rc::new(RefCell::new(Vec::<u8>::new()));
        if let Some(stderr) = child.stderr.take() {
            let held = stderr_text.clone();
            spawn(async move {
                pump(stderr, &|bytes| {
                    let mut held = held.borrow_mut();
                    held.extend_from_slice(bytes);
                    // The end is what explains a failure.
                    if held.len() > 8192 {
                        let cut = held.len() - 4096;
                        held.drain(..cut);
                    }
                })
                .await;
            });
        }
        let stdout = child.stdout.take();
        let this = run.clone();
        spawn(async move {
            const STREAM_COALESCE: Duration = Duration::from_millis(40);
            // Bytes cut inside a character wait for the rest.
            let partial = RefCell::new(Vec::new());
            let buffered = Rc::new(RefCell::new(String::new()));
            let flush_timer: Rc<RefCell<Option<Spawned<()>>>> = Rc::new(RefCell::new(None));
            let flushed_once = Cell::new(false);
            let flush = {
                let (buffered, this) = (buffered.clone(), this.clone());
                move || {
                    let pending = std::mem::take(&mut *buffered.borrow_mut());
                    if !pending.is_empty() && !this.stopped.get() {
                        this.output.update(|o| o.push_str(&pending));
                    }
                }
            };
            if let Some(stdout) = stdout {
                pump(stdout, &|bytes| {
                    let mut partial = partial.borrow_mut();
                    partial.extend_from_slice(bytes);
                    let valid = match std::str::from_utf8(&partial) {
                        Ok(_) => partial.len(),
                        Err(e) if e.error_len().is_none() => e.valid_up_to(),
                        Err(_) => partial.len(),
                    };
                    let text = String::from_utf8_lossy(&partial[..valid]).into_owned();
                    partial.drain(..valid);
                    if !this.stopped.get() && !text.is_empty() {
                        buffered.borrow_mut().push_str(&text);
                        if !flushed_once.replace(true) {
                            flush();
                        } else if flush_timer.borrow().is_none() {
                            let (flush, slot) = (flush.clone(), flush_timer.clone());
                            *flush_timer.borrow_mut() = Some(set_timeout(STREAM_COALESCE, move || {
                                *slot.borrow_mut() = None;
                                flush();
                            }));
                        }
                    }
                })
                .await;
            }
            if let Some(task) = flush_timer.borrow_mut().take() {
                task.cancel();
            }
            flush();
            let status = blocking(move || child.wait()).await;
            this.pid.set(None);
            if this.stopped.get() {
                return;
            }
            let state = match status {
                Ok(Ok(s)) if s.success() => RunState::Done,
                Ok(Ok(s)) => {
                    // Some programs say what went wrong where the reply goes.
                    let stderr = String::from_utf8_lossy(&stderr_text.borrow()).trim().to_owned();
                    let said = if stderr.is_empty() { this.output.get_untracked() } else { stderr };
                    let last = said.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_owned();
                    let code = s.code().map_or("a signal".to_owned(), |c| format!("code {c}"));
                    RunState::Failed(if last.is_empty() { format!("ended with {code}.") } else { format!("stopped: “{last}”") })
                }
                _ => RunState::Failed("could not be waited for.".to_owned()),
            };
            this.state.set(state);
        });
        run
    }

    /// Stops the program, if it still runs; its output stops here.
    pub fn stop(&self) {
        self.stopped.set(true);
        if let Some(pid) = self.pid.take() {
            pty::terminate_group(pid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_lose_a_fence_around_them_only() {
        assert_eq!(clean_reply("```markdown\n# Hi\n\ntext\n```\n"), "# Hi\n\ntext");
        assert_eq!(clean_reply("  plain **text**\n"), "plain **text**");
        let two = "```rust\nfn a() {}\n```\n\nand\n\n```\nb\n```";
        assert_eq!(clean_reply(two), two);
    }

    #[test]
    fn the_prompt_goes_in_an_argument_or_to_stdin() {
        let command = |c: &[&str]| c.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(arguments(&command(&["opencode", "run", "{prompt}"]), "P"), (vec!["run".to_owned(), "P".to_owned()], false));
        assert_eq!(arguments(&command(&["claude", "-p"]), "P"), (vec!["-p".to_owned()], true));
    }

    #[test]
    fn settings_add_actions_and_pick_a_runner() {
        let settings: Value = serde_json::from_str(
            r#"{ "ai": {
                "use": "fake",
                "runners": [ { "name": "fake", "command": ["sh", "-c", "cat"] } ],
                "actions": [ { "name": "Formal", "instruction": "Be formal.", "mode": "replace" }, { "name": "bad", "mode": "sideways" } ]
            } }"#,
        )
        .unwrap();
        let (config, problems) = load(Some(&settings));
        assert_eq!(problems.len(), 1);
        assert_eq!(config.runner().unwrap().command, ["sh", "-c", "cat"]);
        assert_eq!(config.actions.len(), 1, "there are no actions but the user's");
        assert_eq!(config.actions[0].name, "Formal");
    }

    #[test]
    fn asking_can_have_a_model_and_an_effort_of_its_own() {
        let ai = |ai: Value| load(Some(&serde_json::json!({ "ai": ai })));
        let (config, problems) = ai(serde_json::json!({ "use": "Codex", "model": "gpt-6-luna", "effort": "low" }));
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(config.choice, Choice { model: Some("gpt-6-luna".into()), effort: Some("low".into()) });
        assert_eq!(config.runner().unwrap().launch(&config.choice).command[..4], ["codex", "exec", "-m", "gpt-6-luna"]);
        let (config, problems) = ai(serde_json::json!({ "use": "Codex", "effort": "loud" }));
        assert_eq!(config.choice, Choice::default());
        assert!(problems[0].contains("Codex has no effort called “loud”"), "{problems:?}");
        let (config, problems) =
            ai(serde_json::json!({ "use": "mine", "model": "x", "runners": [ { "name": "mine", "command": ["cat"] } ] }));
        assert_eq!((config.choice, problems.len()), (Choice::default(), 1));
    }

    #[test]
    fn the_prompt_names_the_lines_and_wraps_the_text() {
        let p = prompt("Fix it.", Mode::Replace, "Some text.", Some(("note.md", 3, 4)));
        assert!(p.starts_with("Fix it.\n\nReply with only the Markdown that replaces the text"));
        assert!(p.contains("lines 3-4 of note.md"));
        assert!(p.ends_with("<text>\nSome text.\n</text>\n"));
        let p = prompt("Say hi.", Mode::Replace, "", Some(("note.md", 4, 4)));
        assert!(p.contains("empty line after line 4 of note.md") && !p.contains("<text>"), "{p}");
    }
}
