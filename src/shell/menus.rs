//! The menus a right click opens: how they look, the rows of the sidebar's
//! lists that have one, the document's and the agent tabs'.
//!
//! A menu is a list of [`Entry`]. One that does what a command does names
//! it, so that the menu shows the key the keymap has for it.

use std::{cell::Cell, rc::Rc, time::Duration};

use nsh_base::{
    ContextMenuEvents, EditorApi, EditorCommand, EditorContextMenuEvent, EditorSelection, OpenChangeReason, context_menu, menu_item,
    menu_separator, submenu, theme, Tree, TreeApi,
};
use nsh_core::{
    element::ContextMenuEvent,
    geometry::Point,
    prelude::*,
};
use serde_json::Value;

use super::{Ctx, commands};
use crate::{
    doc::{Pointed, Under},
    markdown, workspace,
};

/// The box of a menu and of the ones inside it.
const POPUP: &str = "min-w-[212px] p-1 rounded-lg border border-border bg-popover shadow-lg";
/// One row. The pointer gives the row it is on the focus, as the keys do.
const ITEM: &str = "h-7 px-2.5 gap-6 flex-row items-center rounded-[5px] focus:bg-accent aria-expanded:bg-accent disabled:opacity-40";
const SEPARATOR: &str = "h-px my-1 mx-1.5 bg-border";
/// What is drawn around what a menu is about, while it shows.
const ABOUT: &str = "ring-1 ring-inset ring-ring";

/// A row of a menu.
pub(super) enum Entry {
    Act {
        label: &'static str,
        key: Option<String>,
        act: Rc<dyn Fn(&Ctx)>,
        /// It puts the focus somewhere itself.
        leaves: bool,
    },
    Line,
    More(&'static str, Vec<Entry>),
}

impl Entry {
    pub(super) fn new(label: &'static str, act: impl Fn(&Ctx) + 'static) -> Entry {
        Entry::Act { label, key: None, act: Rc::new(act), leaves: false }
    }

    /// A row with `key` (`"mod+x"`), which is the editor's own.
    fn keyed(label: &'static str, key: &str, act: impl Fn(&Ctx) + 'static) -> Entry {
        Entry::Act { label, key: Some(key.to_owned()), act: Rc::new(act), leaves: false }
    }

    /// A row that does what command `id` does, to what was clicked.
    pub(super) fn like(ctx: &Ctx, label: &'static str, id: &str, act: impl Fn(&Ctx) + 'static) -> Entry {
        Entry::Act { label, key: ctx.shortcut(id), act: Rc::new(act), leaves: false }
    }

    /// A row that runs command `id`.
    pub(super) fn command(ctx: &Ctx, label: &'static str, id: &'static str) -> Entry {
        Entry::like(ctx, label, id, move |ctx| ctx.run(id))
    }

    /// The same row without its key, where the key does something else.
    pub(super) fn unkeyed(mut self) -> Entry {
        if let Entry::Act { key, .. } = &mut self {
            *key = None;
        }
        self
    }

