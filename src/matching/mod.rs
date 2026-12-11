//! What every search in the app matches with: text as it is typed, text
//! typed the way its language is typed on a keyboard (`beijing` or `bj` for
//! 北京, `nihongo` for 日本語, `cafe` for café), and words with a slip in them.
//!
//! [`Query`] looks for a run of text and says how close it came; [`fuzzy`]
//! ranks short names (files, headings, commands) by letters in order.

use std::cell::Cell;

pub mod fuzzy;
mod readings;

pub use readings::is_japanese;
use readings::{Kind, is_kana, is_syllabic, spellings};

/// How a text matches, the closest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Closeness {
    /// As typed, ignoring case unless the query has capitals.
    Literal,
    /// By how it is typed, the last syllable maybe not finished.
    Sound,
    /// By the first letters of its syllables (`bj`), or some of them.
    Initials,
    /// With a letter or two wrong, or the sounds of pinyin that many
    /// speakers do not tell apart.
    Near,
}

use Closeness::{Initials, Literal, Near, Sound};

/// The longest query looked for by how it is typed. More is pasted text.
const LONGEST: usize = 200;

/// Where a query is in a text, as character indices.
pub type Span = (usize, usize);

/// How a text matches a query of one or more words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub how: Closeness,
    /// Its words are in the text, but not as one phrase.
    pub scattered: bool,
    /// Where it is; the first of its words when scattered.
    pub span: Span,
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// `'` and `’` part syllables (`xi'an`).
fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '’')
}

/// Letters and digits of a script with spaces between its words.
fn in_word(c: char) -> bool {
    c.is_alphanumeric() && !is_syllabic(c)
}

/// The words of `text` from `at` on, as spans.
fn words(text: &[char], mut at: usize) -> impl Iterator<Item = Span> + Clone {
    std::iter::from_fn(move || {
        let start = at + text.get(at..)?.iter().position(|c| in_word(*c))?;
        at = start + text[start..].iter().take_while(|c| in_word(**c)).count();
        Some((start, at))
    })
}

/// A text to look for, prepared once for many places.
#[derive(Debug, Clone)]
pub struct Query {
    /// In lower case when the query has no capitals.
    typed: Vec<char>,
    fold: bool,
    /// In lower case.
    lowered: Vec<char>,
    /// Its words when it is nothing but words, to find them misspelled.
    words: Vec<Vec<char>>,
    /// Its parts between spaces when there are several, to find them apart.
    terms: Vec<Query>,
}

impl Query {
    pub fn new(query: &str) -> Query {
        let fold = !query.chars().any(char::is_uppercase);
        let lowered: Vec<char> = query.chars().map(lower).collect();
        let only_words = !query.chars().any(is_syllabic);
        let mut parts = query.split_whitespace();
        Query {
            typed: if fold { lowered.clone() } else { query.chars().collect() },
            fold,
            words: if only_words { words(&lowered, 0).map(|(from, to)| lowered[from..to].to_vec()).collect() } else { Vec::new() },
            terms: if parts.nth(1).is_some() { query.split_whitespace().map(Query::new).collect() } else { Vec::new() },
            lowered,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.typed.is_empty()
    }

    /// Every place in `text` that matches as closely as `how`, none over
    /// another. `japanese` says whether to read kanji in Japanese
    /// ([`is_japanese`] of all there is to search).
    pub fn find(&self, text: &[char], how: Closeness, japanese: bool) -> Vec<Span> {
        if self.is_empty() {
            return Vec::new();
        }
        let all = |next: &dyn Fn(usize) -> Option<Span>| -> Vec<Span> {
            std::iter::successors(next(0), |span| next(span.1)).collect()
        };
        if how != Near {
            return all(&|from| self.next(text, from, how, japanese));
        }
        // Each kind on its own: one that is nowhere is looked for once.
        let mut out = all(&|from| self.next_misspelled(text, from));
        out.extend(all(&|from| self.next_sounded(text, from, how, japanese)));
        out.sort_unstable();
        let mut end = 0;
        out.retain(|&(from, to)| {
            let free = from >= end;
            end = if free { to } else { end };
            free
        });
        out
    }

    /// The closest match of the whole query in `text` up to `limit`: as one
    /// phrase, or else its words in any order.
    pub fn rate(&self, text: &[char], limit: Closeness, japanese: bool) -> Option<Match> {
        if self.is_empty() {
            return None;
        }
        // The words one by one as far as needed: each at its closest.
        let mut apart: Vec<Option<(Closeness, Span)>> = vec![None; self.terms.len()];
        for how in [Literal, Sound, Initials, Near].into_iter().filter(|h| *h <= limit) {
            if let Some(span) = self.next(text, 0, how, japanese) {
                return Some(Match { how, scattered: false, span });
            }
            for (term, found) in self.terms.iter().zip(&mut apart) {
                if found.is_none() {
                    *found = term.next(text, 0, how, japanese).map(|span| (how, span));
                }
            }
            if !apart.is_empty() && apart.iter().all(Option::is_some) {
                let span = apart.iter().flatten().map(|(_, span)| *span).min()?;
                return Some(Match { how, scattered: true, span });
            }
        }
        None
    }

    /// The first match from `from` on.
    fn next(&self, text: &[char], from: usize, how: Closeness, japanese: bool) -> Option<Span> {
        match how {
            Literal => {
                let same = |(c, t): (&char, &char)| c == t || (self.fold && lower(*c) == *t);
                text.get(from..)?.windows(self.typed.len()).position(|w| w.iter().zip(&self.typed).all(same)).map(|i| (from + i, from + i + self.typed.len()))
            }
            Sound | Initials => self.next_sounded(text, from, how, japanese),
            Near => match (self.next_misspelled(text, from), self.next_sounded(text, from, how, japanese)) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            },
        }
    }

