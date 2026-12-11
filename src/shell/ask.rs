//! Ask AI: one line in the page, right under the text it is about. It takes
//! the request, waits, shows the reply in the page's own type, and puts it
//! in the text's place or below it.
//!
//! The document holds the text (`doc::ask`): it keeps room under it, dims it
//! while a reply would replace it, and moves with edits. The line is drawn in
//! the editor's content layer, so it scrolls with the page.
//!
//! Motion (none when the user asks for less): the text below glides 240 ms
//! as the line opens, closes or shows a reply; the line fades in over 180 ms,
//! a reply once its room is opening; what Enter does replaces the tool's name
//! over 120 ms; the old text dims over 180 ms. Nothing moves while typing.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use nsh_base::{input, text_view, theme};
use nsh_core::{
    LayoutAnimation, LayoutCurve, LayoutTransition,
    element::{KeyOptions, KeyScope},
    keymap::{OverFocused, When},
    prelude::*,
};

use super::{Ctx, FLASH_TIME};
use crate::{
    agent::actions::{self, Action, Mode, Run, RunState, Runner},
    doc::Blocks,
    ui,
};

/// Between the text and the line, the reply and the line, and the line and
/// what follows.
const GAP: f32 = 6.0;
/// The line's height with one row of text.
const ROW: f32 = 32.0;
/// How far the wash reaches past the text on both sides: the editor's side
/// padding (`ui::document_classes`).
const SIDE: f32 = 12.0;

/// What the line shows.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    /// A field for the request.
    Asking,
    /// The request, while the AI works on it.
    Waiting,
    /// Its reply, and what to do with it.
    Reply(String),
    /// Why there is none.
    Failed(String),
}

/// Something asked of the AI.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Request {
    /// What the line shows: the request, or an action's name.
    words: String,
    /// What the AI is told: the request, or the action's instruction.
    instruction: String,
    /// The reply goes below the text rather than in its place.
    below: bool,
}

/// The line's state. Clones share it.
#[derive(Clone)]
pub(super) struct AskLine {
    /// `None` while it is closed.
    step: Signal<Option<Step>>,
    /// The request as it is typed.
    words: Signal<String>,
    /// The last request of this session.
    last: Signal<Option<Request>>,
    /// The name of the command asked.
    tool: Signal<String>,
    /// The text is an empty line: a reply just goes in.
    empty: Signal<bool>,
    /// The text changed after it was given to the AI.
    stale: Signal<bool>,
    /// The pointer or the focus is on the place Enter does not put it.
    other: Signal<bool>,
    /// The top and bottom of the text, in the content layer.
    place: Signal<(f32, f32)>,
    /// The line has the keyboard focus.
    pub(super) focused: Signal<bool>,
    /// It had the focus since it opened.
    visited: Rc<Cell<bool>>,
    /// The input method is in the middle of a word.
    composing: Signal<bool>,
    /// The next change of the line's height glides.
    glides: Rc<Cell<bool>>,
    root: ElementRef,
    field: ElementRef,
    run: Rc<RefCell<Option<(Run, Blocks)>>>,
    /// Changes with `run`.
    runs: Signal<u64>,
}

impl AskLine {
    pub(super) fn new() -> Self {
        let line = AskLine {
            step: signal(None),
            words: signal(String::new()),
            last: signal(None),
            tool: signal(String::new()),
            empty: signal(false),
            stale: signal(false),
            other: signal(false),
            place: signal((0.0, 0.0)),
            focused: signal(false),
            visited: Rc::new(Cell::new(false)),
            composing: signal(false),
            glides: Rc::new(Cell::new(false)),
            root: element_ref(),
            field: element_ref(),
            run: Rc::new(RefCell::new(None)),
            runs: signal(0),
        };
        let (focused, visited) = (line.focused, line.visited.clone());
        line.root.on_focus_in(move || {
            visited.set(true);
            focused.set(true);
        });
        line.root.on_focus_out(move || focused.set(false));
        line
    }

    pub(super) fn is_open(&self) -> bool {
        self.step.with_untracked(Option::is_some)
    }

    fn is_asking(&self) -> bool {
        self.step.with_untracked(|s| matches!(s, Some(Step::Asking)))
    }

    /// The reply would go below the text, as things are.
    fn goes_below(&self) -> bool {
        let asked = self.last.with(|l| l.as_ref().is_some_and(|l| l.below));
        self.stale.get() || asked != self.other.get()
    }

