//! Linux GTK 4 input method (fcitx5 / IBus / compose) workarounds.
//!
//! `nsh-platform-linux` mounts the app's keymap (`RichEditor`, `Editor`, and
//! window bindings) as a `ShortcutScope::Global`, `PropagationPhase::Capture`
//! `gtk::ShortcutController`. Because that controller runs in the capture
//! phase before the focused `GtkText` / `GtkTextView` sees the event, keys
//! bound by the editors (`BackSpace`, `Return`, `Escape`, `Delete`, `Tab`,
//! arrow keys, `Home`, `End`, `Page_Up`, `Page_Down`) are stopped before the
//! focused widget's `GtkIMContext` (e.g. fcitx5) can filter them — making it
//! impossible to delete or navigate preedit text in the IME window.
//!
//! Installing a capture-phase `gtk::EventControllerKey` on each toplevel
//! `GtkWindow` lets the focused text widget's `GtkIMContext` filter those keys
//! first. When the IME consumes a key (`filter_keypress` returns `true`), we
//! stop propagation so neither the shortcut controller nor the widget handles
//! it again; when the IME declines it (`false`), propagation proceeds normally.
//!
//! Text widgets are also set up for input methods when they take the focus:
//! [`unwrap_sink`] keeps the candidate window at the caret, and
//! [`set_up_fcitx`] keeps its highlight on the candidate that space types.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use nsh_platform_linux::gtk4::{self as gtk, gdk, gio, glib, prelude::*};

/// Watches GTK's toplevel window list on the main loop and attaches the IME
/// key filter to every window created by the app.
pub fn install() {
    glib::idle_add_local_once(|| {
        let watched: Rc<RefCell<Vec<glib::WeakRef<gtk::Window>>>> = Rc::new(RefCell::new(Vec::new()));
        let toplevels = gtk::Window::toplevels();
        attach_all(&toplevels, &watched);
        toplevels.connect_items_changed(move |list, _, _, _| {
            attach_all(list, &watched);
        });
    });
}

fn attach_all(list: &gio::ListModel, watched: &Rc<RefCell<Vec<glib::WeakRef<gtk::Window>>>>) {
    let mut watched = watched.borrow_mut();
    watched.retain(|w| w.upgrade().is_some());
    for i in 0..list.n_items() {
        let Some(window) = list.item(i).and_downcast::<gtk::Window>() else {
            continue;
        };
        if watched.iter().any(|w| w.upgrade().as_ref() == Some(&window)) {
            continue;
        }
        attach_window(&window);
        watched.push(window.downgrade());
    }
}

