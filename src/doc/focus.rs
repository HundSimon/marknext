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
    let mut decorations = Vec::new();
    for (i, node) in state.doc().content().iter().enumerate() {
        let size = node.node_size();
        if i != current {
            decorations.push(Decoration::node(pos, pos + size, BTreeMap::from([("class".to_owned(), json!(DIMMED))])));
        }
        pos += size;
    }
    DecorationSet::create(state.doc(), decorations)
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

    fn apply_state(&self, tr: &Transaction, value: &PluginState, _: &EditorState, new: &EditorState) -> PluginState {
        let old = value.clone().downcast::<Focus>().unwrap_or_default();
        let on = tr.get_meta(SET).and_then(Value::as_bool).unwrap_or(old.on);
        if !on {
            return if old.on { Arc::new(Focus::default()) } else { old };
        }
        let current = block_of(new);
        if old.on && old.current == Some(current) && !tr.doc_changed() {
            return old;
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
