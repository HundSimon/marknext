//! The front matter a document starts with, at the top of the page.
//!
//! It shows as fields the window makes ([`set_form`]), in the raw block's
//! place, and the caret keeps out of it ([`plugin`]): arrows, Ctrl+Home, a
//! press beside the fields or Select All leave the caret in the text after
//! it, so typing never changes front matter the fields do not show. A
//! transaction marked [`EDIT`] puts the caret in it all the same (Edit
//! Front Matter as Text, a search hit there); the raw block then shows its
//! source until the caret leaves it.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use nsh_base::rich_editor::{
    model::Node,
    state::{EditorState, Plugin, PluginKey, PluginSpec, Selection, SelectionKind, TextSelection, Transaction},
    view::NodeViewCx,
};
use nsh_core::prelude::*;
use serde_json::Value;

use crate::markdown::{RAW_BLOCK, raw_kind};

/// The meta that lets a transaction's selection into the front matter.
pub const EDIT: &str = "marknext-edit-front-matter";

/// What the window shows for front matter, made for its node.
pub type Form = Rc<dyn Fn(&NodeViewCx) -> AnyElement>;

thread_local! {
    static FORM: RefCell<Option<Form>> = const { RefCell::new(None) };
}

/// Sets what front matter shows as while the caret is elsewhere; `None`
/// shows it summed up in a line.
pub fn set_form(form: Option<Form>) {
    FORM.with(|f| *f.borrow_mut() = form);
}

/// The fields of the front matter node `cx` shows, when the window made
/// some.
pub(crate) fn form(cx: &NodeViewCx) -> Option<AnyElement> {
    let form = FORM.with(|f| f.borrow().clone())?;
    Some(form(cx))
}

pub(crate) fn is_front_matter(node: &Node) -> bool {
    node.ty().name() == RAW_BLOCK && node.attrs().get("kind").and_then(Value::as_str) == Some(raw_kind::FRONT_MATTER)
}

/// Where the front matter `doc` starts with ends.
pub fn end(doc: &Node) -> Option<usize> {
    doc.maybe_child(0).filter(|n| is_front_matter(n)).map(Node::node_size)
}

/// The first place for the caret after the front matter.
pub fn body_start(doc: &Node) -> Option<usize> {
    let at = doc.resolve(end(doc)?).ok()?;
    Selection::find_from(&at, 1, true).map(|s| s.head())
}

/// Whether `selection` is in the text of front matter ending at `end`.
fn inside(selection: &Selection, end: usize) -> bool {
    !selection.is_all() && selection.from() >= 1 && selection.to() < end
}

struct KeepOut;

impl PluginSpec for KeepOut {
    fn key(&self) -> PluginKey {
        PluginKey::new("marknext-front-matter")
    }

    /// A selection that came into the front matter goes after it.
    fn append_transaction(&self, trs: &[Transaction], old: &EditorState, new: &EditorState) -> Option<Transaction> {
        let doc = new.doc();
        let fm_end = end(doc)?;
        let selection = new.selection();
        if selection.from() >= fm_end || trs.iter().any(|tr| tr.get_meta(EDIT).is_some()) {
            return None;
        }
        // Already in it as text: the caret goes on as in any text.
        if end(old.doc()).is_some_and(|old_end| inside(old.selection(), old_end)) {
            return None;
        }
        let start = body_start(doc)?;
        let out = |p: usize| if p < fm_end { start } else { p };
        let next: Selection = match selection.kind() {
            SelectionKind::Text(_) => TextSelection::create(doc, out(selection.anchor()), Some(out(selection.head()))).into(),
            // Select All takes the text after it.
            SelectionKind::All(_) => {
                let last = doc
                    .resolve(doc.content().size())
                    .ok()
                    .and_then(|at| Selection::find_from(&at, -1, true))
                    .map_or(start, |s| s.head().max(start));
                TextSelection::create(doc, start, Some(last)).into()
            }
            _ => TextSelection::create(doc, start, None).into(),
        };
        let mut tr = new.tr();
        tr.set_selection(next);
        tr.set_meta("addToHistory", Value::Bool(false));
        Some(tr)
    }
}

pub fn plugin() -> Plugin {
    Arc::new(KeepOut)
}
