//! Keys the window takes from the rich text editor while it needs them.
//!
//! The editor handles Enter and Escape itself, before the app's key
//! bindings see them, so a binding cannot claim them. This plugin comes
//! first among the editor's and offers those keys to a hook the window
//! sets; the editor gets them when the hook declines.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use nsh_base::rich_editor::state::{EditorState, KeyEvent, Plugin, PluginKey, PluginSpec, Transaction};

type Hook = Rc<dyn Fn(&str) -> bool>;

thread_local! {
    static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

/// Sets what is offered `"enter"`, `"alt+enter"` and `"escape"` from the
/// editor; it returns whether it took the key.
pub fn set_hook(hook: Option<Hook>) {
    HOOK.with(|h| *h.borrow_mut() = hook);
}

struct Keys;

impl PluginSpec for Keys {
    fn key(&self) -> PluginKey {
        PluginKey::new("marknext-keys")
    }

    fn handle_key_down(&self, _: &EditorState, event: &KeyEvent, _: &mut dyn FnMut(Transaction)) -> bool {
        let others = event.mod_key || event.ctrl || event.shift || event.meta;
        let name = match (event.key.as_str(), event.alt, others) {
            ("Enter", false, false) => "enter",
            ("Enter", true, false) => "alt+enter",
            ("Escape", false, false) => "escape",
            _ => return false,
        };
        let hook = HOOK.with(|h| h.borrow().clone());
        hook.is_some_and(|hook| hook(name))
    }
}

pub fn plugin() -> Plugin {
    Arc::new(Keys)
}
