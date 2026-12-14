//! The agents on the Settings page: the model and effort each one starts
//! with, and which one answers Ask AI, with a model and effort of its own.
//!
//! A field left empty shows in grey what applies then. The command the
//! choices make shows below, the part being edited in color, with a line on
//! what can go there. A choice is kept (`settings.json`) when the focus
//! leaves its field, on Enter, and when the page goes.

use std::{cell::RefCell, rc::Rc};

use nsh_base::{SelectItem, input, select, theme};
#[cfg(target_arch = "wasm32")]
use crate::platform::blocking;
use nsh_core::{
    LiveRegion,
    element::{KeyOptions, KeyScope},
    keymap::{OverFocused, When},
    prelude::*,
};
use serde_json::Value;

use super::{Ctx, preferences};
use crate::{
    agent::{
        actions::Runner,
        cli::{self, Choice, Cli, Launch, Part, Place},
        profiles::Profile,
    },
    settings, ui,
};

/// A row: the agent's name, its model, its effort.
const ROW: f32 = 38.0;
const HEAD: f32 = 22.0;

/// Whose choice a field holds.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Whose {
    /// The agent's of this name, in the panel and where Ask AI has none.
    Agent(String),
    /// Ask AI's own.
    Asking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Model,
    Effort,
}

impl What {
    fn key(self) -> &'static str {
        match self {
            What::Model => "model",
            What::Effort => "effort",
        }
    }

    fn of(self, choice: &Choice) -> Option<&String> {
        match self {
            What::Model => choice.model.as_ref(),
            What::Effort => choice.effort.as_ref(),
        }
    }

    fn put(self, choice: &mut Choice, word: Option<String>) {
        match self {
            What::Model => choice.model = word,
            What::Effort => choice.effort = word,
        }
    }
}

/// The field being edited, or the last that was, with what it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Editing {
    whose: Whose,
    what: What,
    typed: String,
}

/// What a field's text is kept as: `Err` with the text when its agent has no
/// such effort.
fn kept(cli: &Cli, what: What, typed: &str) -> Result<Option<String>, String> {
    let word = typed.trim();
    match what {
        _ if word.is_empty() => Ok(None),
        What::Model => Ok(Some(word.to_owned())),
        What::Effort => {
            let word = word.to_lowercase();
            if cli.takes_effort(&word) { Ok(Some(word)) } else { Err(word) }
        }
    }
}

/// The rest of the first of `options` that starts with what is `typed`.
fn completion(options: &[String], typed: &str) -> String {
    let start = typed.to_lowercase();
    if start.trim().is_empty() {
        return String::new();
    }
    let found = options.iter().find(|o| o.len() > start.len() && o.is_char_boundary(start.len()) && o[..start.len()].to_lowercase() == start);
    found.map(|o| o[start.len()..].to_owned()).unwrap_or_default()
}

/// The effort a step `by` from what is `typed`, around through none.
fn stepped(efforts: &[&str], typed: &str, by: isize) -> String {
    let typed = typed.trim().to_lowercase();
    let at = efforts.iter().position(|e| *e == typed).map_or(0, |i| i + 1) as isize;
    match (at + by).rem_euclid(efforts.len() as isize + 1) {
        0 => String::new(),
        i => efforts[i as usize - 1].to_owned(),
    }
}