    /// The same row, which puts the focus somewhere itself: giving it back
    /// to where it was would take it from there again.
    pub(super) fn leaving(mut self) -> Entry {
        if let Entry::Act { leaves, .. } = &mut self {
            *leaves = true;
        }
        self
    }
}

type Entries = Rc<dyn Fn() -> Vec<Entry>>;
type Home = Rc<dyn Fn(&Ctx)>;

fn words(label: &'static str) -> impl IntoElement {
    text(label).text_size(Points(13.0)).flex_1().whitespace_nowrap().text_color(move || theme().popover_foreground)
}

fn hint(label: impl Into<SharedString>) -> impl IntoElement {
    let label: SharedString = label.into();
    text(label).text_size(Points(12.0)).whitespace_nowrap().text_color(move || theme().muted_foreground)
}

fn row(ctx: &Ctx, entry: Entry, home: &Home) -> AnyElement {
    match entry {
        Entry::Line => menu_separator().app_class(SEPARATOR).into_element(),
        Entry::Act { label, key, act, leaves } => {
            let (chosen, home, hints) = (ctx.clone(), home.clone(), ctx.shortcut_hints);
            let key = key.and_then(|k| commands::format_label(&k, os(), apple_keys())).map(SharedString::from);
            menu_item()
                .accessibility_label(label)
                .app_class(ITEM)
                .on_select(move || {
                    let (home, act) = (home.clone(), act.clone());
                    // Once the menu has gone, with the focus it gives back.
                    chosen.once_rendered(move |ctx| {
                        if !leaves {
                            home(ctx);
                        }
                        act(ctx);
                    });
                })
                .child(words(label))
                .child(dynamic(move || key.clone().filter(|_| hints.get()).map(hint)))
                .into_element()
        }
        Entry::More(label, entries) => submenu()
            .trigger(view().app_class(ITEM).child(words(label)).child(hint("›")))
            .children(entries.into_iter().map(|e| row(ctx, e, home)).collect::<Vec<_>>())
            .into_element(),
    }
}

/// `trigger` with a menu of `entries`, which are asked for as it opens.
/// `home` takes the focus back when the document did not have it: a right
/// click leaves the focus where it is, but the menu's rows take it.
fn with_menu(
    ctx: &Ctx,
    open: impl Fn() -> bool + 'static,
    on_change: impl Fn(bool) + 'static,
    entries: Entries,
    home: impl Fn(&Ctx) + 'static,
    trigger: View,
) -> AnyElement {
    let in_text = Rc::new(Cell::new(false));
    let home: Home = {
        let in_text = in_text.clone();
        Rc::new(move |ctx| if in_text.get() { ctx.focus_document() } else { home(ctx) })
    };
    let (changed, back) = (ctx.clone(), home.clone());
    let ctx = ctx.clone();
    context_menu()
        .open(move || Some(open()))
        .on_open_change(move |e: &ContextMenuEvents| {
            let ContextMenuEvents::OpenChange(now, reason) = e else { return };
            if *now {
                in_text.set(changed.document_focused.get_untracked());
            } else if *reason == OpenChangeReason::Cancel {
                back(&changed);
            }
            on_change(*now);
        })
        .margin(px(8.0))
        .popup_class(POPUP)
        .trigger(trigger)
        .child(dynamic(move || untracked(|| entries().into_iter().map(|e| row(&ctx, e, &home)).collect::<Vec<_>>())))
        .into_element()
}

/// Which row of a list has its menu open, and whether the space around the
/// rows has.
#[derive(Clone, Copy)]
pub(super) struct RowMenus {
    row: Signal<Option<SharedString>>,
    space: Signal<bool>,
}

impl RowMenus {
    pub(super) fn new() -> Self {
        Self { row: signal(None), space: signal(false) }
    }

    /// `content` as row `id`, all of it taking the right click.
    pub(super) fn row(self, ctx: &Ctx, id: SharedString, class: &str, entries: Entries, home: impl Fn(&Ctx) + 'static, content: impl IntoElement) -> AnyElement {
        let row = self.row;
        let open = {
            let id = id.clone();
            move || row.with(|r| r.as_ref() == Some(&id))
        };
        let (shown, gone) = (open.clone(), id.clone());
        // A row scrolled away takes its menu along.
        cleanup(move || {
            if untracked(|| row.try_get()).flatten().as_ref() == Some(&gone) {
                row.set(None);
            }
        });
        let class = class.to_owned();
        let trigger = view()
            .app_class(move || SharedString::from(if shown() { format!("{class} {ABOUT}") } else { class.clone() }))
            .child(content);
        let now_open = open.clone();
        with_menu(
            ctx,
            open,
            move |now| {
                if now {
                    row.set(Some(id.clone()));
                } else if untracked(&now_open) {
                    row.set(None);
                }
            },
            entries,
            home,
            trigger,
        )
    }

