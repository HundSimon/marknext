//! How characters are spelled on a Latin keyboard: what is typed into an
//! input method to get them. Pinyin for Chinese characters, romaji for kana
//! and kanji, the romanization and the key presses for Hangul, and the plain
//! letter for an accented one.
//!
//! The tables are the text files beside this one, read on first use.

use std::{ops::Range, sync::OnceLock};

use unicode_normalization::char::{decompose_compatible, is_combining_mark};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pinyin,
    Kanji,
    Kana,
    Hangul,
    Letter,
}

/// One way to type the character (or two, as in `きゃ`) at a place in a
/// text: its parts one after the other.
#[derive(Debug, Clone, Copy)]
pub struct Spelling {
    pub kind: Kind,
    /// How many characters of the text it spells.
    pub chars: usize,
    parts: [&'static str; 3],
}

impl Spelling {
    fn one(kind: Kind, part: &'static str) -> Spelling {
        Spelling { kind, chars: 1, parts: [part, "", ""] }
    }

    fn letters(&self) -> impl Iterator<Item = char> {
        self.parts.into_iter().flat_map(str::chars)
    }

    pub fn len(&self) -> usize {
        self.letters().count()
    }

    /// How many of its letters `typed` starts with.
    pub fn agrees(&self, typed: &[char]) -> usize {
        // ü is typed as v, u or itself.
        let same = |letter: char, typed: char| letter == typed || (letter == 'v' && matches!(typed, 'u' | 'ü'));
        self.letters().zip(typed).take_while(|&(letter, &t)| same(letter, t)).count()
    }

    /// A pinyin syllable with the sounds many speakers do not tell apart
    /// taken either way: zh, ch and sh for z, c and s, and a final n for ng.
    pub fn loosened(&self) -> impl Iterator<Item = Spelling> {
        let syllable = self.parts[0];
        let starts = match syllable.as_bytes() {
            [b'z' | b'c' | b's', b'h', ..] => [&syllable[..2], &syllable[..1]],
            [b'z', ..] => ["z", "zh"],
            [b'c', ..] => ["c", "ch"],
            [b's', ..] => ["s", "sh"],
            _ => ["", ""],
        };
        let rest = &syllable[starts[0].len()..];
        let (middle, ends) = match rest.strip_suffix('g') {
            Some(middle) => (middle, ["", "g"]),
            None if rest.ends_with('n') => (rest, ["", "g"]),
            None => (rest, ["", ""]),
        };
        let chars = self.chars;
        starts.into_iter().flat_map(move |s| ends.into_iter().map(move |e| Spelling { kind: Kind::Pinyin, chars, parts: [s, middle, e] }))
    }
}

/// Which characters have which readings, from a file of lines that hold a
/// reading, a space and its characters.
struct Table {
    readings: Vec<&'static str>,
    /// Characters and the indices of their readings, sorted.
    pairs: Vec<(char, u16)>,
    /// Where each character from [`FIRST`] on starts in `pairs`.
    starts: Vec<u32>,
}

/// The characters looked up directly; the few others are searched for.
const FIRST: u32 = 0x3400;
const LAST: u32 = 0x9fff;

impl Table {
    fn read(text: &'static str) -> Table {
        let mut readings = Vec::new();
        let mut pairs = Vec::new();
        for (reading, chars) in text.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once(' ')) {
            pairs.extend(chars.chars().map(|c| (c, readings.len() as u16)));
            readings.push(reading);
        }
        pairs.sort_unstable();
        let mut starts = Vec::with_capacity((LAST - FIRST + 2) as usize);
        let mut at = 0;
        for code in FIRST..=LAST + 1 {
            while pairs.get(at).is_some_and(|&(c, _)| (c as u32) < code) {
                at += 1;
            }
            starts.push(at as u32);
        }
        Table { readings, pairs, starts }
    }

