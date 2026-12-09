//! Linux GTK 4 input method (fcitx5 / IBus / compose) workaround.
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

use std::{cell::RefCell, rc::Rc};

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

/// Attaches the capture-phase IME key filter to `window`.
pub fn attach_window(window: &gtk::Window) {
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
        if !should_filter(key, focus.has_css_class("nsh-composing")) {
            return glib::Propagation::Proceed;
        }
        let Some(event) = controller.current_event() else {
            return glib::Propagation::Proceed;
        };
        if filter_keypress(&focus, &event) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    window.add_controller(keys);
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
    fn gtk_text_exposes_its_im_context_through_event_controller_key() {
        if gtk::init().is_err() {
            // Headless environment without a display server.
            return;
        }
        let text = gtk::Text::new();
        assert!(
            im_context_of(text.upcast_ref()).is_some(),
            "GtkText must expose its internal GtkIMContext via EventControllerKey::im_context()"
        );
    }
}
