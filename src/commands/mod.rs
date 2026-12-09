//! Every command the app has, its default keys, and the user's keymap.
//!
//! The palette lists the commands; the keymap binds keys to them. A
//! command's region says when its keys work: `Global` keys come over
//! anything that has the focus (Ctrl+Shift+P works in a terminal);
//! `Document` keys only while the document has the focus, so a focused
//! terminal keeps Ctrl+P, Ctrl+S and the rest.
//!
//! `keymap.json` in the config folder changes the defaults. It holds a
//! list of `{ "key": "ctrl+alt+s", "command": "file::SaveAs" }`; a command
//! starting with `-` removes that key's binding to it:
//! `{ "key": "mod+p", "command": "-file::QuickOpen" }`.

pub mod fuzzy;

use std::path::Path;

use serde_json::Value;

/// When a command's keys work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    /// Over whatever has the focus.
    Global,
    /// While the document (rich text or source) has the focus.
    Document,
    /// While the find bar shows, wherever the focus is.
    Find,
}

/// A command: what the palette shows and what keys run it.
#[derive(Debug, Clone, Copy)]
pub struct Spec {
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub keys: &'static [&'static str],
    pub region: Region,
}

const fn global(id: &'static str, label: &'static str, group: &'static str, keys: &'static [&'static str]) -> Spec {
    Spec { id, label, group, keys, region: Region::Global }
}

const fn find(id: &'static str, label: &'static str, group: &'static str, keys: &'static [&'static str]) -> Spec {
    Spec { id, label, group, keys, region: Region::Find }
}

const fn document(id: &'static str, label: &'static str, group: &'static str, keys: &'static [&'static str]) -> Spec {
    Spec { id, label, group, keys, region: Region::Document }
}

/// The commands, in palette order. Editing keys follow Typora, app keys
/// VS Code.
pub const COMMANDS: &[Spec] = &[
    global("palette::Toggle", "Show All Commands", "View", &["mod+shift+p"]),
    document("file::New", "New File", "File", &["mod+n"]),
    document("file::Open", "Open File…", "File", &["mod+o"]),
    document("file::Save", "Save", "File", &["mod+s"]),
    document("file::SaveAs", "Save As…", "File", &["mod+shift+s"]),
    document("file::QuickOpen", "Go to File…", "File", &["mod+p"]),
    document("file::OpenFolder", "Open Folder…", "File", &[]),
    document("go::Heading", "Go to Heading…", "Go", &["mod+shift+o"]),
    document("search::InFiles", "Search in Files…", "Go", &["mod+shift+f"]),
    document("find::Find", "Find", "Edit", &["mod+f"]),
    document("find::Replace", "Replace", "Edit", &["mod+h"]),
    find("find::Next", "Find Next", "Edit", &["f3"]),
    find("find::Previous", "Find Previous", "Edit", &["shift+f3"]),
    find("find::ReplaceAll", "Replace All", "Edit", &["mod+alt+enter"]),
    find("find::Close", "Close the Find Bar", "Edit", &[]),
    global("settings::Open", "Settings…", "File", &["mod+,"]),
    document("file::RevealSettings", "Open Settings Folder", "File", &[]),
    document("edit::Paragraph", "Paragraph", "Format", &["mod+0"]),
    document("edit::Heading1", "Heading 1", "Format", &["mod+1"]),
    document("edit::Heading2", "Heading 2", "Format", &["mod+2"]),
    document("edit::Heading3", "Heading 3", "Format", &["mod+3"]),
    document("edit::Heading4", "Heading 4", "Format", &["mod+4"]),
    document("edit::Heading5", "Heading 5", "Format", &["mod+5"]),
    document("edit::Heading6", "Heading 6", "Format", &["mod+6"]),
    document("edit::Bold", "Bold", "Format", &["mod+b"]),
    document("edit::Italic", "Italic", "Format", &["mod+i"]),
    document("edit::Strike", "Strikethrough", "Format", &["alt+shift+5"]),
    document("edit::InlineCode", "Inline Code", "Format", &["mod+shift+`"]),
    document("edit::CodeBlock", "Code Block", "Format", &["mod+shift+k"]),
    document("edit::Quote", "Quote", "Format", &["mod+shift+q"]),
    document("edit::BulletList", "Bullet List", "Format", &["mod+shift+]"]),
    document("edit::OrderedList", "Ordered List", "Format", &["mod+shift+["]),
    document("edit::TaskList", "Task List", "Format", &["mod+shift+x"]),
    document("edit::Table", "Insert Table", "Format", &["mod+t"]),
    document("edit::HorizontalRule", "Horizontal Rule", "Format", &[]),
    document("edit::InsertImage", "Insert Image…", "Format", &["mod+shift+i"]),
    document("table::AddRowBelow", "Table: Add Row Below", "Table", &["mod+enter"]),
    document("table::AddRowAbove", "Table: Add Row Above", "Table", &[]),
    document("table::AddColumnRight", "Table: Add Column Right", "Table", &[]),
    document("table::AddColumnLeft", "Table: Add Column Left", "Table", &[]),
    document("table::DeleteRow", "Table: Delete Row", "Table", &["mod+shift+backspace"]),
    document("table::DeleteColumn", "Table: Delete Column", "Table", &[]),
    document("table::ToggleHeaderRow", "Table: Toggle Header Row", "Table", &[]),
    document("table::Delete", "Table: Delete Table", "Table", &[]),
    document("file::ExportHtml", "Export as HTML…", "File", &[]),
    document("view::ToggleSourceMode", "Toggle Source Mode", "View", &["mod+/"]),
    document("view::FocusMode", "Toggle Focus Mode", "View", &["f8"]),
    global("view::ToggleSidebar", "Toggle Sidebar", "View", &["mod+shift+l"]),
    global("view::ShowFiles", "Show Files", "View", &["mod+shift+e"]),
    global("view::ShowOutline", "Show Outline", "View", &[]),
    global("view::WiderColumn", "Wider Text Column", "View", &["mod+alt+]"]),
    global("view::NarrowerColumn", "Narrower Text Column", "View", &["mod+alt+["]),
    global("view::ResetColumn", "Reset Text Column Width", "View", &[]),
    global("view::LargerAgentText", "Larger Agent Panel Text", "View", &["mod+alt+plus"]),
    global("view::SmallerAgentText", "Smaller Agent Panel Text", "View", &["mod+alt+minus"]),
    global("view::ResetAgentText", "Reset Agent Panel Text Size", "View", &["mod+alt+0"]),
    global("view::ToggleAgentPanel", "Toggle Agent Panel", "View", &["ctrl+`"]),
    global("view::FocusDocument", "Focus Document", "View", &[]),
    global("view::FocusAgentPanel", "Focus Agent Panel", "View", &[]),
    global("view::CycleFocus", "Focus Next Region", "View", &["f6"]),
    global("view::CycleFocusBack", "Focus Previous Region", "View", &["shift+f6"]),
    global("agent::NewTab", "New Agent Tab…", "Agent", &["ctrl+shift+`"]),
    global("agent::CloseTab", "Close Agent Tab", "Agent", &[]),
    global("agent::NextTab", "Next Agent Tab", "Agent", &["ctrl+pagedown"]),
    global("agent::PreviousTab", "Previous Agent Tab", "Agent", &["ctrl+pageup"]),
    document("agent::SendReference", "Send Reference to Agent", "Agent", &["mod+alt+r"]),
    global("doc::KeepMine", "Conflict: Keep My Version", "File", &[]),
    global("doc::TakeTheirs", "Conflict: Take the Version on Disk", "File", &[]),
    global("doc::Compare", "Conflict: Compare the Versions", "File", &[]),
    document("ai::Ask", "Ask AI…", "AI", &["mod+j"]),
    global("ai::Apply", "AI: Put In the Reply", "AI", &[]),
    global("ai::ApplyOther", "AI: Put In the Reply the Other Way", "AI", &[]),
    global("ai::Cancel", "AI: Discard the Reply", "AI", &[]),
    document("agent::SendSelection", "Send Selection to Agent", "Agent", &["mod+alt+s"]),
    document("blog::NewPost", "New Post…", "Blog", &["mod+alt+n"]),
    document("blog::Publish", "Publish Post", "Blog", &[]),
    document("blog::LinkPost", "Link to Post…", "Blog", &["mod+alt+k"]),
    document("blog::InsertShortcode", "Insert Shortcode…", "Blog", &["mod+alt+t"]),
    document("blog::InsertSummary", "Insert Summary Divider", "Blog", &["mod+alt+m"]),
    global("blog::ToggleFrontMatter", "Show or Hide the Post's Fields", "Blog", &[]),
    global("view::ShowPosts", "Show Posts", "View", &[]),
];

/// Keys that differ on macOS: Cmd+H hides the app there, and
/// Cmd+Shift+` moves between its windows.
const MACOS_KEYS: &[(&str, &[&str])] = &[("find::Replace", &["mod+alt+f"]), ("edit::InlineCode", &["mod+e"])];

/// The keys `spec` has by default, on macOS when `macos`.
pub fn default_keys(spec: &Spec, macos: bool) -> &'static [&'static str] {
    let mac = macos.then(|| MACOS_KEYS.iter().find(|(id, _)| *id == spec.id)).flatten();
    mac.map_or(spec.keys, |(_, keys)| keys)
}

pub fn spec(id: &str) -> Option<&'static Spec> {
    COMMANDS.iter().find(|c| c.id == id)
}

/// A key bound to a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub key: String,
    pub command: &'static str,
    pub region: Region,
}