/// The line under the command, about the field `editing` of `cli` or, with
/// none, about the command. `choice` is what applies, the field's text in it.
fn about(cli: &Cli, editing: Option<(What, &str)>, choice: &Choice, place: Place, completes: bool) -> String {
    let name = cli.name;
    if let Some((What::Effort, typed)) = editing
        && let Err(wrong) = kept(cli, What::Effort, typed)
    {
        // Half a word is no mistake yet.
        return if cli.efforts.iter().any(|e| e.starts_with(&wrong)) {
            format!("Takes {}.", cli.efforts_in_words())
        } else {
            format!("{}.", cli.no_such_effort(&wrong))
        };
    }
    if choice.effort.is_some() && cli.effort_needs_model && choice.model.is_none() {
        return format!("{name} takes an effort only with a model. Fill in a model to use it.");
    }
    if choice.effort.is_some() && place == Place::Panel && !cli.effort_in_panel {
        return format!("{name} uses the effort for Ask AI only. Its own screen takes just the model.");
    }
    match editing {
        Some((What::Model, _)) if completes => format!("Any model {name} accepts. Tab completes the ones it lists."),
        Some((What::Model, _)) => format!("Any model {name} accepts."),
        Some((What::Effort, _)) => format!("Takes {}. Up and Down step through them.", cli.efforts_in_words()),
        None if place == Place::Ask => "This runs when you ask for an edit.".to_owned(),
        None => format!("This runs when you start {name} in the agent panel."),
    }
}

impl Ctx {
    /// The model and effort Ask AI uses with the runner `name`: its own, else
    /// the agent's.
    pub(super) fn asking_choice(&self, name: &str) -> Choice {
        let own = self.ai_choice.get_untracked();
        own.or(&self.panel.choice(name).unwrap_or_default())
    }

    /// Makes Ask AI use the runner `name`. A model and effort chosen for
    /// another one go: they may mean nothing to this one.
    fn set_ai_runner(&self, name: &str) {
        if self.ai_runner.get_untracked().as_deref() == Some(name) {
            return;
        }
        let saved = self.pin_ai_runner(name);
        for what in [What::Model, What::Effort] {
            if what.of(&self.ai_choice.get_untracked()).is_some() {
                self.write_setting(&["ai", what.key()], None);
            }
        }
        self.ai_choice.set(Choice::default());
        if saved {
            self.say(format!("Ask AI uses {name}"));
        }
    }

    fn pin_ai_runner(&self, name: &str) -> bool {
        if self.ai_runner.get_untracked().as_deref() == Some(name) {
            return true;
        }
        self.ai.config.borrow_mut().chosen = Some(name.to_owned());
        self.ai_runner.set(Some(name.to_owned()));
        self.write_setting(&["ai", "use"], Some(Value::from(name)))
    }

    /// Keeps `word` as the model or effort of `whose`; `runner` is the one
    /// Ask AI uses now.
    fn set_choice(&self, whose: &Whose, what: What, word: Option<String>, runner: &str) {
        let value = word.clone().map(Value::from);
        let saved = match whose {
            Whose::Agent(name) => {
                let before = self.panel.choice(name).unwrap_or_default();
                if what.of(&before) == word.as_ref() {
                    return;
                }
                self.panel.choices.update(|all| {
                    if let Some((_, choice)) = all.iter_mut().find(|(n, _)| n == name) {
                        what.put(choice, word.clone());
                    }
                });
                self.write_agent_setting(name, what.key(), value)
            }
            Whose::Asking => {
                let now = self.ai_runner.get_untracked();
                if now.is_some_and(|now| now != runner) || what.of(&self.ai_choice.get_untracked()) == word.as_ref() {
                    return;
                }
                self.ai_choice.update(|choice| what.put(choice, word.clone()));
                // It means something to this runner only, so this stays the
                // one even when another that comes first is installed.
                self.pin_ai_runner(runner) && self.write_setting(&["ai", what.key()], value)
            }
        };
        if saved {
            let who = match whose {
                Whose::Agent(name) => name,
                Whose::Asking => "Ask AI",
            };
            self.say(match word {
                Some(word) => format!("{who}: {} {word}", what.key()),
                None => format!("{who}: {} left to the agent", what.key()),
            });
        }
    }

    fn write_agent_setting(&self, name: &str, key: &str, value: Option<Value>) -> bool {
        self.write_settings_file(|file| settings::write_agent(file, name, key, value))
    }

