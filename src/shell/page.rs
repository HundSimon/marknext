//! Settings and Shortcuts as pages: each takes the document's place in the
//! document's own column, under a title that switches between the two.
//!
//! The document stays mounted under the page, only not shown, so its scroll
//! position, caret, undo history and source text are as they were when the
//! page goes. Nothing on a page edits the document; a command that works on
//! it, run from the palette, brings it back first.

use nsh_core::{
    element::{KeyOptions, KeyScope},
    keymap::{OverFocused, When},
    prelude::*,
};

use super::{Ctx, preferences, shortcuts};
use crate::{settings, ui};

/// A page that shows in the document's place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Settings,
    Shortcuts,
}

impl Page {
    pub(super) fn title(self) -> &'static str {
        match self {
            Page::Settings => "Settings",
            Page::Shortcuts => "Shortcuts",
        }
    }
}

/// From the title bar to the title, so it sits where a post's title does.
const ABOVE_TITLE: f32 = 35.0;

/// Whether command `id` (or palette item) works on the document itself, and
/// so needs it shown. The ones that only open the palette do not yet: what is
/// picked there does, and Escape in it goes back to the page.
fn works_on_document(id: &str) -> bool {
    const PREFIXES: &[&str] =
        &["edit::", "table::", "find::", "ai:", "heading:", "hit:", "blog:link:", "blog:code:", "agent::Send"];
    const OPEN_THE_PALETTE: &[&str] = &["blog::LinkPost", "blog::InsertShortcode"];
    const COMMANDS: &[&str] = &[
        "view::ToggleSourceMode",
        "view::FocusMode",
        "view::FocusDocument",
        "blog::Publish",
        "blog::InsertSummary",
        "blog::ToggleFrontMatter",
    ];
    (PREFIXES.iter().any(|p| id.starts_with(p)) && !OPEN_THE_PALETTE.contains(&id)) || COMMANDS.contains(&id)
}

/// The document's keys that open something else, which work on a page too.
pub(super) const PAGE_KEYS: &[&str] = &[
    "file::New",
    "file::Open",
    "file::QuickOpen",
    "file::OpenFolder",
    "file::RevealSettings",
    "go::Heading",
    "search::InFiles",
    "blog::NewPost",
];

impl Ctx {
    pub(super) fn open_page(&self, page: Page) {
        self.palette.set(None);
        self.show_page(page);
        // The page is not there to focus until this change has rendered.
        self.once_rendered(Ctx::focus_page);
    }

    /// Shows `page` and leaves the focus where it is.
    fn show_page(&self, page: Page) {
        if page == Page::Settings {
            self.refresh_cli_availability();
        }
        self.shortcut_filter.set(String::new());
        self.page.set(Some(page));
        // No file is open in the sidebar's sense while a page shows.
        self.select_in_tree();
    }

    /// Shows `page`, or goes back to the document when it already shows.
    pub(super) fn toggle_page(&self, page: Page) {
        if self.page.get_untracked() == Some(page) {
            self.close_page();
        } else {
            self.open_page(page);
        }
    }

    /// Shows the document again, without moving the focus.
    pub(super) fn leave_page(&self) {
        if self.page.get_untracked().is_none() {
            return;
        }
        self.page.set(None);
        self.select_in_tree();
        // The document takes the focus only once it shows again
        // (`focus_document` waits for that while this is set).
        self.returning.set(true);
        self.once_rendered(|ctx| ctx.returning.set(false));
    }

    /// Goes back to the document.
    pub(super) fn close_page(&self) {
        self.leave_page();
        self.focus_document();
    }

    /// Brings the document back when command `id` works on it, with the focus
    /// unless the command puts that elsewhere.
    pub(super) fn leave_page_for(&self, id: &str) {
        if self.page.get_untracked().is_none() || !works_on_document(id) {
            return;
        }
        self.leave_page();
        let elsewhere = id.starts_with("agent::")
            || id.starts_with("ai:action:")
            || matches!(id, "find::Find" | "find::Replace" | "ai::Ask");
        if !elsewhere {
            self.focus_document();
        }
    }

    /// Focuses the page: the filter on Shortcuts, else the page itself, which
    /// the arrow and page keys then scroll.
    pub(super) fn focus_page(&self) {
        match self.page.get_untracked() {
            Some(Page::Shortcuts) => self.shortcut_filter_ref.focus(),
            Some(Page::Settings) => self.page_ref.focus(),
            None => {}
        }
    }

    /// Escape: clears the filter first, then goes back.
    fn escape_page(&self) {
        if self.shortcut_filter.with_untracked(String::is_empty) {
            self.close_page();
        } else {
            self.shortcut_filter.set(String::new());
        }
    }
}

/// Binds Escape while a page shows, even over its filter field.
pub(super) fn escape_key(ctx: &Ctx) -> impl Fn() -> View + 'static {
    let ctx = ctx.clone();
    move || {
        let ctx = ctx.clone();
        let options = KeyOptions {
            scope: KeyScope::App,
            when: When::Always,
            over_focused: OverFocused::Always,
            ..KeyOptions::default()
        };
        on_key_with("escape", options, move |_| ctx.escape_page());
        view()
    }
}

