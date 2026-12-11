//! The file tree: its rows, their menu, and what can be done to a file from
//! there. A file is renamed in its row.
//!
//! A folder can be given a new file, but not renamed or thrown away: the
//! tree lists only Markdown files, so it cannot show what else would go
//! with it.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use nsh_base::{TreeApi, TreeEntry, TreeItem, input, theme, tree};
use nsh_core::{
    element::{KeyOptions, KeyScope},
    keymap::{OverFocused, When},
    prelude::*,
};

use super::{Ctx, PaletteMode, Region, Sidebar, bind, menus::{Entry, RowMenus}};
use crate::{ui, workspace};

/// A file whose name is being typed in its row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Renaming {
    id: SharedString,
    /// It was just made: the document has the focus once it has its name.
    new: bool,
}

fn id_of(relative: &Path) -> SharedString {
    SharedString::from(relative.to_string_lossy().into_owned())
}

/// The file name for what was typed, a Markdown one; why not, when it
/// cannot be one.
fn file_name(typed: &str) -> Result<String, String> {
    let name = typed.trim();
    if name.is_empty() {
        return Err("A file needs a name".to_owned());
    }
    if name.contains(['/', '\\']) || name.starts_with('.') {
        return Err(format!("“{name}” cannot be a file's name here"));
    }
    Ok(if workspace::is_markdown(Path::new(name)) { name.to_owned() } else { format!("{name}.md") })
}

impl Ctx {
    /// `path` as the tree has it: from the open folder.
    fn in_workspace(&self, path: &Path) -> Option<PathBuf> {
        let path = std::path::absolute(path).ok()?;
        Some(path.strip_prefix(self.workspace.get_untracked()?).ok()?.to_path_buf())
    }

    pub(super) fn is_open(&self, path: &Path) -> bool {
        let open = self.document.path().and_then(|p| std::path::absolute(p).ok());
        open.is_some() && open == std::path::absolute(path).ok()
    }

    /// The file commands on a file are about: the one selected in the tree
    /// while it shows, else the document's.
    pub(super) fn chosen_file(&self) -> Option<PathBuf> {
        let selected = self.tree_selected.get_untracked().filter(|_| self.sidebar.get_untracked() == Some(Sidebar::Files));
        let file = match (selected, self.workspace.get_untracked()) {
            (Some(id), Some(root)) => Some(root.join(id.as_str())),
            _ => self.document.path(),
        };
        let file = file.filter(|f| f.is_file());
        if file.is_none() {
            self.say("Select a file first");
        }
        file
    }

    fn focus_files(&self) {
        if let Some(api) = self.files_ref.api::<TreeApi>() {
            api.focus();
        }
    }

    /// Makes an empty file in `folder`, opens it and asks for its name.
    fn new_file_in(&self, folder: &Path) {
        if !self.leave_document() {
            return;
        }
        let path = (1..)
            .map(|n| folder.join(if n == 1 { "Untitled.md".to_owned() } else { format!("Untitled {n}.md") }))
            .find(|p| !p.exists())
            .expect("some name is free");
        if let Err(e) = std::fs::File::create_new(&path) {
            self.say(format!("{}: {e}", path.display()));
            return;
        }
        // The document gets the focus once the file has its name.
        if self.show_path(path.clone()) {
            self.rename_row(&path, true);
        }
    }

    /// Shows `path`'s row in the tree with its name to type over.
    pub(super) fn rename_row(&self, path: &Path, new: bool) {
        let Some(relative) = self.in_workspace(path) else {
            self.say(format!("{} is outside the open folder", path.display()));
            return;
        };
        if !self.files.with_untracked(|files| files.contains(&relative)) {
            self.files.update(|files| {
                files.push(relative.clone());
                files.sort();
            });
        }
        if self.sidebar.get_untracked() != Some(Sidebar::Files) {
            self.switch_sidebar(Sidebar::Files);
        }
        let id = id_of(&relative);
        self.tree_selected.set(Some(id.clone()));
        // Once the tree shows, and the focus has come back from the menu
        // this was chosen in: the field would lose it again.
        self.once_rendered(move |ctx| {
            ctx.renaming.set(Some(Renaming { id: id.clone(), new }));
            if let Some(api) = ctx.files_ref.api::<TreeApi>() {
                api.reveal_item(id.to_string());
            }
        });
    }