    /// Asks the program of `command` for its models, once while the app runs.
    fn list_models(&self, cli: &'static Cli, command: &[String]) {
        let program = command[0].clone();
        if self.agent_models.with_untracked(|all| all.iter().any(|(p, _)| *p == program)) {
            return;
        }
        self.agent_models.update(|all| all.push((program.clone(), cli.known_models())));
        let (models, command) = (self.agent_models, command.to_vec());
        self.ai.owner.run(|| {
            spawn(async move {
                let Ok(listed) = blocking(move || cli.list_models(&command)).await else { return };
                if !listed.is_empty() {
                    models.update(|all| {
                        if let Some((_, models)) = all.iter_mut().find(|(p, _)| *p == program) {
                            models.extend(listed);
                        }
                    });
                }
            });
        });
    }
}

/// What every field of the section shares.
#[derive(Clone)]
struct Section {
    ctx: Ctx,
    narrow: Memo<bool>,
    editing: Signal<Option<Editing>>,
    /// The runner Ask AI uses now: the chosen one, else the first installed.
    runner: Memo<Option<String>>,
}

/// A row's three places, side by side.
fn places(narrow: Memo<bool>, name: AnyElement, model: AnyElement, effort: AnyElement) -> View {
    view()
        .flex_row()
        .items_center()
        .gap_x(move || px(if narrow.get() { 12.0 } else { 18.0 }))
        .child(view().flex_shrink_0().w(move || px(if narrow.get() { 100.0 } else { 120.0 })).child(name))
        .child(view().flex_1().min_w(px(0.0)).child(model))
        .child(view().flex_shrink_0().w(move || px(if narrow.get() { 76.0 } else { 96.0 })).child(effort))
}

fn muted(content: impl IntoReactive<SharedString>) -> Text {
    text(content).text_size(Points(12.0)).line_height(px(18.0)).text_color(move || theme().muted_foreground)
}

/// Binds `key` over the focused field while this is mounted.
fn bind_key(key: &str, pass_through: bool, run: impl Fn() + 'static) {
    let options = KeyOptions {
        scope: KeyScope::App,
        when: When::Always,
        over_focused: OverFocused::Always,
        repeat: true,
        pass_through,
        ..KeyOptions::default()
    };
    on_key_with(key, options, move |_| run());
}

impl Section {
    /// What applies to `whose` for `cli`, and where its command runs.
    fn stored(&self, whose: &Whose) -> Choice {
        match whose {
            Whose::Agent(name) => self.ctx.panel.choices.with(|all| all.iter().find(|(n, _)| n == name).map(|(_, c)| c.clone())).unwrap_or_default(),
            Whose::Asking => self.ctx.ai_choice.get(),
        }
    }

    /// The agent's own choice, which Ask AI takes where it has none.
    fn under(&self, whose: &Whose) -> Choice {
        match whose {
            Whose::Agent(_) => Choice::default(),
            Whose::Asking => self.runner.get().map(|name| self.stored(&Whose::Agent(name))).unwrap_or_default(),
        }
    }