    fn next_sounded(&self, text: &[char], from: usize, how: Closeness, japanese: bool) -> Option<Span> {
        let first = *self.lowered.first().filter(|_| self.lowered.len() <= LONGEST)?;
        let sounds = Sounds { typed: &self.lowered, text, how, japanese, tries: Cell::new(0) };
        (from..text.len()).find_map(|at| {
            // Most places of most texts end here.
            if text[at].is_ascii() && lower(text[at]) != first {
                return None;
            }
            sounds.tries.set(0);
            sounds.end(at, 0, State::default()).map(|end| (at, end))
        })
    }

    /// The next words that are the query's but for a slip in some.
    fn next_misspelled(&self, text: &[char], from: usize) -> Option<Span> {
        // Not worth looking when every word has to be right.
        if self.words.iter().all(|w| slips(w) == 0) {
            return None;
        }
        let last = self.words.len() - 1;
        let mut ahead = words(text, from);
        while let Some(first) = ahead.next() {
            let mut run = std::iter::once(first).chain(ahead.clone());
            let mut end = first.1;
            let all = self.words.iter().enumerate().all(|(i, wanted)| {
                run.next().is_some_and(|(from, to)| {
                    end = to;
                    nearly(wanted, &text[from..to], i == last)
                })
            });
            if all {
                return Some((first.0, end));
            }
        }
        None
    }
}

/// Matching a query against a text by how the text is typed.
struct Sounds<'a> {
    typed: &'a [char],
    text: &'a [char],
    how: Closeness,
    japanese: bool,
    /// Steps taken from the place a match starts at.
    tries: Cell<usize>,
}

/// The most of them: far more than any word takes, but characters with many
/// readings could otherwise be split in endless ways.
const TRIES: usize = 2000;

/// What a match has gone through so far.
#[derive(Debug, Clone, Copy, Default)]
struct State {
    /// Characters matched by a spelling.
    spelled: usize,
    /// The one before was.
    just_spelled: bool,
}

