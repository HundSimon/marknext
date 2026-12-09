//! The settings modal (`Ctrl+,` / `Cmd+,`): a two-pane preferences dialog
//! with a left category rail on desktop viewports and a compact top tab bar on
//! narrow windows.
//!
//! Changes apply immediately. Appearance and the AI runner are written into
//! `settings.json` (preserving every other key); text column width and agent
//! terminal text size are kept in the session. Agent profiles, custom AI
//! runners/actions, blog publish commands, and keybindings live in
//! `settings.json` and `keymap.json`, reachable from the quiet links in the
//! rail.

use nsh_base::{button, dialog, theme};
use nsh_core::{platform::Appearance, prelude::*};
use serde_json::Value;

use super::Ctx;
use crate::{settings, ui};

/// Breakpoint below which the left navigation rail collapses to a top bar.
const COMPACT_WIDTH: f32 = 580.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Appearance,
    Ai,
    Blog,
}

impl SettingsTab {
    fn title(self) -> &'static str {
        match self {
            SettingsTab::Appearance => "Appearance",
            SettingsTab::Ai => "AI Actions",
            SettingsTab::Blog => "Blog",
        }
    }

    fn compact_label(self) -> &'static str {
        match self {
            SettingsTab::Appearance => "Appearance",
            SettingsTab::Ai => "AI",
            SettingsTab::Blog => "Blog",
        }
    }

    fn id(self) -> &'static str {
        match self {
            SettingsTab::Appearance => "settings:tab:appearance",
            SettingsTab::Ai => "settings:tab:ai",
            SettingsTab::Blog => "settings:tab:blog",
        }
    }
}

impl Ctx {
    /// Writes `key` of `settings.json`, or takes it out; says why it could
    /// not.
    fn write_setting(&self, key: &[&str], value: Option<Value>) -> bool {
        let Some(dir) = &self.config_dir else {
            self.say("Not saved: there is no config folder (neither the home folder nor XDG_CONFIG_HOME is set)");
            return false;
        };
        match settings::write_setting(&dir.join(settings::SETTINGS_FILE), key, value) {
            Ok(()) => true,
            Err(e) => {
                self.say(format!("Not saved: {e}"));
                false
            }
        }
    }

    pub(super) fn set_appearance(&self, appearance: Appearance) {
        if self.appearance.get_untracked() == appearance {
            return;
        }
        self.appearance.set(appearance);
        set_color_scheme(appearance);
        let name = settings::appearance_name(appearance);
        let value = (appearance != Appearance::System).then(|| Value::from(name));
        if self.write_setting(&["appearance"], value) {
            self.say(format!("Appearance: {name}"));
        }
    }

    pub(super) fn set_shortcut_hints(&self, show: bool) {
        if self.shortcut_hints.get_untracked() == show {
            return;
        }
        self.shortcut_hints.set(show);
        // True is the default: omit from settings.json unless turned off.
        let value = (!show).then_some(Value::Bool(false));
        if self.write_setting(&["shortcut_hints"], value) {
            self.say(if show { "Shortcut hints shown" } else { "Shortcut hints hidden" });
        }
    }

    pub(super) fn toggle_shortcut_hints(&self) {
        self.set_shortcut_hints(!self.shortcut_hints.get_untracked());
    }

    /// Makes AI actions use the runner `name`, or the first installed one.
    pub(super) fn set_ai_runner(&self, name: Option<String>) {
        if self.ai_runner.get_untracked() == name {
            return;
        }
        self.ai.config.borrow_mut().chosen = name.clone();
        self.ai_runner.set(name.clone());
        if self.write_setting(&["ai", "use"], name.clone().map(Value::from)) {
            match name {
                Some(name) => self.say(format!("AI actions run with {name}")),
                None => self.say("AI actions run with the first AI command installed"),
            }
        }
    }

