//! The app's look: theme tokens (`theme.json`, shadcn's `cssVars` over
//! nsh's defaults, light and dark following the system) and the
//! document's typography as `RichEditor` part classes.

use std::collections::BTreeMap;

use nsh_base::{
    ButtonElement, TabElement, TabsElement, TooltipElement, button, rich_editor::view::RichEditorClasses, tab, tabs, theme,
    tokens_of, tooltip,
};
use nsh_core::{
    color::{Hsla, rgba},
    element::{AdaptiveColor, desktop::current_window},
    geometry::Axis,
    prelude::*,
};

use crate::commands;

/// The theme file, as `nsh.json` names it.
pub const THEME: &str = include_str!("../../theme.json");

/// The width of the text column, in points, until it is changed.
pub const COLUMN_WIDTH: f32 = 760.0;
/// The narrowest and widest the text column can be set to, and the step
/// the Wider and Narrower commands take.
pub const COLUMN_MIN: f32 = 480.0;
pub const COLUMN_MAX: f32 = 2400.0;
pub const COLUMN_STEP: f32 = 80.0;

/// Named reading-width presets offered in Settings.
pub const COLUMN_PRESETS: &[(&str, f32)] = &[("Compact", 600.0), ("Standard", COLUMN_WIDTH), ("Wide", 1000.0)];

/// `width` moved by `steps` steps, kept between the narrowest and widest.
pub fn column_step(width: f32, steps: f32) -> f32 {
    (width + steps * COLUMN_STEP).clamp(COLUMN_MIN, COLUMN_MAX)
}

/// The document pane's title bar holding `content`: a row at least as tall as
/// the window's title bar area that moves the window when dragged, padded
/// clear of native window controls only on edges where no full-height side
/// pane sits beside it.
///
/// It stands in for nsh-base's `title_bar()`, which works its padding out
/// from the window's width as the window state reports it. The engine
/// holds that report back until a resize settles (150 ms), so while the
/// window grew the stale width turned into right padding and the title
/// stayed centred on the old width until the drag stopped.
pub fn pane_title_bar(
    pad_left: impl Fn() -> bool + 'static,
    pad_right: impl Fn() -> bool + 'static,
    content: impl IntoElement,
) -> impl IntoElement {
    let window = current_window();
    let area = computed(move || window.title_bar());
    view()
        .flex_row()
        .items_center()
        .flex_shrink(0.0)
        .min_h(move || Length::from(area.get().top.max(Points(36.0))))
        .pl(move || Length::from(if pad_left() { area.get().left } else { Points(0.0) }))
        .pr(move || Length::from(if pad_right() { area.get().right } else { Points(0.0) }))
        .window_drag(true)
        .child(content)
}

/// Top header of the full-height sidebar. Where no window controls sit on the
/// leading edge (Windows, Linux), `content` takes the title bar row itself,
/// centred on the same line as the document pane's title. Where they do
/// (macOS traffic lights), it drops below them. The whole header drags the
/// window.
pub fn sidebar_top_bar(content: impl IntoElement) -> impl IntoElement {
    let window = current_window();
    let area = computed(move || window.title_bar());
    let row = move || area.get().top.max(Points(36.0));
    let clears_controls = move || area.get().left > Points(0.0);
    view()
        .flex_shrink(0.0)
        .px_4()
        .pb_1()
        .window_drag(true)
        .child(
            view()
                .flex_col()
                .justify_center()
                .min_h(move || Length::from(if clears_controls() { Points(0.0) } else { row() }))
                .pt(move || Length::from(if clears_controls() { row() } else { Points(0.0) }))
                .pb(move || Length::from(if clears_controls() { Points(4.0) } else { Points(0.0) }))
                .child(content),
        )
}

/// Top drag clearance for a full-height trailing pane so its content never
/// sits under right-aligned window controls (Windows and Linux CSD).
pub fn trailing_title_bar_clearance() -> impl IntoElement {
    let window = current_window();
    let area = computed(move || window.title_bar());
    view()
        .w_full()
        .flex_shrink(0.0)
        .h(move || {
            let a = area.get();
            Length::from(if a.right > Points(0.0) { a.top } else { Points(0.0) })
        })
        .window_drag(true)
}

