//! The folder the document belongs to: its Markdown files for the file
//! tree and quick open, and searching them.
//!
//! The workspace is the folder opened (Open Folder, a folder on the command
//! line, the last session's), else the git repository the file is in, else
//! the file's folder. Files come from `git ls-files` in a repository, which
//! leaves out what `.gitignore` does, and from a walk of the folder
//! elsewhere.

pub mod search;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
};

/// The extensions of the files the workspace lists.
pub const MARKDOWN_EXTENSIONS: &[&str] = &["md", "markdown", "mdown", "mkd"];

/// The most files listed; a larger folder lists the first ones found.
pub const FILE_LIMIT: usize = 20_000;

/// Folders a walk skips, besides hidden ones.
const SKIPPED: &[&str] = &["node_modules", "target", "dist", "build", "__pycache__"];

pub fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| MARKDOWN_EXTENSIONS.iter().any(|m| m.eq_ignore_ascii_case(e)))
}

/// The workspace a file opened on its own belongs to: its repository's
/// top folder, else its folder.
pub fn root_for(file: &Path) -> Option<PathBuf> {
    let file = std::path::absolute(file).ok()?;
    let folder = file.parent()?.to_path_buf();
    let repository = folder.ancestors().find(|dir| dir.join(".git").exists()).map(Path::to_path_buf);
    // A file in the home folder's dotfiles repository is not a project.
    let home = std::env::var_os("HOME").map(PathBuf::from);
    Some(repository.filter(|r| Some(r) != home.as_ref()).unwrap_or(folder))
}

/// The Markdown files under `root`, as paths relative to it, sorted.
pub fn list_files(root: &Path) -> Vec<PathBuf> {
    let mut files = git_files(root).unwrap_or_else(|| {
        let mut found = Vec::new();
        walk(root, Path::new(""), 0, &mut found);
        found
    });
    files.retain(|f| is_markdown(f));
    files.sort();
    files.truncate(FILE_LIMIT);
    files
}

fn git_files(root: &Path) -> Option<Vec<PathBuf>> {
    if !root.ancestors().any(|dir| dir.join(".git").exists()) {
        return None;
    }
    let output = Command::new("git")
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .current_dir(root)
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let text = String::from_utf8_lossy(&output.stdout);
    // Files deleted but not yet committed are still listed: keep those on disk.
    Some(text.split('\0').filter(|p| !p.is_empty()).map(PathBuf::from).filter(|p| root.join(p).is_file()).collect())
}

fn walk(root: &Path, relative: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if depth > 12 || found.len() >= FILE_LIMIT {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root.join(relative)) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else { continue };
        if name_str.starts_with('.') {
            continue;
        }
        let path = relative.join(&name);
        // Symbolic links to folders are not followed: they can loop.
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            if !SKIPPED.contains(&name_str) {
                walk(root, &path, depth + 1, found);
            }
        } else if is_markdown(&path) {
            found.push(path);
        }
    }
}

/// A folder or a file of the tree, the folders first, each level sorted by
/// name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The path relative to the workspace.
    pub path: PathBuf,
    pub name: String,
    /// The entries in a folder; `None` for a file.
    pub children: Option<Vec<Entry>>,
}

/// The tree of folders holding `files` (relative paths).
pub fn tree(files: &[PathBuf]) -> Vec<Entry> {
    #[derive(Default)]
    struct Folder {
        folders: BTreeMap<String, Folder>,
        files: Vec<String>,
    }
    let mut top = Folder::default();
    for file in files {
        let parts: Vec<String> = file.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let Some((name, folders)) = parts.split_last() else { continue };
        let mut at = &mut top;
        for folder in folders {
            at = at.folders.entry(folder.clone()).or_default();
        }
        at.files.push(name.clone());
    }
    fn entries(folder: Folder, at: &Path) -> Vec<Entry> {
        let mut out: Vec<Entry> = folder
            .folders
            .into_iter()
            .map(|(name, inner)| {
                let path = at.join(&name);
                Entry { children: Some(entries(inner, &path)), path, name }
            })
            .collect();
        let mut files = folder.files;
        files.sort_by_key(|f| f.to_lowercase());
        out.extend(files.into_iter().map(|name| Entry { path: at.join(&name), name, children: None }));
        out
    }
    entries(top, Path::new(""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_walk_finds_markdown_and_skips_hidden_and_build_folders() {
        let dir = std::env::temp_dir().join(format!("marknext-ws-{}", std::process::id()));
        for f in ["a.md", "notes/b.markdown", "notes/deep/c.md", ".hidden/d.md", "node_modules/e.md", "f.txt"] {
            let path = dir.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        let files = list_files(&dir);
        assert_eq!(files, ["a.md", "notes/b.markdown", "notes/deep/c.md"].map(PathBuf::from));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_tree_puts_folders_first() {
        let files = ["z.md", "docs/b.md", "docs/a.md", "docs/sub/c.md"].map(PathBuf::from);
        let tree = tree(&files);
        let names: Vec<&str> = tree.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["docs", "z.md"]);
        let docs = tree[0].children.as_ref().unwrap();
        let names: Vec<&str> = docs.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["sub", "a.md", "b.md"]);
        assert_eq!(docs[0].children.as_ref().unwrap()[0].path, PathBuf::from("docs/sub/c.md"));
    }
}