    /// The focus goes to the line once it is laid out: to its field, or to
    /// the line itself, whose keys it then is.
    fn take_focus(&self) {
        let line = self.clone();
        set_timeout(Duration::ZERO, move || {
            if line.is_asking() {
                line.field.focus();
            } else if line.is_open() {
                line.root.focus();
                // Its keys are bound with the focus, not a round trip later.
                line.focused.set(true);
            }
        });
    }
}

/// What moves in the next commit glides there.
fn glide() {
    if !reduce_motion() {
        let update = Some(LayoutTransition::new(LayoutCurve::EaseOut, 240.0));
        animate_layout(LayoutAnimation { update, ..LayoutAnimation::default() });
    }
}

/// A fade in over `ms` after `delay`.
fn fade(ms: f32, delay: f32) -> Motion {
    motion().entering(MotionSpec::from(MotionPreset::FadeIn).timing(|mut t| {
        t.duration_ms = ms;
        t.delay_ms = delay;
        t
    }))
}

impl Ctx {
    /// Does `action` under the window: the control it comes from often goes
    /// with it, and would take the timers started meanwhile along.
    fn line_do(&self, action: fn(&Ctx)) {
        self.ai.owner.run(|| action(self));
    }

    /// The command that answers; says why when there is none.
    fn ai_command(&self) -> Option<Runner> {
        let Some(runner) = self.ai.config.borrow().runner().cloned() else {
            self.say("No AI command found: install claude, codex, opencode or pi, or set \"ai\" in settings.json");
            return None;
        };
        if !runner.available() {
            self.say(format!("{} is not installed ({})", runner.name, runner.command[0]));
            return None;
        }
        Some(runner)
    }

    /// Opens the line under the text at the cursor, or goes to the one
    /// there. From the line itself, asks again with the same words.
    pub(super) fn ask_ai(&self) {
        let line = &self.ask;
        if line.is_open() && line.focused.get_untracked() {
            if !line.is_asking() {
                self.ask_again();
            }
        } else if line.is_open() && self.document.selection_held() {
            line.take_focus();
        } else if self.open_line() {
            line.step.set(Some(Step::Asking));
        }
        self.focus_after_page();
    }

    /// Asked from a page: the focus moves on once the document shows again,
    /// to the line or, when none opened, to the document.
    fn focus_after_page(&self) {
        if self.returning.get() {
            self.once_rendered(|ctx| if ctx.ask.is_open() { ctx.ask.take_focus() } else { ctx.focus_document() });
        }
    }

    /// Asks with an action of the user's own (`settings.json`).
    pub(super) fn ask_action(&self, action: &Action) {
        if self.open_line() {
            self.send_request(Request {
                words: action.name.clone(),
                instruction: action.instruction.clone(),
                below: action.mode == Mode::Below,
            });
        }
        self.focus_after_page();
    }

    /// Makes room for the line under the text at the cursor. What was asked
    /// before is dropped.
    fn open_line(&self) -> bool {
        if self.source_mode.get_untracked() {
            self.say("Ask AI works in the rich text view (Toggle Source Mode)");
            return false;
        }
        let Some(runner) = self.ai_command() else { return false };
        let line = &self.ask;
        self.stop_run();
        line.step.set(None);
        glide();
        if !self.document.hold_selection((GAP + ROW + GAP) as u32) {
            self.say("Put the cursor in the text the AI should work on");
            return false;
        }
        line.tool.set(runner.name);
        line.words.set(String::new());
        line.empty.set(self.document.held_blocks().is_some_and(|b| b.markdown.trim().is_empty()));
        line.stale.set(false);
        line.other.set(false);
        line.composing.set(false);
        line.visited.set(false);
        // It scrolls into view once laid out (`make_room`).
        line.glides.set(true);
        self.place_line();
        let ctx = self.clone();
        set_timeout(Duration::ZERO, move || ctx.place_line());
        true
    }

    /// Scrolls the line into view.
    fn show_line(&self) {
        if self.ask.is_open() {
            let options = RevealOptions::default().vertical(ScrollAlignment::Nearest).animated(!reduce_motion());
            self.ask.root.reveal(options);
        }
    }

    /// Puts the line where its text is now.
    pub(super) fn place_line(&self) {
        if let Some((top, bottom)) = self.document.held_box() {
            let place = (top.0, bottom.0);
            if place != self.ask.place.get_untracked() {
                self.ask.place.set(place);
            }
        }
    }