    /// Opens `settings.json` or `keymap.json` in the system's editor,
    /// making it first when there is none.
    pub(super) fn edit_config_file(&self, name: &str, empty: &str) {
        let Some(dir) = &self.config_dir else {
            self.say("No config folder: neither the home folder nor XDG_CONFIG_HOME is set");
            return;
        };
        let file = dir.join(name);
        if !file.exists() {
            let made = std::fs::create_dir_all(dir).and_then(|()| crate::doc::disk::write_atomic(&file, empty.as_bytes()));
            if let Err(e) = made {
                self.say(format!("{}: {e}", file.display()));
                return;
            }
        }
        drop(open_path(file));
        self.say(format!("Opened {name}: changes to it take effect the next time Marknext starts"));
    }

    pub(super) fn toggle_settings(&self) {
        if self.settings_open.get_untracked() {
            self.close_settings();
        } else {
            self.shortcuts_open.set(false);
            self.settings_open.set(true);
        }
    }

    fn close_settings(&self) {
        self.settings_open.set(false);
        self.focus_document();
    }
}

/// A small muted label above a grouped card.
fn group_label(title: &'static str) -> impl IntoElement {
    text(title)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(move || theme().muted_foreground)
}

/// A subtle borderless button inside the stepper capsule.
fn step_cell(
    symbol: &'static str,
    id: String,
    accessibility_label: &'static str,
    disabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(on_press)
        .disabled(disabled)
        .test_id(&id)
        .accessibility_label(Some(SharedString::from(accessibility_label)))
        .flex_row()
        .items_center()
        .justify_center()
        .w(px(28.0))
        .h(px(26.0))
        .hover(|s| s.bg(theme().accent))
        .active(|s| s.opacity(0.75))
        .disabled_style(|s| s.opacity(0.35))
        .focus_visible(|s| s.border_color(theme().ring))
        .child(text(symbol).text_xs().text_color(move || theme().foreground))
}

/// A joined `− | value | +` stepper capsule with a quiet `Reset` link that
/// only appears when the value differs from its default.
fn joined_stepper(
    id: &'static str,
    label: &'static str,
    value: impl Fn() -> f32 + Copy + 'static,
    unit: &'static str,
    (min, max, default): (f32, f32, f32),
    step: impl Fn(f32) + Clone + 'static,
    set: impl Fn(f32) + Clone + 'static,
) -> impl IntoElement {
    let (less, more) = (step.clone(), step);
    let reset_set = set;
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .flex_shrink_0()
        .child(when(
            move || value() != default,
            move || {
                let reset_set = reset_set.clone();
                ui::quiet_button(
                    "Reset",
                    format!("settings:{id}:reset"),
                    format!("Reset {label}"),
                    || false,
                    move || reset_set(default),
                )
            },
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .h(px(28.0))
                .rounded(move || theme().radius)
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().background)
                .overflow_hidden()
                .child(step_cell("−", format!("settings:{id}:less"), "Decrease", move || value() <= min, move || less(-1.0)))
                .child(
                    view()
                        .min_w(px(58.0))
                        .h(px(26.0))
                        .px_2()
                        .border_l_1()
                        .border_r_1()
                        .border_color(move || theme().border)
                        .items_center()
                        .justify_center()
                        .child(
                            text(move || format!("{:.0} {unit}", value()))
                                .test_id(&format!("settings:{id}:value"))
                                .text_xs()
                                .text_center(),
                        ),
                )
                .child(step_cell("+", format!("settings:{id}:more"), "Increase", move || value() >= max, move || more(1.0))),
        )
}

