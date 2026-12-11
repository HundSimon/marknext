//! The Shortcuts page (`Ctrl+Shift+/` / `⇧⌘/`), which shows in the document's
//! place: every key that does something, grouped by the keys held down with
//! it, so each row names only the last one. It follows the live bindings (the
//! defaults merged with `keymap.json`) and adds the editor's own keys. The
//! filter also finds the commands no key runs.

use nsh_base::{input, theme};
use nsh_core::{
    element::{KeyOptions, KeyScope},
    keymap::{Keystroke, Modifiers, OverFocused, When},
    platform::Os,
    prelude::*,
};

use super::Ctx;
use crate::{
    commands::{self, Binding, COMMANDS, Region},
    matching::{Closeness, Query},
    ui,
};

/// The order of the commands under one heading, by what they are about.
const TOPICS: &[&str] = &["File", "Go", "Edit", "Format", "Table", "Blog", "View", "AI", "Agent"];

const HEADING_HEIGHT: f32 = 28.0;
const ROW_HEIGHT: f32 = 24.0;
const GROUP_GAP: f32 = 14.0;
const COLUMN_GAP: f32 = 26.0;
/// The narrowest a column gets before there is one fewer.
const COLUMN_MIN: f32 = 212.0;
const MAX_COLUMNS: usize = 4;

/// What a row shows as its keys.
#[derive(Debug, Clone, PartialEq)]
enum Keys {
    /// No key runs it.
    None,
    /// Keycaps, and the whole shortcut in words for screen readers.
    Caps(Vec<String>, String),
    /// The first and the last of a run of keys (`1` to `6`).
    Run(String, String),
}

#[derive(Debug, Clone, PartialEq)]
struct Row {
    label: String,
    keys: Keys,
    /// It works in the agent panel too.
    everywhere: bool,
    /// What a filter term may be a part of.
    words: String,
    /// The shortcut's keys by every name, lowercased, for the filter.
    names: Vec<String>,
}

/// The rows under one heading.
#[derive(Debug, Clone, PartialEq)]
struct Group {
    heading: Heading,
    rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq)]
enum Heading {
    /// "Hold" and the keys to hold.
    Hold(Vec<String>),
    Words(&'static str),
}

/// The keys of commands that a key runs only in one place, whatever the
/// keymap says.
fn contextual_key(id: &str) -> Option<&'static str> {
    match id {
        "find::Close" | "ai::Cancel" => Some("escape"),
        "ai::Apply" => Some("enter"),
        "ai::ApplyOther" => Some("alt+enter"),
        _ => None,
    }
}

/// Where the group of `held` keys goes: the ones used most come first.
fn rank(held: Modifiers, apple: bool) -> (u8, bool, bool, bool, bool) {
    let (primary, other) = if apple { (held.cmd, held.ctrl) } else { (held.ctrl, held.cmd) };
    let place = match (other, primary, held.alt, held.shift) {
        (false, true, false, false) => 0,
        (false, true, false, true) => 1,
        (false, false, false, true) => 2,
        (false, true, true, false) => 3,
        (false, false, true, false) => 4,
        (false, false, true, true) => 5,
        (false, true, true, true) => 6,
        (true, ..) => 7,
        (false, false, false, false) => 8,
    };
    (place, held.ctrl, held.alt, held.shift, held.cmd)
}

/// Every name of `stroke`'s keys, lowercased: as they are shown and as the
/// keymap file has them.
fn key_names(raw: &str, tokens: &[String], apple: bool) -> Vec<String> {
    let mut names: Vec<String> = tokens.iter().map(|t| t.to_lowercase()).collect();
    for part in raw.to_lowercase().split('+').filter(|p| !p.is_empty()) {
        let part = match part {
            "mod" if apple => "cmd",
            "mod" => "ctrl",
            other => other,
        };
        if !names.iter().any(|n| n == part) {
            names.push(part.to_owned());
        }
    }
    names
}