    /// Ends the renaming of a row, taking the name `typed` (`None`: as it
    /// was).
    fn end_rename(&self, typed: Option<&str>, keep_focus: bool) {
        // Enter ends it, and so does the focus then leaving.
        let Some(renaming) = self.renaming.get_untracked() else { return };
        self.renaming.set(None);
        if let (Some(typed), Some(root)) = (typed, self.workspace.get_untracked()) {
            let result = file_name(typed).and_then(|name| self.rename_file(&root.join(renaming.id.as_str()), &name));
            if let Err(e) = result {
                self.say(e);
            }
        }
        if !keep_focus {
            return;
        }
        // Once the field is gone: going, it would take the focus along.
        self.once_rendered(move |ctx| if renaming.new { ctx.focus_document() } else { ctx.focus_files() });
    }

    fn rename_file(&self, from: &Path, name: &str) -> Result<(), String> {
        let to = from.with_file_name(name);
        if to == from {
            return Ok(());
        }
        // `Note.md` to `note.md` is the same file where case does not count.
        let same = to.exists() && crate::platform::canonical(&to) == crate::platform::canonical(from);
        if to.exists() && !same {
            return Err(format!("There is already a file called {name}"));
        }
        let open = self.is_open(from);
        // Its edits first, under the name they were made in.
        if open && !self.leave_document() {
            return Ok(());
        }
        match self.blog_site().filter(|site| from.starts_with(&site.root)) {
            // Along with its images, where a post has a folder of them.
            Some(site) => site.move_post(from, &to)?,
            None => std::fs::rename(from, &to).map_err(|e| format!("{}: {e}", from.display()))?,
        }
        if open {
            self.document.renamed(to.clone());
        }
        if let (Some(old), Some(new)) = (self.in_workspace(from), self.in_workspace(&to)) {
            self.files.update(|files| {
                files.retain(|f| *f != old);
                files.push(new.clone());
                files.sort();
            });
            if self.tree_selected.get_untracked() == Some(id_of(&old)) {
                self.tree_selected.set(Some(id_of(&new)));
            }
        }
        self.recent.borrow_mut().add(&to);
        if self.site.get_untracked().is_some() {
            self.scan_posts();
        }
        self.refresh();
        self.say(format!("Renamed to {name}"));
        Ok(())
    }

    /// Moves `path` to the system's trash; an untitled document takes its
    /// place when it was open.
    pub(super) fn trash(&self, path: PathBuf) {
        let open = self.is_open(&path);
        if open && !self.leave_document() {
            return;
        }
        let ctx = self.clone();
        self.ai.owner.run(|| {
            spawn(async move {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if let Err(e) = move_to_trash(path.clone()).await {
                    ctx.say(format!("{name} was not moved to the trash: {e}"));
                    return;
                }
                if let Some(gone) = ctx.in_workspace(&path) {
                    ctx.files.update(|files| files.retain(|f| *f != gone));
                }
                // Typed in meanwhile: the text stays, and is saved again.
                if ctx.is_open(&path) && !ctx.document.is_dirty() {
                    if let Err(e) = ctx.document.replace(None, "") {
                        ctx.say(e);
                        return;
                    }
                    ctx.source_mode.set(false);
                    ctx.drop_line();
                }
                ctx.select_in_tree();
                if ctx.site.get_untracked().is_some() {
                    ctx.scan_posts();
                }
                ctx.refresh();
                ctx.say(format!("Moved {name} to the trash"));
            });
        });
    }

    pub(super) fn show_in_folder(&self, path: PathBuf) {
        let ctx = self.clone();
        spawn(async move {
            if let Err(e) = reveal_path(path).await {
                ctx.say(format!("No file manager: {e}"));
            }
        });
    }

    /// Pastes a reference to the whole of `path` into the shown agent tab.
    fn send_file(&self, path: &Path) {
        let Some((session, profile)) = self.panel.active() else {
            self.say("No agent is running: start one first (New Agent Tab)");
            self.open_palette(PaletteMode::Agents);
            return;
        };
        // The agent reads the file: write it first.
        if self.is_open(path) && !self.leave_document() {
            return;
        }
        let (file, full) = self.names_of(path);
        let lines = std::fs::read_to_string(path).map_or(1, |t| t.lines().count());
        session.paste(&profile.reference_to_file(&file, &full, lines));
        self.panel_shown.set(true);
        self.say(format!("Sent a reference to {file} to {}", profile.name));
        self.focus_terminal();
    }
}