/// Miniature stylized document swatch drawn directly from `theme.json`'s
/// exact light and dark tokens.
fn theme_swatch(which: Appearance) -> AnyElement {
    let half = |dark_side: bool| {
        let surface = move || if dark_side { theme().background.dark } else { theme().background.light };
        let heading = move || if dark_side { theme().foreground.dark } else { theme().foreground.light };
        let muted = move || if dark_side { theme().muted_foreground.dark } else { theme().muted_foreground.light };
        let accent = move || if dark_side { theme().primary.dark } else { theme().primary.light };
        view()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .p(px(6.0))
            .gap(px(4.0))
            .bg(surface)
            .child(view().h(px(3.0)).w(relative(0.55)).rounded(px(2.0)).bg(heading).opacity(0.75))
            .child(view().h(px(3.0)).w(relative(0.85)).rounded(px(2.0)).bg(muted).opacity(0.45))
            .child(view().h(px(3.0)).w(relative(0.45)).rounded(px(2.0)).bg(accent).opacity(0.85))
    };
    let frame = view()
        .flex_row()
        .w_full()
        .h(px(36.0))
        .rounded(px(5.0))
        .border_1()
        .overflow_hidden();
    match which {
        Appearance::System => frame
            .border_color(move || theme().border)
            .child(half(false))
            .child(view().w(px(1.0)).h_full().bg(move || theme().border))
            .child(half(true))
            .into_element(),
        Appearance::Light => frame
            .border_color(move || theme().border.light)
            .child(half(false))
            .into_element(),
        Appearance::Dark => frame
            .border_color(move || theme().border.dark)
            .child(half(true))
            .into_element(),
    }
}

/// One visual theme card (`System`, `Light`, `Dark`) for the desktop Appearance tab.
fn theme_card(
    label: &'static str,
    which: Appearance,
    appearance: Signal<Appearance>,
    ctx: Ctx,
) -> impl IntoElement {
    let active = move || appearance.get() == which;
    button()
        .on_press(move || ctx.set_appearance(which))
        .selected(active)
        .role(Some(AccessibilityRole::Radio))
        .test_id(&format!("settings:appearance:{}", settings::appearance_name(which)))
        .accessibility_label(Some(SharedString::from(format!("Appearance: {label}"))))
        .flex_1()
        .min_w(px(0.0))
        .p_2()
        .gap_2()
        .rounded(move || theme().radius)
        .border_1()
        .bg(move || if active() { theme().accent } else { theme().background })
        .border_color(move || if active() { theme().primary } else { theme().border })
        .hover(|s| s.bg(theme().accent))
        .active(|s| s.opacity(0.82))
        .focus_visible(|s| s.border_color(theme().ring))
        .child(theme_swatch(which))
        .child(
            view()
                .flex_row()
                .items_center()
                .child(
                    text(label)
                        .flex_1()
                        .text_xs()
                        .app_class(move || SharedString::from(if active() { "font-medium" } else { "font-normal" }))
                        .text_color(move || if active() { theme().foreground } else { theme().muted_foreground }),
                )
                .child(when(active, || view().w(px(6.0)).h(px(6.0)).rounded(px(3.0)).bg(move || theme().primary))),
        )
}

/// One row inside the AI runner radio card.
fn runner_row(
    id: String,
    name: String,
    subtitle: String,
    badge: &'static str,
    installed: bool,
    show_dot: bool,
    chosen: impl Fn() -> bool + Clone + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let (selected, ring, dot, dim) = (chosen.clone(), chosen.clone(), chosen.clone(), chosen);
    button()
        .on_press(on_press)
        .selected(move || selected())
        .role(Some(AccessibilityRole::Radio))
        .test_id(&id)
        .accessibility_label(Some(SharedString::from(name.clone())))
        .flex_row()
        .items_center()
        .gap_3()
        .w_full()
        .px_3()
        .py_2()
        .opacity(move || if installed || dim() { 1.0_f32 } else { 0.62_f32 })
        .hover(|s| s.bg(theme().accent))
        .active(|s| s.opacity(0.8))
        .focus_visible(|s| s.border_color(theme().ring))
        .child(
            view()
                .w(px(14.0))
                .h(px(14.0))
                .flex_shrink_0()
                .rounded(px(7.0))
                .border_1()
                .border_color(move || if ring() { theme().primary } else { theme().border })
                .items_center()
                .justify_center()
                .child(when(
                    move || dot(),
                    || view().w(px(6.0)).h(px(6.0)).rounded(px(3.0)).bg(move || theme().primary),
                )),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(1.0))
                .child(text(name).text_xs().font_weight(FontWeight::MEDIUM).truncate())
                .child(
                    text(subtitle)
                        .text_xs()
                        .app_class("font-mono")
                        .truncate()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .flex_shrink_0()
                .child(when(
                    move || show_dot && installed,
                    || view().w(px(6.0)).h(px(6.0)).rounded(px(3.0)).bg(move || theme().primary),
                ))
                .child(text(badge).text_xs().text_color(move || theme().muted_foreground)),
        )
}