    /// `list` with a menu of `entries` where it has no row. A key asks the
    /// focused list for its menu: that is the one of the row it is on,
    /// `selected`, which the list has.
    pub(super) fn around(
        self,
        ctx: &Ctx,
        tree: &ComponentRef<Tree>,
        selected: impl Fn() -> Option<SharedString> + 'static,
        entries: Entries,
        home: impl Fn(&Ctx) + 'static,
        list: View,
    ) -> AnyElement {
        let (keyed, tree) = (Rc::new(Cell::new(false)), *tree);
        let asked = keyed.clone();
        let trigger = list.on_context_menu(move |e: &ContextMenuEvent| asked.set(e.pointer_type.is_none()));
        with_menu(
            ctx,
            move || self.space.get(),
            move |now| match untracked(&selected).filter(|_| now && keyed.take()) {
                Some(id) => {
                    // Rows out of sight are not made.
                    if let Some(api) = tree.api::<TreeApi>() {
                        api.reveal_item(id.to_string());
                    }
                    self.row.set(Some(id));
                }
                None => self.space.set(now),
            },
            entries,
            home,
            trigger,
        )
    }
}

/// What the document's menu is about.
#[derive(Clone)]
pub(super) struct DocumentMenu {
    open: Signal<bool>,
    at: Signal<Option<Pointed>>,
    /// Where in the pane the menu shows when no right click of the pane's
    /// own opens it: source mode's, and the one a key asks for.
    point: Signal<Option<Point<Points>>>,
    pane: ElementRef,
}

impl DocumentMenu {
    pub(super) fn new() -> Self {
        Self { open: signal(false), at: signal(None), point: signal(None), pane: element_ref() }
    }
}

/// `pane`, which shows the document, with its menu.
pub(super) fn document(ctx: &Ctx, pane: View) -> AnyElement {
    let DocumentMenu { open, at, point, pane: area } = ctx.document_menu.clone();
    let pointed = ctx.clone();
    let trigger = pane.flex_1().min_w(px(0.0)).min_h(px(0.0)).element_ref(&area).on_context_menu(move |e: &ContextMenuEvent| {
        at.set(pointed.document.point_at(e.pointer_type.map(|_| e.page_position)));
    });
    let entries: Entries = {
        let ctx = ctx.clone();
        Rc::new(move || at.get().map(|at| document_entries(&ctx, at)).unwrap_or_default())
    };
    let point_entries: Entries = {
        let (ctx, rich) = (ctx.clone(), entries.clone());
        Rc::new(move || if ctx.source_mode.get() { source_entries() } else { rich() })
    };
    let menu = with_menu(ctx, move || open.get(), move |now| open.set(now && at.with_untracked(Option::is_some)), entries, Ctx::focus_document, trigger);
    let point_ctx = ctx.clone();
    view()
        .flex_1()
        .min_w(px(0.0))
        .child(menu)
        // The source editor tells where it was clicked, and a key asks for
        // the menu at the caret: it hangs from a point there.
        .child(dynamic(move || {
            let at = point.get()?;
            let on_change = move |now: bool| if !now { point.set(None) };
            let menu = with_menu(&point_ctx, || true, on_change, point_entries.clone(), Ctx::focus_document, view().size(px(1.0)));
            Some(view().absolute().left(at.x).top(at.y).child(menu))
        }))
        .into_element()
}

fn document_entries(ctx: &Ctx, at: Pointed) -> Vec<Entry> {
    let paste = || Entry::keyed("Paste", "mod+v", Ctx::paste);
    let ask = || Entry::command(ctx, "Ask AI…", "ai::Ask").leaving();
    let mut entries = Vec::new();
    match at.under {
        Under::Image { pos, src } => {
            return image_entries(ctx, pos, src);
        }
        Under::Selection => entries.extend([
            Entry::keyed("Cut", "mod+x", |ctx| ctx.copy_selection(true)),
            Entry::keyed("Copy", "mod+c", |ctx| ctx.copy_selection(false)),
            paste(),
            Entry::Line,
            Entry::More(
                "Format",
                vec![
                    Entry::command(ctx, "Bold", "edit::Bold"),
                    Entry::command(ctx, "Italic", "edit::Italic"),
                    Entry::command(ctx, "Strikethrough", "edit::Strike"),
                    Entry::command(ctx, "Inline Code", "edit::InlineCode"),
                    Entry::Line,
                    Entry::command(ctx, "Paragraph", "edit::Paragraph"),
                    Entry::command(ctx, "Heading 1", "edit::Heading1"),
                    Entry::command(ctx, "Heading 2", "edit::Heading2"),
                    Entry::command(ctx, "Heading 3", "edit::Heading3"),
                    Entry::Line,
                    Entry::command(ctx, "Quote", "edit::Quote"),
                    Entry::command(ctx, "Bullet List", "edit::BulletList"),
                    Entry::command(ctx, "Ordered List", "edit::OrderedList"),
                ],
            ),
            Entry::Line,
            ask(),
            Entry::command(ctx, "Send to Agent", "agent::SendSelection").leaving(),
        ]),
        Under::Link { .. } | Under::Text => entries.extend([
            paste(),
            Entry::keyed("Select All", "mod+a", |ctx| ctx.format("selectAll", Value::Null)),
            Entry::Line,
            ask(),
        ]),
    }
    if at.in_table {
        let table = Entry::More(
            "Table",
            vec![
                Entry::command(ctx, "Add Row Above", "table::AddRowAbove"),
                Entry::command(ctx, "Add Row Below", "table::AddRowBelow"),
                Entry::command(ctx, "Add Column Left", "table::AddColumnLeft"),
                Entry::command(ctx, "Add Column Right", "table::AddColumnRight"),
                Entry::Line,
                Entry::command(ctx, "Delete Row", "table::DeleteRow"),
                Entry::command(ctx, "Delete Column", "table::DeleteColumn"),
            ],
        );
        let first_line = entries.iter().position(|e| matches!(e, Entry::Line)).unwrap_or(entries.len());
        entries.splice(first_line..first_line, [Entry::Line, table]);
    }
    if let Under::Link { href } = at.under {
        let copied = href.clone();
        entries.splice(
            0..0,
            [
                Entry::new("Open Link", move |ctx| ctx.open_link(&href)).leaving(),
                Entry::new("Copy Link", move |ctx| ctx.copy(&copied, "Copied the link")),
                Entry::new("Remove Link", |ctx| ctx.format("unsetLink", Value::Null)),
                Entry::Line,
            ],
        );
    }
    entries
}

fn image_entries(ctx: &Ctx, pos: usize, src: String) -> Vec<Entry> {
    let mut entries = match ctx.document.image_file(&src) {
        Some(file) => {
            let shown = file.clone();
            vec![
                Entry::new("Copy Image", move |ctx| ctx.copy_image(&file)),
                Entry::new("Show in Folder", move |ctx| ctx.show_in_folder(shown.clone())),
            ]
        }
        // On the web, or not there: its address is all there is.
        None => vec![Entry::new("Copy Image Link", move |ctx| ctx.copy(&src, "Copied the image's link"))],
    };
    entries.push(Entry::Line);
    entries.push(Entry::new("Remove Image", move |ctx| {
        if let Some(command) = markdown::command("deleteRange", &serde_json::json!({ "from": pos, "to": pos + 1 })) {
            ctx.document.session.run(&command);
        }
    }));
    entries
}

/// `tab`, agent tab `id` of the strip, with its menu.
pub(super) fn agent_tab(ctx: &Ctx, id: u64, tab: View) -> AnyElement {
    let open = signal(false);
    let of = ctx.clone();
    let entries: Entries = Rc::new(move || {
        let mut entries = vec![Entry::like(&of, "Close", "agent::CloseTab", move |ctx| ctx.close_agent_tabs(|tab| tab == id))];
        if of.panel.ids().len() > 1 {
            entries.push(Entry::new("Close Others", move |ctx| ctx.close_agent_tabs(|tab| tab != id)));
        }
        entries.extend([Entry::Line, Entry::command(&of, "New Agent Tab…", "agent::NewTab").leaving()]);
        entries
    });
    with_menu(ctx, move || open.get(), move |now| open.set(now), entries, |ctx| ctx.panel.focus(), tab)
}

fn source_entries() -> Vec<Entry> {
    let edit = |label, key, command| {
        Entry::keyed(label, key, move |ctx: &Ctx| {
            if let Some(api) = ctx.source_ref.api::<EditorApi>() {
                api.run(command);
            }
        })
    };
    vec![
        edit("Cut", "mod+x", EditorCommand::Cut),
        edit("Copy", "mod+c", EditorCommand::Copy),
        edit("Paste", "mod+v", EditorCommand::Paste),
        Entry::Line,
        edit("Select All", "mod+a", EditorCommand::SelectAll),
    ]
}

impl Ctx {
    fn close_agent_tabs(&self, closes: impl Fn(u64) -> bool) {
        for id in self.panel.ids().into_iter().filter(|id| closes(*id)) {
            self.panel.close(id);
        }
        if self.panel.is_empty() {
            self.panel_shown.set(false);
            self.focus_document();
        } else {
            self.panel.focus();
        }
    }