/// All groups, in order, the commands without a key last.
fn groups(bindings: &[Binding], target_os: Os, apple: bool) -> Vec<Group> {
    /// The held keys, the topic's place and the row.
    type Placed = (Modifiers, usize, Row);
    let topic = |group: &str| TOPICS.iter().position(|t| *t == group).unwrap_or(TOPICS.len());
    let mut placed: Vec<Placed> = Vec::with_capacity(COMMANDS.len());
    let mut contextual = Vec::new();
    let mut without = Vec::new();

    let stroke = |label: &str, group: &str, raw: &str, everywhere: bool, whole: bool| -> Option<Placed> {
        let stroke = Keystroke::parse_with(raw, apple).ok()?;
        let tokens = commands::key_tokens(stroke, target_os, apple);
        let names = key_names(raw, &tokens, apple);
        let caps = if whole { tokens } else { tokens.last().cloned().into_iter().collect() };
        let row = Row {
            label: label.to_owned(),
            keys: Keys::Caps(caps, stroke.label(target_os, apple)),
            everywhere,
            words: format!("{label} {group}").to_lowercase(),
            names,
        };
        Some((stroke.modifiers, topic(group), row))
    };

    placed.extend(stroke("Undo", "Edit", "mod+z", false, false));
    placed.extend(stroke("Redo", "Edit", "mod+shift+z", false, false));
    for spec in COMMANDS {
        let everywhere = spec.region == Region::Global;
        let keys = commands::shortcuts(bindings, spec.id);
        if keys.is_empty() {
            match contextual_key(spec.id) {
                Some(raw) => contextual.extend(stroke(spec.label, spec.group, raw, false, true).map(|(.., row)| row)),
                None => without.push(Row {
                    label: spec.label.to_owned(),
                    keys: Keys::None,
                    everywhere: false,
                    words: format!("{} {}", spec.label, spec.group).to_lowercase(),
                    names: Vec::new(),
                }),
            }
        }
        placed.extend(keys.into_iter().filter_map(|raw| stroke(spec.label, spec.group, raw, everywhere, false)));
    }
    placed.push((
        Modifiers::default(),
        topic("Blog"),
        Row {
            label: "Link to another post".to_owned(),
            keys: Keys::Caps(vec!["[[".to_owned()], "[[".to_owned()),
            everywhere: false,
            words: "link to another post (in a blog)".to_owned(),
            names: vec!["[[".to_owned(), "[".to_owned()],
        },
    ));
    for (label, group, raw) in [("Complete tag or category", "Blog", "tab"), ("Restart ended agent", "Agent", "enter")] {
        contextual.extend(stroke(label, group, raw, false, true).map(|(.., row)| row));
    }

    // Those that work everywhere go last in each group; the sort is stable,
    // so within a topic the commands keep their own order.
    placed.sort_by_key(|(held, topic, row)| (rank(*held, apple), row.everywhere, *topic));
    let mut groups: Vec<(Modifiers, Group)> = Vec::new();
    for (held, _, row) in placed {
        match groups.last_mut() {
            Some((of, group)) if *of == held => group.rows.push(row),
            _ => {
                let keys = held_tokens(held, target_os, apple);
                let heading = if keys.is_empty() { Heading::Words("On their own") } else { Heading::Hold(keys) };
                groups.push((held, Group { heading, rows: vec![row] }));
            }
        }
    }
    let mut groups: Vec<Group> = groups.into_iter().map(|(_, g)| g).collect();
    for group in &mut groups {
        merge_headings(&mut group.rows);
    }
    groups.push(Group { heading: Heading::Words("In certain places"), rows: contextual });
    groups.push(Group { heading: Heading::Words("No shortcut"), rows: without });
    groups.retain(|g| !g.rows.is_empty());
    groups
}

/// The names of `held` alone: those of a shortcut with them, less its key.
fn held_tokens(held: Modifiers, target_os: Os, apple: bool) -> Vec<String> {
    let Ok(mut stroke) = Keystroke::parse_with("a", apple) else { return Vec::new() };
    stroke.modifiers = held;
    let mut tokens = commands::key_tokens(stroke, target_os, apple);
    tokens.pop();
    tokens
}