    fn of(&self, c: char) -> impl Iterator<Item = &'static str> {
        let code = c as u32;
        let range: Range<usize> = if (FIRST..=LAST).contains(&code) {
            let i = (code - FIRST) as usize;
            self.starts[i] as usize..self.starts[i + 1] as usize
        } else {
            let start = self.pairs.partition_point(|&(p, _)| p < c);
            start..start + self.pairs[start..].iter().take_while(|&&(p, _)| p == c).count()
        };
        self.pairs[range].iter().map(|&(_, r)| self.readings[r as usize])
    }
}

fn pinyin() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| Table::read(include_str!("pinyin.txt")))
}

fn kanji() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| Table::read(include_str!("kanji.txt")))
}

/// Romaji for each hiragana, Hepburn first, then as input methods take it.
const KANA: &str = "ぁa あa ぃi いi ぅu うu ぇe えe ぉo おo \
    かka がga きki ぎgi くku ぐgu けke げge こko ごgo \
    さsa ざza しshi しsi じji じzi すsu ずzu せse ぜze そso ぞzo \
    たta だda ちchi ちti ぢji ぢdi つtsu つtu づzu づdu てte でde とto どdo \
    なna にni ぬnu ねne のno \
    はha ばba ぱpa ひhi びbi ぴpi ふfu ふhu ぶbu ぷpu へhe べbe ぺpe ほho ぼbo ぽpo \
    まma みmi むmu めme もmo ゃya やya ゅyu ゆyu ょyo よyo \
    らra りri るru れre ろro ゎwa わwa ゐi ゑe をo をwo んn んnn んm ゔvu";

fn kana(c: char) -> &'static [&'static str] {
    static TABLE: OnceLock<Vec<Vec<&'static str>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = vec![Vec::new(); 0x60];
        for entry in KANA.split_whitespace() {
            let c = entry.chars().next().expect("no entry is empty");
            table[c as usize - 0x3040].push(&entry[c.len_utf8()..]);
        }
        table
    });
    (c as usize).checked_sub(0x3040).and_then(|i| table.get(i)).map_or(&[], Vec::as_slice)
}

/// Katakana as hiragana; anything else as it is.
fn hiragana(c: char) -> char {
    if ('ァ'..='ヶ').contains(&c) { char::from_u32(c as u32 - 0x60).unwrap_or(c) } else { c }
}

/// What a kana before the small `second` is typed as with it: the starts,
/// and the vowel that ends them (`しゃ`: sh, sy; a).
fn contracted(first: char, second: char) -> Option<(&'static [&'static str], &'static str)> {
    let vowel = match second {
        'ゃ' | 'ぁ' => "a",
        'ぃ' => "i",
        'ゅ' | 'ぅ' => "u",
        'ぇ' => "e",
        'ょ' | 'ぉ' => "o",
        _ => return None,
    };
    let starts: &[&str] = match (first, second) {
        ('ふ', 'ぁ' | 'ぃ' | 'ぇ' | 'ぉ') => &["f"],
        ('ゔ', 'ぁ' | 'ぃ' | 'ぇ' | 'ぉ') => &["v"],
        ('う', 'ぃ' | 'ぇ' | 'ぉ') => &["w"],
        ('て', 'ぃ') | ('と', 'ぅ') => &["t"],
        ('で', 'ぃ') | ('ど', 'ぅ') => &["d"],
        (_, 'ゃ' | 'ゅ' | 'ょ' | 'ぇ') => match first {
            'き' => &["ky"],
            'ぎ' => &["gy"],
            'し' => &["sh", "sy"],
            'じ' => &["j", "zy", "jy"],
            'ち' => &["ch", "ty", "cy"],
            'ぢ' => &["j", "dy"],
            'に' => &["ny"],
            'ひ' => &["hy"],
            'び' => &["by"],
            'ぴ' => &["py"],
            'み' => &["my"],
            'り' => &["ry"],
            _ => return None,
        },
        _ => return None,
    };
    Some((starts, vowel))
}

