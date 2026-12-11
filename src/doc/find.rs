//! Find in the document: every match of the find bar's text highlighted,
//! the current one more strongly, kept up to date as the text changes.
//!
//! A transaction with the [`SET`] meta (`{ "query": text, "current": n }`)
//! sets what is found; an empty query clears it. Matching ignores case
//! unless the query has capitals, and stays within one block of text. Text
//! that is nowhere as typed is looked for by how it is typed on a keyboard
//! (`beijing` for 北京), then with a slip in it, unless the meta has
//! `"exact": true`, as it has while replacing.

use std::{collections::BTreeMap, sync::Arc};

use nsh_base::rich_editor::{
    model::Node,
    state::{Decoration, DecorationSet, EditorState, EditorStateConfig, Plugin, PluginKey, PluginSpec, PluginState, Transaction},
};
use serde_json::{Value, json};

use crate::matching::{Closeness, Query, is_japanese};

pub const SET: &str = "marknext:find";
const MATCH: &str = "bg-accent rounded-sm";
const CURRENT: &str = "bg-primary text-primary-foreground rounded-sm";

/// What is found: the query, its matches in document order, and the
/// current one.
#[derive(Clone)]
pub struct Found {
    pub query: String,
    /// Only text as typed is looked for.
    pub exact: bool,
    /// How close the matches are: all the same.
    pub how: Closeness,
    pub matches: Vec<(usize, usize)>,
    pub current: Option<usize>,
    set: DecorationSet,
}

impl Default for Found {
    fn default() -> Found {
        Found { query: String::new(), exact: false, how: Closeness::Literal, matches: Vec::new(), current: None, set: DecorationSet::default() }
    }
}

impl Found {
    /// These matches with `current` the current one.
    fn at(self, doc: &Node, current: Option<usize>) -> Found {
        let Found { query, exact, how, matches, .. } = self;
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
        Found { query, exact, how, matches, current, set }
    }

    /// The closest matches of `query` in `doc`, none current yet.
    fn look(doc: &Node, query: String, exact: bool) -> Found {
        let (how, matches) = closest(doc, &query, exact);
        Found { query, exact, how, matches, ..Found::default() }
    }

    /// The first match at or after `pos`, or the first of all.
    fn first_from(&self, pos: usize) -> usize {
        self.matches.iter().position(|&(from, _)| from >= pos).unwrap_or(0)
    }
}

/// Puts `node`'s characters in `chars`, and where each starts in `places`
/// with where the last one ends after it. Anything inline but text is one
/// character no query matches.
fn read_block(node: &Node, pos: usize, chars: &mut Vec<char>, places: &mut Vec<usize>) {
    chars.clear();
    places.clear();
    let mut at = pos + 1;
    for child in node.content().iter() {
        match child.text() {
            Some(text) => {
                for c in text.chars() {
                    chars.push(c);
                    places.push(at);
                    at += c.len_utf16();
                }
            }
            None => {
                chars.push('\u{fffc}');
                places.push(at);
                at += child.node_size();
            }
        }
    }
    places.push(at);
}

/// Where `query` is in `doc` as typed, or else the closest there is to it,
/// and how close that is.
fn closest(doc: &Node, query: &str, exact: bool) -> (Closeness, Vec<(usize, usize)>) {
    let literal = matches(doc, query);
    if exact || !literal.is_empty() || query.trim().is_empty() {
        return (Closeness::Literal, literal);
    }
    let query = Query::new(query.trim());
    let mut blocks = Vec::new();
    let mut japanese = false;
    doc.descendants(&mut |node, pos, _, _| {
        if !node.is_textblock() {
            return true;
        }
        let (mut chars, mut places) = (Vec::new(), Vec::new());
        read_block(node, pos, &mut chars, &mut places);
        japanese |= is_japanese(&node.text_content());
        blocks.push((chars, places));
        false
    });
    for how in [Closeness::Sound, Closeness::Initials, Closeness::Near] {
        let found: Vec<(usize, usize)> = blocks
            .iter()
            .flat_map(|(chars, places)| query.find(chars, how, japanese).into_iter().map(|(from, to)| (places[from], places[to])))
            .collect();
        if !found.is_empty() {
            return (how, found);
        }
    }
    (Closeness::Literal, Vec::new())
}

/// Where `query` is in `doc`'s text blocks as typed, as `(from, to)`
/// positions.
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
    let (mut chars, mut places) = (Vec::new(), Vec::new());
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
        read_block(node, pos, &mut chars, &mut places);
        let mut i = 0;
        while i + wanted.len() <= chars.len() {
            if chars[i..i + wanted.len()].iter().map(|c| lower(*c)).eq(wanted.iter().copied()) {
                out.push((places[i], places[i + wanted.len()]));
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
            let exact = meta.get("exact").and_then(Value::as_bool).unwrap_or(old.exact);
            let number = |name: &str| meta.get(name).and_then(Value::as_u64).map(|n| n as usize);
            let same = !tr.doc_changed() && query == old.query && exact == old.exact;
            let found = if same { (*old).clone() } else { Found::look(new.doc(), query, exact) };
            let current = number("from").map(|pos| found.first_from(pos)).or(number("current"));
            if same && (current == old.current || old.matches.is_empty()) {
                return old;
            }
            return Arc::new(found.at(new.doc(), current));
        }
        if old.query.is_empty() || !tr.doc_changed() {
            return old;
        }
        Arc::new(Found::look(new.doc(), old.query.clone(), old.exact).at(new.doc(), old.current))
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
    fn what_is_not_there_as_typed_is_found_by_how_it_is_typed_or_misspelled() {
        let (doc, _) = markdown::parse(&markdown::schema(), "# 北京\n\n去**北**京，then receive 😀 上海\n").unwrap();
        let find = |query: &str| {
            let (how, found) = closest(&doc, query, false);
            (how, texts(&doc, &found))
        };
        let is = |how: Closeness, found: &[&str]| (how, found.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>());
        assert_eq!(find("beijing"), is(Closeness::Sound, &["北京", "北京"]));
        assert_eq!(find("shanghai "), is(Closeness::Sound, &["上海"]));
        assert_eq!(find("bj"), is(Closeness::Initials, &["北京", "北京"]));
        assert_eq!(find("recieve"), is(Closeness::Near, &["receive"]));
        // Text as typed leaves no room for guesses.
        assert_eq!(find("he"), is(Closeness::Literal, &["he"]));
        assert_eq!(find("zzz"), is(Closeness::Literal, &[]));
        assert!(closest(&doc, "beijing", true).1.is_empty());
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