/// What can be done to the file at `path`, wherever it is listed.
/// `renames`: its name can be changed without moving what belongs to it.
pub(super) fn file_entries(ctx: &Ctx, path: &Path, renames: bool) -> Vec<Entry> {
    let of = |act: fn(&Ctx, &Path)| {
        let path = path.to_path_buf();
        move |ctx: &Ctx| act(ctx, &path)
    };
    let mut entries = Vec::new();
    if renames {
        entries.push(Entry::like(ctx, "Rename…", "file::Rename", of(|ctx, path| ctx.rename_row(path, false))).leaving());
    }
    entries.extend(place_entries(path));
    entries.extend([
        Entry::Line,
        Entry::new("Send Reference to Agent", of(Ctx::send_file)).leaving(),
        Entry::Line,
        Entry::like(ctx, "Move to Trash", "file::Trash", of(|ctx, path| ctx.trash(path.to_path_buf()))),
    ]);
    entries
}

/// What says where `path` is.
fn place_entries(path: &Path) -> [Entry; 2] {
    let (copied, shown) = (path.display().to_string(), path.to_path_buf());
    [
        Entry::new("Copy Path", move |ctx| ctx.copy(&copied, "Copied the path")),
        Entry::new("Show in Folder", move |ctx| ctx.show_in_folder(shown.clone())),
    ]
}

fn row_entries(ctx: &Ctx, id: &str) -> Vec<Entry> {
    let Some(root) = ctx.workspace.get_untracked() else { return Vec::new() };
    let path = root.join(id);
    let folder = path.is_dir();
    let here = if folder { path.clone() } else { path.parent().map(PathBuf::from).unwrap_or(root) };
    let mut entries = vec![Entry::new("New File Here", move |ctx| ctx.new_file_in(&here)).leaving(), Entry::Line];
    if folder {
        entries.extend(place_entries(&path));
    } else {
        entries.extend(file_entries(ctx, &path, true));
    }
    entries
}

