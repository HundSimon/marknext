//! Where the app keeps its files: the config folder (`settings.json`,
//! `keymap.json`) and the recent files list in nsh's data folder.

use std::path::{Path, PathBuf};

use nsh_core::platform::Appearance;
use serde_json::{Map, Value};

/// `$XDG_CONFIG_HOME/marknext`, else `~/.config/marknext`, or
/// `%APPDATA%\marknext` on Windows.
pub fn config_dir() -> Option<PathBuf> {
    crate::platform::config_base().map(|base| base.join("marknext"))
}

pub const SETTINGS_FILE: &str = "settings.json";
pub const KEYMAP_FILE: &str = "keymap.json";

/// `settings.json` from the config folder `dir`: `None` when there is
/// none, and what was wrong with it.
pub fn load_settings(dir: Option<&Path>) -> (Option<Value>, Option<String>) {
    let Some(path) = dir.map(|d| d.join(SETTINGS_FILE)) else { return (None, None) };
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(value) => (Some(value), None),
            Err(e) => (None, Some(format!("settings.json: {e}"))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (None, None),
        Err(e) => (None, Some(format!("{}: {e}", path.display()))),
    }
}

/// Sets `key` (a path into nested objects, such as `["ai", "use"]`) in
/// the settings file `file` to `value`, or takes it out when `value` is
/// `None`; an object left empty by that goes too. Everything else in the
/// file stays. A missing file is made. A file that is not a JSON object
/// is left alone and the error says why.
pub fn write_setting(file: &Path, key: &[&str], value: Option<Value>) -> Result<(), String> {
    change(file, |root| set_in(root, key, value).map_err(|at| format!("\"{at}\" is not an object")))
}

/// Sets `key` of the entry called `name` in the settings file's `agents`
/// list, or takes it out, as [`write_setting`] does for the rest. An entry is
/// made when there is none, and goes when only its name is left.
pub fn write_agent(file: &Path, name: &str, key: &str, value: Option<Value>) -> Result<(), String> {
    let named = |entry: &Value| entry.get("name").and_then(Value::as_str) == Some(name);
    change(file, |root| {
        if value.is_none() && !root.contains_key("agents") {
            return Ok(());
        }
        let list = root.entry("agents").or_insert_with(|| Value::Array(Vec::new()));
        let Value::Array(list) = list else { return Err("\"agents\" is not a list".to_owned()) };
        for entry in list.iter_mut().filter(|e| named(e)) {
            if let Value::Object(entry) = entry {
                entry.remove(key);
            }
        }
        if let Some(value) = value {
            match list.iter_mut().rev().find(|e| named(e)) {
                Some(Value::Object(entry)) => {
                    entry.insert(key.to_owned(), value);
                }
                _ => list.push(serde_json::json!({ "name": name, key: value })),
            }
        }
        list.retain(|e| !(named(e) && e.as_object().is_some_and(|e| e.len() == 1)));
        if list.is_empty() {
            root.remove("agents");
        }
        Ok(())
    })
}

/// Reads the settings file, changes its object and writes it back; an error
/// of `change` leaves it as it was.
fn change(file: &Path, change: impl FnOnce(&mut Map<String, Value>) -> Result<(), String>) -> Result<(), String> {
    let name = file.file_name().map_or_else(|| file.display().to_string(), |n| n.to_string_lossy().into_owned());
    let mut root = match std::fs::read_to_string(file) {
        Ok(text) if text.trim().is_empty() => Map::new(),
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(map)) => map,
            Ok(_) => return Err(format!("{name} is not a JSON object, so it was left as it is")),
            Err(e) => return Err(format!("{name} has a mistake ({e}); fix it to save settings")),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    change(&mut root).map_err(|why| format!("{name}: {why}, so it was left as it is"))?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut text = serde_json::to_string_pretty(&Value::Object(root)).expect("a JSON value prints");
    text.push('\n');
    crate::doc::disk::write_atomic(file, text.as_bytes()).map_err(|e| format!("{}: {e}", file.display()))
}