/// The page over the document's place, made when one opens.
pub(super) fn page_view(ctx: &Ctx) -> impl Fn() -> AnyElement + 'static {
    let ctx = ctx.clone();
    move || {
        let page = ctx.page;
        let column = {
            let width = ctx.column_width;
            move || px(width.get())
        };

        let area = element_ref();
        let focused = ctx.page_focused;
        area.on_focus_in(move || focused.set(true));
        area.on_focus_out(move || focused.set(false));
        cleanup(move || focused.set(false));

        let words = element_ref();
        let words_focused = signal(false);
        words.on_focus_in(move || words_focused.set(true));
        words.on_focus_out(move || words_focused.set(false));
        let word = {
            let ctx = ctx.clone();
            move |what: Page, id: &'static str| {
                let ctx = ctx.clone();
                ui::title_tab(
                    what.title(),
                    id,
                    move || page.get() == Some(what),
                    move || {
                        // The arrow keys press the word they reach, so the
                        // focus stays on the words; Enter goes into the page.
                        if words_focused.get_untracked() && page.get_untracked() != Some(what) {
                            ctx.show_page(what);
                        } else {
                            ctx.open_page(what);
                        }
                    },
                )
            }
        };

        // The text's width, which decides what goes side by side.
        let width = signal((ctx.column_width.get_untracked() - 64.0).min(window().width.0 - 64.0));
        let strip = {
            let ctx = ctx.clone();
            move || match page.get() {
                Some(Page::Shortcuts) => untracked(|| shortcuts::strip(&ctx)),
                _ => {
                    let edit = ctx.clone();
                    ui::file_link("More options in", "settings.json", "settings:edit-settings", move || {
                        edit.edit_config_file(settings::SETTINGS_FILE, "{}\n")
                    })
                    .into_element()
                }
            }
        };
        let keymap_link = {
            let ctx = ctx.clone();
            move || {
                let edit = ctx.clone();
                ui::file_link("Change keys in", "keymap.json", "shortcuts:edit-keymap", move || {
                    edit.edit_config_file(settings::KEYMAP_FILE, "[]\n")
                })
            }
        };
        let back = {
            let (close, title) = (ctx.clone(), ctx.title);
            ui::back_link(move || format!("Back to {}", title.get()), "page:back", ctx.shortcut_hints, move || close.close_page())
        };

        let header = view()
            .w_full()
            .max_w(column.clone())
            .flex_shrink_0()
            .px_8()
            .pt(px(ABOVE_TITLE))
            .child(
                view().element_ref(&words).child(
                    ui::title_tabs("Page").child(word(Page::Settings, "page:settings")).child(word(Page::Shortcuts, "page:shortcuts")),
                ),
            )
            .child(
                view()
                    .mt(px(12.0))
                    .min_h(px(24.0))
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(18.0))
                    .gap_y(px(4.0))
                    // Takes the room the links leave, and a line of its own
                    // when that is too little.
                    .child(view().flex_1().min_w(px(180.0)).flex_row().items_center().child(dynamic(strip)))
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .max_w(relative(1.0))
                            .gap_x(px(18.0))
                            .gap_y(px(4.0))
                            .child(when(move || page.get() == Some(Page::Shortcuts), keymap_link))
                            .child(back),
                    ),
            )
            .child(ui::hairline().mt(px(17.0)));

        let body = {
            let ctx = ctx.clone();
            move || match page.get() {
                Some(Page::Settings) => untracked(|| preferences::settings_page(&ctx, width)),
                Some(Page::Shortcuts) => untracked(|| shortcuts::shortcuts_page(&ctx, width)),
                None => view().into_element(),
            }
        };
        let offset = ctx.page_scroll.clone();

        view()
            .absolute()
            .inset(px(0.0))
            .items_center()
            .element_ref(&area)
            .test_id("page")
            .child(header)
            .child(
                scroll()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.0))
                    .element_ref(&ctx.page_scroll_ref)
                    .on_scroll(move |e: &ScrollEvent| offset.set((e.offset.y.0, e.size.height.0)))
                    .test_id("page:body")
                    .child(
                        view()
                            .w_full()
                            .items_center()
                            .element_ref(&ctx.page_ref)
                            .focusable(true)
                            .label(move || SharedString::from(page.get().map_or("", Page::title)))
                            .child(
                                view().w_full().max_w(column).px_8().child(
                                    view()
                                        .w_full()
                                        .on_layout(move |b: &Bounds<Points>| {
                                            if b.size.width.0 != width.get_untracked() {
                                                width.set(b.size.width.0);
                                            }
                                        })
                                        .child(dynamic(body)),
                                ),
                            ),
                    ),
            )
            .into_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{COMMANDS, Region};

    #[test]
    fn the_keys_a_page_keeps_are_document_commands_that_leave_it_alone() {
        for id in PAGE_KEYS {
            let spec = COMMANDS.iter().find(|c| c.id == *id).unwrap_or_else(|| panic!("no command {id}"));
            assert_eq!(spec.region, Region::Document, "{id}");
            assert!(!works_on_document(id), "{id}");
        }
    }

    #[test]
    fn commands_on_the_text_bring_it_back_and_the_others_do_not() {
        for id in ["edit::Bold", "find::Find", "ai::Ask", "ai::Apply", "ai:action:Shorten", "heading:12", "view::FocusMode", "agent::SendSelection"] {
            assert!(works_on_document(id), "{id}");
        }
        for id in ["file::Save", "settings::Open", "view::WiderColumn", "agent:new:Claude", "doc::KeepMine", "view::ShowFiles", "blog::LinkPost"] {
            assert!(!works_on_document(id), "{id}");
        }
    }
}