/// Fully transparent adaptive color for borderless resting controls.
pub fn clear_color() -> AdaptiveColor {
    let clear = Hsla::from(rgba(0));
    AdaptiveColor { light: clear, dark: clear }
}

fn adaptive_rgba(light: u32, dark: u32) -> AdaptiveColor {
    AdaptiveColor { light: Hsla::from(rgba(light)), dark: Hsla::from(rgba(dark)) }
}

/// Sidebar surface colors matching `theme.json`'s `--sidebar*` OKLCH tokens.
pub fn sidebar_surface() -> AdaptiveColor {
    adaptive_rgba(0xf6f4f1ff, 0x161412ff)
}

pub fn sidebar_pill() -> AdaptiveColor {
    adaptive_rgba(0xfdfcfbff, 0x201e1bff)
}

pub fn sidebar_pill_border() -> AdaptiveColor {
    adaptive_rgba(0xe1dfdbff, 0x2a2725ff)
}

pub fn sidebar_hover() -> AdaptiveColor {
    adaptive_rgba(0xefede9ff, 0x1c1a17ff)
}

/// The agent panel's text size, in points, until it is changed; the
/// smallest and largest it can be set to; and the step the Larger and
/// Smaller commands take.
pub const AGENT_TEXT_SIZE: f32 = 13.0;
pub const AGENT_TEXT_MIN: f32 = 9.0;
pub const AGENT_TEXT_MAX: f32 = 28.0;
pub const AGENT_TEXT_STEP: f32 = 1.0;

/// `size` moved by `steps` steps, kept between the smallest and largest.
pub fn agent_text_step(size: f32, steps: f32) -> f32 {
    (size + steps * AGENT_TEXT_STEP).clamp(AGENT_TEXT_MIN, AGENT_TEXT_MAX)
}

/// The height of a terminal row for text of `size` points: 18 at the
/// default 13, as nsh has it, and in proportion.
pub fn agent_line_height(size: f32) -> f32 {
    (size * 18.0 / 13.0).round()
}

/// Sets the app's theme over nsh's default.
pub fn install_theme() {
    match tokens_of(Some(THEME)) {
        Ok(tokens) => set_tokens(tokens),
        Err(e) => log::error!("theme.json: {e}"),
    }
}

fn map(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
}

/// The document's typography: a reading column with quiet headings, as
/// Typora's default theme has it.
pub fn document_classes() -> RichEditorClasses {
    let mut classes = RichEditorClasses::default();
    // The side padding is room for what reaches a little past the text: the
    // AI's line and highlights.
    classes.content = Some("pt-10 pb-40 px-3".into());
    classes.caret = Some("bg-primary".into());
    classes.placeholder = Some("text-muted-foreground".into());
    classes.list_marker = Some("text-muted-foreground".into());
    classes.task_checkbox = Some("mt-3 size-4 rounded-sm border border-border checked:bg-primary checked:border-primary".into());
    classes.task_checkmark = Some("text-primary-foreground".into());
    classes.nodes = Some(map(&[
        ("paragraph", "text-base leading-7 my-1.5"),
        ("heading", "font-semibold leading-tight text-foreground"),
        ("heading[level=1]", "text-3xl mt-6 mb-4 pb-2 border-b border-border"),
        ("heading[level=2]", "text-2xl mt-6 mb-3 pb-1 border-b border-border"),
        ("heading[level=3]", "text-xl mt-5 mb-2"),
        ("heading[level=4]", "text-lg mt-4 mb-2"),
        ("heading[level=5]", "text-base mt-4 mb-2"),
        ("heading[level=6]", "text-base mt-4 mb-2 text-muted-foreground"),
        ("blockquote", "my-3 pl-4 border-l-4 border-border text-(--quote)"),
        ("codeBlock", "my-3 px-4 py-3 rounded-md bg-(--code) font-mono text-sm leading-6"),
        ("rawBlock", "my-3 px-4 py-3 rounded-md bg-(--code) font-mono text-sm leading-6 text-muted-foreground"),
        // Its fields are part of the page; its source, edited as text, has
        // its own code look (`doc::views`).
        ("rawBlock[kind=frontMatter]", "mt-0 mb-6 px-0 py-0 rounded-none bg-transparent font-sans text-sm text-foreground"),
        ("rawBlock[kind=footnote]", "bg-transparent px-0 py-1 my-1 font-sans text-sm leading-6"),
        ("rawBlock[kind=shortcode]", "py-2 border-l-2 border-primary rounded-l-none"),
        ("rawBlock[kind=summary]", "bg-transparent px-0 py-1 my-4 font-sans text-xs"),
        ("bulletList", "my-2 pl-7"),
        ("orderedList", "my-2 pl-7"),
        ("taskList", "my-2 pl-1"),
        ("listItem", "leading-7"),
        ("taskItem", "leading-7 gap-2 items-start"),
        ("horizontalRule", "my-6 h-px bg-border"),
        ("table", "my-3 border border-border"),
        ("tableHeader", "px-3 py-1.5 border border-border bg-muted font-semibold"),
        ("tableCell", "px-3 py-1.5 border border-border"),
        ("image", "my-2 rounded-md"),
    ]));
    classes.marks = Some(map(&[
        ("bold", "font-semibold"),
        ("italic", "italic"),
        ("strike", "line-through text-muted-foreground"),
        ("code", "font-mono text-sm px-1 rounded-sm bg-(--code)"),
        ("rawInline", "font-mono text-sm text-muted-foreground"),
        ("rawInline[kind=math]", "text-(--quote) italic"),
        ("rawInline[kind=footnote]", "text-primary text-xs"),
        ("rawInline[kind=shortcode]", "text-primary bg-(--code) rounded-sm px-0.5"),
        ("link", "text-primary underline underline-offset-2"),
    ]));
    classes
}