impl Sounds<'_> {
    /// Where a match ends that has `typed[..done]` before `at`; `None` when
    /// the rest of the query does not go on there.
    fn end(&self, at: usize, done: usize, state: State) -> Option<usize> {
        self.tries.set(self.tries.get() + 1);
        if self.tries.get() > TRIES {
            return None;
        }
        // Accents on their own, as some file names have them.
        if at > 0 && done > 0 && self.text.get(at).is_some_and(|c| matches!(c, '\u{300}'..='\u{36f}')) {
            return self.end(at + 1, done, State { spelled: state.spelled + 1, ..state });
        }
        let typed = &self.typed[done..];
        let Some(&wanted) = typed.first() else {
            let enough = match self.how {
                Literal => false,
                Sound => state.spelled > 0,
                Initials | Near => state.spelled > 1,
            };
            return enough.then_some(at);
        };
        let &c = self.text.get(at)?;
        if lower(c) == wanted
            && let Some(end) = self.end(at + 1, done + 1, State { just_spelled: false, ..state })
        {
            return Some(end);
        }
        if state.just_spelled && (wanted == ' ' || is_apostrophe(wanted)) && typed.len() > 1 {
            return self.end(at, done + 1, State { just_spelled: false, ..state });
        }
        let mut found = None;
        spellings(self.text, at, self.japanese, |spelling| {
            if self.how == Near && spelling.kind == Kind::Pinyin {
                for spelling in spelling.loosened() {
                    let len = spelling.len();
                    if found.is_none() && spelling.agrees(typed) == len {
                        found = self.after(at + 1, done + len, state);
                    }
                }
                return;
            }
            let (agrees, len) = (spelling.agrees(typed), spelling.len());
            // Nothing comes before a long vowel's mark.
            if found.is_some() || (len == 0 && done == 0) || (agrees == 0 && len > 0) {
                return;
            }
            // A kanji in a word keeps only the start of some readings (日本語:
            // nichi, hon, go), and others have the kana after it in them
            // (食べる: taberu), so those are tried first.
            if spelling.kind == Kind::Kanji {
                let whole = if self.text.get(at + 1).is_some_and(|c| is_kana(*c)) { None } else { Some(len) };
                for part in whole.into_iter().chain((1..len).rev()).filter(|part| *part <= agrees) {
                    if part > 1 || matches!(typed[0], 'a' | 'i' | 'u' | 'e' | 'o') {
                        found = found.or_else(|| self.after(at + 1, done + part, state));
                    }
                }
                if found.is_some() {
                    return;
                }
            }
            if agrees == len {
                found = self.after(at + spelling.chars, done + len, state);
            } else if agrees == typed.len() && (agrees > 1 || state.spelled > 0) && self.how == Sound {
                // The query ends in the middle of this syllable.
                found = Some(at + spelling.chars);
            }
            if self.how == Initials && matches!(spelling.kind, Kind::Pinyin | Kind::Kanji | Kind::Hangul) && len > 1 {
                let start = if agrees > 1 && typed[1] == 'h' { 2 } else { 1 };
                for part in (1..=start).rev() {
                    found = found.or_else(|| self.after(at + 1, done + part, state));
                }
            }
        });
        found
    }

    fn after(&self, at: usize, done: usize, state: State) -> Option<usize> {
        self.end(at, done, State { spelled: state.spelled + 1, just_spelled: true })
    }
}

/// How many slips a word may have: none in a short word or a number, where
/// another word is as likely meant.
fn slips(word: &[char]) -> usize {
    match word.len() {
        _ if word.iter().any(|c| c.is_numeric()) => 0,
        0..4 => 0,
        4..8 => 1,
        _ => 2,
    }
}

