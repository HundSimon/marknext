//! Keys the window takes from the rich text editor while it needs them.
//!
//! The editor handles Enter, Escape, Ctrl+Enter (a line break) and
//! Ctrl+Shift+Backspace itself, before the app's key
//! bindings see them, so a binding cannot claim them. This plugin comes
//! first among the editor's and offers those keys to a hook the window
//! sets; the editor gets them when the hook declines.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use nsh_base::rich_editor::state::{EditorState, KeyEvent, Plugin, PluginKey, PluginSpec, TextSelection, Transaction};

use super::front;

type Hook = Rc<dyn Fn(&str) -> bool>;

thread_local! {
    static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

/// Sets what is offered `"enter"`, `"alt+enter"`, `"escape"`,
/// `"mod+enter"` and `"mod+shift+backspace"` from the editor; it returns
/// whether it took the key.
pub fn set_hook(hook: Option<Hook>) {
    HOOK.with(|h| *h.borrow_mut() = hook);
}

struct Keys;

impl PluginSpec for Keys {
    fn key(&self) -> PluginKey {
        PluginKey::new("marknext-keys")
    }

    fn handle_key_down(&self, state: &EditorState, event: &KeyEvent, dispatch: &mut dyn FnMut(Transaction)) -> bool {
        let modifier = event.mod_key || event.ctrl || event.meta;
        if event.key == "Backspace" && !modifier && !event.alt && at_body_start(state) {
            take_empty_first_line(state, dispatch);
            return true;
        }
        let name = match (event.key.as_str(), modifier, event.alt, event.shift) {
            ("Enter", false, false, false) => "enter",
            ("Enter", false, true, false) => "alt+enter",
            ("Escape", false, false, false) => "escape",
            ("Enter", true, false, false) => "mod+enter",
            ("Backspace", true, false, true) => "mod+shift+backspace",
            _ => return false,
        };
        let hook = HOOK.with(|h| h.borrow().clone());
        hook.is_some_and(|hook| hook(name))
    }

    /// `[[` typed in a line of text is offered as `"[["`: when the hook
    /// takes it, the first `[` is taken out and the second not put in.
    fn handle_text_input(&self, state: &EditorState, from: usize, to: usize, text: &str, dispatch: &mut dyn FnMut(Transaction)) -> bool {
        if text != "[" || from != to || from == 0 {
            return false;
        }
        let Ok(at) = state.doc().resolve(from) else { return false };
        let parent = at.parent();
        if !matches!(parent.ty().name(), "paragraph" | "heading") || at.parent_offset == 0 {
            return false;
        }
        let before = state.doc().text_between(from - 1, from, None, None);
        let in_code = at.marks().iter().any(|m| matches!(m.ty.name(), "code" | crate::markdown::RAW_INLINE));
        if before != "[" || in_code {
            return false;
        }
        let hook = HOOK.with(|h| h.borrow().clone());
        if !hook.is_some_and(|hook| hook("[[")) {
            return false;
        }
        let mut tr = state.tr();
        tr.insert_text("", Some(from - 1), Some(from));
        dispatch(tr);
        true
    }
}

/// Whether the caret is where the text after the front matter starts,
/// where Backspace would join that text to the front matter's.
fn at_body_start(state: &EditorState) -> bool {
    let selection = state.selection();
    selection.empty() && selection.as_text().is_some() && front::body_start(state.doc()) == Some(selection.head())
}

/// Takes out the empty paragraph right after the front matter when text
/// follows it, with the caret going to that text.
fn take_empty_first_line(state: &EditorState, dispatch: &mut dyn FnMut(Transaction)) {
    let doc = state.doc();
    let Some(end) = front::end(doc) else { return };
    let first = doc.child(1);
    if first.ty().name() != "paragraph" || first.child_count() > 0 || doc.child_count() < 3 {
        return;
    }
    let mut tr = state.tr();
    if tr.delete(end, end + first.node_size()).is_err() {
        return;
    }
    if let Some(start) = front::body_start(tr.doc()) {
        tr.set_selection(TextSelection::create(tr.doc(), start, None));
    }
    dispatch(tr);
}

pub fn plugin() -> Plugin {
    Arc::new(Keys)
}