/// Attaches the capture-phase IME key filter to `window`, and sets up its
/// text widgets for input methods as they take the focus.
pub fn attach_window(window: &gtk::Window) {
    set_up_focus(window);
    window.connect_focus_widget_notify(set_up_focus);
    ask_fcitx(window);
    window.connect_is_active_notify(ask_fcitx);

    let compose = compose_context(window);
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = window.downgrade();
    keys.connect_key_pressed(move |controller, key, _, _| {
        let Some(window) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let Some(focus) = GtkWindowExt::focus(&window) else {
            return glib::Propagation::Proceed;
        };
        let Some(event) = controller.current_event() else {
            return glib::Propagation::Proceed;
        };
        if compose_key(&compose, &focus, key, &event) {
            return glib::Propagation::Stop;
        }
        if !should_filter(key, focus.has_css_class("nsh-composing")) {
            return glib::Propagation::Proceed;
        }
        if filter_keypress(&focus, &event) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    window.add_controller(keys);
}

/// Sets up the text widget that has the focus in `window`, if any.
fn set_up_focus(window: &gtk::Window) {
    let Some(focus) = GtkWindowExt::focus(window) else {
        return;
    };
    if let Some(view) = focus.downcast_ref::<gtk::TextView>() {
        unwrap_sink(view);
    }
    set_up_fcitx(&focus, FCITX_IN_KWIN.get());
}

/// CSS class marking a sink [`unwrap_sink`] has already set up.
const UNWRAPPED: &str = "marknext-unwrapped-sink";

/// Stops the rich editor's invisible text sink from wrapping its text.
///
/// `nsh` gives `RichEditor` an invisible multiline `GtkTextView` at the
/// caret to take keys and input methods. It is laid out only a character or
/// two wide and wraps by word and character, so a long preedit (a pinyin
/// syllable string, say) breaks onto a new line every couple of characters.
/// GTK reports the caret on each new line to the input method as its cursor
/// location, and fcitx5's candidate window steps lower and lower as the
/// word grows. Unwrapped, the view scrolls its line sideways to keep the
/// caret in its narrow box instead, so the candidates stay at the caret.
fn unwrap_sink(view: &gtk::TextView) {
    if view.has_css_class(UNWRAPPED) || !is_sink(view) {
        return;
    }
    let Some(scroller) = view.parent().and_downcast::<gtk::ScrolledWindow>() else {
        return;
    };
    view.add_css_class(UNWRAPPED);
    view.set_wrap_mode(gtk::WrapMode::None);
    // `External`, not `Never`: the unwrapped line must not grow the field's
    // minimum width, yet the view still scrolls itself to its caret.
    let external = |s: &gtk::ScrolledWindow| {
        if s.hscrollbar_policy() != gtk::PolicyType::External {
            s.set_policy(gtk::PolicyType::External, s.vscrollbar_policy());
        }
    };
    external(&scroller);
    // `nsh` sets the policies again whenever the input's config changes.
    scroller.connect_hscrollbar_policy_notify(external);
}

/// Whether `view` is an editor's text sink: a multiline field `nsh` draws
/// nothing of (no caret) and that lets the pointer through to the editor.
fn is_sink(view: &gtk::TextView) -> bool {
    !view.is_cursor_visible()
        && view.is_editable()
        && view.parent().is_some_and(|p| p.is::<gtk::ScrolledWindow>() && !p.can_target())
}

thread_local! {
    /// Whether fcitx5 was KWin's input method when last asked.
    static FCITX_IN_KWIN: Cell<bool> = const { Cell::new(false) };
}

/// CSS class marking a text widget [`set_up_fcitx`] has already prepared.
const FCITX: &str = "marknext-fcitx";

/// GTK's input module that reaches the compositor's input method.
const COMPOSITOR: &str = "wayland";

/// Keeps the candidate window's highlight on the candidate that space types,
/// if `widget` uses fcitx5's own GTK module (`GTK_IM_MODULE=fcitx`).
///
/// On Wayland that module draws the candidate window in this process, and
/// its maintainer does not plan to improve it (fcitx/fcitx5-gtk#44). The
/// window highlights whatever lies under the pointer, and GTK reports the
/// pointer to a popover each time it is laid out, so a pointer that merely
/// rests where the window opens moves the highlight. It also shows hairlines
/// between the theme's image tiles at fractional scales.
///
/// Where fcitx5 is KWin's input method too (`in_kwin`), GTK's [`COMPOSITOR`]
/// module reaches the same fcitx5, which then draws the window itself with
/// neither fault. [`report_edits`] and [`compose_key`] then do what fcitx5's
/// module did for the app besides. Elsewhere that module stays, and its window
/// stops following the pointer.
fn set_up_fcitx(widget: &gtk::Widget, in_kwin: bool) {
    let Some(im) = im_context_of(widget).and_downcast::<gtk::IMMulticontext>() else {
        return;
    };
    if !widget.has_css_class(FCITX) {
        if !im.context_id().starts_with("fcitx") {
            return;
        }
        widget.add_css_class(FCITX);
        pin_highlight(widget);
        report_edits(widget, &im);
    }
    if (im.context_id() == COMPOSITOR) != in_kwin {
        im.set_context_id(in_kwin.then_some(COMPOSITOR));
    }
}

/// Asks fcitx5 whether it is KWin's input method, and sets up the text
/// widgets that have the focus again if that changed.
///
/// Asked whenever a window becomes active: fcitx5 may start, or be chosen as
/// the virtual keyboard, after Marknext did, and KWin does not take it back
/// when it is restarted by hand. Other compositors are left alone: not all of
/// them show the window of an input method.
fn ask_fcitx(window: &gtk::Window) {
    let plasma = || std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|d| d == "KDE"));
    if !window.is_active() || !WidgetExt::display(window).backend().is_wayland() || !plasma() {
        return;
    }
    glib::spawn_future_local(async {
        let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
            return;
        };
        let reply = bus.call_future(
            Some("org.fcitx.Fcitx5"),
            "/controller",
            "org.fcitx.Fcitx.Controller1",
            "DebugInfo",
            None,
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            -1,
        );
        let Some((info,)) = reply.await.ok().and_then(|reply| reply.get::<(String,)>()) else {
            return;
        };
        let in_kwin = serves_compositor(&info);
        if FCITX_IN_KWIN.replace(in_kwin) != in_kwin {
            for window in gtk::Window::list_toplevels() {
                if let Some(window) = window.downcast_ref() {
                    set_up_focus(window);
                }
            }
        }
    });
}