fn appearance_pane(ctx: &Ctx, compact: bool) -> AnyElement {
    let appearance = ctx.appearance;
    let width = ctx.column_width;
    let text_size = ctx.panel.text_size;

    let theme_section: AnyElement = if compact {
        let seg = |label: &'static str, which: Appearance| {
            let ctx = ctx.clone();
            ui::segmented_option(
                label,
                format!("settings:appearance:{}", settings::appearance_name(which)),
                Some(AccessibilityRole::Radio),
                move || appearance.get() == which,
                move || ctx.set_appearance(which),
            )
        };
        ui::card()
            .px_3()
            .py_2()
            .flex_row()
            .items_center()
            .gap_3()
            .child(text("Theme").text_xs().font_weight(FontWeight::MEDIUM).flex_1())
            .child(
                ui::segmented_track()
                    .child(seg("System", Appearance::System))
                    .child(seg("Light", Appearance::Light))
                    .child(seg("Dark", Appearance::Dark)),
            )
            .into_element()
    } else {
        view()
            .gap_2()
            .child(group_label("Theme"))
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(theme_card("System", Appearance::System, appearance, ctx.clone()))
                    .child(theme_card("Light", Appearance::Light, appearance, ctx.clone()))
                    .child(theme_card("Dark", Appearance::Dark, appearance, ctx.clone())),
            )
            .into_element()
    };

    let mut presets = view().flex_row().items_center().gap_1().pt_1();
    for &(label, preset) in ui::COLUMN_PRESETS {
        let ctx = ctx.clone();
        let active = move || (width.get() - preset).abs() < 0.5;
        presets = presets.child(
            button()
                .on_press(move || ctx.set_column_width(preset))
                .selected(active)
                .test_id(&format!("settings:column:preset:{preset:.0}"))
                .accessibility_label(Some(SharedString::from(format!("Reading width: {label}"))))
                .flex_row()
                .items_center()
                .justify_center()
                .h(px(20.0))
                .px_2()
                .rounded(px(4.0))
                .bg(move || if active() { theme().accent } else { theme().background })
                .hover(|s| s.bg(theme().accent))
                .active(|s| s.opacity(0.78))
                .focus_visible(|s| s.border_color(theme().ring))
                .child(
                    text(label)
                        .text_xs()
                        .app_class(move || SharedString::from(if active() { "font-medium" } else { "font-normal" }))
                        .text_color(move || if active() { theme().foreground } else { theme().muted_foreground }),
                ),
        );
    }

    let column_stepper = {
        let (step, set) = (ctx.clone(), ctx.clone());
        joined_stepper(
            "column",
            "reading width",
            move || width.get(),
            "pt",
            (ui::COLUMN_MIN, ui::COLUMN_MAX, ui::COLUMN_WIDTH),
            move |steps| step.set_column_width(ui::column_step(step.column_width.get_untracked(), steps)),
            move |w| set.set_column_width(w),
        )
    };

    let agent_stepper = {
        let (step, set) = (ctx.clone(), ctx.clone());
        joined_stepper(
            "agent-text",
            "agent terminal text size",
            move || text_size.get(),
            "pt",
            (ui::AGENT_TEXT_MIN, ui::AGENT_TEXT_MAX, ui::AGENT_TEXT_SIZE),
            move |steps| step.set_agent_text_size(ui::agent_text_step(step.panel.text_size.get_untracked(), steps)),
            move |s| set.set_agent_text_size(s),
        )
    };

    let shortcut_hints = ctx.shortcut_hints;
    let hints_toggle = {
        let (show_ctx, hide_ctx) = (ctx.clone(), ctx.clone());
        ui::segmented_track()
            .child(ui::segmented_option(
                "Show",
                "settings:shortcut-hints:show",
                Some(AccessibilityRole::Radio),
                move || shortcut_hints.get(),
                move || show_ctx.set_shortcut_hints(true),
            ))
            .child(ui::segmented_option(
                "Hide",
                "settings:shortcut-hints:hide",
                Some(AccessibilityRole::Radio),
                move || !shortcut_hints.get(),
                move || hide_ctx.set_shortcut_hints(false),
            ))
    };

    let layout_card = ui::card()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .px_3()
                .py_3()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(text("Reading width").text_xs().font_weight(FontWeight::MEDIUM))
                        .child(presets),
                )
                .child(column_stepper),
        )
        .child(ui::hairline())
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .px_3()
                .py_3()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(text("Agent terminal text").text_xs().font_weight(FontWeight::MEDIUM))
                        .child(text("Side panel font size").text_xs().text_color(move || theme().muted_foreground)),
                )
                .child(agent_stepper),
        )
        .child(ui::hairline())
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .px_3()
                .py_3()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(text("Shortcut hints").text_xs().font_weight(FontWeight::MEDIUM))
                        .child(
                            text("Keycaps in palette, tooltips & dialogs")
                                .text_xs()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(hints_toggle),
        );

    view()
        .gap_4()
        .child(theme_section)
        .child(view().gap_2().child(group_label("Layout")).child(layout_card))
        .into_element()
}