    /// A word to fill in: a dotted line, solid in the focus color while
    /// typing, with the rest of a known word in grey after what is typed.
    /// `runner` is the one Ask AI uses, for a field of its row.
    fn field(&self, whose: Whose, what: What, cli: &'static Cli, command: Vec<String>, runner: &str) -> AnyElement {
        let name = match &whose {
            Whose::Agent(name) => name.clone(),
            Whose::Asking => "Ask AI".to_owned(),
        };
        if what == What::Effort && cli.efforts.is_empty() {
            return muted("None").line_height(px(30.0)).into_element();
        }
        let typed = signal(untracked(|| what.of(&self.stored(&whose)).cloned().unwrap_or_default()));
        let (focused, composing) = (signal(false), signal(false));
        let field = element_ref();

        let options = {
            let (models, program) = (self.ctx.agent_models, command[0].clone());
            computed(move || match what {
                What::Model => models.with(|all| all.iter().find(|(p, _)| *p == program).map(|(_, m)| m.clone())).unwrap_or_default(),
                What::Effort => cli.efforts.iter().map(|e| (*e).to_owned()).collect(),
            })
        };
        let rest = computed(move || {
            if !focused.get() || composing.get() {
                return String::new();
            }
            options.with(|options| typed.with(|typed| completion(options, typed)))
        });
        let tell = {
            let (editing, whose) = (self.editing, whose.clone());
            move || editing.set(Some(Editing { whose: whose.clone(), what, typed: typed.get_untracked() }))
        };
        let put = {
            let tell = tell.clone();
            move |word: String| {
                let end = word.encode_utf16().count() as u32;
                typed.set(word);
                field.set_selection(end, end);
                tell();
            }
        };
        let complete = {
            let put = put.clone();
            move || {
                let rest = rest.get_untracked();
                if !rest.is_empty() {
                    put(format!("{}{rest}", typed.get_untracked()));
                }
            }
        };
        let keep = {
            let (ctx, whose, runner) = (self.ctx.clone(), whose.clone(), runner.to_owned());
            move |typed: &str| {
                if let Ok(word) = kept(cli, what, typed) {
                    ctx.set_choice(&whose, what, word, &runner);
                }
            }
        };
        // The page can go with the focus still here (Escape, opening a file),
        // and the field's signals with it: its text while focused, for then.
        let unsaved: Rc<RefCell<Option<String>>> = Rc::default();
        effect({
            let unsaved = unsaved.clone();
            move || *unsaved.borrow_mut() = focused.get().then(|| typed.get())
        });
        cleanup({
            let keep = keep.clone();
            move || {
                if let Some(typed) = unsaved.take() {
                    keep(&typed);
                }
            }
        });

        let placeholder = {
            let (section, whose) = (self.clone(), whose.clone());
            move || what.of(&section.under(&whose)).cloned().unwrap_or_else(|| "Default".to_owned())
        };
        let wrong = computed(move || kept(cli, what, &typed.get()).is_err() && rest.with(String::is_empty));
        let palette = self.ctx.palette;
        let keys_on = move || focused.get() && !composing.get() && palette.with(Option::is_none);
        // Tab takes the grey rest and moves on; bound only while there is one.
        let tab = {
            let complete = complete.clone();
            move || {
                let complete = complete.clone();
                bind_key("tab", true, complete);
                view()
            }
        };
        let arrows = move || {
            for (key, by) in [("down", 1), ("up", -1)] {
                let put = put.clone();
                bind_key(key, false, move || put(stepped(cli.efforts, &typed.get_untracked(), by)));
            }
            view()
        };
        let id = match &whose {
            Whose::Agent(name) => format!("settings:agent:{name}:{}", what.key()),
            Whose::Asking => format!("settings:ask:{}", what.key()),
        };
        let (on_focus, on_change, on_blur, on_submit) = (tell.clone(), tell, keep.clone(), keep);
        let lists = (what == What::Model).then(|| self.ctx.clone());
        view()
            .w_full()
            .h(px(30.0))
            .border_b_1()
            .border_dotted()
            .border_color(move || if focused.get() || wrong.get() { theme().foreground } else { theme().muted_foreground })
            .style_when(move || focused.get(), |s| s.border_solid())
            .style_when(move || focused.get() && !wrong.get(), |s| s.border_color(theme().ring))
            .child(
                view()
                    .absolute()
                    .left(px(0.0))
                    .right(px(0.0))
                    .top(px(5.0))
                    .flex_row()
                    .overflow_hidden()
                    .pointer_events(PointerEvents::None)
                    .accessibility_elements_hidden(true)
                    .child(preferences::body_text(move || SharedString::from(typed.get())).whitespace_nowrap().flex_shrink_0().opacity(0.0))
                    .child(
                        preferences::body_text(move || SharedString::from(rest.get()))
                            .test_id(&format!("{id}:rest"))
                            .whitespace_nowrap()
                            .text_color(move || theme().muted_foreground),
                    ),
            )
            .child(
                input()
                    .value(move || typed.get())
                    .placeholder(placeholder)
                    .label(format!("{name} {}", what.key()))
                    .submit_behavior(SubmitBehavior::Submit)
                    .auto_correct(false)
                    .auto_capitalize(AutoCapitalize::None)
                    .element_ref(&field)
                    .test_id(&id)
                    .w_full()
                    .h(px(29.0))
                    .px_0()
                    .text_size(Points(14.0))
                    .border_color(ui::clear_color())
                    .bg(ui::clear_color())
                    .on_focus(move || {
                        focused.set(true);
                        if let Some(ctx) = &lists {
                            ctx.list_models(cli, &command);
                        }
                        on_focus();
                    })
                    .on_blur(move || {
                        on_blur(&typed.get_untracked());
                        focused.set(false);
                    })
                    .on_composition_change(move |c: &Composition| composing.set(c.composing))
                    .on_change(move |v: &str| {
                        typed.set(v.to_owned());
                        on_change();
                    })
                    .on_submit(move |_: &str| {
                        complete();
                        on_submit(&typed.get_untracked());
                    }),
            )
            .child(when(move || keys_on() && rest.with(|r| !r.is_empty()), tab))
            .child(when(move || what == What::Effort && keys_on(), arrows))
            .into_element()
    }