/// Whether fcitx5's `DebugInfo` lists an input context that came through the
/// compositor (frontend `wayland`, or `wayland_v2`). fcitx5 keeps one for as
/// long as it is the compositor's input method, and its own diagnosis of the
/// session looks for the same.
fn serves_compositor(debug_info: &str) -> bool {
    debug_info.contains(" frontend:wayland")
}

/// Keeps the compositor told of the text at the caret of `widget`, while
/// `im` goes through it.
///
/// GTK reports what the input method types, but other edits and caret moves
/// only once it saw the input method take a key, and the compositor takes
/// keys before they get here. After Enter or a click elsewhere, fcitx5 would
/// go on from the word typed last: it ranks candidates by it, and puts spaces
/// between Chinese and Latin text by it.
fn report_edits(widget: &gtk::Widget, im: &gtk::IMMulticontext) {
    let weak = im.downgrade();
    on_own_edits(widget, im, move || {
        if let Some(im) = weak.upgrade()
            && im.context_id() == COMPOSITOR
        {
            // In this module a reset reports the text, and drops nothing.
            im.reset();
        }
    });
}

/// Calls `then` after the text or the caret of `widget` changed, unless by what
/// the input method `im` committed: once for all the signals of an edit, and
/// before the next key or redraw.
fn on_own_edits(widget: &gtk::Widget, im: &gtk::IMMulticontext, then: impl Fn() + 'static) {
    let edited = Rc::new(Cell::new(false));
    let committed = edited.clone();
    // Runs after GTK's own handler, which inserts the text.
    im.connect_commit(move |_, _| committed.set(false));
    let then = Rc::new(then);
    let edit = move || {
        if !edited.replace(true) {
            let (edited, then) = (edited.clone(), then.clone());
            glib::idle_add_local_full(glib::Priority::HIGH, move || {
                if edited.take() {
                    then();
                }
                glib::ControlFlow::Break
            });
        }
    };
    let moved = edit.clone();
    if let Some(view) = widget.downcast_ref::<gtk::TextView>() {
        let buffer = view.buffer();
        buffer.connect_changed(move |_| edit());
        buffer.connect_cursor_position_notify(move |_| moved());
    } else if let Some(text) = widget.downcast_ref::<gtk::Text>() {
        text.connect_changed(move |_| edit());
        text.connect_cursor_position_notify(move |_| moved());
    }
}

/// Composes the dead keys and Compose sequences that fcitx5 leaves to the app,
/// returning whether it took `key`.
///
/// [`COMPOSITOR`] types plain characters only. Most engines compose by
/// themselves, and for the others fcitx5's own module has a context like
/// `compose`.
fn compose_key(compose: &gtk::IMContextSimple, focus: &gtk::Widget, key: gdk::Key, event: &gdk::Event) -> bool {
    if !starts_sequence(key) && compose.preedit_string().0.is_empty() {
        return false;
    }
    let im = im_context_of(focus).and_downcast::<gtk::IMMulticontext>();
    focus.has_css_class(FCITX) && im.is_some_and(|im| im.context_id() == COMPOSITOR) && compose.filter_keypress(event)
}

/// Whether `key` is a dead key or the Compose key.
fn starts_sequence(key: gdk::Key) -> bool {
    key == gdk::Key::Multi_key || key.name().is_some_and(|name| name.starts_with("dead_"))
}

/// The context [`compose_key`] needs. It types into the text widget that has
/// the focus in `window`.
fn compose_context(window: &gtk::Window) -> gtk::IMContextSimple {
    let compose = gtk::IMContextSimple::new();
    let window = window.downgrade();
    compose.connect_commit(move |_, text| {
        let focus = window.upgrade().and_then(|window| GtkWindowExt::focus(&window));
        if let Some(im) = focus.as_ref().and_then(im_context_of) {
            im.emit_by_name::<()>("commit", &[&text]);
            // Passes for what the input method typed, so it is reported here.
            im.reset();
        }
    });
    compose
}