    /// The line is `height` tall: the text after it makes room.
    fn make_room(&self, height: f32) {
        let glides = self.ask.glides.take();
        if !self.document.holds() {
            return;
        }
        if glides {
            glide();
        }
        self.document.set_room((GAP + height + GAP).ceil() as u32);
        if glides {
            let ctx = self.clone();
            set_timeout(Duration::ZERO, move || ctx.show_line());
        }
    }

    /// After an edit: the line follows its text, or goes when that is gone.
    pub(super) fn line_edited(&self) {
        let line = &self.ask;
        if !line.is_open() {
            return;
        }
        if !self.document.holds() {
            self.drop_line();
            return;
        }
        let stale = line.run.borrow().as_ref().is_some_and(|(_, asked)| !self.document.unchanged(asked));
        if stale != line.stale.get_untracked() {
            line.stale.set(stale);
        }
        let ctx = self.clone();
        set_timeout(Duration::ZERO, move || ctx.place_line());
    }

    /// The editor took the focus: a line nothing was typed in goes.
    pub(super) fn line_left(&self) {
        let line = &self.ask;
        line.focused.set(false);
        if line.is_asking() && line.visited.get() && line.words.with_untracked(|w| w.trim().is_empty()) {
            self.drop_line();
        }
    }

    fn stop_run(&self) {
        if let Some((run, _)) = self.ask.run.borrow_mut().take() {
            run.stop();
        }
    }

    /// Takes the line away, with what was asked. Whether there was one.
    pub(super) fn drop_line(&self) -> bool {
        let line = &self.ask;
        if !line.is_open() {
            return false;
        }
        self.stop_run();
        line.step.set(None);
        line.focused.set(false);
        if self.document.holds() {
            glide();
            self.document.let_go();
        }
        true
    }

    /// The line's Escape: stops, discards or closes it.
    pub(super) fn close_line(&self) {
        if self.drop_line() {
            self.focus_document();
        }
    }

    /// Asks with what is typed in the line.
    fn submit_line(&self, below: bool) {
        let words = self.ask.words.with_untracked(|w| w.trim().to_owned());
        if !words.is_empty() && !self.ask.composing.get_untracked() {
            self.send_request(Request { instruction: words.clone(), words, below });
        }
    }

    fn send_request(&self, request: Request) {
        let Some(runner) = self.ai_command() else { return };
        // The line numbers the AI is given are the file's: write it first.
        if self.document.path().is_some() && self.document.is_dirty() && !self.conflict.get_untracked() {
            if let Err(e) = self.document.save() {
                self.say(e);
            }
            self.refresh();
        }
        let Some(blocks) = self.document.held_blocks() else {
            self.drop_line();
            return;
        };
        self.stop_run();
        let line = &self.ask;
        let names = self.file_names();
        let place = names.as_ref().map(|(file, _)| (file.as_str(), blocks.start, blocks.end));
        let mode = if request.below { Mode::Below } else { Mode::Replace };
        let prompt = actions::prompt(&request.instruction, mode, &blocks.markdown, place);
        let cwd = self.panel.cwd.borrow().clone();
        let launch = runner.launch(&self.asking_choice(&runner.name));
        let run = self.ai.owner.run(|| Run::start(&launch, prompt, cwd));
        *line.run.borrow_mut() = Some((run, blocks));
        line.tool.set(runner.name);
        line.stale.set(false);
        line.other.set(false);
        line.last.set(Some(request));
        line.glides.set(true);
        line.step.set(Some(Step::Waiting));
        line.runs.update(|n| *n += 1);
        line.take_focus();
    }

    /// Back to the field, with the last request in it.
    fn ask_again(&self) {
        let line = &self.ask;
        self.stop_run();
        line.words.set(line.last.with_untracked(|l| l.as_ref().map(|l| l.instruction.clone()).unwrap_or_default()));
        line.stale.set(false);
        line.other.set(false);
        line.glides.set(true);
        line.step.set(Some(Step::Asking));
    }

    fn retry(&self) {
        if let Some(last) = self.ask.last.get_untracked() {
            self.send_request(last);
        }
    }

    /// The last request goes in the empty field.
    fn recall(&self) {
        if let Some(last) = self.ask.last.get_untracked() {
            self.ask.field.focus();
            self.ask.field.insert_text(last.instruction);
        }
    }

