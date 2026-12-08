//! Where the app keeps its files: the config folder (`keymap.json`) and
//! the recent files list in nsh's data folder.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// `$XDG_CONFIG_HOME/marknext`, or `~/.config/marknext`.
pub fn config_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("marknext"))
}

pub fn keymap_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("keymap.json"))
}

/// `settings.json` from the config folder: `None` when there is none, and
/// what was wrong with it.
pub fn load_settings() -> (Option<Value>, Option<String>) {
    let Some(path) = config_dir().map(|d| d.join("settings.json")) else { return (None, None) };
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(value) => (Some(value), None),
            Err(e) => (None, Some(format!("settings.json: {e}"))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (None, None),
        Err(e) => (None, Some(format!("{}: {e}", path.display()))),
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
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        self.paths.retain(|p| p != &path);
        self.paths.insert(0, path);
        self.paths.truncate(RECENT_LIMIT);
        let Some(file) = &self.file else { return };
        let list: Vec<Value> = self.paths.iter().map(|p| Value::from(p.to_string_lossy().into_owned())).collect();
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = crate::doc::disk::write_atomic(file, Value::Array(list).to_string().as_bytes()) {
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