fn kana_spellings(text: &[char], at: usize, each: &mut impl FnMut(Spelling)) {
    let c = hiragana(text[at]);
    let next = text.get(at + 1).map(|&c| hiragana(c));
    match c {
        // Doubles the consonant after it.
        'っ' => {
            let Some(next) = next else { return };
            let mut double = |start: &'static str| {
                each(Spelling::one(Kind::Kana, &start[..1]));
                if start.starts_with("ch") {
                    each(Spelling::one(Kind::Kana, "t"));
                }
            };
            kana(next).iter().for_each(|s| double(s));
        }
        // Lengthens the vowel before it, which is mostly not typed in romaji.
        'ー' => {
            each(Spelling::one(Kind::Kana, "-"));
            let before = at.checked_sub(1).and_then(|i| {
                let (c, before) = (hiragana(text[i]), i.checked_sub(1).map(|i| hiragana(text[i])));
                let pair = before.and_then(|b| contracted(b, c)).map(|(_, vowel)| vowel);
                pair.or_else(|| kana(c).first().map(|s| &s[s.len() - 1..]))
            });
            if let Some(vowel) = before {
                each(Spelling::one(Kind::Kana, vowel));
                each(Spelling::one(Kind::Kana, ""));
            }
        }
        _ => {
            if let Some((starts, vowel)) = next.and_then(|next| contracted(c, next)) {
                for start in starts {
                    each(Spelling { kind: Kind::Kana, chars: 2, parts: [start, vowel, ""] });
                }
            }
            kana(c).iter().for_each(|s| each(Spelling::one(Kind::Kana, s)));
        }
    }
}

/// The parts of a Hangul syllable, in the order Unicode composes them: the
/// Revised Romanization, the keys of the two-set layout, and the letter that
/// starts it, which is how Korean names are often looked up.
const STARTS: [&str; 19] = ["g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p", "h"];
const VOWELS: [&str; 21] =
    ["a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we", "wi", "yu", "eu", "ui", "i"];
const ENDS: [&str; 28] = [
    "", "k", "k", "k", "n", "n", "n", "t", "l", "k", "m", "l", "l", "l", "p", "l", "m", "p", "p", "t", "t", "ng", "t", "t", "k", "t", "p", "t",
];
const START_KEYS: [&str; 19] = ["r", "r", "s", "e", "e", "f", "a", "q", "q", "t", "t", "d", "w", "w", "c", "z", "x", "v", "g"];
const VOWEL_KEYS: [&str; 21] =
    ["k", "o", "i", "o", "j", "p", "u", "p", "h", "hk", "ho", "hl", "y", "n", "nj", "np", "nl", "b", "m", "ml", "l"];
const END_KEYS: [&str; 28] = [
    "", "r", "r", "rt", "s", "sw", "sg", "e", "f", "fr", "fa", "fq", "ft", "fx", "fv", "fg", "a", "q", "qt", "t", "t", "d", "w", "c", "z", "x", "v",
    "g",
];
const START_LETTERS: [&str; 19] =
    ["ㄱ", "ㄲ", "ㄴ", "ㄷ", "ㄸ", "ㄹ", "ㅁ", "ㅂ", "ㅃ", "ㅅ", "ㅆ", "ㅇ", "ㅈ", "ㅉ", "ㅊ", "ㅋ", "ㅌ", "ㅍ", "ㅎ"];

fn hangul_spellings(c: char, each: &mut impl FnMut(Spelling)) {
    let index = c as usize - 0xac00;
    let (start, vowel, end) = (index / 588, index % 588 / 28, index % 28);
    each(Spelling { kind: Kind::Hangul, chars: 1, parts: [STARTS[start], VOWELS[vowel], ENDS[end]] });
    each(Spelling { kind: Kind::Hangul, chars: 1, parts: [START_KEYS[start], VOWEL_KEYS[vowel], END_KEYS[end]] });
    each(Spelling::one(Kind::Hangul, START_LETTERS[start]));
}

