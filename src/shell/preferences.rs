//! The Settings page (`Ctrl+,` / `Cmd+,`), which shows in the document's place.
//!
//! Changes apply immediately. Appearance and the AI runner are written into
//! `settings.json` (preserving every other key); text column width and agent
//! terminal text size are kept in the session. Agent profiles, custom AI
//! runners/actions and the blog's publish command live in `settings.json`,
//! which the link under the page's title opens.

use nsh_base::{button, radio_group, theme};
use nsh_core::{geometry::Axis, platform::Appearance, prelude::*};
use serde_json::Value;

use super::Ctx;
use crate::{settings, ui};

/// The labels' column; the controls line up after it.
const LABEL_WIDTH: f32 = 180.0;
/// Below this text width a row's controls go under its label.
const NARROW: f32 = 500.0;
/// A chosen row's fill reaches this far past its text.
const ROW_INSET: f32 = 10.0;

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
}

/// A row's label, on a line of its own when the page is narrow.
fn label(title: &'static str, narrow: Memo<bool>) -> View {
    view()
        .flex_shrink_0()
        .w(move || if narrow.get() { Length::from(relative(1.0)) } else { Length::from(px(LABEL_WIDTH)) })
        .child(body_text(title))
}

/// Text at the page's reading size.
fn body_text(content: impl IntoReactive<SharedString>) -> Text {
    text(content).text_size(Points(14.0)).line_height(px(20.0))
}

/// A setting: its label, its choices, and what adjusts it at the far edge.
fn row(title: &'static str, narrow: Memo<bool>, choices: Option<AnyElement>, adjust: Option<AnyElement>) -> View {
    let mut row = view()
        .flex_row()
        .items_center()
        .min_h(px(40.0))
        .style_when(move || narrow.get(), |s| s.flex_wrap().py(px(6.0)).gap_y(px(2.0)))
        .child(label(title, narrow));
    if let Some(choices) = choices {
        row = row.child(view().style_when(move || narrow.get(), |s| s.mr(px(24.0))).child(choices));
    }
    if let Some(adjust) = adjust {
        // At the far edge, or under its label where the other rows' choices
        // start.
        row = row.child(
            view()
                .style_when(move || !narrow.get(), |s| s.flex_1().items_end())
                .style_when(move || narrow.get(), |s| s.ml(px(-8.0)))
                .child(adjust),
        );
    }
    row
}

/// Words on one line, of which one is chosen.
fn words(label: &'static str, options: Vec<AnyElement>) -> AnyElement {
    let mut group = radio_group().axis(Some(Axis::Horizontal)).accessibility_label(label).flex_row().items_center().ml(px(-8.0));
    for option in options {
        group = group.child(option);
    }
    group.into_element()
}

