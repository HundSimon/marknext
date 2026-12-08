//! Find in the document: every match of the find bar's text highlighted,
//! the current one more strongly, kept up to date as the text changes.
//!
//! A transaction with the [`SET`] meta (`{ "query": text, "current": n }`)
//! sets what is found; an empty query clears it. Matching ignores case
//! unless the query has capitals, and stays within one block of text.

use std::{collections::BTreeMap, sync::Arc};

use nsh_base::rich_editor::{
    model::Node,
    state::{Decoration, DecorationSet, EditorState, EditorStateConfig, Plugin, PluginKey, PluginSpec, PluginState, Transaction},
};
use serde_json::{Value, json};

pub const SET: &str = "marknext:find";
const MATCH: &str = "bg-accent rounded-sm";
const CURRENT: &str = "bg-primary text-primary-foreground rounded-sm";

/// What is found: the query, its matches in document order, and the
/// current one.
#[derive(Clone, Default)]
pub struct Found {
    pub query: String,
    pub matches: Vec<(usize, usize)>,
    pub current: Option<usize>,
    set: DecorationSet,
}

impl Found {
    fn new(doc: &Node, query: String, current: Option<usize>) -> Found {
        let matches = if query.is_empty() { Vec::new() } else { matches(doc, &query) };
        let current = if matches.is_empty() { None } else { Some(current.unwrap_or(0).min(matches.len() - 1)) };
        let decorations = matches
            .iter()
            .enumerate()
            .map(|(i, &(from, to))| {
                let class = if Some(i) == current { CURRENT } else { MATCH };
                Decoration::inline(from, to, BTreeMap::from([("class".to_owned(), json!(class))]))
            })
            .collect();
        let set = DecorationSet::create(doc, decorations);
        Found { query, matches, current, set }
    }
}

/// Where `query` is in `doc`'s text blocks, as `(from, to)` positions.
pub fn matches(doc: &Node, query: &str) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    let fold = !query.chars().any(char::is_uppercase);
    let lower = |c: char| if fold { c.to_lowercase().next().unwrap_or(c) } else { c };
    let wanted: Vec<char> = query.chars().map(lower).collect();
    let mut out = Vec::new();
    doc.descendants(&mut |node, pos, _, _| {
        if !node.is_textblock() {
            return true;
        }
        // Each character and where it starts; anything inline but text is
        // one position no query matches.
        let mut chars: Vec<(char, usize)> = Vec::new();
        let mut at = pos + 1;
        for child in node.content().iter() {
            match child.text() {
                Some(text) => {
                    for c in text.chars() {
                        chars.push((lower(c), at));
                        at += c.len_utf16();
                    }
                }
                None => {
                    chars.push(('\u{fffc}', at));
                    at += child.node_size();
                }
            }
        }
        let end = at;
        let mut i = 0;
        while i + wanted.len() <= chars.len() {
            if chars[i..i + wanted.len()].iter().map(|(c, _)| *c).eq(wanted.iter().copied()) {
                let to = chars.get(i + wanted.len()).map_or(end, |(_, p)| *p);
                out.push((chars[i].1, to));
                i += wanted.len();
            } else {
                i += 1;
            }
        }
        false
    });
    out
}

struct Find;

fn key() -> PluginKey {
    PluginKey::new("marknext-find")
}

impl PluginSpec for Find {
    fn key(&self) -> PluginKey {
        key()
    }

    fn init_state(&self, _: &EditorStateConfig, _: &EditorState) -> Option<PluginState> {
        Some(Arc::new(Found::default()))
    }

    fn apply_state(&self, tr: &Transaction, value: &PluginState, _: &EditorState, new: &EditorState) -> PluginState {
        let old = value.clone().downcast::<Found>().unwrap_or_default();
        if let Some(meta) = tr.get_meta(SET) {
            let query = meta.get("query").and_then(Value::as_str).unwrap_or_default().to_owned();
            let current = meta.get("current").and_then(Value::as_u64).map(|n| n as usize);
            return Arc::new(Found::new(new.doc(), query, current));
        }
        if old.query.is_empty() || !tr.doc_changed() {
            return old;
        }
        Arc::new(Found::new(new.doc(), old.query.clone(), old.current))
    }

    fn decorations(&self, state: &EditorState) -> Option<DecorationSet> {
        key().get_state::<Found>(state).map(|found| found.set.clone())
    }
}

pub fn plugin() -> Plugin {
    Arc::new(Find)
}

/// What `state` has found.
pub fn found(state: &EditorState) -> Found {
    key().get_state::<Found>(state).map(|f| (*f).clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown;

    fn texts(doc: &Node, found: &[(usize, usize)]) -> Vec<String> {
        found.iter().map(|&(from, to)| doc.text_between(from, to, None, None)).collect()
    }

    #[test]
    fn finds_text_in_every_block_ignoring_case_without_capitals() {
        let (doc, _) = markdown::parse(&markdown::schema(), "# Cat\n\nA cat and a **CAT**.\n\n- the cat\n").unwrap();
        let found = matches(&doc, "cat");
        assert_eq!(texts(&doc, &found), ["Cat", "cat", "CAT", "cat"]);
        assert_eq!(texts(&doc, &matches(&doc, "CAT")), ["CAT"]);
        // Across a mark's edge, and not across blocks.
        assert_eq!(texts(&doc, &matches(&doc, "a cat")), ["A cat", "a CAT"]);
        assert!(matches(&doc, "cat.the").is_empty());
    }

    #[test]
    fn positions_count_utf16_units() {
        let (doc, _) = markdown::parse(&markdown::schema(), "😀 é x\n").unwrap();
        assert_eq!(texts(&doc, &matches(&doc, "x")), ["x"]);
    }
}