/// Stops the candidate window that fcitx5's module adds to `widget` from
/// following the pointer. Clicking a candidate still picks it.
fn pin_highlight(widget: &gtk::Widget) {
    let children = widget.observe_children();
    children.connect_items_changed(|children, at, _, added| {
        for i in at..at + added {
            if let Some(popup) = children.item(i).and_downcast::<gtk::Popover>()
                && popup.has_css_class("fcitx-popup")
            {
                ignore_hover(&popup);
            }
        }
    });
    // GTK stops updating the list once nothing holds it.
    widget.connect_destroy(move |_| {
        let _ = &children;
    });
}

/// Turns off the controllers through which `popup` follows the pointer.
fn ignore_hover(popup: &gtk::Popover) {
    let controllers = popup.observe_controllers();
    for i in 0..controllers.n_items() {
        if let Some(motion) = controllers.item(i).and_downcast::<gtk::EventControllerMotion>() {
            motion.set_propagation_phase(gtk::PropagationPhase::None);
        }
    }
}

/// Whether `key` should be offered to the focused widget's `GtkIMContext` in
/// the window's capture phase before `ShortcutController` can claim it.
///
/// Bare modifier keys are always left alone so IM modules that toggle on
/// modifier press/release (e.g. fcitx5 Shift toggle) never see a duplicate
/// press event. Printable keys when not inline-composing are also left alone
/// because editors do not bind unmodified printable keys, and `nsh`'s
/// `text_input` records raw printable keys before insertion.
fn should_filter(key: gdk::Key, composing: bool) -> bool {
    if is_modifier(key) {
        return false;
    }
    composing || is_ime_editing_key(key)
}

fn is_modifier(key: gdk::Key) -> bool {
    matches!(
        key,
        gdk::Key::Shift_L
            | gdk::Key::Shift_R
            | gdk::Key::Control_L
            | gdk::Key::Control_R
            | gdk::Key::Alt_L
            | gdk::Key::Alt_R
            | gdk::Key::Super_L
            | gdk::Key::Super_R
            | gdk::Key::Meta_L
            | gdk::Key::Meta_R
            | gdk::Key::Hyper_L
            | gdk::Key::Hyper_R
            | gdk::Key::Caps_Lock
            | gdk::Key::Num_Lock
            | gdk::Key::Scroll_Lock
            | gdk::Key::Shift_Lock
            | gdk::Key::ISO_Level3_Shift
            | gdk::Key::ISO_Level5_Shift
            | gdk::Key::Mode_switch
    )
}

/// Named editing and navigation keys that `RichEditor` / `Editor` bind in
/// `nsh`'s global capture-phase keymap and that IMEs (fcitx5, IBus) also use
/// to edit preedit text or navigate candidates — even when inline preedit is
/// disabled so `nsh-composing` is not set.
fn is_ime_editing_key(key: gdk::Key) -> bool {
    matches!(
        key,
        gdk::Key::BackSpace
            | gdk::Key::Delete
            | gdk::Key::KP_Delete
            | gdk::Key::Return
            | gdk::Key::KP_Enter
            | gdk::Key::ISO_Enter
            | gdk::Key::Escape
            | gdk::Key::Tab
            | gdk::Key::ISO_Left_Tab
            | gdk::Key::KP_Tab
            | gdk::Key::Left
            | gdk::Key::Right
            | gdk::Key::Up
            | gdk::Key::Down
            | gdk::Key::KP_Left
            | gdk::Key::KP_Right
            | gdk::Key::KP_Up
            | gdk::Key::KP_Down
            | gdk::Key::Home
            | gdk::Key::End
            | gdk::Key::KP_Home
            | gdk::Key::KP_End
            | gdk::Key::Page_Up
            | gdk::Key::Page_Down
            | gdk::Key::KP_Page_Up
            | gdk::Key::KP_Page_Down
            | gdk::Key::Insert
            | gdk::Key::KP_Insert
    )
}

/// Offers `event` to the focused text widget's `GtkIMContext`, returning
/// whether the input method consumed it.
fn filter_keypress(focus: &gtk::Widget, event: &gdk::Event) -> bool {
    if let Some(view) = focus.downcast_ref::<gtk::TextView>() {
        return view.im_context_filter_keypress(event);
    }
    if let Some(im) = im_context_of(focus) {
        return im.filter_keypress(event);
    }
    false
}