/// `− value +`, its minus and plus without a frame.
fn stepper(
    id: &'static str,
    (less_label, more_label): (&'static str, &'static str),
    value: impl Fn() -> f32 + Copy + 'static,
    (min, max): (f32, f32),
    step: impl Fn(f32) + Clone + 'static,
) -> View {
    let (less, more) = (step.clone(), step);
    let sign = |symbol: &'static str, id: String, label: &'static str, disabled: Box<dyn Fn() -> bool>, press: Box<dyn Fn()>| {
        button()
            .on_press(press)
            .disabled(disabled)
            .test_id(&id)
            .accessibility_label(Some(SharedString::from(label)))
            .group()
            .items_center()
            .justify_center()
            .w(px(26.0))
            .h(px(26.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(ui::clear_color())
            .hover(|s| s.bg(theme().accent))
            .active(|s| s.opacity(0.75))
            .disabled_style(|s| s.opacity(0.35))
            .focus_visible(|s| s.border_color(theme().ring))
            .child(text(symbol).text_size(Points(15.0)).line_height(px(20.0)).text_color(move || theme().muted_foreground))
    };
    view()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .mr(px(-8.0))
        .child(sign("−", format!("settings:{id}:less"), less_label, Box::new(move || value() <= min), Box::new(move || less(-1.0))))
        .child(
            view().w(px(62.0)).items_center().child(
                body_text(move || SharedString::from(format!("{:.0} pt", value())))
                    .test_id(&format!("settings:{id}:value"))
                    .tabular_nums()
                    .whitespace_nowrap(),
            ),
        )
        .child(sign("+", format!("settings:{id}:more"), more_label, Box::new(move || value() >= max), Box::new(move || more(1.0))))
}

/// What an AI runner's second column says.
#[derive(Clone, PartialEq)]
enum About {
    Says(String),
    Runs(String),
}

/// The program AI actions run, one per row; the chosen row is filled.
fn runners(ctx: &Ctx, narrow: Memo<bool>) -> AnyElement {
    let chosen = ctx.ai_runner;
    let available = ctx.runner_available;
    let ctx = ctx.clone();
    dynamic(move || {
        let found = available.get();
        let first = found.iter().find(|(_, installed)| *installed).map(|(name, _)| name.clone());
        let auto = match &first {
            Some(name) => format!("Uses {name}"),
            None => "No supported CLI found on PATH".to_owned(),
        };
        let mut rows: Vec<(Option<String>, bool, About)> = vec![(None, first.is_some(), About::Says(auto))];
        for (name, installed) in found {
            let about = if installed {
                let config = ctx.ai.config.borrow();
                About::Runs(config.runners.iter().find(|r| r.name == name).map(|r| r.command.join(" ")).unwrap_or_default())
            } else {
                About::Says("Not installed".to_owned())
            };
            rows.push((Some(name), installed, about));
        }
        let mut group = radio_group().axis(Some(Axis::Vertical)).accessibility_label("Ask AI with").w_full();
        for (name, installed, about) in rows {
            let (mine, set_to, ctx) = (name.clone(), name.clone(), ctx.clone());
            let on = move || chosen.with(|c| *c == mine);
            let shown = name.clone().unwrap_or_else(|| "Automatic".to_owned());
            let id = format!("settings:runner:{}", name.as_deref().unwrap_or("auto"));
            let (about, mono) = match about {
                About::Says(text) => (text, false),
                About::Runs(text) => (text, true),
            };
            let says = format!("{shown}, {about}");
            group = group.child(
                ui::choice_row(id, says, on.clone(), move || ctx.set_ai_runner(set_to.clone()))
                    .child(
                        view().flex_shrink_0().w(move || px(if narrow.get() { 112.0 } else { 130.0 })).child(
                            body_text(shown)
                                .truncate()
                                .app_class({
                                    let on = on.clone();
                                    move || SharedString::from(if on() { "font-medium" } else { "font-normal" })
                                })
                                .text_color(move || if installed || on() { theme().foreground } else { theme().muted_foreground }),
                        ),
                    )
                    .child(
                        text(about)
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(Points(12.0))
                            .line_height(px(18.0))
                            .app_class(if mono { "font-mono" } else { "" })
                            .truncate()
                            .text_color(move || theme().muted_foreground),
                    ),
            );
        }
        group
    })
}

/// A line that only tells: the blog's folder, its publish command.
fn fact(title: &'static str, id: &'static str, value: String, mono: bool, aside: Option<&'static str>, narrow: Memo<bool>) -> View {
    let mut said = view().min_w(px(0.0)).flex_row().items_center().child(
        text(value)
            .test_id(id)
            .flex_1()
            .min_w(px(0.0))
            .text_size(Points(12.0))
            .line_height(px(18.0))
            .app_class(if mono { "font-mono" } else { "" })
            .truncate()
            .text_color(move || theme().muted_foreground),
    );
    if let Some(aside) = aside {
        said = said.child(text(aside).flex_shrink_0().pl(px(12.0)).text_xs().text_color(move || theme().muted_foreground));
    }
    view()
        .flex_row()
        .items_center()
        .min_h(px(36.0))
        .child(label(title, narrow))
        .child(said.style_when(move || !narrow.get(), |s| s.flex_1()).style_when(move || narrow.get(), |s| s.w_full()))
        .style_when(move || narrow.get(), |s| s.flex_col().items_start().py(px(6.0)).gap_y(px(2.0)))
}

/// The Settings page under its title; `width` is its text's width.
pub(super) fn settings_page(ctx: &Ctx, width: Signal<f32>) -> AnyElement {
    let narrow = computed(move || width.get() < NARROW);
    let line = || ui::hairline().my(px(16.0));

    let appearance = ctx.appearance;
    let theme_words = [("System", Appearance::System), ("Light", Appearance::Light), ("Dark", Appearance::Dark)]
        .into_iter()
        .map(|(name, which)| {
            let ctx = ctx.clone();
            let id = format!("settings:appearance:{}", settings::appearance_name(which));
            ui::choice_word(name, id, move || appearance.get() == which, move || ctx.set_appearance(which)).into_element()
        })
        .collect();

    let column = ctx.column_width;
    let column_words = ui::COLUMN_PRESETS
        .iter()
        .map(|&(name, points)| {
            let ctx = ctx.clone();
            let id = format!("settings:column:preset:{points:.0}");
            ui::choice_word(name, id, move || column.get() == points, move || ctx.set_column_width(points)).into_element()
        })
        .collect();
    let step_column = ctx.clone();

    let agent_text = ctx.panel.text_size;
    let (step_agent, reset_agent) = (ctx.clone(), ctx.clone());
    let agent_stepper = view()
        .flex_row()
        .items_center()
        .child(stepper(
            "agent-text",
            ("Smaller agent panel text", "Larger agent panel text"),
            move || agent_text.get(),
            (ui::AGENT_TEXT_MIN, ui::AGENT_TEXT_MAX),
            move |by| step_agent.set_agent_text_size(ui::agent_text_step(agent_text.get_untracked(), by)),
        ));
    let agent_reset = when(
        move || agent_text.get() != ui::AGENT_TEXT_SIZE,
        move || {
            let ctx = reset_agent.clone();
            ui::quiet_button("Reset", "settings:agent-text:reset", "Reset agent panel text", || false, move || {
                ctx.set_agent_text_size(ui::AGENT_TEXT_SIZE)
            })
        },
    );

    let hints = ctx.shortcut_hints;
    let hint_words = [("Show", "settings:shortcut-hints:show", true), ("Hide", "settings:shortcut-hints:hide", false)]
        .into_iter()
        .map(|(name, id, show)| {
            let ctx = ctx.clone();
            ui::choice_word(name, id, move || hints.get() == show, move || ctx.set_shortcut_hints(show)).into_element()
        })
        .collect();

    let (site, publish) = (ctx.site, ctx.publish_command.clone());
    let blog = when(
        move || site.with(Option::is_some),
        move || {
            let publish = publish.clone();
            dynamic(move || {
                let Some((kind, root)) = site.with(|s| s.as_ref().map(|s| (s.kind.name(), s.root.display().to_string()))) else {
                    return view();
                };
                let (command, set) = if publish.is_empty() { ("Not set".to_owned(), false) } else { (publish.join(" "), true) };
                view()
                    .child(ui::hairline().my(px(16.0)))
                    .child(fact("Blog", "settings:site", root, true, Some(kind), narrow))
                    .child(fact("Publish command", "settings:publish", command, set, None, narrow))
            })
        },
    );

    view()
        .pt(px(16.0))
        .pb(px(40.0))
        .test_id("settings")
        .child(row("Theme", narrow, Some(words("Theme", theme_words)), None))
        .child(row(
            "Reading width",
            narrow,
            Some(words("Reading width", column_words)),
            Some(
                stepper(
                    "column",
                    ("Narrower text column", "Wider text column"),
                    move || column.get(),
                    (ui::COLUMN_MIN, ui::COLUMN_MAX),
                    move |by| step_column.set_column_width(ui::column_step(column.get_untracked(), by)),
                )
                .into_element(),
            ),
        ))
        .child(
            text("This page uses the same column, so you can see it change.")
                .text_size(Points(12.0))
                .line_height(px(18.0))
                .mt(px(-6.0))
                .mb(px(8.0))
                .style_when(move || !narrow.get(), |s| s.pl(px(LABEL_WIDTH)))
                .style_when(move || narrow.get(), |s| s.mt(px(0.0)))
                .text_color(move || theme().muted_foreground),
        )
        .child(row(
            "Agent panel text",
            narrow,
            None,
            Some(view().flex_row().items_center().child(agent_reset).child(agent_stepper).into_element()),
        ))
        .child(row("Shortcut hints", narrow, Some(words("Shortcut hints", hint_words)), None))
        .child(line())
        .child(
            view()
                .flex_row()
                .style_when(move || narrow.get(), |s| s.flex_col())
                .child(label("Ask AI with", narrow).h(px(36.0)).justify_center())
                .child(
                    view()
                        .min_w(px(0.0))
                        .ml(px(-ROW_INSET))
                        .style_when(move || !narrow.get(), |s| s.flex_1())
                        .style_when(move || narrow.get(), |s| s.mr(px(-ROW_INSET)))
                        .child(runners(ctx, narrow)),
                ),
        )
        .child(blog)
        .into_element()
}
