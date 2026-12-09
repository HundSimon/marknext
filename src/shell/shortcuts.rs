//! The keyboard shortcuts reference modal (`Ctrl+Shift+/` / `⇧⌘/`): a live,
//! searchable list of every command and its active bindings from the defaults
//! merged with `keymap.json`, plus built-in editor and contextual keys.

use nsh_base::{dialog, input, theme};
use nsh_core::{
    element::{KeyOptions, KeyScope},
    keymap::{OverFocused, When},
    platform::Os,
    prelude::*,
};

use super::Ctx;
use crate::{
    commands::{self, Binding, COMMANDS},
    settings, ui,
};

/// Breakpoint below which modal outer padding tightens for narrow windows.
const COMPACT_WIDTH: f32 = 580.0;

/// Display order of command groups in the reference.
const GROUP_ORDER: &[&str] = &["File", "Go", "Edit", "Format", "Table", "View", "Agent", "AI", "Blog"];

#[derive(Clone)]
enum KeyDisplay {
    /// A keystroke string parsed and formatted for the active platform.
    Stroke(String),
    /// A literal non-keystroke trigger such as `[[`.
    Literal(&'static str),
}

#[derive(Clone)]
struct ShortcutRow {
    label: String,
    group: &'static str,
    scope: &'static str,
    keys: Vec<KeyDisplay>,
    search: String,
}

impl Ctx {
    pub(super) fn open_shortcuts(&self) {
        self.settings_open.set(false);
        self.palette.set(None);
        self.shortcuts_open.set(true);
    }

    pub(super) fn toggle_shortcuts(&self) {
        if self.shortcuts_open.get_untracked() {
            self.close_shortcuts();
        } else {
            self.open_shortcuts();
        }
    }

    fn close_shortcuts(&self) {
        self.shortcuts_open.set(false);
        self.focus_document();
    }
}

fn contextual_fallback(id: &str) -> Option<&'static str> {
    match id {
        "find::Close" | "ai::Cancel" => Some("escape"),
        "ai::Apply" => Some("enter"),
        "ai::ApplyOther" => Some("alt+enter"),
        _ => None,
    }
}

fn build_rows(bindings: &[Binding], target_os: Os, apple: bool) -> Vec<ShortcutRow> {
    let mut rows = Vec::with_capacity(COMMANDS.len() + 6);

    let key_search_text = |keys: &[KeyDisplay]| -> String {
        keys.iter()
            .filter_map(|k| match k {
                KeyDisplay::Stroke(raw) => {
                    let formatted = commands::format_label(raw, target_os, apple).unwrap_or_default();
                    Some(format!("{raw} {formatted}"))
                }
                KeyDisplay::Literal(lit) => Some((*lit).to_owned()),
            })
            .collect::<Vec<_>>()
            .join(" ")
    };

    for &group in GROUP_ORDER {
        for spec in COMMANDS.iter().filter(|c| c.group == group) {
            let mut keys: Vec<KeyDisplay> = commands::shortcuts(bindings, spec.id)
                .into_iter()
                .map(|k| KeyDisplay::Stroke(k.to_owned()))
                .collect();
            if keys.is_empty()
                && let Some(fallback) = contextual_fallback(spec.id)
            {
                keys.push(KeyDisplay::Stroke(fallback.to_owned()));
            }
            let scope = spec.region.label();
            let search = format!("{} {} {} {}", spec.label, group, scope, key_search_text(&keys)).to_lowercase();
            rows.push(ShortcutRow {
                label: spec.label.to_owned(),
                group,
                scope,
                keys,
                search,
            });
        }
    }

    let extras: &[(&str, &str, KeyDisplay)] = &[
        ("Undo", "Document", KeyDisplay::Stroke("mod+z".to_owned())),
        ("Redo", "Document", KeyDisplay::Stroke("mod+shift+z".to_owned())),
        ("Link to another post (in a blog)", "Document", KeyDisplay::Literal("[[")),
        ("Complete tag or category", "Front matter", KeyDisplay::Stroke("tab".to_owned())),
        ("Restart ended agent", "Agent panel", KeyDisplay::Stroke("enter".to_owned())),
    ];
    for (label, scope, key) in extras {
        let keys = vec![key.clone()];
        let group = "Editor & Contextual";
        let search = format!("{label} {group} {scope} {}", key_search_text(&keys)).to_lowercase();
        rows.push(ShortcutRow {
            label: (*label).to_owned(),
            group,
            scope,
            keys,
            search,
        });
    }

    rows
}

