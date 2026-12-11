//! The agent panel: a tab per running program, each a terminal.
//!
//! Every tab's terminal stays mounted while another is shown (they share
//! one grid cell; the active one is on top), so switching keeps each
//! program's screen and scrollback and every program keeps its size.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use super::{
    cli::{self, Choice, Place},
    profiles::Profile,
};
use crate::{
    term::{
        emulator::Palette,
        pty::PtyCommand,
        session::{Session, State},
    },
    ui,
};

/// What the tab bar shows of a tab.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    id: u64,
    name: String,
}

struct Tab {
    id: u64,
    profile: Profile,
    session: Session,
}

/// The panel. Clones share it.
#[derive(Clone)]
pub struct Panel {
    pub profiles: Rc<Vec<Profile>>,
    /// The model and effort each profile starts with, by its name; at first
    /// the ones in the profiles.
    pub choices: Signal<Vec<(String, Choice)>>,
    tabs: Rc<RefCell<Vec<Tab>>>,
    items: Signal<Vec<Item>>,
    active: Signal<Option<u64>>,
    next_id: Rc<Cell<u64>>,
    /// The window's owner: a tab opened from the palette outlives it.
    owner: Owner,
    /// Where programs start: the document's folder.
    pub cwd: Rc<RefCell<Option<PathBuf>>>,
    /// The terminals' text size, in points.
    pub text_size: Signal<f32>,
}

fn rgb(color: nsh_core::color::Hsla) -> [u8; 3] {
    let c = color.to_rgb();
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [byte(c.r), byte(c.g), byte(c.b)]
}

/// The colors programs are told the terminal has.
fn palette() -> Palette {
    let theme = theme();
    let pick = |c: nsh_core::element::AdaptiveColor| if dark() { c.dark } else { c.light };
    Palette {
        foreground: rgb(pick(theme.foreground)),
        background: rgb(pick(theme.background)),
        cursor: rgb(pick(theme.foreground)),
    }
}

impl Panel {
    pub fn new(profiles: Vec<Profile>, text_size: f32) -> Panel {
        let choices = profiles.iter().map(|p| (p.name.clone(), p.choice.clone())).collect();
        Panel {
            choices: signal(choices),
            profiles: Rc::new(profiles),
            tabs: Rc::new(RefCell::new(Vec::new())),
            items: signal(Vec::new()),
            active: signal(None),
            next_id: Rc::new(Cell::new(1)),
            owner: Owner::current(),
            cwd: Rc::new(RefCell::new(None)),
            text_size: signal(text_size),
        }
    }

    fn command(&self, profile: &Profile) -> PtyCommand {
        let launch = cli::launch(&profile.command, &self.choice(&profile.name).unwrap_or_else(|| profile.choice.clone()), Place::Panel);
        let mut command = PtyCommand::new(&launch.command[0])
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env("MARKNEXT", "1");
        for (name, value) in &launch.env {
            command = command.env(name, value);
        }
        for arg in &launch.command[1..] {
            command = command.arg(arg);
        }
        if let Some(cwd) = self.cwd.borrow().as_ref() {
            command = command.cwd(cwd);
        }
        command
    }

    /// The model and effort the profile `name` starts with.
    pub fn choice(&self, name: &str) -> Option<Choice> {
        self.choices.with_untracked(|all| all.iter().find(|(n, _)| n == name).map(|(_, c)| c.clone()))
    }

    /// Starts `profile` in a new tab and shows it.
    pub fn open(&self, profile: &Profile) {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let command = self.command(profile);
        let session = self.owner.run(|| Session::new(command));
        // A second tab of one profile is told apart by its number.
        let same = self.tabs.borrow().iter().filter(|t| t.profile.name == profile.name).count();
        let name = if same == 0 { profile.name.clone() } else { format!("{} {}", profile.name, same + 1) };
        self.tabs.borrow_mut().push(Tab { id, profile: profile.clone(), session });
        self.items.update(|items| items.push(Item { id, name }));
        self.active.set(Some(id));
    }

