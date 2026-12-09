//! Focus mode: every top-level block but the one the caret is in is dimmed,
//! so the paragraph being written stands out.
//!
//! A transaction with the [`SET`] meta (`true` or `false`) turns it on or
//! off.

use std::{collections::BTreeMap, sync::Arc};

use nsh_base::rich_editor::state::{
    Decoration, DecorationSet, EditorState, EditorStateConfig, Plugin, PluginKey, PluginSpec, PluginState, Transaction,
};
use serde_json::{Value, json};

pub const SET: &str = "marknext:focus-mode";
const DIMMED: &str = "opacity-35";

#[derive(Clone, Default)]
struct Focus {
    on: bool,
    /// The top-level block the caret was in when the set was made.
    current: Option<usize>,
    set: DecorationSet,
}

fn block_of(state: &EditorState) -> usize {
    state.selection().resolved_head().index(0)
}

fn dimmed(state: &EditorState, current: usize) -> DecorationSet {
    let mut pos = 0;
    let count = state.doc().child_count();
    let mut decorations = Vec::with_capacity(count.saturating_sub(1));
    let attrs = BTreeMap::from([("class".to_owned(), json!(DIMMED))]);
    for (i, node) in state.doc().content().iter().enumerate() {
        let size = node.node_size();
        if i != current {
            decorations.push(Decoration::node(pos, pos + size, attrs.clone()));
        }
        pos += size;
    }
    DecorationSet::create(state.doc(), decorations)
}

/// Whether `new` edited only inside top-level block `current` without
/// inserting, deleting, or replacing any other top-level block or moving
/// `current`'s opening boundary.
fn edited_within_block(old: &EditorState, new: &EditorState, current: usize) -> bool {
    let (old_doc, new_doc) = (old.doc(), new.doc());
    let count = new_doc.child_count();
    if old_doc.child_count() != count || current >= count {
        return false;
    }
    if old_doc.child(current).ty() != new_doc.child(current).ty() {
        return false;
    }
    (0..count).all(|i| i == current || old_doc.child(i).ptr_eq(new_doc.child(i)))
}

struct Plug;

fn key() -> PluginKey {
    PluginKey::new("marknext-focus")
}

impl PluginSpec for Plug {
    fn key(&self) -> PluginKey {
        key()
    }

    fn init_state(&self, _: &EditorStateConfig, _: &EditorState) -> Option<PluginState> {
        Some(Arc::new(Focus::default()))
    }

    fn apply_state(&self, tr: &Transaction, value: &PluginState, old_state: &EditorState, new: &EditorState) -> PluginState {
        let old = value.clone().downcast::<Focus>().unwrap_or_default();
        let on = tr.get_meta(SET).and_then(Value::as_bool).unwrap_or(old.on);
        if !on {
            return if old.on { Arc::new(Focus::default()) } else { old };
        }
        let current = block_of(new);
        if old.on && old.current == Some(current) {
            if !tr.doc_changed() {
                return old;
            }
            if edited_within_block(old_state, new, current) {
                return Arc::new(Focus { on, current: Some(current), set: old.set.map(&tr.mapping, new.doc()) });
            }
        }
        Arc::new(Focus { on, current: Some(current), set: dimmed(new, current) })
    }

    fn decorations(&self, state: &EditorState) -> Option<DecorationSet> {
        key().get_state::<Focus>(state).map(|f| f.set.clone())
    }
}

pub fn plugin() -> Plugin {
    Arc::new(Plug)
}

/// Whether focus mode is on in `state`.
pub fn is_on(state: &EditorState) -> bool {
    key().get_state::<Focus>(state).is_some_and(|f| f.on)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown;
    use nsh_base::rich_editor::state::{EditorStateConfig, TextSelection};

    fn state_with_focus(md: &str) -> EditorState {
        let (doc, _) = markdown::parse(&markdown::schema(), md).unwrap();
        let state = EditorState::create(EditorStateConfig::new(doc.ty().schema().clone()).doc(doc).plugins(vec![plugin()])).unwrap();
        let mut tr = state.tr();
        tr.set_meta(SET, json!(true));
        state.apply(tr).unwrap()
    }

    fn ranges(state: &EditorState) -> Vec<(usize, usize)> {
        let set = key().get_state::<Focus>(state).unwrap().set.clone();
        let mut out: Vec<(usize, usize)> = set.find(None, None).into_iter().map(|d| (d.from, d.to)).collect();
        out.sort();
        out
    }

    #[test]
    fn mapped_focus_decorations_match_full_rebuild_after_edits_and_splits() {
        let state = state_with_focus("first block\n\nsecond block\n\nthird block\n");
        let expected_ranges = |s: &EditorState| {
            let set = dimmed(s, block_of(s));
            let mut out: Vec<(usize, usize)> = set.find(None, None).into_iter().map(|d| (d.from, d.to)).collect();
            out.sort();
            out
        };
        assert_eq!(ranges(&state), expected_ranges(&state));

        // Typing inside the middle block takes the DecorationSet::map fast path.
        let mid_start = state.doc().child(0).node_size() + 1;
        let mut tr = state.tr();
        tr.set_selection(TextSelection::create(state.doc(), mid_start, None));
        let state = state.apply(tr).unwrap();
        assert_eq!(ranges(&state), expected_ranges(&state));

        let mut tr = state.tr();
        tr.insert_text("inserted text ", Some(mid_start), None);
        let state = state.apply(tr).unwrap();
        assert_eq!(ranges(&state), expected_ranges(&state));

        // Splitting the middle block changes child_count and falls back to full rebuild.
        let split_at = state.selection().head();
        let mut tr = state.tr();
        tr.split(split_at, 1, None).unwrap();
        let state = state.apply(tr).unwrap();
        assert_eq!(ranges(&state), expected_ranges(&state));
    }
}
