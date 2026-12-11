//! Fuzzy matching for the palette's lists: the query's letters in order
//! anywhere in the candidate, as they are or by how the candidate is typed,
//! scored so that runs of letters, word starts and matches in the file name
//! rank first.

use super::{Closeness, Query, is_apostrophe, is_japanese, lower, readings::{is_syllabic, spellings}};

/// For each letter of a run after the first.
const RUN: i64 = 6;
/// For the start of a word, and of a syllable inside one.
const WORD: i64 = 10;
const SYLLABLE: i64 = 4;
/// For each letter in the file name.
const NAME: i64 = 2;

/// Scores below any a match can have.
const NONE: i64 = i64::MIN / 2;

#[derive(Default)]
struct Scorer {
    query: Vec<char>,
    japanese: bool,
    chars: Vec<char>,
    /// For each place in the candidate and each number of the query's
    /// letters matched before it, the best score: with the last of them
    /// right before the place, and wherever it is.
    ending: Vec<i64>,
    best: Vec<i64>,
}

impl Scorer {
    fn new(query: &str, japanese: bool) -> Scorer {
        let query = query.chars().filter(|&c| !c.is_whitespace() && !is_apostrophe(c)).map(lower).collect();
        Scorer { query, japanese, ..Scorer::default() }
    }

    /// The score of `candidate` (higher is better), or `None` when it does
    /// not hold the query's letters in order.
    fn score(&mut self, candidate: &str) -> Option<i64> {
        let Scorer { query, japanese, chars, ending, best } = self;
        let wanted = query.len();
        if wanted == 0 {
            return Some(0);
        }
        // Most candidates of a long list are ruled out here.
        if candidate.is_ascii() {
            let mut letters = candidate.chars().map(|c| c.to_ascii_lowercase());
            if !query.iter().all(|q| letters.any(|c| c == *q)) {
                return None;
            }
        }
        chars.clear();
        chars.extend(candidate.chars());
        // No character is typed with more letters than this.
        if wanted > chars.len() * 12 {
            return None;
        }
        // Where the file name starts: matches there count more.
        let name_start = chars.iter().rposition(|&c| c == '/' || c == '\\').map_or(0, |i| i + 1);
        let starts_word = |i: usize| {
            i == 0 || {
                let (before, c) = (chars[i - 1], chars[i]);
                matches!(before, '/' | '\\' | '_' | '-' | '.' | ' ')
                    || (before.is_lowercase() && c.is_uppercase())
                    || is_syllabic(before) != is_syllabic(c)
            }
        };

        let width = wanted + 1;
        ending.clear();
        ending.resize((chars.len() + 1) * width, NONE);
        best.clear();
        best.resize((chars.len() + 1) * width, NONE);
        best[0] = 0;
        for i in 0..chars.len() {
            let (at, next) = (i * width, (i + 1) * width);
            let start = if starts_word(i) { WORD } else { 0 };
            let name = if i >= name_start { NAME } else { 0 };
            for done in 0..wanted {
                let from = if done == 0 { -(i.min(50) as i64) } else { best[at + done].max(ending[at + done] + RUN * 100) };
                if from < NONE / 2 {
                    continue;
                }
                let mut take = |chars: usize, letters: usize, start: i64| {
                    let gain = letters as i64 * (1 + name) + (letters as i64 - 1) * RUN + start;
                    let to = (i + chars) * width + done + letters;
                    ending[to] = ending[to].max(from + gain * 100);
                };
                if lower(chars[i]) == query[done] {
                    take(1, 1, start);
                }
                spellings(chars, i, *japanese, |spelling| {
                    for letters in 1..=spelling.agrees(&query[done..]) {
                        take(spelling.chars, letters, start.max(SYLLABLE));
                    }
                });
            }
            for done in 0..=wanted {
                best[next + done] = best[at + done].max(ending[next + done]);
            }
        }
        // Among equals: shorter candidates, and matches that start sooner.
        let score = best[chars.len() * width + wanted];
        (score > NONE / 2).then(|| score - chars.len() as i64)
    }
}

/// The indices of `candidates` that match `query`, best first; ties keep
/// their order. When none holds the query's letters in order, those that
/// have its words with a slip in them.
pub fn rank<'a>(query: &str, candidates: impl IntoIterator<Item = &'a str, IntoIter: Clone>) -> Vec<usize> {
    let candidates = candidates.into_iter();
    if query.trim().is_empty() {
        return candidates.enumerate().map(|(i, _)| i).collect();
    }
    let japanese = candidates.clone().any(is_japanese);
    let mut scorer = Scorer::new(query, japanese);
    let mut scored: Vec<(i64, usize)> =
        candidates.clone().enumerate().filter_map(|(i, c)| scorer.score(c).map(|s| (s, i))).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    if scored.is_empty() {
        let query = Query::new(query.trim());
        let near = |c: &str| query.rate(&c.chars().collect::<Vec<_>>(), Closeness::Near, japanese).is_some();
        return candidates.enumerate().filter(|(_, c)| near(c)).map(|(i, _)| i).collect();
    }
    scored.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranked<'a>(query: &str, candidates: &[&'a str]) -> Vec<&'a str> {
        rank(query, candidates.iter().copied()).into_iter().map(|i| candidates[i]).collect()
    }

    #[test]
    fn matches_characters_in_order_ignoring_case() {
        assert_eq!(ranked("rdm", &["README.md"]), ["README.md"]);
        assert!(ranked("mdr", &["README.md"]).is_empty());
        assert_eq!(ranked("", &["b", "a"]), ["b", "a"]);
        assert!(ranked("x", &[""]).is_empty());
    }

    #[test]
    fn file_names_and_word_starts_rank_first() {
        let files = ["docs/notes/plan.md", "src/planner/x.md", "plan.md", "explanation.md"];
        assert_eq!(ranked("plan", &files)[..3], ["plan.md", "docs/notes/plan.md", "src/planner/x.md"]);
        assert_eq!(ranked("gs", &["guide/setup.md", "getting-started.md"])[0], "getting-started.md");
        // The best way through a name, not the first.
        assert_eq!(ranked("foo", &["fobo.md", "fob-food.md"])[0], "fob-food.md");
    }

    #[test]
    fn names_are_ranked_by_how_they_are_typed() {
        let files = ["subject.md", "notes/不见了.md", "旅行/北京.md", "北京旅行计划.md"];
        assert_eq!(ranked("beijing", &files), ["北京旅行计划.md", "旅行/北京.md"]);
        assert_eq!(ranked("bj", &files)[..2], ["北京旅行计划.md", "旅行/北京.md"]);
        assert_eq!(ranked("bjjh", &files), ["北京旅行计划.md"]);
        assert_eq!(ranked("北计", &files), ["北京旅行计划.md"]);
        assert_eq!(ranked("xi'an", &["西安"]), ["西安"]);
        assert_eq!(ranked("nihongo", &["日本語", "ひらがな"]), ["日本語"]);
        assert_eq!(ranked("resume", &["Résumé.md"]), ["Résumé.md"]);
    }

    #[test]
    fn a_slip_is_forgiven_when_nothing_else_matches() {
        assert_eq!(ranked("shortcust", &["Shortcuts", "Settings"]), ["Shortcuts"]);
    }
}