/// Whether `word` is `wanted` but for its slips: letters wrong, missing,
/// extra or swapped with the next. `open` takes a longer word that starts
/// so, as the last word of a query may not be finished.
fn nearly(wanted: &[char], word: &[char], open: bool) -> bool {
    let most = slips(wanted);
    let open = open && wanted.len() > 4;
    if word.first().map(|c| lower(*c)) != wanted.first().copied() || word.len() + most < wanted.len() || (!open && word.len() > wanted.len() + most) {
        return false;
    }
    // The distance from each start of `wanted` to each of `word`, a row for
    // each letter of `wanted`; the two rows before are enough.
    let word = &word[..word.len().min(wanted.len() + most)];
    let mut before = Vec::new();
    let mut row: Vec<usize> = (0..=word.len()).collect();
    for (i, w) in wanted.iter().enumerate() {
        let mut next = vec![i + 1];
        for (j, &c) in word.iter().enumerate() {
            let c = lower(c);
            let mut cost = (row[j] + usize::from(c != *w)).min(row[j + 1] + 1).min(next[j] + 1);
            if i > 0 && j > 0 && c == wanted[i - 1] && lower(word[j - 1]) == *w {
                cost = cost.min(before[j - 1] + 1);
            }
            next.push(cost);
        }
        before = std::mem::replace(&mut row, next);
    }
    let distance = if open { row.iter().min() } else { row.last() };
    distance.is_some_and(|d| *d <= most)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How `query` matches `text`, and the text it matches.
    fn rate(query: &str, text: &str) -> Option<(Closeness, String)> {
        let chars: Vec<char> = text.chars().collect();
        Query::new(query).rate(&chars, Near, is_japanese(text)).map(|m| (m.how, chars[m.span.0..m.span.1].iter().collect()))
    }

    fn is(how: Closeness, text: &str) -> Option<(Closeness, String)> {
        Some((how, text.to_owned()))
    }

    #[test]
    fn chinese_is_found_by_pinyin() {
        let text = "我们去北京大学，然后去西安";
        assert_eq!(rate("北京", text), is(Literal, "北京"));
        for query in ["beijing", "BeiJing", "bei jing", "bei'jing", "beij", "beijin"] {
            assert_eq!(rate(query, text), is(Sound, "北京"), "{query}");
        }
        assert_eq!(rate("xian", text), is(Sound, "西安"));
        assert_eq!(rate("xi'an", text), is(Sound, "西安"));
        assert_eq!(rate("bjdx", text), is(Initials, "北京大学"));
        assert_eq!(rate("beijdaxue", text), is(Initials, "北京大学"));
        assert_eq!(rate("zq", text), None);
        // Every reading, and what is in between as it is.
        assert_eq!(rate("chongqing", "重庆"), is(Sound, "重庆"));
        assert_eq!(rate("yinhang", "去银行"), is(Sound, "银行"));
        assert_eq!(rate("2024zongjie", "2024总结"), is(Sound, "2024总结"));
        assert_eq!((rate("nv", "女"), rate("nü", "女"), rate("lue", "略")), (is(Sound, "女"), is(Sound, "女"), is(Sound, "略")));
        // Sounds that are mixed up.
        assert_eq!(rate("sijian", "时间"), is(Near, "时间"));
        assert_eq!(rate("shanhang", "上海 上杭"), is(Near, "上杭"));
        // One letter is too little to go by.
        assert_eq!(rate("b", text), None);
    }

    #[test]
    fn japanese_and_korean_are_found_as_typed() {
        let text = "東京で日本語の勉強をしています";
        assert_eq!(rate("nihongo", text), is(Sound, "日本語"));
        assert_eq!(rate("tokyo", text), is(Sound, "東京"));
        assert_eq!(rate("benkyou", text), is(Sound, "勉強"));
        assert_eq!(rate("shiteimasu", text), is(Sound, "しています"));
        assert_eq!(rate("taberu", "寿司を食べる"), is(Sound, "食べる"));
        assert_eq!(rate("gakkou", "学校へ"), is(Sound, "学校"));
        for (query, text) in [("sakka", "サッカー"), ("su-pa-", "スーパー"), ("suupaa", "スーパー"), ("jisho", "じしょ"), ("matcha", "まっちゃ")] {
            assert_eq!(rate(query, text).map(|m| m.0), Some(Sound), "{query}");
        }
        // Chinese is not read in Japanese.
        assert_eq!(rate("nihon", "日本"), None);
        for query in ["hangeul", "gksrmf", "ㅎㄱ", "hang"] {
            assert_eq!(rate(query, "나는 한글"), is(Sound, "한글"), "{query}");
        }
    }

    #[test]
    fn accents_need_not_be_typed() {
        assert_eq!(rate("cafe", "Un Café noir"), is(Sound, "Café"));
        assert_eq!(rate("resume", "Un re\u{301}sume\u{301} court"), is(Sound, "re\u{301}sume\u{301}"));
        assert_eq!(rate("tieng viet", "Tiếng Việt"), is(Sound, "Tiếng Việt"));
        assert_eq!(rate("strasse", "Straße"), is(Sound, "Straße"));
    }

    #[test]
    fn words_may_have_a_slip() {
        assert_eq!(rate("recieve", "to receive mail"), is(Near, "receive"));
        assert_eq!(rate("recieve mail", "to receive mail"), is(Near, "receive mail"));
        assert_eq!(rate("shortct", "The Shortcuts page"), is(Near, "Shortcuts"));
        assert_eq!(rate("Javascript", "JavaScript"), is(Near, "JavaScript"));
        // Not short words, numbers or another first letter.
        assert_eq!(rate("cat", "car"), None);
        assert_eq!(rate("2024", "2025"), None);
        assert_eq!(rate("node", "code"), None);
        assert_eq!(rate("zzz", "anything at all"), None);
    }

    #[test]
    fn words_are_found_apart_when_not_together() {
        let chars: Vec<char> = "Notes on the 北京 trip, in spring".chars().collect();
        let found = Query::new("trip beijing").rate(&chars, Near, false).unwrap();
        assert_eq!(found, Match { how: Sound, scattered: true, span: (13, 15) });
        assert_eq!(Query::new("trip autumn").rate(&chars, Near, false), None);
        assert_eq!(Query::new("the trip").rate(&chars, Literal, false).map(|m| m.scattered), Some(true));
    }

    #[test]
    fn every_place_is_found_once() {
        let chars: Vec<char> = "北京，北京北京 Beijing".chars().collect();
        let query = Query::new("beijing");
        assert_eq!(query.find(&chars, Sound, false), [(0, 2), (3, 5), (5, 7)]);
        assert_eq!(query.find(&chars, Literal, false), [(8, 15)]);
        assert!(Query::new("").find(&chars, Literal, false).is_empty());
    }
}