    /// The installed agents that take a model, each with its choice.
    fn agents(&self, shown: Vec<Profile>) -> View {
        let narrow = self.narrow;
        let mut list = view().w_full().child(
            places(narrow, view().into_element(), muted("Model").into_element(), muted("Effort").into_element()).h(px(HEAD)),
        );
        for profile in shown {
            let Some(cli) = Cli::of(&profile.command) else { continue };
            let whose = Whose::Agent(profile.name.clone());
            list = list.child(
                places(
                    narrow,
                    preferences::body_text(profile.name.clone()).truncate().into_element(),
                    self.field(whose.clone(), What::Model, cli, profile.command.clone(), ""),
                    self.field(whose, What::Effort, cli, profile.command, ""),
                )
                .h(px(ROW)),
            );
        }
        list
    }

    /// Who answers Ask AI, and its model and effort for that.
    fn asking(&self, runners: Vec<String>) -> AnyElement {
        let section = self.clone();
        dynamic(move || {
            let Some(name) = section.runner.get() else { return view() };
            let mut items: Vec<SelectItem> = runners.iter().map(|r| SelectItem::new(r.clone(), r.clone())).collect();
            if !runners.contains(&name) {
                items.push(SelectItem::new(name.clone(), name.clone()));
            }
            let (ctx, editing) = (section.ctx.clone(), section.editing);
            let picker = select()
                .items(items)
                .value(SharedString::from(name.clone()))
                .accessibility_label("Agent for Ask AI")
                .test_id("settings:ask:agent")
                .trigger(
                    view().h(px(30.0)).justify_center().items_start().child(
                        preferences::body_text(name.clone())
                            .truncate()
                            .underline()
                            .text_decoration_dotted()
                            .text_decoration_color(move || theme().muted_foreground),
                    ),
                )
                .popup_class("min-w-40 rounded-md border border-border bg-popover")
                .list_class("p-1")
                .item_class("h-8 px-2 justify-center rounded-md text-sm text-foreground focus:bg-accent selected:font-medium")
                .on_change(move |chosen: &Option<SharedString>| {
                    if let Some(chosen) = chosen {
                        // Under the window: the row this is in goes with it.
                        ctx.ai.owner.run(|| ctx.set_ai_runner(chosen));
                        // The command below is now this one's.
                        editing.set(None);
                    }
                })
                .into_element();
            let Some(runner) = section.runner_named(&name) else { return view() };
            let (model, effort) = match Cli::of(&runner.command) {
                Some(cli) => (
                    section.field(Whose::Asking, What::Model, cli, runner.command.clone(), &name),
                    section.field(Whose::Asking, What::Effort, cli, runner.command, &name),
                ),
                // A command of the user's own, which says its model itself.
                None => (view().into_element(), view().into_element()),
            };
            places(section.narrow, picker, model, effort).h(px(ROW))
        })
    }