fn ai_pane(ctx: &Ctx) -> AnyElement {
    let ask_key = ctx.shortcut("ai::Ask");
    let show_hints = ctx.shortcut_hints;
    let runner_availability = ctx.runner_available;
    let chosen = ctx.ai_runner;
    let runner_list = {
        let ctx = ctx.clone();
        dynamic(move || {
            let runners = runner_availability.get();
            let first_installed = runners.iter().find(|(_, installed)| *installed).map(|(name, _)| name.clone());
            let commands: Vec<(String, String)> = ctx
                .ai
                .config
                .borrow()
                .runners
                .iter()
                .map(|r| (r.name.clone(), r.command.join(" ")))
                .collect();

            let mut card = ui::card();
            {
                let ctx = ctx.clone();
                let sub = match &first_installed {
                    Some(name) => format!("Uses {name}"),
                    None => "No supported CLI found on PATH".to_owned(),
                };
                let badge = if first_installed.is_some() { "Default" } else { "None found" };
                card = card.child(runner_row(
                    "settings:runner:auto".to_owned(),
                    "Automatic".to_owned(),
                    sub,
                    badge,
                    first_installed.is_some(),
                    false,
                    move || chosen.with(Option::is_none),
                    move || ctx.set_ai_runner(None),
                ));
            }
            for (name, installed) in runners {
                let ctx = ctx.clone();
                let cmd = commands
                    .iter()
                    .find(|(n, _)| n == &name)
                    .map(|(_, c)| c.clone())
                    .unwrap_or_default();
                let (mine, set_to) = (name.clone(), name.clone());
                let badge = if installed { "Installed" } else { "Not on PATH" };
                card = card.child(ui::hairline()).child(runner_row(
                    format!("settings:runner:{name}"),
                    name,
                    cmd,
                    badge,
                    installed,
                    true,
                    move || chosen.with(|c| c.as_deref() == Some(mine.as_str())),
                    move || ctx.set_ai_runner(Some(set_to.clone())),
                ));
            }
            card.into_element()
        })
    };

    let edit_settings = ctx.clone();
    view()
        .gap_3()
        .child(
            view()
                .gap_2()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(view().flex_1().child(group_label("Inline AI runner")))
                        .child(when(
                            move || show_hints.get() && ask_key.is_some(),
                            {
                                let ask_key = ctx.shortcut("ai::Ask");
                                move || {
                                    let mut hint = view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(5.0))
                                        .child(text("Ask AI").text_xs().text_color(move || theme().muted_foreground));
                                    if let Some(key) = ask_key.as_deref()
                                        && let Some(badges) = ui::shortcut_keys(key)
                                    {
                                        hint = hint.child(badges);
                                    }
                                    hint
                                }
                            },
                        )),
                )
                .child(runner_list),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text("Custom runners, actions & agent profiles")
                        .text_xs()
                        .flex_1()
                        .truncate()
                        .text_color(move || theme().muted_foreground),
                )
                .child(ui::inline_link("settings.json", "settings:ai:edit-settings", move || {
                    edit_settings.edit_config_file(settings::SETTINGS_FILE, "{}\n")
                })),
        )
        .into_element()
}