    /// The AI's command ended as `state` says.
    fn run_ended(&self, state: RunState) {
        let line = &self.ask;
        if !line.step.with_untracked(|s| matches!(s, Some(Step::Waiting))) {
            return;
        }
        let output = line.run.borrow().as_ref().map(|(run, _)| run.output.get_untracked()).unwrap_or_default();
        let reply = actions::clean_reply(&output);
        let tool = line.tool.get_untracked();
        let step = match state {
            RunState::Running => return,
            RunState::Failed(why) => Step::Failed(format!("{tool} {why}")),
            RunState::Done if reply.is_empty() => Step::Failed(format!("{tool} sent nothing back.")),
            RunState::Done => Step::Reply(reply),
        };
        let replied = matches!(step, Step::Reply(_));
        line.glides.set(true);
        line.step.set(Some(step));
        if line.focused.get_untracked() {
            // The button that had it may have gone.
            line.take_focus();
        } else if replied {
            self.say(format!("{tool} replied"));
        } else {
            self.say(format!("{tool} did not reply"));
        }
    }

    /// Puts the reply in where it was asked to go, or in the `other` place.
    pub(super) fn put_reply(&self, other: bool) {
        let line = &self.ask;
        let reply = match line.step.get_untracked() {
            Some(Step::Reply(reply)) => reply,
            Some(Step::Waiting) => {
                self.say(format!("{} is still writing", line.tool.get_untracked()));
                return;
            }
            _ => {
                self.say("There is no AI reply to put in");
                return;
            }
        };
        let empty = line.empty.get_untracked();
        let asked_below = line.last.with_untracked(|l| l.as_ref().is_some_and(|l| l.below));
        let below = if empty { false } else { line.stale.get_untracked() || asked_below != other };
        let run = line.run.borrow_mut().take();
        let Some((_, blocks)) = run.as_ref() else { return };
        match self.document.put_reply(blocks, &reply, below || (empty && line.stale.get_untracked())) {
            Ok(()) => {
                line.step.set(None);
                line.focused.set(false);
                let undo = self.key_label("mod+z");
                let done = match (empty, below) {
                    (true, _) => "Inserted",
                    (_, true) => "Inserted below",
                    (_, false) => "Replaced",
                };
                self.say(format!("{done}. {undo} undoes it"));
                let document = self.document.clone();
                set_timeout(FLASH_TIME, move || document.clear_flash());
                self.edited();
                self.focus_document();
            }
            Err(e) => {
                *line.run.borrow_mut() = run;
                self.say(e);
            }
        }
    }
}

/// Hears when the AI's command ends.
pub(super) fn watch_runs(ctx: &Ctx) {
    let ctx = ctx.clone();
    effect(move || {
        ctx.ask.runs.get();
        let state = ctx.ask.run.borrow().as_ref().map(|(run, _)| run.state);
        if let Some(state) = state.map(|s| s.get()).filter(|s| *s != RunState::Running) {
            untracked(|| ctx.ai.owner.run(|| ctx.run_ended(state)));
        }
    });
}