    fn runner_named(&self, name: &str) -> Option<Runner> {
        self.ctx.ai.config.borrow().runners.iter().find(|r| r.name == name).cloned()
    }

    /// The command the choices make, which part of it to color, and the line
    /// on it.
    fn command(&self) -> Option<(Launch, Option<Part>, String)> {
        let editing = self.editing.get();
        let asked = || editing.as_ref().map(|e| (e.what, e.typed.as_str()));
        let with = |whose: &Whose, cli: &Cli| {
            let mut choice = self.stored(whose);
            if let Some((what, typed)) = asked() {
                what.put(&mut choice, kept(cli, what, typed).unwrap_or_default());
            }
            choice.or(&self.under(whose))
        };
        let part = asked().map(|(what, _)| if what == What::Model { Part::Model } else { Part::Effort });
        let completes = |command: &[String]| self.ctx.agent_models.with(|all| all.iter().any(|(p, m)| p == &command[0] && !m.is_empty()));
        if let Some(Editing { whose: whose @ Whose::Agent(name), .. }) = &editing {
            let profile = self.ctx.panel.profile(name)?;
            let cli = Cli::of(&profile.command)?;
            let choice = with(whose, cli);
            let says = about(cli, asked(), &choice, Place::Panel, completes(&profile.command));
            return Some((cli::launch(&profile.command, &choice, Place::Panel), part, says));
        }
        let name = self.runner.get()?;
        let runner = self.runner_named(&name)?;
        let found = self.ctx.runner_available.with(|all| all.iter().any(|(n, found)| *n == name && *found));
        let Some(cli) = Cli::of(&runner.command).filter(|_| found) else {
            let says = if found {
                "This runs when you ask for an edit.".to_owned()
            } else {
                format!("{} was not found on this computer. Install it or choose another agent.", runner.command[0])
            };
            return Some((runner.launch(&Choice::default()), None, says));
        };
        let choice = with(&Whose::Asking, cli);
        let says = about(cli, asked(), &choice, Place::Ask, completes(&runner.command));
        Some((runner.launch(&choice), part, says))
    }

    fn command_view(&self) -> AnyElement {
        let section = self.clone();
        let made = computed(move || section.command());
        let line = move || {
            let mut line = text("").test_id("settings:command").text_size(Points(13.0)).line_height(px(20.0)).app_class("font-mono");
            if let Some((launch, edited, _)) = made.get() {
                for (part, words) in launch.shown {
                    let mark = edited == Some(part);
                    line = line.child(text(words).text_color(move || if mark { theme().primary } else { theme().foreground }));
                }
            }
            line
        };
        let says = move || SharedString::from(made.with(|m| m.as_ref().map(|(_, _, says)| says.clone()).unwrap_or_default()));
        view()
            .mt(px(14.0))
            .min_h(px(63.0))
            .px(px(14.0))
            .py(px(11.0))
            .rounded(px(6.0))
            .bg(move || theme().muted)
            .child(dynamic(line))
            .child(muted(says).test_id("settings:command:about").mt(px(3.0)).accessibility_live_region(|| LiveRegion::Polite))
            .into_element()
    }
}

/// A label with what it names beside it, or under it when narrow. `drop` is
/// how far down the label's first line goes.
fn labelled(title: &'static str, drop: f32, narrow: Memo<bool>, content: impl IntoElement) -> View {
    view()
        .flex_row()
        .style_when(move || narrow.get(), |s| s.flex_col())
        .child(
            preferences::label(title, narrow)
                .justify_center()
                .h(move || px(if narrow.get() { 28.0 } else { ROW }))
                .mt(move || px(if narrow.get() { 0.0 } else { drop })),
        )
        .child(view().min_w(px(0.0)).style_when(move || !narrow.get(), |s| s.flex_1()).child(content))
}