/// The look of an AI reply: the document's own, so that putting it in moves
/// nothing. It starts and ends with its text, without a block's margins.
pub fn reply_classes() -> nsh_base::TextViewClasses {
    let page = document_classes();
    let (nodes, marks) = (page.nodes.unwrap_or_default(), page.marks.unwrap_or_default());
    let node = |names: &[&str], more: &str| {
        let own: Vec<&str> = names.iter().map(|n| nodes[*n].as_str()).collect();
        Some(SharedString::from(format!("{} {more} first:mt-0 last:mb-0", own.join(" "))))
    };
    let mark = |name: &str| Some(SharedString::from(marks[name].clone()));
    let heading = |level: &str| node(&["heading", level], "tracking-normal");
    let mut classes = nsh_base::TextViewClasses::default();
    classes.root = Some("gap-0 text-base leading-7".into());
    classes.paragraph = node(&["paragraph"], "");
    classes.heading1 = heading("heading[level=1]");
    classes.heading2 = heading("heading[level=2]");
    classes.heading3 = heading("heading[level=3]");
    classes.heading4 = heading("heading[level=4]");
    classes.heading5 = heading("heading[level=5]");
    classes.heading6 = heading("heading[level=6]");
    classes.blockquote = node(&["blockquote"], "gap-0 py-1.5");
    classes.list = Some("my-2 gap-0 first:mt-0 last:mb-0".into());
    // An item's first text keeps a paragraph's margin above it, so its
    // marker moves down as far; the one below is the item's.
    classes.list_item = Some("pb-1.5".into());
    classes.list_marker = Some("pt-1.5".into());
    classes.unordered_list = Some("pl-1.5".into());
    classes.ordered_list = Some("pl-1.5".into());
    classes.code_block = Some("my-3 rounded-md bg-foreground/5 border-0 first:mt-0 last:mb-0".into());
    classes.code_block_code = Some("px-4 py-3 font-mono text-sm leading-6".into());
    classes.table = Some("my-3 self-start max-w-full first:mt-0 last:mb-0".into());
    classes.table_header_cell = Some("text-foreground font-semibold".into());
    classes.strong = mark("bold");
    // On the line's wash the page's own fill would not show.
    classes.code = mark("code").map(|c| SharedString::from(c.replace("bg-(--code)", "bg-foreground/5")));
    classes.link = mark("link");
    classes.strikethrough = mark("strike");
    classes
}

/// A faint fill behind the AI's line and the text it is about.
pub fn wash() -> AdaptiveColor {
    theme().foreground.opacity(0.05)
}