/// A key, whether it goes before what has the focus, and what it does.
type LineKey = (&'static str, OverFocused, fn(&Ctx));

fn bind(ctx: &Ctx, key: &str, over_focused: OverFocused, action: fn(&Ctx)) {
    let ctx = ctx.clone();
    let options = KeyOptions { scope: KeyScope::App, when: When::Always, over_focused, ..KeyOptions::default() };
    on_key_with(key, options, move |_| ctx.line_do(action));
}

/// The line's keys, while it has the focus.
pub(super) fn keys(ctx: &Ctx) -> View {
    // The document's own bindings rest while the line has the focus.
    for binding in ctx.bindings.iter().filter(|b| b.command == "ai::Ask") {
        bind(ctx, &binding.key, OverFocused::Always, Ctx::ask_ai);
    }
    let line = ctx.ask.clone();
    let asking = {
        let line = line.clone();
        move || line.step.with(|s| matches!(s, Some(Step::Asking)))
    };
    // Keys the input method may want are left to it mid-word.
    let typing = {
        let line = line.clone();
        move || line.step.with(|s| matches!(s, Some(Step::Asking))) && !line.composing.get()
    };
    let recalls = {
        let (line, typing) = (line.clone(), typing);
        move || typing() && line.words.with(String::is_empty) && line.last.with(Option::is_some)
    };
    let resting = {
        let line = line.clone();
        move || line.step.with(|s| matches!(s, Some(Step::Waiting | Step::Reply(_) | Step::Failed(_))))
    };
    let replied = {
        let line = line.clone();
        move || line.step.with(|s| matches!(s, Some(Step::Reply(_))))
    };
    let failed = move || line.step.with(|s| matches!(s, Some(Step::Failed(_))));
    let bound = |keys: Vec<LineKey>| {
        let ctx = ctx.clone();
        move || {
            for &(key, over_focused, action) in &keys {
                bind(&ctx, key, over_focused, action);
            }
            view()
        }
    };
    view()
        // Held mid-word too, or the field would take it for a line break.
        .child(when(asking, bound(vec![("alt+enter", OverFocused::Always, |c| c.submit_line(true))])))
        .child(when(typing, bound(vec![("escape", OverFocused::Always, Ctx::close_line)])))
        .child(when(recalls, bound(vec![("up", OverFocused::Always, Ctx::recall)])))
        .child(when(resting, bound(vec![("escape", OverFocused::Always, Ctx::close_line)])))
        // A button the keyboard is on keeps its own Enter.
        .child(when(
            replied,
            bound(vec![
                ("enter", OverFocused::Pointer, |c| c.put_reply(false)),
                ("alt+enter", OverFocused::Always, |c| c.put_reply(true)),
            ]),
        ))
        .child(when(failed, bound(vec![("enter", OverFocused::Pointer, Ctx::retry)])))
}

/// The layer over the page that holds the line.
pub(super) fn layer(ctx: &Ctx) -> impl IntoElement {
    let step = ctx.ask.step;
    let ctx = ctx.clone();
    view()
        .absolute()
        .inset(px(0.0))
        .pointer_events(PointerEvents::BoxNone)
        .child(when(move || step.with(Option::is_some), move || strip(&ctx).into_element()))
}

/// The wash and what is in it. Until there is a reply it takes in the text
/// too, which shows through.
fn strip(ctx: &Ctx) -> View {
    let line = ctx.ask.clone();
    let (step, place) = (line.step, line.place);
    let replied = computed(move || step.with(|s| matches!(s, Some(Step::Reply(_)))));
    {
        let (document, line) = (ctx.document.clone(), line.clone());
        let dims = computed(move || replied.get() && !line.empty.get() && !line.goes_below());
        effect(move || {
            let dims = dims.get();
            untracked(|| document.set_dimmed(dims));
        });
    }
    let top = move || {
        let (top, bottom) = place.get();
        Length::from(px(if replied.get() { bottom + GAP } else { top }))
    };
    let text_height = move || {
        let (top, bottom) = place.get();
        Length::from(px(if replied.get() { 0.0 } else { bottom - top + GAP }))
    };

    let reply = {
        move || {
            let Some(Step::Reply(reply)) = step.get_untracked() else { return view().into_element() };
            view()
                .pb(px(GAP))
                .bind_motion(&fade(180.0, 60.0))
                .test_id("ask-reply")
                .child(
                    text_view()
                        .markdown(Some(SharedString::from(reply)))
                        .selectable(true)
                        .classes(ui::reply_classes()),
                )
                .into_element()
        }
    };
    let press = line.clone();
    let size = ctx.clone();
    let why = move || {
        step.with(|s| match s {
            Some(Step::Failed(why)) => Some(why.clone()),
            Some(Step::Reply(_)) if line.stale.get() => {
                Some("This text changed after you asked, so the reply can only go below it.".to_owned())
            }
            _ => None,
        })
    };
    let why = computed(why);
    let body = view()
        // Presses on the line are its own, not the editor's under it.
        .claim_touches(TouchClaim::on_start().block_native(false))
        .keep_touches(true)
        .on_press(move || press.take_focus())
        .focusable(false)
        .cursor(Cursor::Default)
        .on_layout(move |b: &Bounds<Points>| size.make_room(b.size.height.0))
        .test_id("ask-line")
        .child(when(replied, reply))
        .child(row(ctx))
        .child(when(
            move || why.with(Option::is_some),
            move || {
                text(move || why.get().unwrap_or_default())
                    .test_id("ask-why")
                    .text_sm()
                    .pt(px(2.0))
                    .pb(px(10.0))
                    .text_color(move || theme().foreground)
            },
        ));
    view()
        .absolute()
        .left(px(0.0))
        .right(px(0.0))
        .top(top)
        .px(px(SIDE))
        .rounded(px(8.0))
        .bg(ui::wash)
        .pointer_events(PointerEvents::BoxNone)
        .focusable(true)
        .label("Ask AI")
        .element_ref(&ctx.ask.root)
        .test_id("ask")
        .bind_motion(&fade(180.0, 0.0))
        .child(view().h(text_height).flex_shrink_0().pointer_events(PointerEvents::None))
        .child(body)
}

/// The request on the left; on the right what can be done.
fn row(ctx: &Ctx) -> impl IntoElement {
    let ctx = ctx.clone();
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Asking,
        Waiting,
        Reply,
        Failed,
    }
    let step = ctx.ask.step;
    let kind = computed(move || {
        step.with(|s| match s {
            None | Some(Step::Asking) => Kind::Asking,
            Some(Step::Waiting) => Kind::Waiting,
            Some(Step::Reply(_)) => Kind::Reply,
            Some(Step::Failed(_)) => Kind::Failed,
        })
    });
    let asking = computed(move || kind.get() == Kind::Asking);
    let left = {
        let ctx = ctx.clone();
        move || if asking.get() { untracked(|| field(&ctx)) } else { untracked(|| request(&ctx)) }
    };
    let right = move || {
        let kind = kind.get();
        untracked(|| match kind {
            Kind::Asking => asking_side(&ctx),
            Kind::Waiting => waiting_side(&ctx),
            Kind::Reply => reply_side(&ctx),
            Kind::Failed => failed_side(&ctx),
        })
    };
    view()
        .flex_row()
        .flex_wrap()
        .items_start()
        .gap_x(px(14.0))
        .child(dynamic(left))
        .child(dynamic(right))
}

