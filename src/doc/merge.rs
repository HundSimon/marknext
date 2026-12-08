//! Three-way merge of block lists.
//!
//! The file changed on disk while the document had unsaved edits. Base is
//! the text both started from (the last read or write), mine the document
//! now, theirs the file now. Each side's changes are the stretches of base
//! blocks it replaced. Changes to different blocks all land, even next to
//! each other; the same change on both sides lands once; different
//! changes to one block (or different blocks inserted at one place) are a
//! conflict.

/// Where a merged block comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Mine(usize),
    Theirs(usize),
}

/// The base positions matched by a longest common subsequence of `a` and
/// `b`: `map[i]` is the index in `b` of `a[i]`, when it has one.
fn matches<T: PartialEq>(a: &[T], b: &[T]) -> Vec<Option<usize>> {
    let mut map = vec![None; a.len()];
    // Common ends first: an edit usually touches a few blocks.
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    for (i, m) in map.iter_mut().enumerate().take(head) {
        *m = Some(i);
    }
    for k in 0..tail {
        map[a.len() - 1 - k] = Some(b.len() - 1 - k);
    }
    let (a_mid, b_mid) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let (n, m) = (a_mid.len(), b_mid.len());
    if n == 0 || m == 0 {
        return map;
    }
    // lengths[i][j]: the LCS of a_mid[i..] and b_mid[j..].
    let mut lengths = vec![0u32; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lengths[at(i, j)] = if a_mid[i] == b_mid[j] {
                lengths[at(i + 1, j + 1)] + 1
            } else {
                lengths[at(i + 1, j)].max(lengths[at(i, j + 1)])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a_mid[i] == b_mid[j] {
            map[head + i] = Some(head + j);
            i += 1;
            j += 1;
        } else if lengths[at(i + 1, j)] >= lengths[at(i, j + 1)] {
            i += 1;
        } else {
            j += 1;
        }
    }
    map
}

/// A stretch of base blocks (`base`) one side replaced with its blocks
/// `side`.
#[derive(Debug, Clone)]
struct Hunk {
    base: std::ops::Range<usize>,
    side: std::ops::Range<usize>,
    mine: bool,
}

fn hunks<T: PartialEq>(base: &[T], side: &[T], mine: bool) -> (Vec<Hunk>, Vec<Option<usize>>) {
    let map = matches(base, side);
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i <= base.len() {
        let k = (i..base.len()).find(|&k| map[k].is_some()).unwrap_or(base.len());
        let sk = if k < base.len() { map[k].unwrap_or(j) } else { side.len() };
        if k > i || sk > j {
            out.push(Hunk { base: i..k, side: j..sk, mine });
        }
        (i, j) = (k + 1, sk + 1);
    }
    (out, map)
}

/// The merged list, or `None` when both sides changed the same base
/// blocks differently (or inserted different blocks at one place).
pub fn merge3<T: PartialEq>(base: &[T], mine: &[T], theirs: &[T]) -> Option<Vec<Pick>> {
    let (mine_hunks, to_mine) = hunks(base, mine, true);
    let (their_hunks, _) = hunks(base, theirs, false);
    let content = |h: &Hunk| if h.mine { &mine[h.side.clone()] } else { &theirs[h.side.clone()] };
    let mut all: Vec<Hunk> = mine_hunks.clone();
    for t in their_hunks {
        let same = mine_hunks.iter().any(|m| m.base == t.base && content(m) == content(&t));
        if same {
            continue;
        }
        let clash = mine_hunks.iter().any(|m| {
            let overlap = m.base.start < t.base.end && t.base.start < m.base.end;
            let both_insert = m.base.is_empty() && t.base.is_empty() && m.base.start == t.base.start;
            overlap || both_insert
        });
        if clash {
            return None;
        }
        all.push(t);
    }
    // At one place an insertion goes before a replacement.
    all.sort_by_key(|h| (h.base.start, h.base.end));
    let mut out = Vec::new();
    let mut at = 0;
    let unchanged = |out: &mut Vec<Pick>, range: std::ops::Range<usize>| {
        // Not in any of mine: every such block is in mine as it was.
        out.extend(range.filter_map(|b| to_mine[b]).map(Pick::Mine));
    };
    for h in &all {
        unchanged(&mut out, at..h.base.start);
        out.extend(h.side.clone().map(if h.mine { Pick::Mine } else { Pick::Theirs }));
        at = h.base.end;
    }
    unchanged(&mut out, at..base.len());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(base: &str, mine: &str, theirs: &str) -> Option<String> {
        let split = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        let (base, mine, theirs) = (split(base), split(mine), split(theirs));
        let picks = merge3(&base, &mine, &theirs)?;
        Some(
            picks
                .iter()
                .map(|p| match *p {
                    Pick::Mine(i) => mine[i].clone(),
                    Pick::Theirs(i) => theirs[i].clone(),
                })
                .collect::<Vec<_>>()
                .join(" "),
        )
    }

    #[test]
    fn changes_to_different_blocks_both_land() {
        assert_eq!(run("a b c d", "a B c d", "a b c D").as_deref(), Some("a B c D"));
        assert_eq!(run("a b c", "x a b c", "a b c y").as_deref(), Some("x a b c y"));
        assert_eq!(run("a b c", "a c", "a b c new").as_deref(), Some("a c new"));
        assert_eq!(run("a b c", "a B c", "a b C").as_deref(), Some("a B C"));
        assert_eq!(run("a b", "x a b", "a B").as_deref(), Some("x a B"));
    }

    #[test]
    fn one_change_on_both_sides_lands_once() {
        assert_eq!(run("a b c", "a X c", "a X c").as_deref(), Some("a X c"));
    }

    #[test]
    fn different_changes_to_one_block_conflict() {
        assert_eq!(run("a b c", "a X c", "a Y c"), None);
        assert_eq!(run("a b c", "a c", "a Y c"), None);
        assert_eq!(run("a b", "a x b", "a y b"), None);
    }

    #[test]
    fn nothing_changed_keeps_mine() {
        assert_eq!(run("a b", "a b", "a b").as_deref(), Some("a b"));
        assert_eq!(run("", "", "new").as_deref(), Some("new"));
    }
}