/// The row's name as a field, the part before the extension selected.
fn name_field(ctx: &Ctx, name: &str) -> AnyElement {
    let area = element_ref();
    let stem = Path::new(name).file_stem().map_or(0, |s| s.to_string_lossy().encode_utf16().count() as u32);
    let typed = signal(name.to_string());
    let composing = signal(false);
    let (enter, escape, left) = (ctx.clone(), ctx.clone(), ctx.clone());
    // Escape in the middle of a word is the input method's.
    let escape_key = move || {
        let ctx = escape.clone();
        let options = KeyOptions { scope: KeyScope::App, when: When::Always, over_focused: OverFocused::Always, ..KeyOptions::default() };
        on_key_with("escape", options, move |_| ctx.end_rename(None, true));
        view()
    };
    let field = input()
        .submit_behavior(SubmitBehavior::Submit)
        .default_value(name.to_owned())
        .auto_focus(true)
        .element_ref(&area)
        .test_id("rename")
        .label("File name")
        .flex_1()
        .min_w(px(0.0))
        .h(px(24.0))
        .ml(px(-5.0))
        .px(px(4.0))
        .text_size(Points(13.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(move || theme().ring)
        .bg(move || theme().background)
        .on_focus(move || area.set_selection(0, stem))
        .on_change(move |text: &str| typed.set(text.to_owned()))
        .on_composition_change(move |c: &Composition| composing.set(c.composing))
        .on_submit(move |text: &str| {
            if !composing.get_untracked() {
                enter.end_rename(Some(text), true);
            }
        })
        .on_blur(move || left.end_rename(Some(&typed.get_untracked()), false));
    view().flex_1().min_w(px(0.0)).child(when(move || !composing.get(), escape_key)).child(field).into_element()
}

/// A row of the tree: indented by depth, a chevron on folders that turns
/// when expanded, and `name`.
pub(super) fn row(entry: &TreeEntry, name: impl IntoElement) -> View {
    let chevron = if entry.folder {
        view()
            .w(px(12.0))
            .items_center()
            .justify_center()
            .app_class("transition-transform group-aria-expanded:rotate-90")
            .child(text("›").text_xs().text_color(move || theme().muted_foreground))
    } else {
        view().w(px(12.0))
    };
    view().flex_row().items_center().gap(px(5.0)).pl(px(entry.depth as f32 * 14.0)).child(chevron).child(name)
}

pub(super) fn label(entry: &TreeEntry) -> Text {
    text(entry.label.clone()).text_size(Points(13.0)).truncate()
}

/// The sidebar's file tree.
pub(super) fn files_tree(ctx: &Ctx) -> impl Fn() -> AnyElement + 'static {
    let ctx = ctx.clone();
    move || {
        let (files, workspace, expanded, selected, renaming) = (ctx.files, ctx.workspace, ctx.expanded, ctx.tree_selected, ctx.renaming);
        let menus = RowMenus::new();
        let open = ctx.clone();
        let items = move || {
            fn items(entries: Vec<workspace::Entry>) -> Vec<TreeItem> {
                entries
                    .into_iter()
                    .map(|e| {
                        let item = TreeItem::new(e.path.to_string_lossy().into_owned(), e.name);
                        match e.children {
                            Some(children) => item.children(items(children)),
                            None => item,
                        }
                    })
                    .collect()
            }
            files.with(|list| items(workspace::tree(list)))
        };
        let empty_message = computed(move || match (workspace.with(Option::is_some), files.with(Vec::is_empty)) {
            (false, _) => Some("No folder is open: Open Folder…"),
            (true, true) => Some("No Markdown files here"),
            _ => None,
        });
        let row_ctx = ctx.clone();
        let render = move |entry: &TreeEntry| {
            let (id, of, name) = (entry.id.clone(), entry.id.clone(), entry.clone());
            let (ctx, menu) = (row_ctx.clone(), row_ctx.clone());
            let typing = computed(move || renaming.with(|r| r.as_ref().is_some_and(|r| r.id == id)));
            let content = row(
                entry,
                when(typing, move || name_field(&ctx, name.label.as_str())).otherwise({
                    let entry = entry.clone();
                    move || label(&entry)
                }),
            );
            let id = of.clone();
            menus.row(&row_ctx, of, "h-8 px-2.5 rounded-md justify-center", Rc::new(move || row_entries(&menu, &id)), Ctx::focus_files, content)
        };
        // The tree's own keys work while it has the focus, and not while a
        // name is typed in it.
        let area = element_ref();
        let focused = signal(false);
        area.on_focus_in(move || focused.set(true));
        area.on_focus_out(move || focused.set(false));
        let keys = {
            let ctx = ctx.clone();
            move || {
                bind(&ctx, &ctx.bindings, Region::Files);
                view()
            }
        };
        let list = view()
            .flex_1()
            .min_h(px(0.0))
            .element_ref(&area)
            .child(when(move || focused.get() && renaming.with(Option::is_none), keys))
            .child(when(
                move || empty_message.with(Option::is_some),
                move || {
                    text(move || empty_message.get().unwrap_or_default())
                        .text_xs()
                        .px_6()
                        .py_3()
                        .text_color(move || theme().muted_foreground)
                },
            ))
            .child(
                tree()
                    .items(items)
                    .expanded(move || Some(expanded.get()))
                    .on_expanded_change(move |ids: &Vec<SharedString>| expanded.set(ids.clone()))
                    .selected(move || selected.get())
                    .on_selected_change(move |id: &SharedString| selected.set(Some(id.clone())))
                    .on_action(move |id: &SharedString| {
                        let Some(root) = open.workspace.get_untracked() else { return };
                        let path = root.join(id.as_str());
                        if path.is_file() {
                            open.open_path(path);
                        }
                    })
                    .item_class(ui::TREE_ROW)
                    .render_item(render)
                    .accessibility_label("Files")
                    .component_ref(&ctx.files_ref)
                    .test_id("files")
                    .list_class("px-4 pb-3 gap-0.5")
                    .flex_1(),
            );
        let listed = move || selected.get().filter(|id| files.with(|files| files.iter().any(|f| f.starts_with(id.as_str()))));
        let space = ctx.clone();
        let space = Rc::new(move || vec![Entry::command(&space, "New File", "file::New").leaving(), Entry::command(&space, "Open Folder…", "file::OpenFolder")]);
        view().flex_1().min_h(px(0.0)).child(menus.around(&ctx, &ctx.files_ref, listed, space, Ctx::focus_files, list)).into_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_names_are_markdown_files_names() {
        assert_eq!(file_name(" plan "), Ok("plan.md".into()));
        assert_eq!(file_name("plan.markdown"), Ok("plan.markdown".into()));
        assert_eq!(file_name("v1.2"), Ok("v1.2.md".into()));
        for wrong in ["", "  ", "a/b", "..", ".hidden", "a\\b"] {
            assert!(file_name(wrong).is_err(), "{wrong:?}");
        }
    }
}