fn field(ctx: &Ctx) -> AnyElement {
    let line = ctx.ask.clone();
    let (words, empty, composing) = (line.words, line.empty, line.composing);
    let submit = ctx.clone();
    let start = words.get_untracked();
    let end = start.encode_utf16().count() as u32;
    if end > 0 {
        let field = line.field;
        set_timeout(Duration::ZERO, move || field.set_selection(end, end));
    }
    input()
        .multiline(true)
        .submit_behavior(SubmitBehavior::Submit)
        .default_value(start)
        .placeholder(move || {
            (if empty.get() { "What should go here?" } else { "What should change, or come next?" }).to_owned()
        })
        .label("Ask AI")
        .auto_focus(true)
        .element_ref(&line.field)
        .test_id("ask-field")
        .flex_1()
        // Its whole question fits before the keys go to a row of their own.
        .basis(move || Length::from(px(if words.with(String::is_empty) { 226.0 } else { 110.0 })))
        .min_w(px(0.0))
        .min_h(px(ROW))
        .px_0()
        .py(px(6.0))
        .text_sm()
        .border_color(ui::clear_color())
        .bg(ui::clear_color())
        .on_change(move |text: &str| words.set(text.to_owned()))
        .on_submit(move |_: &str| submit.line_do(|c| c.submit_line(false)))
        .on_composition_change(move |c: &Composition| composing.set(c.composing))
        .into_element()
}

/// The request, once asked.
fn request(ctx: &Ctx) -> AnyElement {
    let last = ctx.ask.last;
    // The words stay where they were typed and turn quiet.
    let quiet = signal(false);
    set_timeout(Duration::ZERO, move || quiet.set(true));
    text(move || last.with(|l| l.as_ref().map(|l| l.words.lines().collect::<Vec<_>>().join(" ")).unwrap_or_default()))
        .test_id("ask-request")
        .flex_1()
        .basis(px(110.0))
        .min_w(px(0.0))
        .py(px(6.0))
        .text_sm()
        .truncate()
        .text_color(move || if quiet.get() { theme().muted_foreground } else { theme().foreground })
        .transition_colors()
        .duration(120.0)
        .into_element()
}

/// The right side: groups on the text's own edge.
fn side() -> View {
    view().flex_row().flex_wrap().items_center().content_center().gap_x(px(16.0)).min_h(px(ROW)).bind_motion(&fade(120.0, 0.0))
}

/// Buttons side by side; their words, not their padding, meet the edges.
fn keys_group() -> View {
    view().flex_row().flex_wrap().items_center().gap(px(2.0)).mx(px(-6.0))
}