/// Puts Heading 1 to 6 in one row when their keys are 1 to 6.
fn merge_headings(rows: &mut Vec<Row>) {
    let is = |row: &Row, n: usize| {
        row.label == format!("Heading {n}") && matches!(&row.keys, Keys::Caps(caps, _) if *caps == [n.to_string()])
    };
    let Some(at) = rows.windows(6).position(|w| w.iter().enumerate().all(|(i, row)| is(row, i + 1))) else { return };
    let six: Vec<Row> = rows.drain(at..at + 6).collect();
    let mut names = Vec::new();
    for name in six.iter().flat_map(|r| &r.names) {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    let one = Row {
        label: "Heading 1 to 6".to_owned(),
        keys: Keys::Run("1".to_owned(), "6".to_owned()),
        everywhere: six[0].everywhere,
        words: six.iter().map(|r| r.words.as_str()).collect::<Vec<_>>().join(" "),
        names,
    };
    rows.insert(at, one);
}

impl Row {
    /// Whether every term of `query` is in the command or its keys, with a
    /// slip in it when `near`. A term with a `+` is a shortcut (`ctrl+b`):
    /// all of its keys have to be there.
    fn matches(&self, query: &str, near: bool) -> bool {
        let slipped = |term: &str| near && Query::new(term).rate(&self.words.chars().collect::<Vec<_>>(), Closeness::Near, false).is_some();
        query.to_lowercase().split_whitespace().all(|term| {
            let keys: Vec<&str> = term.split('+').filter(|k| !k.is_empty()).collect();
            if term.contains('+') && !keys.is_empty() {
                return keys.iter().all(|k| self.names.iter().any(|n| n == k));
            }
            self.words.contains(term) || self.names.iter().any(|n| if term.chars().count() == 1 { n == term } else { n.starts_with(term) }) || slipped(term)
        })
    }
}

/// The groups `query` leaves; without one, those with keys. A misspelled
/// query leaves those it is close to.
fn narrowed(groups: &[Group], query: &str) -> Vec<Group> {
    let found = narrowed_to(groups, query, false);
    if found.is_empty() { narrowed_to(groups, query, true) } else { found }
}

fn narrowed_to(groups: &[Group], query: &str, near: bool) -> Vec<Group> {
    let all = query.trim().is_empty();
    groups
        .iter()
        .filter_map(|group| {
            let rows: Vec<Row> =
                group.rows.iter().filter(|r| if all { r.keys != Keys::None } else { r.matches(query, near) }).cloned().collect();
            (!rows.is_empty()).then(|| Group { heading: group.heading.clone(), rows })
        })
        .collect()
}

fn height(groups: &[Group]) -> f32 {
    let rows: usize = groups.iter().map(|g| g.rows.len()).sum();
    rows as f32 * ROW_HEIGHT + groups.len() as f32 * HEADING_HEIGHT + groups.len().saturating_sub(1) as f32 * GROUP_GAP
}

/// Splits `groups`, in their order, into at most `count` columns whose
/// tallest is as short as it can be.
fn columns(groups: &[Group], count: usize) -> Vec<&[Group]> {
    /// The tallest column and where each one after the first starts.
    fn best(groups: &[Group], count: usize) -> (f32, Vec<usize>) {
        let mut found = (height(groups), Vec::new());
        if count > 1 {
            for at in 1..groups.len() {
                let first = height(&groups[..at]);
                if first >= found.0 {
                    break;
                }
                let (rest, starts) = best(&groups[at..], count - 1);
                if first.max(rest) < found.0 {
                    found = (first.max(rest), std::iter::once(at).chain(starts.iter().map(|s| s + at)).collect());
                }
            }
        }
        found
    }
    let (_, starts) = best(groups, count);
    let mut out = Vec::new();
    let mut from = 0;
    for to in starts.into_iter().chain([groups.len()]) {
        if to > from {
            out.push(&groups[from..to]);
        }
        from = to;
    }
    out
}

fn column_count(width: f32) -> usize {
    (((width + COLUMN_GAP) / (COLUMN_MIN + COLUMN_GAP)) as usize).clamp(1, MAX_COLUMNS)
}

fn note(content: &'static str) -> Text {
    text(content).text_size(Points(12.0)).line_height(px(18.0)).text_color(move || theme().muted_foreground)
}

/// The mark of a command that works in the agent panel too.
fn mark() -> View {
    view().w(px(4.0)).h(px(4.0)).flex_shrink_0().rounded(px(2.0)).bg(move || theme().muted_foreground)
}

fn heading_view(heading: &Heading, apple: bool) -> View {
    let row = view().flex_row().items_center().h(px(HEADING_HEIGHT)).gap(px(6.0));
    match heading {
        Heading::Hold(keys) => row.child(note("Hold")).child(ui::kbd_row(keys, apple, None)),
        Heading::Words(words) => row.child(note(words)),
    }
}

fn row_view(row: &Row, apple: bool) -> View {
    let mut name = view().flex_1().min_w(px(0.0)).flex_row().items_center().gap(px(5.0)).child(
        text(row.label.clone()).flex_shrink(1.0).min_w(px(0.0)).text_size(Points(13.0)).line_height(px(20.0)),
    );
    if row.everywhere {
        name = name.child(mark());
    }
    let line = view().flex_row().items_center().min_h(px(ROW_HEIGHT)).py(px(2.0)).gap(px(8.0)).child(name);
    match &row.keys {
        Keys::None => line,
        Keys::Caps(caps, spoken) => line.child(ui::kbd_row(caps, apple, Some(spoken.clone()))),
        Keys::Run(first, last) => line.child(
            view()
                .flex_row()
                .items_center()
                .flex_shrink_0()
                .gap(px(4.0))
                .child(ui::kbd(first.clone()))
                .child(note("to").text_size(Points(11.0)))
                .child(ui::kbd(last.clone())),
        ),
    }
}

/// The filter, under the page's title.
pub(super) fn strip(ctx: &Ctx) -> AnyElement {
    let query = ctx.shortcut_filter;
    let focused = signal(false);
    let scrolls = ctx.clone();
    // The list scrolls under the filter, which keeps the focus.
    let keys = move || {
        for (key, by) in [("down", Err(40.0)), ("up", Err(-40.0)), ("pagedown", Ok(0.875)), ("pageup", Ok(-0.875))] {
            let ctx = scrolls.clone();
            let options = KeyOptions {
                scope: KeyScope::App,
                when: When::Always,
                over_focused: OverFocused::Always,
                ..KeyOptions::default()
            };
            on_key_with(key, options, move |_| {
                let (at, shown) = ctx.page_scroll.get();
                let by: f32 = match by {
                    Ok(pages) => pages * shown,
                    Err(points) => points,
                };
                ctx.page_scroll_ref.scroll_to(Point { x: Points(0.0), y: Points((at + by).max(0.0)) }, false);
            });
        }
        view()
    };
    let palette = ctx.palette;
    view()
        .flex_1()
        .min_w(px(0.0))
        .child(
            input()
                .value(move || query.get())
                .placeholder("Filter by command or key…")
                .label("Filter shortcuts")
                .test_id("shortcuts:filter")
                .element_ref(&ctx.shortcut_filter_ref)
                .w_full()
                .h(px(24.0))
                .px_0()
                .text_size(Points(13.0))
                .border_color(ui::clear_color())
                .bg(ui::clear_color())
                .on_focus(move || focused.set(true))
                .on_blur(move || focused.set(false))
                .on_change(move |v: &str| query.set(v.to_owned())),
        )
        .child(when(move || focused.get() && palette.with(Option::is_none), keys))
        .into_element()
}

/// The Shortcuts page under its title; `width` is its text's width.
pub(super) fn shortcuts_page(ctx: &Ctx, width: Signal<f32>) -> AnyElement {
    let apple = apple_keys();
    let all = groups(&ctx.bindings, os(), apple);
    let query = ctx.shortcut_filter;
    let shown = computed(move || narrowed(&all, &query.get()));
    let count = computed(move || column_count(width.get()));
    view()
        .pt(px(14.0))
        .pb(px(40.0))
        .test_id("shortcuts")
        .child(dynamic(move || {
            let groups = shown.get();
            if groups.is_empty() {
                return view().py(px(32.0)).items_center().child(note("No shortcuts match that filter"));
            }
            let marked = groups.iter().any(|g| g.rows.iter().any(|r| r.everywhere));
            let count = count.get();
            let filled = columns(&groups, count);
            let empty = count - filled.len();
            let mut page = view().flex_row().gap_x(px(COLUMN_GAP));
            for (i, groups) in filled.into_iter().enumerate() {
                let mut column = view().flex_1().min_w(px(0.0));
                for (j, group) in groups.iter().enumerate() {
                    let heading = heading_view(&group.heading, apple);
                    column = column.child(if j == 0 { heading } else { heading.mt(px(GROUP_GAP)) });
                    for row in &group.rows {
                        column = column.child(row_view(row, apple));
                    }
                }
                if i == 0 && marked {
                    column = column.child(
                        view().flex_row().items_center().gap(px(6.0)).mt(px(18.0)).child(mark()).child(note("Also in the agent panel")),
                    );
                }
                page = page.child(column);
            }
            // A short result keeps the columns' width.
            for _ in 0..empty {
                page = page.child(view().flex_1());
            }
            page
        }))
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults(apple: bool) -> Vec<Group> {
        let (bindings, _) = commands::keymap(None, apple);
        groups(&bindings, if apple { Os::MacOs } else { Os::Linux }, apple)
    }

    fn hold(keys: &[&str]) -> Heading {
        Heading::Hold(keys.iter().map(|k| (*k).to_owned()).collect())
    }

    #[test]
    fn every_command_is_listed_under_the_keys_it_is_held_with() {
        let groups = defaults(false);
        assert_eq!(groups[0].heading, hold(&["Ctrl"]));
        assert_eq!(groups[1].heading, hold(&["Ctrl", "Shift"]));
        let listed: String = groups.iter().flat_map(|g| &g.rows).map(|r| r.words.as_str()).collect::<Vec<_>>().join("\n");
        for spec in COMMANDS {
            assert!(listed.contains(&spec.label.to_lowercase()), "{} is missing", spec.label);
        }
        let bold = groups[0].rows.iter().find(|r| r.label == "Bold").expect("Bold is held with Ctrl");
        assert_eq!(bold.keys, Keys::Caps(vec!["B".into()], "Ctrl+B".into()));
    }

    #[test]
    fn macos_groups_by_its_own_symbols() {
        let groups = defaults(true);
        assert_eq!(groups[0].heading, hold(&["⌘"]));
        assert!(groups.iter().all(|g| g.heading != hold(&["Ctrl"])));
    }

    #[test]
    fn six_headings_take_one_row_only_while_their_keys_are_a_run() {
        let count = |groups: &[Group]| groups.iter().flat_map(|g| &g.rows).filter(|r| r.label.starts_with("Heading ")).count();
        assert_eq!(count(&defaults(false)), 1);
        let keymap = r#"[{ "key": "mod+3", "command": "-edit::Heading3" }, { "key": "mod+alt+9", "command": "edit::Heading3" }]"#;
        let (bindings, _) = commands::keymap(Some(keymap), false);
        assert_eq!(count(&groups(&bindings, Os::Linux, false)), 6);
    }

    #[test]
    fn the_filter_finds_commands_keys_and_whole_shortcuts() {
        let groups = defaults(false);
        let labels = |query: &str| -> Vec<String> { narrowed(&groups, query).into_iter().flat_map(|g| g.rows).map(|r| r.label).collect() };
        assert_eq!(labels("ctrl+b"), ["Bold"]);
        assert_eq!(labels("heading 3"), ["Heading 1 to 6"]);
        assert!(labels("esc").contains(&"Close the Find Bar".to_owned()));
        assert!(labels("export").iter().any(|l| l.contains("Export")), "a command without a key is found");
        assert!(labels("zzz").is_empty());
        assert!(labels("serach").contains(&"Search in Files…".to_owned()), "a slip is forgiven");
        assert!(narrowed(&groups, "  ").iter().all(|g| g.heading != Heading::Words("No shortcut")));
    }

    #[test]
    fn columns_keep_the_order_and_balance() {
        let groups = narrowed(&defaults(false), "");
        for count in 1..=4 {
            let split = columns(&groups, count);
            assert!(split.len() <= count);
            assert_eq!(split.concat(), groups);
        }
        let three = columns(&groups, 3);
        assert_eq!(three.len(), 3);
        assert_eq!(three[1][0].heading, hold(&["Ctrl", "Shift"]));
        assert_eq!((column_count(696.0), column_count(536.0), column_count(416.0)), (3, 2, 1));
    }
}