    /// A right click in the source editor.
    pub(super) fn source_clicked(&self, e: &EditorContextMenuEvent) {
        let Some(api) = self.source_ref.api::<EditorApi>() else { return };
        let at = (e.position.line, e.position.column);
        let inside = api.selections().iter().any(|s| {
            let (a, b) = ((s.anchor.line, s.anchor.column), (s.head.line, s.head.column));
            a != b && a.min(b) <= at && at <= a.max(b)
        });
        if !inside {
            api.set_selections(vec![EditorSelection::caret(e.position)]);
        }
        self.menu_at(Point::new(e.x, e.y));
    }

    /// The document's menu, asked for by a key: at the caret.
    pub(super) fn caret_menu(&self) {
        let caret = if self.source_mode.get_untracked() {
            self.source_ref.api::<EditorApi>().and_then(|api| api.caret_bounds()).map(|b| b.page_bounds)
        } else {
            let at = self.document.point_at(None);
            self.document_menu.at.set(at);
            let head = self.document.session.state().selection().head();
            // With everything selected the end is past the last text.
            (0..=head).rev().take(8).find_map(|pos| self.document.session.page_coords_at_pos(pos))
        };
        if let Some(caret) = caret {
            self.menu_at(Point::new(caret.origin.x, caret.origin.y + caret.size.height));
        }
    }