fn tool_name(ctx: &Ctx) -> impl IntoElement {
    let tool = ctx.ask.tool;
    text(move || tool.get()).test_id("ask-tool").text_xs().whitespace_nowrap().text_color(move || theme().muted_foreground)
}

/// One of the line's buttons, with the key that does the same.
fn act(ctx: &Ctx, key: Option<&'static str>, label: &'static str, id: &str, strong: bool, run: fn(&Ctx)) -> nsh_base::ButtonElement {
    let on_press = ctx.clone();
    ui::key_button(key, label, id, strong, ctx.shortcut_hints, move || on_press.line_do(run))
}

fn asking_side(ctx: &Ctx) -> AnyElement {
    let ctx = ctx.clone();
    let line = ctx.ask.clone();
    let typed = computed(move || line.words.with(|w| !w.trim().is_empty()));
    dynamic(move || {
        let line = &ctx.ask;
        if !typed.get() {
            let last = line.last;
            let recall = ctx.clone();
            return side()
                .child(when(
                    move || last.with(Option::is_some),
                    move || keys_group().child(act(&recall, Some("up"), "Same as before", "ask-last", false, Ctx::recall)),
                ))
                .child(tool_name(&ctx))
                .into_element();
        }
        let group = if line.empty.get() {
            keys_group().child(act(&ctx, Some("enter"), "Write", "ask-rewrite", true, |c| c.submit_line(false)))
        } else {
            keys_group()
                .child(act(&ctx, Some("enter"), "Rewrite", "ask-rewrite", true, |c| c.submit_line(false)))
                .child(act(&ctx, Some("alt+enter"), "Write below", "ask-below", false, |c| c.submit_line(true)))
        };
        side().child(group).into_element()
    })
    .into_element()
}

fn waiting_side(ctx: &Ctx) -> AnyElement {
    let seconds = signal(0u32);
    set_interval(Duration::from_secs(1), move || seconds.update(|s| *s += 1));
    side()
        .child(
            view().flex_row().items_center().gap(px(6.0)).child(tool_name(ctx)).child(
                text(move || match seconds.get() {
                    0 => String::new(),
                    s => format!("{s} s"),
                })
                .test_id("ask-seconds")
                .text_xs()
                .tabular_nums()
                .text_color(move || theme().muted_foreground),
            ),
        )
        .child(keys_group().child(act(ctx, Some("escape"), "Stop", "ask-stop", false, Ctx::close_line)))
        .into_element()
}

fn reply_side(ctx: &Ctx) -> AnyElement {
    let ctx = ctx.clone();
    dynamic(move || {
        let line = &ctx.ask;
        let below = line.last.with(|l| l.as_ref().is_some_and(|l| l.below));
        let group = if line.empty.get() {
            keys_group().child(act(&ctx, Some("enter"), "Insert", "ask-put", true, |c| c.put_reply(false)))
        } else if line.stale.get() {
            keys_group().child(act(&ctx, Some("enter"), "Insert below", "ask-put", true, |c| c.put_reply(false)))
        } else {
            let (first, second) = if below { ("Insert below", "Replace") } else { ("Replace", "Insert below") };
            // The old text shows what the other place would do to it.
            let other = line.other;
            let area = element_ref();
            area.on_focus_in(move || other.set(true));
            area.on_focus_out(move || other.set(false));
            keys_group().child(act(&ctx, Some("enter"), first, "ask-put", true, |c| c.put_reply(false))).child(
                view()
                    .element_ref(&area)
                    .on_mouse_enter(move |_: &MouseEvent| other.set(true))
                    .on_mouse_leave(move |_: &MouseEvent| other.set(false))
                    .child(act(&ctx, Some("alt+enter"), second, "ask-put-other", false, |c| c.put_reply(true))),
            )
        };
        side()
            .child(
                group
                    .child(act(&ctx, None, "Ask again", "ask-again", false, Ctx::ask_again))
                    .child(act(&ctx, Some("escape"), "Discard", "ask-discard", false, Ctx::close_line)),
            )
            .into_element()
    })
    .into_element()
}

fn failed_side(ctx: &Ctx) -> AnyElement {
    side()
        .child(
            keys_group()
                .child(act(ctx, Some("enter"), "Try again", "ask-retry", true, Ctx::retry))
                .child(act(ctx, Some("escape"), "Close", "ask-close", false, Ctx::close_line)),
        )
        .into_element()
}