fn render_keys(keys: &[KeyDisplay]) -> AnyElement {
    if keys.is_empty() {
        return text("Palette only")
            .text_xs()
            .flex_shrink_0()
            .text_color(move || theme().muted_foreground)
            .into_element();
    }
    let mut row = view().flex_row().items_center().gap_2().flex_shrink_0();
    for (i, key) in keys.iter().enumerate() {
        if i > 0 {
            row = row.child(text("or").text_xs().text_color(move || theme().muted_foreground));
        }
        match key {
            KeyDisplay::Stroke(raw) => {
                if let Some(badges) = ui::shortcut_keys(raw) {
                    row = row.child(badges);
                }
            }
            KeyDisplay::Literal(lit) => {
                row = row.child(ui::literal_keys(&[lit]));
            }
        }
    }
    row.into_element()
}

fn render_row(entry: &ShortcutRow) -> View {
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .px_3()
        .py_2()
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_2()
                .child(text(entry.label.clone()).text_xs().font_weight(FontWeight::MEDIUM).truncate())
                .child(
                    text(entry.scope)
                        .text_xs()
                        .flex_shrink_0()
                        .text_color(move || theme().muted_foreground)
                        .opacity(0.75),
                ),
        )
        .child(render_keys(&entry.keys))
}

/// The searchable Keyboard Shortcuts modal, built each time it opens.
pub(super) fn shortcuts_dialog(ctx: &Ctx) -> impl Fn() -> AnyElement + 'static {
    let ctx = ctx.clone();
    move || {
        let rows = std::rc::Rc::new(build_rows(&ctx.bindings, os(), apple_keys()));
        let bound_total = rows.iter().filter(|r| !r.keys.is_empty()).count();
        let query = signal(String::new());
        let compact_viewport = computed(move || window().width.0 < COMPACT_WIDTH);
        let show_hints = ctx.shortcut_hints;

        let filtered = {
            let rows = rows.clone();
            computed(move || {
                let q = query.get();
                let terms: Vec<String> = q.split_whitespace().map(str::to_lowercase).collect();
                rows.iter()
                    .enumerate()
                    .filter(|(_, row)| terms.iter().all(|t| row.search.contains(t)))
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>()
            })
        };

        let summary = move || {
            let q = query.get();
            if q.trim().is_empty() {
                format!("{bound_total} shortcuts")
            } else {
                match filtered.with(Vec::len) {
                    0 => "No matches".to_owned(),
                    1 => "1 match".to_owned(),
                    n => format!("{n} matches"),
                }
            }
        };

        let body_content = {
            let rows = rows.clone();
            dynamic(move || {
                let indices = filtered.get();
                if indices.is_empty() {
                    return view()
                        .py_8()
                        .items_center()
                        .justify_center()
                        .child(
                            text("No shortcuts match that filter")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        )
                        .into_element();
                }

                let mut container = view().gap_4();
                let mut current_group: Option<&'static str> = None;
                let mut current_card: Option<View> = None;

                let flush = |container: View, group: Option<&'static str>, card: Option<View>| -> View {
                    match (group, card) {
                        (Some(heading), Some(card)) => container.child(
                            view()
                                .gap_2()
                                .child(
                                    text(heading)
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(card),
                        ),
                        _ => container,
                    }
                };

                for idx in indices {
                    let row = &rows[idx];
                    if current_group != Some(row.group) {
                        container = flush(container, current_group, current_card.take());
                        current_group = Some(row.group);
                        current_card = Some(ui::card().child(render_row(row)));
                    } else if let Some(card) = current_card.take() {
                        current_card = Some(card.child(ui::hairline()).child(render_row(row)));
                    }
                }
                container = flush(container, current_group, current_card.take());
                container.into_element()
            })
        };

        let (cancel, close_btn, close_key, edit_keymap) = (ctx.clone(), ctx.clone(), ctx.clone(), ctx.clone());
        // Bind Escape while the modal is open (even with the filter input
        // focused): first press clears an active filter, second closes.
        on_key_with(
            "escape",
            KeyOptions {
                scope: KeyScope::App,
                when: When::Always,
                over_focused: OverFocused::Always,
                ..KeyOptions::default()
            },
            move |_| {
                if !query.get_untracked().is_empty() {
                    query.set(String::new());
                } else {
                    close_key.close_shortcuts();
                }
            },
        );
        let filter_input = input()
            .value(move || query.get())
            .placeholder("Filter by command, group, or key…")
            .auto_focus(true)
            .test_id("shortcuts:filter")
            .flex_1()
            .min_w(px(0.0))
            .h(px(28.0))
            .px_2()
            .text_sm()
            .rounded(move || theme().radius)
            .border_1()
            .border_color(move || theme().border)
            .bg(move || theme().background)
            .on_change(move |v: &str| query.set(v.to_owned()));

        let esc_hint = when(show_hints, move || {
            ui::shortcut_keys("escape")
                .map(|k| ui::key_hint(k, "closes").into_element())
                .unwrap_or_else(|| view().into_element())
        });

        dialog()
            .animation(ModalAnimation::Fade)
            .on_cancel(move || cancel.close_shortcuts())
            .child(
                view()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .p(move || px(if compact_viewport.get() { 12.0 } else { 24.0 }))
                    .child(
                        view()
                            .w_full()
                            .max_w(px(640.0))
                            .h(px(480.0))
                            .max_h(relative(1.0))
                            .rounded(move || theme().radius)
                            .border_1()
                            .border_color(move || theme().border)
                            .bg(move || theme().popover)
                            .overflow_hidden()
                            .test_id("shortcuts")
                            .child(
                                view()
                                    .flex_row()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_3()
                                    .px_5()
                                    .h(px(46.0))
                                    .border_b_1()
                                    .border_color(move || theme().border)
                                    .child(text("Keyboard Shortcuts").text_sm().font_weight(FontWeight::SEMIBOLD).flex_1())
                                    .child(esc_hint)
                                    .child(
                                        ui::quiet_button("×", "shortcuts:close", "Close keyboard shortcuts", || false, move || {
                                            close_btn.close_shortcuts()
                                        })
                                        .tooltip(ui::shortcut_tooltip("Close", Some("escape".into()), show_hints)),
                                    ),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_3()
                                    .px_4()
                                    .py_2()
                                    .border_b_1()
                                    .border_color(move || theme().border)
                                    .child(filter_input)
                                    .child(
                                        text(summary)
                                            .test_id("shortcuts:count")
                                            .text_xs()
                                            .flex_shrink_0()
                                            .text_color(move || theme().muted_foreground),
                                    ),
                            )
                            .child(
                                scroll()
                                    .flex_1()
                                    .min_h(px(0.0))
                                    .test_id("shortcuts:body")
                                    .child(view().px_4().py_3().child(body_content)),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_2()
                                    .px_4()
                                    .py_2()
                                    .bg(move || theme().muted)
                                    .border_t_1()
                                    .border_color(move || theme().border)
                                    .child(ui::inline_link("keymap.json", "shortcuts:edit-keymap", move || {
                                        edit_keymap.edit_config_file(settings::KEYMAP_FILE, "[]\n")
                                    }))
                                    .child(
                                        text("Custom bindings apply on next start")
                                            .text_xs()
                                            .flex_1()
                                            .truncate()
                                            .text_color(move || theme().muted_foreground),
                                    ),
                            ),
                    ),
            )
            .into_element()
    }
}