fn blog_pane(ctx: &Ctx) -> AnyElement {
    let site = ctx.site.get_untracked();
    let (kind_name, root_display) = match site {
        Some(site) => (site.kind.name().to_owned(), site.root.display().to_string()),
        None => ("None".to_owned(), "No blog site detected".to_owned()),
    };
    let has_publish = !ctx.publish_command.is_empty();
    let publish_text = if has_publish {
        ctx.publish_command.join(" ")
    } else {
        "Not configured".to_owned()
    };
    let edit_settings = ctx.clone();

    let card = ui::card()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .px_3()
                .py_3()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(text("Detected site").text_xs().font_weight(FontWeight::MEDIUM))
                        .child(
                            text(root_display)
                                .test_id("settings:site")
                                .text_xs()
                                .app_class("font-mono")
                                .truncate()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .px_2()
                        .py_1()
                        .rounded(px(4.0))
                        .bg(move || theme().muted)
                        .child(text(kind_name).text_xs().font_weight(FontWeight::MEDIUM)),
                ),
        )
        .child(ui::hairline())
        .child(
            view()
                .gap_2()
                .px_3()
                .py_3()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .child(text("Publish command").text_xs().font_weight(FontWeight::MEDIUM).flex_1())
                        .child(text("Runs in agent panel").text_xs().text_color(move || theme().muted_foreground)),
                )
                .child(
                    view()
                        .w_full()
                        .px_2()
                        .py_2()
                        .rounded(px(5.0))
                        .bg(move || theme().muted)
                        .child(
                            text(publish_text)
                                .test_id("settings:publish")
                                .text_xs()
                                .app_class(if has_publish { "font-mono" } else { "" })
                                .truncate()
                                .text_color(move || if has_publish { theme().foreground } else { theme().muted_foreground }),
                        ),
                ),
        );

    view()
        .gap_3()
        .child(card)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text("Placeholders: {title}, {file}, {path}")
                        .text_xs()
                        .flex_1()
                        .truncate()
                        .text_color(move || theme().muted_foreground),
                )
                .child(ui::inline_link("settings.json", "settings:blog:edit-settings", move || {
                    edit_settings.edit_config_file(settings::SETTINGS_FILE, "{}\n")
                })),
        )
        .into_element()
}