/// Sets or takes out `key` under `map`; `Err` names a key on the way that
/// holds something other than an object.
fn set_in(map: &mut Map<String, Value>, key: &[&str], value: Option<Value>) -> Result<(), String> {
    let Some((first, rest)) = key.split_first() else { return Ok(()) };
    if rest.is_empty() {
        match value {
            Some(value) => map.insert((*first).to_owned(), value),
            None => map.remove(*first),
        };
        return Ok(());
    }
    if value.is_none() && !map.contains_key(*first) {
        return Ok(());
    }
    let inner = map.entry((*first).to_owned()).or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(inner) = inner else { return Err((*first).to_owned()) };
    set_in(inner, rest, value)?;
    if inner.is_empty() {
        map.remove(*first);
    }
    Ok(())
}

/// The `appearance` setting: `"system"` (or none), `"light"` or `"dark"`,
/// and what was wrong with it.
pub fn appearance(settings: Option<&Value>) -> (Appearance, Option<String>) {
    match settings.and_then(|s| s.get("appearance")) {
        None => (Appearance::System, None),
        Some(value) => match value.as_str().and_then(appearance_named) {
            Some(appearance) => (appearance, None),
            None => (Appearance::System, Some(format!("settings.json: \"appearance\" should be \"system\", \"light\" or \"dark\", not {value}"))),
        },
    }
}

fn appearance_named(name: &str) -> Option<Appearance> {
    match name {
        "system" => Some(Appearance::System),
        "light" => Some(Appearance::Light),
        "dark" => Some(Appearance::Dark),
        _ => None,
    }
}

/// How `appearance` is written in `settings.json`.
pub fn appearance_name(appearance: Appearance) -> &'static str {
    match appearance {
        Appearance::System => "system",
        Appearance::Light => "light",
        Appearance::Dark => "dark",
    }
}

/// The `shortcut_hints` setting: whether keycap hints and shortcut tooltips
/// show in the UI (`true` when absent), and what was wrong with it.
pub fn shortcut_hints(settings: Option<&Value>) -> (bool, Option<String>) {
    match settings.and_then(|s| s.get("shortcut_hints")) {
        None => (true, None),
        Some(value) => match value.as_bool() {
            Some(show) => (show, None),
            None => (true, Some(format!("settings.json: \"shortcut_hints\" should be true or false, not {value}"))),
        },
    }
}

const RECENT_LIMIT: usize = 20;

/// Recently opened files, newest first, kept in `file`.
pub struct Recent {
    file: Option<PathBuf>,
    pub paths: Vec<PathBuf>,
}

impl Recent {
    pub fn load(file: Option<PathBuf>) -> Recent {
        let paths = file
            .as_deref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|v| v.as_array().cloned())
            .map(|list| list.iter().filter_map(Value::as_str).map(PathBuf::from).collect())
            .unwrap_or_default();
        Recent { file, paths }
    }

    /// Puts `path` first and writes the list.
    pub fn add(&mut self, path: &Path) {
        let path = crate::platform::canonical(path);
        self.paths.retain(|p| p != &path);
        self.paths.insert(0, path);
        self.paths.truncate(RECENT_LIMIT);
        let Some(file) = &self.file else { return };
        let list: Vec<Value> = self.paths.iter().map(|p| Value::from(p.to_string_lossy().into_owned())).collect();
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = crate::doc::disk::write_atomic_fast(file, Value::Array(list).to_string().as_bytes()) {
            log::warn!("{}: {e}", file.display());
        }
    }
}

/// The text of the untitled document, kept on disk as it is typed so
/// closing the window or a crash loses nothing. It comes back the next
/// time the app starts without a file.
#[derive(Clone)]
pub struct Draft {
    file: Option<PathBuf>,
}

impl Draft {
    pub fn new(file: Option<PathBuf>) -> Draft {
        Draft { file }
    }