/// A button of the AI's line: the key that does the same, then what it does.
/// `strong` is for what Enter does.
pub fn key_button(
    key: Option<&'static str>,
    label: &'static str,
    id: impl AsRef<str>,
    strong: bool,
    hints: Signal<bool>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    button()
        .on_press(on_press)
        .test_id(id.as_ref())
        .accessibility_label(Some(SharedString::from(label)))
        .group()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .gap(px(5.0))
        .h(px(26.0))
        .px(px(5.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(clear_color())
        .hover(|s| s.bg(theme().foreground.opacity(0.07)))
        .active(|s| s.scale(0.97))
        .focus_visible(|s| s.border_color(theme().ring))
        .transition_colors()
        .duration(120.0)
        .child(when(
            move || hints.get() && key.is_some(),
            move || match key {
                Some("up") => literal_keys(&["↑"]),
                key => key.and_then(shortcut_keys).unwrap_or_else(view),
            },
        ))
        .child(
            text(label)
                .text_xs()
                .whitespace_nowrap()
                .font_weight(if strong { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                .text_color(move || if strong { theme().foreground } else { theme().muted_foreground })
                .group_hover(|s| s.text_color(move || theme().foreground))
                .transition_colors()
                .duration(120.0),
        )
}

/// A compact bordered button (`primary` fills with the primary accent).
pub fn push_button(
    label: impl Into<SharedString>,
    id: impl AsRef<str>,
    primary: bool,
    disabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let label: SharedString = label.into();
    let base = button()
        .on_press(on_press)
        .disabled(disabled)
        .test_id(id.as_ref())
        .accessibility_label(Some(label.clone()))
        .flex_row()
        .items_center()
        .justify_center()
        .min_w(px(28.0))
        .h(px(28.0))
        .px_2()
        .rounded(move || theme().radius)
        .border_1()
        .active(|s| s.opacity(0.75))
        .disabled_style(|s| s.opacity(0.4))
        .focus_visible(|s| s.border_color(theme().ring));
    if primary {
        base.bg(move || theme().primary)
            .border_color(move || theme().primary)
            .hover(|s| s.opacity(0.9))
            .child(text(label).text_xs().font_weight(FontWeight::MEDIUM).text_color(move || theme().primary_foreground))
            .into_element()
    } else {
        base.bg(move || theme().background)
            .border_color(move || theme().border)
            .hover(|s| s.bg(theme().accent))
            .child(text(label).text_xs().text_color(move || theme().foreground))
            .into_element()
    }
}

/// A quiet, borderless chrome button (find bar, inline actions, tab controls).
pub fn quiet_button(
    label: impl Into<SharedString>,
    id: impl AsRef<str>,
    accessibility_label: impl Into<SharedString>,
    disabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let label: SharedString = label.into();
    let a11y: SharedString = accessibility_label.into();
    button()
        .on_press(on_press)
        .disabled(disabled)
        .test_id(id.as_ref())
        .accessibility_label(Some(a11y))
        .flex_row()
        .items_center()
        .justify_center()
        .min_w(px(24.0))
        .h(px(26.0))
        .px_2()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(nsh_core::color::rgba(0))
        .hover(|s| s.bg(theme().accent))
        .active(|s| s.opacity(0.75))
        .disabled_style(|s| s.opacity(0.35))
        .focus_visible(|s| s.border_color(theme().ring))
        .child(text(label).text_xs().text_color(move || theme().muted_foreground))
}

/// The sidebar's tab list: plain words on one line with the document's name.
/// Its 2pt inset and a tab's 8pt padding start the first word at the text
/// edge of the rows below (`px_4` and their 10pt padding).
pub fn sidebar_tabs() -> TabsElement {
    tabs().orientation(Axis::Horizontal).accessibility_label("Sidebar").flex_row().items_center().pl(px(2.0))
}

/// One word of [`sidebar_tabs`]: the shown view's is stronger and a little
/// heavier, and the others take its color under the pointer.
pub fn sidebar_tab(
    label: &'static str,
    id: impl AsRef<str>,
    active: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> TabElement {
    tab()
        .selected(active)
        .on_press(on_press)
        .test_id(id.as_ref())
        .accessibility_label(label)
        .group()
        .flex_shrink(0.0)
        .flex_row()
        .items_center()
        .h(px(28.0))
        .px(px(7.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(clear_color())
        .active(|s| s.opacity(0.75))
        // Closures: the first tabs mount before the app's theme is set.
        .focus_visible(|s| s.border_color(move || theme().ring))
        .child(
            view()
                // Keeps the heavier word's width, so switching moves nothing.
                .child(
                    text(label)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .whitespace_nowrap()
                        .invisible()
                        .accessibility_elements_hidden(true),
                )
                .child(
                    text(label)
                        .absolute()
                        .left(px(0.0))
                        .top(px(0.0))
                        .text_sm()
                        .whitespace_nowrap()
                        .app_class(move || SharedString::from(if active() { "font-medium" } else { "font-normal" }))
                        .text_color(move || if active() { theme().foreground } else { theme().muted_foreground })
                        .group_hover(|s| s.text_color(move || theme().foreground))
                        .transition_colors()
                        .duration(120.0),
                ),
        )
}

/// A calm bordered card that groups related rows on a popover surface.
pub fn card() -> View {
    view()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
}

/// A subtle 1px horizontal separator between rows inside a [`card`].
pub fn hairline() -> View {
    view().w_full().h(px(1.0)).bg(move || theme().border)
}

/// A recessed track holding mutually exclusive [`segmented_option`] items.
pub fn segmented_track() -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(move || theme().radius)
        .bg(move || theme().muted)
}

/// One option inside a [`segmented_track`]; raised on the popover surface
/// while active.
pub fn segmented_option(
    label: impl Into<SharedString>,
    id: impl AsRef<str>,
    role: Option<AccessibilityRole>,
    active: impl Fn() -> bool + Clone + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let label: SharedString = label.into();
    let (selected, fill, edge, fg, weight) = (active.clone(), active.clone(), active.clone(), active.clone(), active);
    button()
        .on_press(on_press)
        .selected(move || selected())
        .role(role)
        .test_id(id.as_ref())
        .accessibility_label(Some(label.clone()))
        .flex_row()
        .items_center()
        .justify_center()
        .h(px(26.0))
        .px_3()
        .rounded(px(6.0))
        .bg(move || if fill() { theme().popover } else { theme().muted })
        .border_1()
        .border_color(move || if edge() { theme().border } else { theme().muted })
        .hover(|s| s.bg(theme().accent))
        .active(|s| s.opacity(0.8))
        .focus_visible(|s| s.border_color(theme().ring))
        .child(
            text(label)
                .text_xs()
                .app_class(move || SharedString::from(if weight() { "font-medium" } else { "font-normal" }))
                .text_color(move || if fg() { theme().foreground } else { theme().muted_foreground }),
        )
}

/// A left-rail navigation item sitting on a `theme().muted` sidebar.
pub fn nav_item(
    label: impl Into<SharedString>,
    id: impl AsRef<str>,
    active: impl Fn() -> bool + Clone + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let label: SharedString = label.into();
    let (selected, fill, edge, fg, weight) = (active.clone(), active.clone(), active.clone(), active.clone(), active);
    button()
        .on_press(on_press)
        .selected(move || selected())
        .role(Some(AccessibilityRole::Tab))
        .test_id(id.as_ref())
        .accessibility_label(Some(label.clone()))
        .flex_row()
        .items_center()
        .w_full()
        .h(px(30.0))
        .px_2()
        .rounded(px(6.0))
        .bg(move || if fill() { theme().popover } else { theme().muted })
        .border_1()
        .border_color(move || if edge() { theme().border } else { theme().muted })
        .hover(|s| s.bg(theme().accent))
        .active(|s| s.opacity(0.8))
        .focus_visible(|s| s.border_color(theme().ring))
        .child(
            text(label)
                .text_xs()
                .app_class(move || SharedString::from(if weight() { "font-medium" } else { "font-normal" }))
                .text_color(move || if fg() { theme().foreground } else { theme().muted_foreground }),
        )
}

/// A full-width quiet borderless link for utility actions in a vertical rail.
pub fn rail_link(
    label: impl Into<SharedString>,
    id: impl AsRef<str>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let label: SharedString = label.into();
    button()
        .on_press(on_press)
        .test_id(id.as_ref())
        .accessibility_label(Some(label.clone()))
        .flex_row()
        .items_center()
        .gap_2()
        .w_full()
        .h(px(26.0))
        .px_2()
        .rounded(px(6.0))
        .border_1()
        .border_color(nsh_core::color::rgba(0))
        .hover(|s| s.bg(theme().accent))
        .active(|s| s.opacity(0.75))
        .focus_visible(|s| s.border_color(theme().ring))
        .child(text(label).text_xs().flex_1().truncate().text_color(move || theme().muted_foreground))
        .child(text("↗").text_xs().text_color(move || theme().muted_foreground).opacity(0.65))
}

/// A compact borderless inline link (`label ↗`) for horizontal rows and footers.
pub fn inline_link(
    label: impl Into<SharedString>,
    id: impl AsRef<str>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let label: SharedString = label.into();
    button()
        .on_press(on_press)
        .test_id(id.as_ref())
        .accessibility_label(Some(label.clone()))
        .flex_row()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .h(px(24.0))
        .px_2()
        .rounded(px(6.0))
        .border_1()
        .border_color(nsh_core::color::rgba(0))
        .hover(|s| s.bg(theme().accent))
        .active(|s| s.opacity(0.75))
        .focus_visible(|s| s.border_color(theme().ring))
        .child(text(label).text_xs().text_color(move || theme().muted_foreground))
        .child(text("↗").text_xs().text_color(move || theme().muted_foreground).opacity(0.65))
}

/// A single tactile keycap pill (for example `Ctrl`, `Shift`, `P`, or `⌘`).
pub fn kbd(token: impl Into<SharedString>) -> View {
    let token: SharedString = token.into();
    view()
        .flex_row()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .min_w(px(18.0))
        .h(px(18.0))
        .px(px(5.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
        .child(
            text(token)
                .text_size(Points(11.0))
                .app_class("font-mono")
                .text_color(move || theme().muted_foreground),
        )
}

/// A horizontal row of individual [`kbd`] keycaps.
pub fn kbd_row(tokens: &[String], apple: bool, a11y: Option<String>) -> View {
    let mut row = view()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .gap(px(if apple { 2.0 } else { 3.0 }));
    if let Some(label) = a11y {
        row = row.label(label);
    }
    for token in tokens {
        row = row.child(kbd(token.clone()));
    }
    row
}

/// Individual keycaps for a literal sequence of tokens (such as `["↑", "↓"]` or `["[["]`).
pub fn literal_keys(tokens: &[&str]) -> View {
    let owned: Vec<String> = tokens.iter().map(|t| (*t).to_owned()).collect();
    kbd_row(&owned, false, None)
}

/// Individual platform-formatted keycaps for a raw keystroke string (such as
/// `"mod+shift+p"`), or `None` if it does not parse.
pub fn shortcut_keys(key: &str) -> Option<View> {
    let target_os = os();
    let apple = apple_keys();
    let tokens = commands::format_tokens(key, target_os, apple)?;
    let label = commands::format_label(key, target_os, apple);
    Some(kbd_row(&tokens, apple, label))
}

/// One `[keycaps] description` pair used inside hint bars.
pub fn key_hint(keys: View, description: &'static str) -> View {
    view()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .gap(px(5.0))
        .child(keys)
        .child(text(description).text_xs().text_color(move || theme().muted_foreground))
}

/// A compact tooltip displaying `label` and optional individual keycaps for `key`.
/// Automatically disables itself while `enabled` is `false`.
pub fn shortcut_tooltip(
    label: impl Into<SharedString>,
    key: Option<String>,
    enabled: Signal<bool>,
) -> TooltipElement {
    let label: SharedString = label.into();
    let mut content = view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(text(label).text_xs().text_color(move || theme().popover_foreground));
    if let Some(key) = key
        && let Some(badges) = shortcut_keys(&key)
    {
        content = content.child(badges);
    }
    tooltip()
        .disabled(move || !enabled.get())
        .px_2()
        .py_1()
        .rounded(px(6.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().popover)
        .child(content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_json_parses_cleanly() {
        tokens_of(Some(THEME)).expect("theme.json should parse");
    }
}