/// Finds the `GtkIMContext` attached to `widget`'s `GtkEventControllerKey`
/// (which `GtkText` creates internally during construction).
fn im_context_of(widget: &gtk::Widget) -> Option<gtk::IMContext> {
    let controllers = widget.observe_controllers();
    for i in 0..controllers.n_items() {
        if let Some(keys) = controllers.item(i).and_downcast::<gtk::EventControllerKey>()
            && let Some(im) = keys.im_context()
        {
            return Some(im);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_editing_keys_and_skips_bare_modifiers() {
        assert!(should_filter(gdk::Key::BackSpace, false));
        assert!(should_filter(gdk::Key::Return, false));
        assert!(should_filter(gdk::Key::Escape, false));
        assert!(should_filter(gdk::Key::Left, false));
        assert!(should_filter(gdk::Key::Page_Down, false));

        assert!(!should_filter(gdk::Key::a, false));
        assert!(should_filter(gdk::Key::a, true));

        assert!(!should_filter(gdk::Key::Shift_L, false));
        assert!(!should_filter(gdk::Key::Shift_L, true));
        assert!(!should_filter(gdk::Key::Control_L, true));
    }

    #[test]
    fn finds_fcitx_behind_the_compositor() {
        let dbus_only = "Group [x11::0] has 1 InputContext(s)\n  IC [01] program:gedit frontend:dbus cap:72 focus:1\n\
                         Input Context without group\n";
        assert!(!serves_compositor(dbus_only));
        assert!(!serves_compositor(""));
        // The context fcitx5 keeps while no text field has the focus.
        for frontend in ["wayland", "wayland_v2"] {
            assert!(serves_compositor(&format!(
                "Group [wayland:] has 1 InputContext(s)\n  IC [02] program: frontend:{frontend} cap:72 focus:0\n{dbus_only}"
            )));
        }
    }

    #[test]
    fn dead_keys_and_compose_start_a_sequence() {
        for key in [gdk::Key::Multi_key, gdk::Key::dead_acute, gdk::Key::dead_greek] {
            assert!(starts_sequence(key), "{key:?}");
        }
        for key in [gdk::Key::e, gdk::Key::apostrophe, gdk::Key::Shift_L, gdk::Key::Return] {
            assert!(!starts_sequence(key), "{key:?}");
        }
    }

    /// GTK belongs to the first thread that uses it, so every check that
    /// needs a display runs from this one test.
    #[test]
    fn gtk_widgets_are_set_up_for_input_methods() {
        if gtk::init().is_err() {
            // Headless environment without a display server.
            return;
        }
        editor_sink_stops_wrapping_and_keeps_its_external_policy();
        text_widgets_expose_their_im_context();
        fcitx_widgets_follow_fcitx_into_the_compositor_and_back();
        only_edits_the_input_method_did_not_make_are_reported();
        composed_text_goes_into_the_focused_widget();
        fcitx_candidate_window_ignores_the_pointer();
    }

    fn editor_sink_stops_wrapping_and_keeps_its_external_policy() {
        let sink = || {
            let view = gtk::TextView::new();
            view.set_wrap_mode(gtk::WrapMode::WordChar);
            view.set_cursor_visible(false);
            let scroller = gtk::ScrolledWindow::new();
            scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
            scroller.set_child(Some(&view));
            scroller.set_can_target(false);
            (view, scroller)
        };

        let (view, scroller) = sink();
        unwrap_sink(&view);
        assert_eq!(view.wrap_mode(), gtk::WrapMode::None);
        assert_eq!(scroller.hscrollbar_policy(), gtk::PolicyType::External);
        // nsh resets the policies on config changes.
        scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::External);
        assert_eq!(scroller.hscrollbar_policy(), gtk::PolicyType::External);
        assert_eq!(scroller.vscrollbar_policy(), gtk::PolicyType::External);

        // An ordinary text area the pointer can reach keeps wrapping.
        let (view, scroller) = sink();
        scroller.set_can_target(true);
        view.set_cursor_visible(true);
        unwrap_sink(&view);
        assert_eq!(view.wrap_mode(), gtk::WrapMode::WordChar);
        assert_eq!(scroller.hscrollbar_policy(), gtk::PolicyType::Never);
    }

    /// A `GtkText` and a `GtkTextView` that use the input module `id`, and
    /// their contexts.
    fn text_widgets(id: &str) -> [(gtk::Widget, gtk::IMMulticontext); 2] {
        let text = gtk::Text::new();
        text.set_im_module(Some(id));
        let view = gtk::TextView::new();
        view.set_im_module(Some(id));
        [text.upcast::<gtk::Widget>(), view.upcast()].map(|widget| {
            let im = im_context_of(&widget).and_downcast().expect("a text widget exposes its GtkIMMulticontext");
            (widget, im)
        })
    }

    fn text_widgets_expose_their_im_context() {
        for (_, im) in text_widgets("simple") {
            assert_eq!(im.context_id(), "simple");
        }
    }

    fn fcitx_widgets_follow_fcitx_into_the_compositor_and_back() {
        // The module in use once the context made its delegate again.
        let module = |im: &gtk::IMMulticontext| {
            im.reset();
            im.context_id()
        };
        for (widget, im) in text_widgets("fcitx") {
            set_up_fcitx(&widget, false);
            assert_eq!(module(&im), "fcitx", "kept where fcitx5 is not the compositor's input method");
            set_up_fcitx(&widget, true);
            assert_eq!(module(&im), COMPOSITOR);
            set_up_fcitx(&widget, false);
            assert_eq!(module(&im), module(&gtk::IMMulticontext::new()), "back to the user's own module");
        }
        // Another input module is the user's choice.
        for (widget, im) in text_widgets("simple") {
            set_up_fcitx(&widget, true);
            assert_eq!(module(&im), "simple");
        }
    }

    fn only_edits_the_input_method_did_not_make_are_reported() {
        for (widget, im) in text_widgets("simple") {
            let reports = Rc::new(Cell::new(0));
            let count = reports.clone();
            on_own_edits(&widget, &im, move || count.set(count.get() + 1));
            // By the time this one runs, every more urgent callback has.
            let idle = || {
                let done = Rc::new(Cell::new(false));
                let ran = done.clone();
                glib::idle_add_local_once(move || ran.set(true));
                while !done.get() {
                    glib::MainContext::default().iteration(true);
                }
                reports.take()
            };
            let set_text = |text: &str| match widget.downcast_ref::<gtk::TextView>() {
                Some(view) => view.buffer().set_text(text),
                None => widget.downcast_ref::<gtk::Text>().expect("a text widget").set_text(text),
            };

            im.emit_by_name::<()>("commit", &[&"\u{4f60}\u{597d}"]);
            assert_eq!(idle(), 0, "GTK reports what the input method commits");
            set_text("");
            assert_eq!(idle(), 1, "once, however many signals an edit sends");
            im.emit_by_name::<()>("commit", &[&"\u{4f60}\u{597d}"]);
            set_text("");
            assert_eq!(idle(), 1, "an edit right after a commit");
            assert_eq!(idle(), 0);
        }
    }

    fn composed_text_goes_into_the_focused_widget() {
        for (widget, _) in text_widgets("simple") {
            let window = gtk::Window::new();
            window.set_child(Some(&widget));
            GtkWindowExt::set_focus(&window, Some(&widget));
            compose_context(&window).emit_by_name::<()>("commit", &[&"\u{e9}"]);
            let text = match widget.downcast_ref::<gtk::TextView>() {
                Some(view) => view.buffer().property::<String>("text"),
                None => widget.downcast_ref::<gtk::Text>().expect("a text widget").text().into(),
            };
            assert_eq!(text, "\u{e9}");
            window.destroy();
        }
    }

    fn fcitx_candidate_window_ignores_the_pointer() {
        for (widget, _) in text_widgets("fcitx") {
            set_up_fcitx(&widget, false);
            let popover = |class: &str| {
                let popover = gtk::Popover::new();
                popover.add_css_class(class);
                let motion = gtk::EventControllerMotion::new();
                popover.add_controller(motion.clone());
                popover.set_parent(&widget);
                (popover, motion)
            };
            let (candidates, motion) = popover("fcitx-popup");
            assert_eq!(motion.propagation_phase(), gtk::PropagationPhase::None);
            let (menu, hover) = popover("menu");
            assert_eq!(hover.propagation_phase(), gtk::PropagationPhase::Bubble);
            candidates.unparent();
            menu.unparent();
        }
    }
}