    /// The kept text, if there is any.
    pub fn load(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.file.as_ref()?).ok()?;
        (!text.trim().is_empty()).then_some(text)
    }

    /// Keeps `text`; empty text removes the draft.
    pub fn save(&self, text: &str) {
        let Some(file) = &self.file else { return };
        if text.trim().is_empty() {
            self.clear();
            return;
        }
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = crate::doc::disk::write_atomic(file, text.as_bytes()) {
            log::warn!("{}: {e}", file.display());
        }
    }

    /// Forgets the draft (the document got a file).
    pub fn clear(&self) {
        if let Some(file) = &self.file {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// What the window showed when it was last used: the workspace, the
/// file, where the cursor was, and the sidebar. It comes back when the app
/// starts without a file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    pub workspace: Option<PathBuf>,
    pub file: Option<PathBuf>,
    pub cursor: Option<usize>,
    /// "files" or "outline"; `None` when it was hidden.
    pub sidebar: Option<String>,
    /// The text column's width in points, when it was changed.
    pub column_width: Option<u32>,
    /// The agent panel's text size in points, when it was changed.
    pub agent_text_size: Option<u32>,
}

impl Session {
    pub fn load(file: &Path) -> Session {
        let Some(value) = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else {
            return Session::default();
        };
        let path = |key: &str| value.get(key).and_then(Value::as_str).map(PathBuf::from);
        Session {
            workspace: path("workspace"),
            file: path("file"),
            cursor: value.get("cursor").and_then(Value::as_u64).map(|c| c as usize),
            sidebar: value.get("sidebar").and_then(Value::as_str).map(str::to_owned),
            column_width: value.get("column_width").and_then(Value::as_u64).map(|w| w as u32),
            agent_text_size: value.get("agent_text_size").and_then(Value::as_u64).map(|s| s as u32),
        }
    }

    pub fn to_json(&self) -> String {
        let path = |p: &Option<PathBuf>| p.as_ref().map(|p| Value::from(p.to_string_lossy().into_owned()));
        serde_json::json!({
            "workspace": path(&self.workspace),
            "file": path(&self.file),
            "cursor": self.cursor,
            "sidebar": self.sidebar,
            "column_width": self.column_width,
            "agent_text_size": self.agent_text_size,
        })
        .to_string()
    }

    pub fn save(&self, file: &Path) {
        Session::save_json(file, &self.to_json());
    }

    /// Writes a pre-serialized session JSON payload atomically without `fsync`.
    pub fn save_json(file: &Path, json: &str) {
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = crate::doc::disk::write_atomic_fast(file, json.as_bytes()) {
            log::warn!("{}: {e}", file.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_files_come_back_newest_first_without_repeats() {
        let dir = std::env::temp_dir().join(format!("marknext-recent-{}", std::process::id()));
        let file = dir.join("recent.json");
        let mut recent = Recent::load(Some(file.clone()));
        assert!(recent.paths.is_empty());
        recent.add(Path::new("/tmp/a.md"));
        recent.add(Path::new("/tmp/b.md"));
        recent.add(Path::new("/tmp/a.md"));
        let again = Recent::load(Some(file));
        assert_eq!(again.paths, vec![PathBuf::from("/tmp/a.md"), PathBuf::from("/tmp/b.md")]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_session_comes_back_as_saved() {
        let file = std::env::temp_dir().join(format!("marknext-session-{}/session.json", std::process::id()));
        assert_eq!(Session::load(&file), Session::default());
        let session = Session {
            workspace: Some(PathBuf::from("/w")),
            file: Some(PathBuf::from("/w/a.md")),
            cursor: Some(12),
            sidebar: Some("outline".into()),
            column_width: Some(1040),
            agent_text_size: Some(16),
        };
        session.save(&file);
        assert_eq!(Session::load(&file), session);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_setting_is_written_and_the_rest_of_the_file_stays() {
        let dir = std::env::temp_dir().join(format!("marknext-write-setting-{}", std::process::id()));
        let file = dir.join("settings.json");
        write_setting(&file, &["appearance"], Some("dark".into())).unwrap();
        let read = || serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(read(), serde_json::json!({ "appearance": "dark" }));

        std::fs::write(&file, r#"{ "agents": [ { "name": "aider", "command": ["aider"] } ], "ai": { "runners": [] } }"#).unwrap();
        write_setting(&file, &["ai", "use"], Some("Codex".into())).unwrap();
        write_setting(&file, &["appearance"], Some("light".into())).unwrap();
        let value = read();
        assert_eq!(value["ai"], serde_json::json!({ "runners": [], "use": "Codex" }));
        assert_eq!(value["agents"][0]["name"], "aider");
        assert_eq!(appearance(Some(&value)), (Appearance::Light, None));

        write_setting(&file, &["ai", "use"], None).unwrap();
        assert_eq!(read()["ai"], serde_json::json!({ "runners": [] }));
        std::fs::write(&file, r#"{ "ai": { "use": "x" } }"#).unwrap();
        write_setting(&file, &["ai", "use"], None).unwrap();
        assert_eq!(read(), serde_json::json!({}));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_agents_choice_is_written_beside_the_rest_of_its_entry() {
        let dir = std::env::temp_dir().join(format!("marknext-write-agent-{}", std::process::id()));
        let file = dir.join("settings.json");
        let read = || serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap();
        write_agent(&file, "pi", "model", Some("gpt-6".into())).unwrap();
        write_agent(&file, "pi", "effort", Some("high".into())).unwrap();
        assert_eq!(read(), serde_json::json!({ "agents": [ { "name": "pi", "model": "gpt-6", "effort": "high" } ] }));
        write_agent(&file, "pi", "model", None).unwrap();
        write_agent(&file, "pi", "effort", None).unwrap();
        assert_eq!(read(), serde_json::json!({}), "nothing is left behind");

        let mine = serde_json::json!({ "name": "Codex", "command": ["codex", "--full-auto"] });
        std::fs::write(&file, serde_json::json!({ "agents": [mine] }).to_string()).unwrap();
        write_agent(&file, "Codex", "effort", Some("low".into())).unwrap();
        assert_eq!(read()["agents"][0], serde_json::json!({ "name": "Codex", "command": ["codex", "--full-auto"], "effort": "low" }));
        write_agent(&file, "Codex", "effort", None).unwrap();
        assert_eq!(read()["agents"], serde_json::json!([mine]));

        std::fs::write(&file, r#"{ "agents": "codex" }"#).unwrap();
        assert!(write_agent(&file, "Codex", "effort", Some("low".into())).unwrap_err().contains("not a list"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{ "agents": "codex" }"#);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_broken_settings_file_is_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("marknext-broken-setting-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(&file, "{ \"ai\": ").unwrap();
        assert!(write_setting(&file, &["appearance"], Some("dark".into())).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ \"ai\": ");
        std::fs::write(&file, r#"{ "ai": "claude" }"#).unwrap();
        assert!(write_setting(&file, &["ai", "use"], Some("Codex".into())).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn appearance_reads_its_three_names() {
        assert_eq!(appearance(None).0, Appearance::System);
        let dark = serde_json::json!({ "appearance": "dark" });
        assert_eq!(appearance(Some(&dark)), (Appearance::Dark, None));
        let odd = serde_json::json!({ "appearance": "sepia" });
        assert_eq!(appearance(Some(&odd)).0, Appearance::System);
        assert!(appearance(Some(&odd)).1.is_some());
    }

    #[test]
    fn shortcut_hints_defaults_true_and_validates_booleans() {
        assert_eq!(shortcut_hints(None), (true, None));
        let off = serde_json::json!({ "shortcut_hints": false });
        assert_eq!(shortcut_hints(Some(&off)), (false, None));
        let on = serde_json::json!({ "shortcut_hints": true });
        assert_eq!(shortcut_hints(Some(&on)), (true, None));
        let bad = serde_json::json!({ "shortcut_hints": "no" });
        assert_eq!(shortcut_hints(Some(&bad)).0, true);
        assert!(shortcut_hints(Some(&bad)).1.is_some());
    }

    #[test]
    fn a_draft_comes_back_until_cleared() {
        let dir = std::env::temp_dir().join(format!("marknext-draft-{}", std::process::id()));
        let draft = Draft::new(Some(dir.join("drafts/untitled.md")));
        assert_eq!(draft.load(), None);
        draft.save("# Notes\n");
        assert_eq!(Draft::new(Some(dir.join("drafts/untitled.md"))).load().as_deref(), Some("# Notes\n"));
        draft.save("  \n");
        assert_eq!(draft.load(), None);
        draft.save("again");
        draft.clear();
        assert_eq!(draft.load(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
