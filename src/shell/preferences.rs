//! The settings dialog (Ctrl+,): the look, the text column, the agent
//! panel's text and the AI runner, changed by pointing instead of editing
//! `settings.json`.
//!
//! What the dialog changes takes effect at once. The appearance and the
//! runner are written into `settings.json` (only their keys: the rest of
//! the file stays); the column width and the agent text size are kept
//! with the session, as their commands keep them. Agent profiles, runners,
//! actions and keys stay in the files, which the dialog opens.

use nsh_base::{dialog, theme};
use nsh_core::{platform::Appearance, prelude::*};
use serde_json::Value;

use super::Ctx;
use crate::{settings, ui};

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
    fn edit_config_file(&self, name: &str, empty: &str) {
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

    fn close_settings(&self) {
        self.settings_open.set(false);
        self.focus_document();
    }
}

/// A heading over a group of rows.
fn section(title: &'static str) -> impl IntoElement {
    text(title)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .pt_4()
        .pb_1()
        .text_color(move || theme().muted_foreground)
}

/// A setting: its name and what it does on the left, its control on the
/// right.
fn row(label: &'static str, hint: &'static str, control: impl IntoElement) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_4()
        .py_2()
        .child(
            view()
                .flex_1()
                .gap_1()
                .child(text(label).text_sm())
                .child(text(hint).text_xs().text_color(move || theme().muted_foreground)),
        )
        .child(control)
}

/// A small bordered button.
fn push(
    label: impl Into<SharedString>,
    id: impl AsRef<str>,
    disabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    ui::push_button(label, id, false, disabled, on_press)
}

/// One choice of several: filled while it is the chosen one.
fn choice(
    label: impl Into<SharedString>,
    id: impl AsRef<str>,
    chosen: impl Fn() -> bool + Clone + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    ui::toggle_button(label, id, Some(AccessibilityRole::Radio), chosen, on_press)
}

/// A number with − and + on either side and a way back to the default.
fn stepper(
    id: &'static str,
    value: impl Fn() -> f32 + Copy + 'static,
    unit: &'static str,
    (min, max, default): (f32, f32, f32),
    step: impl Fn(f32) + Clone + 'static,
    set: impl Fn(f32) + 'static,
) -> impl IntoElement {
    let (less, more) = (step.clone(), step);
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .child(push("−", format!("settings:{id}:less"), move || value() <= min, move || less(-1.0)))
        .child(
            text(move || format!("{:.0} {unit}", value()))
                .test_id(&format!("settings:{id}:value"))
                .text_xs()
                .w(px(56.0))
                .text_center(),
        )
        .child(push("+", format!("settings:{id}:more"), move || value() >= max, move || more(1.0)))
        .child(push("Reset", format!("settings:{id}:reset"), move || value() == default, move || set(default)))
}

