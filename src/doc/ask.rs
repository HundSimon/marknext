//! The blocks the AI is asked about, held while its line shows under them.
//!
//! The window draws that line over the page (`shell::ask`); this plugin
//! keeps room for it under the last block, dims the blocks while a reply
//! would replace them, and moves with the text as it is edited. A
//! transaction with the [`SET`] meta starts, changes or ends that; an edit
//! that takes the blocks away ends it too.

use std::{collections::BTreeMap, sync::Arc};

use nsh_base::rich_editor::{
    model::Node,
    state::{Decoration, DecorationSet, EditorState, EditorStateConfig, Plugin, PluginKey, PluginSpec, PluginState, Transaction},
};
use serde_json::{Value, json};

/// A [`Held`] as JSON, or null to let go of the blocks.
pub const SET: &str = "marknext:ask";

/// The classes every held block gets, and what a dimmed one gets besides.
const HELD: &str = "transition-opacity duration-180";
const DIMMED: &str = "opacity-55";

/// Whole top-level blocks of the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Held {
    /// Where the first block starts.
    pub from: usize,
    /// Where the last one ends.
    pub to: usize,
    /// The points kept free between the last block and the text after it.
    pub room: u32,
    /// The blocks are dimmed.
    pub dim: bool,
}

impl Held {
    pub fn to_json(self) -> Value {
        json!({ "from": self.from, "to": self.to, "room": self.room, "dim": self.dim })
    }

    fn from_json(value: &Value) -> Option<Held> {
        Some(Held {
            from: value.get("from")?.as_u64()? as usize,
            to: value.get("to")?.as_u64()? as usize,
            room: value.get("room")?.as_u64()? as u32,
            dim: value.get("dim")?.as_bool()?,
        })
    }

    /// Where each held block starts and ends in `doc`; `None` when they are
    /// not whole top-level blocks of it.
    fn blocks(&self, doc: &Node) -> Option<Vec<(usize, usize)>> {
        let mut blocks = Vec::new();
        let mut at = 0;
        for node in doc.content().iter() {
            let end = at + node.node_size();
            if at >= self.from && end <= self.to {
                blocks.push((at, end));
            }
            at = end;
        }
        let whole = blocks.first()?.0 == self.from && blocks.last()?.1 == self.to;
        whole.then_some(blocks)
    }

    /// Where the last held block starts in `doc`.
    pub fn last(&self, doc: &Node) -> Option<usize> {
        self.blocks(doc)?.last().map(|(from, _)| *from)
    }
}

#[derive(Clone, Default)]
struct Ask {
    held: Option<Held>,
    set: DecorationSet,
}

impl Ask {
    /// What holds `held` in `doc`: nothing when its blocks are not there.
    fn new(held: Held, doc: &Node) -> Ask {
        let Some(blocks) = held.blocks(doc) else { return Ask::default() };
        let last = blocks.len() - 1;
        let decorations = blocks
            .into_iter()
            .enumerate()
            .map(|(i, (from, to))| {
                let mut class = HELD.to_owned();
                if held.dim {
                    class.push(' ');
                    class.push_str(DIMMED);
                }
                if i == last {
                    class.push_str(&format!(" mb-[{}px]", held.room));
                }
                Decoration::node(from, to, BTreeMap::from([("class".to_owned(), json!(class))]))
            })
            .collect();
        Ask { held: Some(held), set: DecorationSet::create(doc, decorations) }
    }
}

struct Plug;

fn key() -> PluginKey {
    PluginKey::new("marknext-ask")
}

impl PluginSpec for Plug {
    fn key(&self) -> PluginKey {
        key()
    }

    fn init_state(&self, _: &EditorStateConfig, _: &EditorState) -> Option<PluginState> {
        Some(Arc::new(Ask::default()))
    }

    fn apply_state(&self, tr: &Transaction, value: &PluginState, _: &EditorState, new: &EditorState) -> PluginState {
        if let Some(set) = tr.get_meta(SET) {
            return Arc::new(Held::from_json(set).map_or_else(Ask::default, |held| Ask::new(held, new.doc())));
        }
        let old = value.clone().downcast::<Ask>().unwrap_or_default();
        let Some(held) = old.held.filter(|_| tr.doc_changed()) else { return old };
        // Text put in right before the blocks or right after them is not
        // theirs.
        let (from, to) = (tr.mapping.map(held.from, 1), tr.mapping.map(held.to, -1));
        if from >= to {
            return Arc::new(Ask::default());
        }
        Arc::new(Ask::new(Held { from, to, ..held }, new.doc()))
    }