/// The dialog, built each time Settings opens.
pub(super) fn settings_dialog(ctx: &Ctx) -> impl Fn() -> AnyElement + 'static {
    let ctx = ctx.clone();
    move || {
        // Show cached runner availability immediately, and refresh on the
        // blocking pool so opening Settings never stalls on PATH scans.
        ctx.refresh_cli_availability();

        let active_tab = signal(SettingsTab::Appearance);
        let site = ctx.site;
        let has_site = move || site.with(Option::is_some);
        let effective_tab = computed(move || match active_tab.get() {
            SettingsTab::Blog if !has_site() => SettingsTab::Appearance,
            other => other,
        });

        let compact_viewport = computed(move || window().width.0 < COMPACT_WIDTH);
        let cancel = ctx.clone();
        let body_ctx = ctx.clone();

        dialog()
            .animation(ModalAnimation::Fade)
            .on_cancel(move || cancel.close_settings())
            .child(dynamic(move || {
                let compact = compact_viewport.get();
                let ctx = body_ctx.clone();
                let (edit_settings, edit_keymap, open_shortcuts, close) = (ctx.clone(), ctx.clone(), ctx.clone(), ctx.clone());
                let show_hints = ctx.shortcut_hints;
                let shortcuts_key = ctx.shortcut("help::Shortcuts");

                let content = {
                    let ctx = ctx.clone();
                    dynamic(move || match effective_tab.get() {
                        SettingsTab::Appearance => appearance_pane(&ctx, compact),
                        SettingsTab::Ai => ai_pane(&ctx),
                        SettingsTab::Blog => blog_pane(&ctx),
                    })
                };

                if compact {
                    let seg = move |tab: SettingsTab| {
                        ui::segmented_option(
                            tab.compact_label(),
                            tab.id(),
                            Some(AccessibilityRole::Tab),
                            move || effective_tab.get() == tab,
                            move || active_tab.set(tab),
                        )
                    };
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .p_3()
                        .child(
                            view()
                                .w_full()
                                .max_w(px(560.0))
                                .h(px(430.0))
                                .max_h(relative(1.0))
                                .rounded(move || theme().radius)
                                .border_1()
                                .border_color(move || theme().border)
                                .bg(move || theme().popover)
                                .overflow_hidden()
                                .test_id("settings")
                                .child(
                                    view()
                                        .flex_row()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_2()
                                        .px_3()
                                        .py_2()
                                        .border_b_1()
                                        .border_color(move || theme().border)
                                        .child(
                                            view().flex_1().min_w(px(0.0)).flex_row().child(
                                                ui::segmented_track()
                                                    .child(seg(SettingsTab::Appearance))
                                                    .child(seg(SettingsTab::Ai))
                                                    .child(when(has_site, move || seg(SettingsTab::Blog))),
                                            ),
                                        )
                                        .child(
                                            ui::quiet_button("×", "settings:close", "Close settings", || false, move || {
                                                close.close_settings()
                                            })
                                            .tooltip(ui::shortcut_tooltip("Close", Some("escape".into()), show_hints)),
                                        ),
                                )
                                .child(
                                    scroll()
                                        .flex_1()
                                        .min_h(px(0.0))
                                        .test_id("settings:body")
                                        .child(view().px_4().py_3().child(content)),
                                )
                                .child(
                                    view()
                                        .flex_row()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_2()
                                        .px_3()
                                        .py_2()
                                        .bg(move || theme().muted)
                                        .border_t_1()
                                        .border_color(move || theme().border)
                                        .child(ui::inline_link("settings.json", "settings:edit-settings", move || {
                                            edit_settings.edit_config_file(settings::SETTINGS_FILE, "{}\n")
                                        }))
                                        .child(ui::inline_link("keymap.json", "settings:edit-keymap", move || {
                                            edit_keymap.edit_config_file(settings::KEYMAP_FILE, "[]\n")
                                        }))
                                        .child(
                                            ui::quiet_button("Shortcuts", "settings:open-shortcuts", "Keyboard shortcuts", || false, move || {
                                                open_shortcuts.open_shortcuts()
                                            })
                                            .tooltip(ui::shortcut_tooltip("Keyboard Shortcuts", shortcuts_key.clone(), show_hints)),
                                        )
                                        .child(view().flex_1())
                                        .child(text("Saved automatically").text_xs().text_color(move || theme().muted_foreground)),
                                ),
                        )
                        .into_element()
                } else {
                    let nav = move |tab: SettingsTab| {
                        ui::nav_item(
                            tab.title(),
                            tab.id(),
                            move || effective_tab.get() == tab,
                            move || active_tab.set(tab),
                        )
                    };
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .p_6()
                        .child(
                            view()
                                .flex_row()
                                .w_full()
                                .max_w(px(620.0))
                                .h(px(430.0))
                                .max_h(relative(1.0))
                                .rounded(move || theme().radius)
                                .border_1()
                                .border_color(move || theme().border)
                                .bg(move || theme().popover)
                                .overflow_hidden()
                                .test_id("settings")
                                .child(
                                    view()
                                        .w(px(164.0))
                                        .flex_shrink_0()
                                        .bg(move || theme().muted)
                                        .border_r_1()
                                        .border_color(move || theme().border)
                                        .p_3()
                                        .child(
                                            view()
                                                .flex_1()
                                                .gap_1()
                                                .child(
                                                    text("Settings")
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .px_2()
                                                        .pt_1()
                                                        .pb_2()
                                                        .text_color(move || theme().muted_foreground),
                                                )
                                                .child(nav(SettingsTab::Appearance))
                                                .child(nav(SettingsTab::Ai))
                                                .child(when(has_site, move || nav(SettingsTab::Blog))),
                                        )
                                        .child(
                                            view()
                                                .pt_2()
                                                .gap(px(2.0))
                                                .border_t_1()
                                                .border_color(move || theme().border)
                                                .child(
                                                    text("Config files")
                                                        .text_xs()
                                                        .px_2()
                                                        .pb_1()
                                                        .text_color(move || theme().muted_foreground)
                                                        .opacity(0.8),
                                                )
                                                .child(
                                                    button()
                                                        .on_press(move || open_shortcuts.open_shortcuts())
                                                        .test_id("settings:open-shortcuts")
                                                        .accessibility_label(Some(SharedString::from("Keyboard Shortcuts")))
                                                        .tooltip(ui::shortcut_tooltip("Keyboard Shortcuts", shortcuts_key.clone(), show_hints))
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
                                                        .child(
                                                            text("Shortcuts")
                                                                .text_xs()
                                                                .flex_1()
                                                                .truncate()
                                                                .text_color(move || theme().muted_foreground),
                                                        ),
                                                )
                                                .child(ui::rail_link("settings.json", "settings:edit-settings", move || {
                                                    edit_settings.edit_config_file(settings::SETTINGS_FILE, "{}\n")
                                                }))
                                                .child(ui::rail_link("keymap.json", "settings:edit-keymap", move || {
                                                    edit_keymap.edit_config_file(settings::KEYMAP_FILE, "[]\n")
                                                })),
                                        ),
                                )
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .min_h(px(0.0))
                                        .child(
                                            view()
                                                .flex_row()
                                                .flex_shrink_0()
                                                .items_center()
                                                .px_5()
                                                .h(px(46.0))
                                                .border_b_1()
                                                .border_color(move || theme().border)
                                                .child(
                                                    text(move || effective_tab.get().title())
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .flex_1(),
                                                )
                                                .child(
                                                    ui::quiet_button("×", "settings:close", "Close settings", || false, move || {
                                                        close.close_settings()
                                                    })
                                                    .tooltip(ui::shortcut_tooltip("Close", Some("escape".into()), show_hints)),
                                                ),
                                        )
                                        .child(
                                            scroll()
                                                .flex_1()
                                                .min_h(px(0.0))
                                                .test_id("settings:body")
                                                .child(view().px_5().py_4().child(content)),
                                        ),
                                ),
                        )
                        .into_element()
                }
            }))
            .into_element()
    }
}