/// The dialog, made each time it opens.
pub(super) fn settings_dialog(ctx: &Ctx) -> impl Fn() -> AnyElement + 'static {
    let ctx = ctx.clone();
    move || {
        let appearance = ctx.appearance;
        let appearance_choice = |label: &'static str, which: Appearance| {
            let ctx = ctx.clone();
            choice(
                label,
                format!("settings:appearance:{}", settings::appearance_name(which)),
                move || appearance.get() == which,
                move || ctx.set_appearance(which),
            )
        };

        let column = {
            let width = ctx.column_width;
            let (step, set) = (ctx.clone(), ctx.clone());
            stepper(
                "column",
                move || width.get(),
                "pt",
                (ui::COLUMN_MIN, ui::COLUMN_MAX, ui::COLUMN_WIDTH),
                move |steps| step.set_column_width(ui::column_step(step.column_width.get_untracked(), steps)),
                move |w| set.set_column_width(w),
            )
        };
        let agent_text = {
            let size = ctx.panel.text_size;
            let (step, set) = (ctx.clone(), ctx.clone());
            stepper(
                "agent-text",
                move || size.get(),
                "pt",
                (ui::AGENT_TEXT_MIN, ui::AGENT_TEXT_MAX, ui::AGENT_TEXT_SIZE),
                move |steps| step.set_agent_text_size(ui::agent_text_step(step.panel.text_size.get_untracked(), steps)),
                move |s| set.set_agent_text_size(s),
            )
        };

        // Show cached runner availability immediately, and refresh on the
        // blocking pool so opening Settings never stalls on PATH scans.
        ctx.refresh_cli_availability();
        let runner_availability = ctx.runner_available;
        let runner_choices = {
            let ctx = ctx.clone();
            let chosen = ctx.ai_runner;
            dynamic(move || {
                let runners = runner_availability.get();
                let first_installed = runners.iter().find(|(_, installed)| *installed).map(|(name, _)| name.clone());
                let mut choices = view().flex_row().flex_wrap().gap_1().justify_end().max_w(px(300.0));
                {
                    let ctx = ctx.clone();
                    let automatic = match &first_installed {
                        Some(name) => format!("Automatic ({name})"),
                        None => "Automatic (none installed)".to_owned(),
                    };
                    choices = choices.child(choice(
                        automatic,
                        "settings:runner:auto",
                        move || chosen.with(Option::is_none),
                        move || ctx.set_ai_runner(None),
                    ));
                }
                for (name, installed) in runners {
                    let ctx = ctx.clone();
                    let label = if installed { name.clone() } else { format!("{name} (not installed)") };
                    let (mine, set_to) = (name.clone(), name.clone());
                    let chosen_me = move || chosen.with(|c| c.as_deref() == Some(mine.as_str()));
                    choices = choices.child(choice(
                        label,
                        format!("settings:runner:{name}"),
                        chosen_me,
                        move || ctx.set_ai_runner(Some(set_to.clone())),
                    ));
                }
                choices.into_element()
            })
        };

        let site_text = match ctx.site.get_untracked() {
            Some(site) => format!("{} at {}", site.kind.name(), site.root.display()),
            None => "None: open a file or folder of a blog".to_owned(),
        };
        let publish_text = if ctx.publish_command.is_empty() { "Nothing yet".to_owned() } else { ctx.publish_command.join(" ") };
        let (edit_settings, edit_keymap, done, cancel) = (ctx.clone(), ctx.clone(), ctx.clone(), ctx.clone());
        let status = ctx.status;
        dialog()
            .animation(ModalAnimation::Fade)
            .on_cancel(move || cancel.close_settings())
            .child(
                view().flex_1().items_center().justify_center().p_6().child(
                    view()
                        .w_full()
                        .max_w(px(600.0))
                        .max_h(relative(1.0))
                        .rounded(move || theme().radius)
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().popover)
                        .test_id("settings")
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .px_5()
                                .pt_4()
                                .pb_3()
                                .border_b_1()
                                .border_color(move || theme().border)
                                .child(text("Settings").text_base().font_weight(FontWeight::SEMIBOLD).flex_1())
                                .child(text("Escape closes").text_xs().text_color(move || theme().muted_foreground)),
                        )
                        .child(
                            scroll()
                                .flex_1()
                                .min_h(px(0.0))
                                .child(
                                    view()
                                        .px_5()
                                        .pb_3()
                                        .child(section("Look"))
                                        .child(row(
                                            "Appearance",
                                            "Light, dark, or whichever the system uses.",
                                            view()
                                                .flex_row()
                                                .gap_1()
                                                .child(appearance_choice("System", Appearance::System))
                                                .child(appearance_choice("Light", Appearance::Light))
                                                .child(appearance_choice("Dark", Appearance::Dark)),
                                        ))
                                        .child(row("Text column", "How wide the document's text runs.", column))
                                        .child(row("Agent panel text", "The size of the text in agent terminals.", agent_text))
                                        .child(section("AI actions"))
                                        .child(row("Run with", "The command Ask AI and the AI: actions use.", runner_choices))
                                        .child(section("Blog"))
                                        .child(row(
                                            "Site",
                                            "Found from the open file or folder.",
                                            text(site_text).test_id("settings:site").text_xs().max_w(px(300.0)).truncate(),
                                        ))
                                        .child(row(
                                            "Publish runs",
                                            "After Publish Post, in the agent panel, from the site's folder: \"blog\": { \"publish\": [...] } in settings.json.",
                                            text(publish_text).text_xs().max_w(px(300.0)).truncate(),
                                        ))
                                        .child(section("In the files"))
                                        .child(row(
                                            "More settings",
                                            "Agent profiles, AI runners and actions live in settings.json; keys in keymap.json. Changes there apply at the next start.",
                                            view()
                                                .flex_row()
                                                .gap_1()
                                                .child(push("settings.json", "settings:edit-settings", || false, move || {
                                                    edit_settings.edit_config_file(settings::SETTINGS_FILE, "{}\n")
                                                }))
                                                .child(push("keymap.json", "settings:edit-keymap", || false, move || {
                                                    edit_keymap.edit_config_file(settings::KEYMAP_FILE, "[]\n")
                                                })),
                                        )),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .px_5()
                                .py_3()
                                .border_t_1()
                                .border_color(move || theme().border)
                                .child(
                                    text(status)
                                        .test_id("settings:status")
                                        .text_xs()
                                        .flex_1()
                                        .truncate()
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(ui::push_button("Done", "settings:done", true, || false, move || done.close_settings())),
                        ),
                ),
            )
            .into_element()
    }
}