    /// Starts `profile` in `cwd` in a new tab and shows it.
    pub fn open_in(&self, profile: &Profile, cwd: &std::path::Path) {
        let before = self.cwd.replace(Some(cwd.to_path_buf()));
        self.open(profile);
        *self.cwd.borrow_mut() = before;
    }

    pub fn profile(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.name == name)
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.borrow().is_empty()
    }

    /// The shown tab's session and profile.
    pub fn active(&self) -> Option<(Session, Profile)> {
        let id = self.active.get_untracked()?;
        self.tabs.borrow().iter().find(|t| t.id == id).map(|t| (t.session.clone(), t.profile.clone()))
    }

    pub fn focus(&self) {
        if let Some((session, _)) = self.active() {
            session.focus();
        }
    }

    /// Shows the tab `step` places after the shown one (wrapping).
    pub fn cycle(&self, step: isize) {
        let tabs = self.tabs.borrow();
        if tabs.is_empty() {
            return;
        }
        let at = self.active.get_untracked().and_then(|id| tabs.iter().position(|t| t.id == id)).unwrap_or(0);
        let next = (at as isize + step).rem_euclid(tabs.len() as isize) as usize;
        self.active.set(Some(tabs[next].id));
        let session = tabs[next].session.clone();
        drop(tabs);
        session.focus();
    }

    /// Ends the shown tab's program and closes the tab; false when there
    /// was none.
    pub fn close_active(&self) -> bool {
        let Some(id) = self.active.get_untracked() else { return false };
        self.close(id)
    }

    /// Ends tab `id`'s program and closes it; false when it is not present.
    pub fn close(&self, id: u64) -> bool {
        let mut tabs = self.tabs.borrow_mut();
        let Some(at) = tabs.iter().position(|t| t.id == id) else { return false };
        let tab = tabs.remove(at);
        tab.session.close();
        let active_was_closed = self.active.get_untracked() == Some(id);
        let next = if active_was_closed {
            tabs.get(at).or_else(|| tabs.last()).map(|t| t.id)
        } else {
            self.active.get_untracked()
        };
        drop(tabs);
        self.items.update(|items| items.retain(|i| i.id != id));
        if active_was_closed {
            self.active.set(next);
        }
        true
    }

    /// The tabs, as the strip shows them.
    pub fn ids(&self) -> Vec<u64> {
        self.items.with_untracked(|items| items.iter().map(|i| i.id).collect())
    }

    fn session(&self, id: u64) -> Option<Session> {
        self.tabs.borrow().iter().find(|t| t.id == id).map(|t| t.session.clone())
    }

    pub fn view(
        &self,
        shortcut_hints: Signal<bool>,
        new_tab_key: Option<String>,
        close_tab_key: Option<String>,
        on_new_tab: impl Fn() + Clone + 'static,
        on_empty: impl Fn() + Clone + 'static,
        with_menu: impl Fn(u64, View) -> AnyElement + Clone + 'static,
    ) -> impl IntoElement {
        let active = self.active;
        // Keep open terminals' OSC 10/11/12 color replies synced with live
        // appearance changes.
        {
            let panel = self.clone();
            effect(move || {
                let current = palette();
                for tab in panel.tabs.borrow().iter() {
                    tab.session.shared.palette.set(current);
                }
            });
        }
        // With one program the strip would only repeat its name (the
        // program's own banner says it, and its screen says when it
        // ended), so it shows from the second tab on.
        let strip = {
            let panel = self.clone();
            let (on_new_tab, on_empty) = (on_new_tab.clone(), on_empty.clone());
            let (new_tab_key, close_tab_key) = (new_tab_key.clone(), close_tab_key.clone());
            move || {
                let panel = panel.clone();
                let on_empty = on_empty.clone();
                let close_tab_key = close_tab_key.clone();
                let with_menu = with_menu.clone();
                let tab_bar = each(
                    panel.items,
                    |item: &Item| item.id,
                    move |item, _| {
                        let id = item.get_untracked().id;
                        let state = panel.session(id).map(|s| s.state);
                        let label = move || {
                            let item = item.get();
                            match state.map(|s| s.get()) {
                                Some(State::Exited(_)) => format!("{} (ended)", item.name),
                                _ => item.name,
                            }
                        };
                        let shown = move || active.get() == Some(id);
                        let (select_panel, close_panel, on_empty) = (panel.clone(), panel.clone(), on_empty.clone());
                        let close_key = close_tab_key.clone();
                        let tab = view()
                            .flex_row()
                            .items_center()
                            .min_w(px(0.0))
                            .border_b(move || if shown() { px(2.0) } else { px(0.0) })
                            .border_color(move || theme().primary)
                            .child(
                                button()
                                    .role(Some(AccessibilityRole::Tab))
                                    .selected(shown)
                                    .test_id(&format!("agent-tab-{id}"))
                                    .flex_row()
                                    .items_center()
                                    .h(px(28.0))
                                    .pl_3()
                                    .pr_1()
                                    .min_w(px(0.0))
                                    .hover(|s| s.bg(theme().accent))
                                    .active(|s| s.opacity(0.8))
                                    .focus_visible(|s| s.border_color(theme().ring))
                                    .on_press(move || {
                                        select_panel.active.set(Some(id));
                                        select_panel.focus();
                                    })
                                    .child(
                                        text(label)
                                            .text_xs()
                                            .truncate()
                                            .text_color(move || if shown() { theme().foreground } else { theme().muted_foreground }),
                                    ),
                            )
                            .child(
                                button()
                                    .test_id(&format!("agent-tab-close-{id}"))
                                    .accessibility_label(Some(SharedString::from("Close agent tab")))
                                    .tooltip(ui::shortcut_tooltip("Close agent tab", close_key, shortcut_hints))
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .w(px(20.0))
                                    .h(px(20.0))
                                    .mr_1()
                                    .rounded(move || theme().radius)
                                    .hover(|s| s.bg(theme().accent))
                                    .active(|s| s.opacity(0.75))
                                    .focus_visible(|s| s.border_color(theme().ring))
                                    .on_press(move || {
                                        if close_panel.close(id) {
                                            if close_panel.is_empty() {
                                                on_empty();
                                            } else {
                                                close_panel.focus();
                                            }
                                        }
                                    })
                                    .child(text("×").text_xs().text_color(move || theme().muted_foreground)),
                            );
                        with_menu(id, tab)
                    },
                );
                let new_tab = on_new_tab.clone();
                let new_key = new_tab_key.clone();
                view()
                    .flex_row()
                    .items_center()
                    .border_b_1()
                    .border_color(move || theme().border)
                    .child(view().flex_row().items_center().flex_1().min_w(px(0.0)).child(tab_bar))
                    .child(
                        view().px_1().child(
                            ui::quiet_button("+", "agent-tab-new", "New agent tab", || false, new_tab)
                                .tooltip(ui::shortcut_tooltip("New agent tab", new_key, shortcut_hints)),
                        ),
                    )
            }
        };
        let items = self.items;
        let several = move || items.with(|items| items.len() > 1);
        let terminals = {
            let panel = self.clone();
            each(
                self.items,
                |item: &Item| item.id,
                move |item, _| {
                    let id = item.get_untracked().id;
                    let shown = move || active.get() == Some(id);
                    let content = match panel.session(id) {
                        Some(session) => session.view(palette(), panel.text_size, format!("agent-terminal-{id}")).into_element(),
                        None => view().into_element(),
                    };
                    view()
                        .col_start(1)
                        .row_start(1)
                        .min_h(px(0.0))
                        .min_w(px(0.0))
                        .z_index(move || if shown() { 1 } else { 0 })
                        .opacity(move || if shown() { 1.0_f32 } else { 0.0_f32 })
                        .child(content)
                }
            )
        };
        view()
            .flex_1()
            .border_l_1()
            .border_color(move || theme().border)
            .child(ui::trailing_title_bar_clearance())
            .child(when(several, strip))
            .child(view().flex_1().grid().grid_cols(1).grid_rows(1).p_1().child(terminals))
    }
}