/// The default bindings (macOS's when `macos`) with the user's
/// `keymap.json` text over them. Problems in the file are returned with
/// the bindings and skipped.
pub fn keymap(user: Option<&str>, macos: bool) -> (Vec<Binding>, Vec<String>) {
    let mut bindings: Vec<Binding> = COMMANDS
        .iter()
        .flat_map(|c| default_keys(c, macos).iter().map(|k| Binding { key: (*k).to_owned(), command: c.id, region: c.region }))
        .collect();
    let mut problems = Vec::new();
    let Some(user) = user else { return (bindings, problems) };
    let entries = match serde_json::from_str::<Value>(user) {
        Ok(Value::Array(entries)) => entries,
        Ok(_) => return (bindings, vec!["keymap.json: expected a list of bindings".into()]),
        Err(e) => return (bindings, vec![format!("keymap.json: {e}")]),
    };
    for (i, entry) in entries.iter().enumerate() {
        let key = entry.get("key").and_then(Value::as_str).map(normalize_key);
        let command = entry.get("command").and_then(Value::as_str);
        let (Some(key), Some(command)) = (key, command) else {
            problems.push(format!("keymap.json: entry {i} needs \"key\" and \"command\""));
            continue;
        };
        let (remove, id) = match command.strip_prefix('-') {
            Some(id) => (true, id),
            None => (false, command),
        };
        let Some(spec) = spec(id) else {
            problems.push(format!("keymap.json: unknown command {id}"));
            continue;
        };
        if remove {
            bindings.retain(|b| !(b.key == key && b.command == spec.id));
        } else {
            // A key runs one command: the user's binding replaces others.
            bindings.retain(|b| b.key != key);
            bindings.push(Binding { key, command: spec.id, region: spec.region });
        }
    }
    (bindings, problems)
}