/// The section, under a line of the Settings page.
pub(super) fn section(ctx: &Ctx, narrow: Memo<bool>) -> AnyElement {
    let (chosen, found) = (ctx.ai_runner, ctx.runner_available);
    let runner = computed(move || {
        chosen.get().or_else(|| found.with(|all| all.iter().find(|(_, installed)| *installed).map(|(name, _)| name.clone())))
    });
    let section = Section { ctx: ctx.clone(), narrow, editing: signal(None), runner };
    let available = ctx.agent_available;
    dynamic(move || {
        let names = available.get();
        let shown: Vec<Profile> =
            section.ctx.panel.profiles.iter().filter(|p| names.contains(&p.name) && Cli::of(&p.command).is_some()).cloned().collect();
        let runners: Vec<String> = found.get().into_iter().filter(|(_, installed)| *installed).map(|(name, _)| name).collect();
        section.editing.set(None);
        if shown.is_empty() && runners.is_empty() && chosen.get_untracked().is_none() {
            return labelled(
                "Agents",
                0.0,
                narrow,
                view()
                    .test_id("settings:no-agents")
                    .py(px(9.0))
                    .child(preferences::body_text("No agents found on this computer."))
                    .child(
                        muted("Install Claude Code, Codex, opencode, pi or another agent, then open Settings again. Marknext looks for them each time.")
                            .mt(px(4.0)),
                    ),
            );
        }
        let agents = (!shown.is_empty()).then(|| labelled("Agents", HEAD, narrow, section.agents(shown)).mb(px(14.0)));
        let asking = view().child(section.asking(runners)).child(section.command_view());
        let mut page = view();
        if let Some(agents) = agents {
            page = page.child(agents);
        }
        page.child(labelled("Ask AI with", 0.0, narrow, asking))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(name: &str) -> &'static Cli {
        cli::KNOWN.iter().find(|c| c.name == name).unwrap()
    }

    #[test]
    fn a_known_word_completes_what_is_typed() {
        let options = ["gpt-6-sol".to_owned(), "gpt-6-luna".to_owned()];
        assert_eq!(completion(&options, "gpt-6-l"), "una");
        assert_eq!(completion(&options, "GPT"), "-6-sol");
        for typed in ["", " ", "gpt-6-sol", "opus", "模型"] {
            assert_eq!(completion(&options, typed), "", "{typed}");
        }
    }

    #[test]
    fn efforts_step_around_through_none() {
        let efforts = ["low", "high"];
        assert_eq!(stepped(&efforts, "", 1), "low");
        assert_eq!(stepped(&efforts, "low", 1), "high");
        assert_eq!(stepped(&efforts, "high", 1), "");
        assert_eq!(stepped(&efforts, "", -1), "high");
        assert_eq!(stepped(&efforts, "odd", 1), "low");
    }

    #[test]
    fn a_wrong_effort_is_named_only_once_it_cannot_become_one() {
        let says = |typed: &str| about(known("Codex"), Some((What::Effort, typed)), &Choice::default(), Place::Panel, false);
        assert!(says("hi").starts_with("Takes low"), "{}", says("hi"));
        assert!(says("hgih").contains("no effort called “hgih”"), "{}", says("hgih"));
        assert!(says("High").contains("step through"), "{}", says("High"));
    }

    #[test]
    fn limits_of_an_agent_are_said() {
        let effort = Choice { model: None, effort: Some("high".into()) };
        let both = Choice { model: Some("a/b".into()), ..effort.clone() };
        let says = |choice: &Choice, place| about(known("opencode"), None, choice, place, false);
        assert!(says(&effort, Place::Ask).contains("only with a model"));
        assert_eq!(says(&both, Place::Ask), "This runs when you ask for an edit.");
        assert_eq!(about(known("Droid"), None, &effort, Place::Panel, false), "Droid uses the effort for Ask AI only. Its own screen takes just the model.");
    }
}