    fn decorations(&self, state: &EditorState) -> Option<DecorationSet> {
        key().get_state::<Ask>(state).map(|a| a.set.clone())
    }
}

pub fn plugin() -> Plugin {
    Arc::new(Plug)
}

/// The blocks held in `state`.
pub fn held(state: &EditorState) -> Option<Held> {
    key().get_state::<Ask>(state).and_then(|a| a.held)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown;

    /// A document of `md` that holds blocks `first..=last`.
    fn holding(md: &str, first: usize, last: usize) -> EditorState {
        let (doc, _) = markdown::parse(&markdown::schema(), md).unwrap();
        let start = |i: usize| (0..i).map(|k| doc.child(k).node_size()).sum::<usize>();
        let held = Held { from: start(first), to: start(last + 1), room: 40, dim: false };
        let state = EditorState::create(EditorStateConfig::new(doc.ty().schema().clone()).doc(doc.clone()).plugins(vec![plugin()])).unwrap();
        let mut tr = state.tr();
        tr.set_meta(SET, held.to_json());
        state.apply(tr).unwrap()
    }

    /// The text of the held blocks.
    fn text(state: &EditorState) -> Option<String> {
        let held = held(state)?;
        Some(state.doc().text_between(held.from, held.to, Some("|"), None))
    }

    fn classes(state: &EditorState) -> Vec<String> {
        let set = key().get_state::<Ask>(state).unwrap().set.clone();
        let mut found: Vec<_> = set.find(None, None);
        found.sort_by_key(|d| d.from);
        found
            .into_iter()
            .map(|d| match &d.kind {
                nsh_base::rich_editor::state::DecorationKind::Node { attrs } => attrs["class"].as_str().unwrap().to_owned(),
                _ => unreachable!("the held blocks are marked whole"),
            })
            .collect()
    }

    const MD: &str = "before\n\nfirst\n\nsecond\n\nafter\n";

    #[test]
    fn only_the_last_block_makes_room() {
        let state = holding(MD, 1, 2);
        assert_eq!(text(&state).as_deref(), Some("first|second"));
        let classes = classes(&state);
        assert_eq!(classes.len(), 2);
        assert!(!classes[0].contains("mb-"), "{classes:?}");
        assert!(classes[1].ends_with("mb-[40px]"), "{classes:?}");
        assert!(!classes.iter().any(|c| c.contains(DIMMED)), "{classes:?}");
    }

    #[test]
    fn the_blocks_move_with_the_text_and_keep_what_is_typed_in_them() {
        let state = holding(MD, 1, 2);
        let from = held(&state).unwrap().from;
        let mut tr = state.tr();
        tr.insert_text("well ", Some(1), None);
        let state = state.apply(tr).unwrap();
        assert_eq!(held(&state).unwrap().from, from + 5);
        assert_eq!(text(&state).as_deref(), Some("first|second"));

        // Splitting a held paragraph holds both halves, whatever the caret
        // is at: the start, the middle or the end.
        for at in [1, 3, 6] {
            let mut tr = state.tr();
            tr.split(held(&state).unwrap().from + at, 1, None).unwrap();
            let split = state.apply(tr).unwrap();
            assert_eq!(text(&split).map(|t| t.replace('|', "")).as_deref(), Some("firstsecond"), "split at {at}");
            assert_eq!(classes(&split).len(), 3, "split at {at}");
        }
    }

    #[test]
    fn blocks_taken_away_or_joined_to_their_neighbor_are_let_go() {
        let state = holding(MD, 1, 2);
        let Held { from, to, .. } = held(&state).unwrap();
        for (a, b) in [(from, to), (from - 2, to + 2), (from - 1, from + 1), (to - 1, to + 1)] {
            let mut tr = state.tr();
            tr.delete(a, b).unwrap();
            assert_eq!(held(&state.apply(tr).unwrap()), None, "deleting {a}..{b}");
        }
        let mut tr = state.tr();
        tr.set_meta(SET, Value::Null);
        assert_eq!(held(&state.apply(tr).unwrap()), None);
    }
}
