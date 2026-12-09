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
    fn from_matches(doc: &Node, query: String, matches: Vec<(usize, usize)>, current: Option<usize>) -> Found {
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

    fn new(doc: &Node, query: String, current: Option<usize>) -> Found {
        let matches = if query.is_empty() { Vec::new() } else { matches(doc, &query) };
        Found::from_matches(doc, query, matches, current)
    }

    fn new_from(doc: &Node, query: String, from_pos: usize) -> Found {
        let matches = if query.is_empty() { Vec::new() } else { matches(doc, &query) };
        let current = matches.iter().position(|&(f, _)| f >= from_pos).unwrap_or(0);
        Found::from_matches(doc, query, matches, Some(current))
    }
}

/// Where `query` is in `doc`'s text blocks, as `(from, to)` positions.
pub fn matches(doc: &Node, query: &str) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    let fold = !query.chars().any(char::is_uppercase);
    let ascii_query = query.is_ascii();
    let lower = |c: char| if fold { c.to_lowercase().next().unwrap_or(c) } else { c };
    let wanted: Vec<char> = query.chars().map(lower).collect();
    let wanted_bytes = query.as_bytes();
    let mut out = Vec::new();
    let mut chars: Vec<(char, usize)> = Vec::new();
    doc.descendants(&mut |node, pos, _, _| {
        if !node.is_textblock() {
            return true;
        }
        // Fast path: single plain-ASCII text child and ASCII query -> zero
        // per-block heap allocation (UTF-16 offsets equal byte offsets).
        if ascii_query
            && node.child_count() == 1
            && let Some(text) = node.child(0).text()
            && text.is_ascii()
        {
            let hay = text.as_bytes();
            let qlen = wanted_bytes.len();
            let base = pos + 1;
            let mut i = 0;
            while i + qlen <= hay.len() {
                let hit = if fold {
                    hay[i..i + qlen].eq_ignore_ascii_case(wanted_bytes)
                } else {
                    &hay[i..i + qlen] == wanted_bytes
                };
                if hit {
                    out.push((base + i, base + i + qlen));
                    i += qlen;
                } else {
                    i += 1;
                }
            }
            return false;
        }
        // Each character and where it starts; anything inline but text is
        // one position no query matches.
        chars.clear();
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
            if let Some(from_pos) = meta.get("from").and_then(Value::as_u64).map(|n| n as usize) {
                return if !tr.doc_changed() && query == old.query {
                    let current = old.matches.iter().position(|&(f, _)| f >= from_pos).unwrap_or(0);
                    if old.matches.is_empty() || old.current == Some(current) {
                        old
                    } else {
                        Arc::new(Found::from_matches(new.doc(), query, old.matches.clone(), Some(current)))
                    }
                } else {
                    Arc::new(Found::new_from(new.doc(), query, from_pos))
                };
            }
            let current = meta.get("current").and_then(Value::as_u64).map(|n| n as usize);
            if !tr.doc_changed() && query == old.query {
                if current == old.current {
                    return old;
                }
                return Arc::new(Found::from_matches(new.doc(), query, old.matches.clone(), current));
            }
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

    #[test]
    fn ascii_fast_path_matches_case_and_multiple_occurrences() {
        let (doc, _) = markdown::parse(&markdown::schema(), "alpha Alpha ALPHA\n\nno hit here\n\nalpha!\n").unwrap();
        assert_eq!(texts(&doc, &matches(&doc, "alpha")), ["alpha", "Alpha", "ALPHA", "alpha"]);
        assert_eq!(texts(&doc, &matches(&doc, "Alpha")), ["Alpha"]);
        assert_eq!(texts(&doc, &matches(&doc, "ALPHA")), ["ALPHA"]);
    }
}