    /// Opens the document's menu at `page`.
    fn menu_at(&self, page: Point<Points>) {
        let menu = self.document_menu.clone();
        self.ai.owner.run(|| {
            spawn(async move {
                if let Some(pane) = menu.pane.measure().await {
                    menu.point.set(Some(page - pane.page));
                }
            });
        });
    }

    pub(super) fn copy(&self, text: &str, said: &str) {
        drop(set_clipboard_text(text));
        self.say(said);
    }

    fn copy_selection(&self, cut: bool) {
        let Some(item) = self.document.copied() else { return };
        drop(set_clipboard_item(item));
        if cut {
            self.format("deleteSelection", Value::Null);
        }
    }

    /// Pastes as Ctrl+V does, images and formatting included: the system
    /// asks the editor to, so it must have the focus back first.
    fn paste(&self) {
        fn when_focused(ctx: &Ctx, tries: u32) {
            let ctx = ctx.clone();
            set_timeout(Duration::from_millis(15), move || {
                if ctx.document_focused.get_untracked() {
                    crate::platform::paste();
                } else if tries > 0 {
                    when_focused(&ctx, tries - 1);
                }
            });
        }
        when_focused(self, 20);
    }

    fn copy_image(&self, file: &std::path::Path) {
        use base64::Engine;
        match std::fs::read(file) {
            Ok(bytes) => {
                let data = base64::engine::general_purpose::STANDARD.encode(bytes);
                let kind = match file.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
                    Some("jpg") => "jpeg".to_owned(),
                    Some("svg") => "svg+xml".to_owned(),
                    Some(other) => other.to_owned(),
                    None => "png".to_owned(),
                };
                set_clipboard_image(format!("data:image/{kind};base64,{data}"));
                self.say("Copied the image");
            }
            Err(e) => self.say(format!("{}: {e}", file.display())),
        }
    }

    /// Opens what a link in the document goes to: a Markdown file here, the
    /// rest in the system's app for it.
    fn open_link(&self, href: &str) {
        match self.document.linked_file(href) {
            Some(file) if workspace::is_markdown(&file) => self.open_path(file),
            Some(file) => drop(open_path(file)),
            None if href.contains(':') => drop(open_url(href)),
            None => self.say(format!("Nothing to open at {href}")),
        }
    }
}
