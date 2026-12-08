//! A brief highlight on blocks another program changed, so a reload that
//! lands while you read shows where it landed.
//!
//! A transaction with the [`SHOW`] meta (a list of `[from, to]` block
//! ranges in the new document) starts it; one with [`CLEAR`] ends it.
//! Edits in between move the highlight with the text.

use std::{collections::BTreeMap, sync::Arc};

use nsh_base::rich_editor::state::{
    Decoration, DecorationSet, EditorState, EditorStateConfig, Plugin, PluginKey, PluginSpec, PluginState, Transaction,
};
use serde_json::{Value, json};

pub const SHOW: &str = "marknext:flash";
pub const CLEAR: &str = "marknext:flash-clear";
/// The classes a changed block gets.
const CLASS: &str = "bg-accent rounded-md";

struct Flash;

fn key() -> PluginKey {
    PluginKey::new("marknext-flash")
}

impl PluginSpec for Flash {
    fn key(&self) -> PluginKey {
        key()
    }

    fn init_state(&self, _: &EditorStateConfig, _: &EditorState) -> Option<PluginState> {
        Some(Arc::new(DecorationSet::empty()))
    }

    fn apply_state(&self, tr: &Transaction, value: &PluginState, _: &EditorState, new: &EditorState) -> PluginState {
        if tr.get_meta(CLEAR).is_some() {
            return Arc::new(DecorationSet::empty());
        }
        if let Some(Value::Array(ranges)) = tr.get_meta(SHOW) {
            let decorations = ranges
                .iter()
                .filter_map(|r| Some((r.get(0)?.as_u64()? as usize, r.get(1)?.as_u64()? as usize)))
                .map(|(from, to)| Decoration::node(from, to, BTreeMap::from([("class".to_owned(), json!(CLASS))])))
                .collect();
            return Arc::new(DecorationSet::create(new.doc(), decorations));
        }
        match value.clone().downcast::<DecorationSet>() {
            Ok(set) if set.is_empty() || !tr.doc_changed() => set,
            Ok(set) => Arc::new(set.map(&tr.mapping, new.doc())),
            Err(_) => Arc::new(DecorationSet::empty()),
        }
    }

    fn decorations(&self, state: &EditorState) -> Option<DecorationSet> {
        key().get_state::<DecorationSet>(state).map(|set| (*set).clone())
    }
}

pub fn plugin() -> Plugin {
    Arc::new(Flash)
}

/// Whether `state` shows a highlight.
pub fn shown(state: &EditorState) -> bool {
    key().get_state::<DecorationSet>(state).is_some_and(|s| !s.is_empty())
}