/// The plain letters or digit typed for `c`: e for é, d for đ, a for ａ.
fn plain(c: char) -> Option<&'static str> {
    const PLAIN: &str = "abcdefghijklmnopqrstuvwxyz0123456789";
    match c {
        'đ' | 'Đ' | 'ð' | 'Ð' => return Some("d"),
        'ł' | 'Ł' => return Some("l"),
        'ø' | 'Ø' => return Some("o"),
        'ı' => return Some("i"),
        'ß' | 'ẞ' => return Some("ss"),
        'æ' | 'Æ' => return Some("ae"),
        'œ' | 'Œ' => return Some("oe"),
        'þ' | 'Þ' => return Some("th"),
        _ => {}
    }
    let (mut base, mut single) = (None, true);
    decompose_compatible(c, |part| match base {
        None => base = Some(part.to_ascii_lowercase()),
        Some(_) => single &= is_combining_mark(part),
    });
    let at = PLAIN.find(base.filter(|_| single)?)?;
    Some(&PLAIN[at..=at])
}

/// Whether `c` is written one syllable or word to a character, without
/// spaces between words.
pub fn is_syllabic(c: char) -> bool {
    is_kana(c) || is_hangul(c) || is_han(c)
}

fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}' | '〇')
}

fn is_hangul(c: char) -> bool {
    ('\u{ac00}'..='\u{d7a3}').contains(&c)
}

pub fn is_kana(c: char) -> bool {
    matches!(c, 'ぁ'..='ゖ' | 'ァ'..='ヶ' | 'ー')
}

/// Whether `text` is Japanese: it has kana. Only there are Chinese
/// characters looked up by their Japanese readings too, which would be noise
/// in a Chinese text.
pub fn is_japanese(text: &str) -> bool {
    text.chars().any(is_kana)
}

/// Calls `each` with every way to type what is at `at` in `text`, other than
/// as it is.
pub fn spellings(text: &[char], at: usize, japanese: bool, mut each: impl FnMut(Spelling)) {
    let c = text[at];
    if c.is_ascii() {
    } else if is_han(c) {
        pinyin().of(c).for_each(|s| each(Spelling::one(Kind::Pinyin, s)));
        if japanese {
            kanji().of(c).for_each(|s| each(Spelling::one(Kind::Kanji, s)));
        }
    } else if is_kana(c) {
        kana_spellings(text, at, &mut each);
    } else if is_hangul(c) {
        hangul_spellings(c, &mut each);
    } else if let Some(letters) = plain(c) {
        each(Spelling::one(Kind::Letter, letters));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        let mut out = Vec::new();
        spellings(&chars, 0, is_japanese(text), |s| out.push(s.letters().collect()));
        out
    }

    #[test]
    fn characters_have_all_their_readings() {
        assert_eq!(typed("京"), ["jing"]);
        assert_eq!(typed("重"), ["chong", "zhong"]);
        assert_eq!(typed("长"), ["chang", "zhang"]);
        assert_eq!(typed("广"), ["an", "guang", "yan"]);
        assert_eq!(typed("女"), ["nv"]);
        // Past the characters looked up directly.
        assert_eq!(typed("𫟼"), ["da"]);
        assert!(typed("，").is_empty() && typed("я").is_empty() && typed("a").is_empty());
        // Japanese readings only beside kana.
        assert!(typed("日の").contains(&"nichi".to_owned()) && typed("日") == ["ri"]);
    }

    #[test]
    fn kana_hangul_and_accented_letters_are_typed_in_latin() {
        assert_eq!(typed("し"), ["shi", "si"]);
        assert_eq!(typed("シャ"), ["sha", "sya", "shi", "si"]);
        assert_eq!(typed("っち"), ["c", "t", "t"]);
        assert_eq!(typed("한"), ["han", "gks", "ㅎ"]);
        assert_eq!((typed("é"), typed("ế"), typed("Đ"), typed("Ｑ")), (vec!["e".into()], vec!["e".into()], vec!["d".into()], vec!["q".into()]));
    }

    #[test]
    fn loosened_pinyin_mixes_up_the_sounds_speakers_do() {
        let loose = |s: &'static str| Spelling::one(Kind::Pinyin, s).loosened().map(|s| s.letters().collect::<String>()).collect::<Vec<_>>();
        assert_eq!(loose("zhang"), ["zhan", "zhang", "zan", "zang"]);
        assert_eq!(loose("sen"), ["sen", "seng", "shen", "sheng"]);
        assert!(loose("ba").iter().all(|s| s == "ba"));
    }
}