/// Reads `path` (a missing file is no keymap) and merges it.
pub fn load_keymap(path: &Path, macos: bool) -> (Vec<Binding>, Vec<String>) {
    match std::fs::read_to_string(path) {
        Ok(text) => keymap(Some(&text), macos),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => keymap(None, macos),
        Err(e) => {
            let (bindings, _) = keymap(None, macos);
            (bindings, vec![format!("{}: {e}", path.display())])
        }
    }
}

/// The first key bound to `command`, for the palette.
pub fn shortcut<'a>(bindings: &'a [Binding], command: &str) -> Option<&'a str> {
    bindings.iter().find(|b| b.command == command).map(|b| b.key.as_str())
}

fn normalize_key(key: &str) -> String {
    key.trim().to_lowercase().replace(' ', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_keeps_clear_of_the_systems_keys() {
        let (mac, _) = keymap(None, true);
        let (other, _) = keymap(None, false);
        assert_eq!(shortcut(&mac, "find::Replace"), Some("mod+alt+f"));
        assert_eq!(shortcut(&other, "find::Replace"), Some("mod+h"));
        assert!(mac.iter().all(|b| b.key != "mod+h" && b.key != "mod+shift+`"));
        for keys in [&mac, &other] {
            let mut seen = std::collections::HashSet::new();
            assert!(keys.iter().all(|b| seen.insert((b.key.clone(), b.region as u8))), "a key bound twice");
        }
    }

    #[test]
    fn defaults_bind_every_listed_key() {
        let (bindings, problems) = keymap(None, false);
        assert!(problems.is_empty());
        assert_eq!(shortcut(&bindings, "palette::Toggle"), Some("mod+shift+p"));
        assert_eq!(shortcut(&bindings, "file::Save"), Some("mod+s"));
        let keys: Vec<&str> = bindings.iter().map(|b| b.key.as_str()).collect();
        let mut unique = keys.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(keys.len(), unique.len(), "a default key is bound twice");
    }

    #[test]
    fn the_user_keymap_rebinds_and_unbinds() {
        let user = r#"[
            { "key": "Ctrl+Alt+S", "command": "file::SaveAs" },
            { "key": "mod+p", "command": "-file::QuickOpen" },
            { "key": "mod+b", "command": "file::Save" },
            { "key": "f1", "command": "nope::Nothing" }
        ]"#;
        let (bindings, problems) = keymap(Some(user), false);
        assert_eq!(problems, vec!["keymap.json: unknown command nope::Nothing".to_owned()]);
        assert!(bindings.iter().any(|b| b.key == "ctrl+alt+s" && b.command == "file::SaveAs"));
        assert_eq!(shortcut(&bindings, "file::QuickOpen"), None);
        assert_eq!(bindings.iter().filter(|b| b.key == "mod+b").count(), 1);
        assert_eq!(bindings.iter().find(|b| b.key == "mod+b").unwrap().command, "file::Save");
    }

    #[test]
    fn a_broken_file_keeps_the_defaults() {
        let (bindings, problems) = keymap(Some("{ not json"), false);
        assert_eq!(problems.len(), 1);
        assert_eq!(shortcut(&bindings, "file::Save"), Some("mod+s"));
    }
}
