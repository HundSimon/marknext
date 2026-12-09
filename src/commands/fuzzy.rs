//! Fuzzy matching for quick open and the palette's lists: the query's
//! characters in order anywhere in the candidate, scored so that runs of
//! characters, word starts and matches in the file name rank first.

fn prepare_query(query: &str) -> Vec<char> {
    query.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect()
}

fn score_prepared(query: &[char], candidate: &str, chars: &mut Vec<char>, lower: &mut Vec<char>) -> Option<i64> {
    if query.is_empty() {
        return Some(0);
    }
    chars.clear();
    chars.extend(candidate.chars());
    lower.clear();
    lower.extend(chars.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)));
    // Where the file name starts: matches there count more.
    let name_start = chars.iter().rposition(|&c| c == '/' || c == '\\').map_or(0, |i| i + 1);
    let word_start = |i: usize| {
        i == 0 || {
            let before = chars[i - 1];
            matches!(before, '/' | '\\' | '_' | '-' | '.' | ' ') || (before.is_lowercase() && chars[i].is_uppercase())
        }
    };

    // Each query character takes the first place after the one before,
    // unless a word start or the next character of a run comes later: one
    // pass, no search over every alignment.
    let mut total = 0;
    let mut previous: Option<usize> = None;
    let mut first = 0;
    for (j, &q) in query.iter().enumerate() {
        let from = previous.map_or(0, |p| p + 1);
        let mut places = (from..lower.len()).filter(|&i| lower[i] == q);
        let earliest = places.next()?;
        let good = |i: usize| word_start(i) || (previous.is_some() && i == from);
        let i = if good(earliest) { earliest } else { places.find(|&i| word_start(i)).unwrap_or(earliest) };
        let mut s = 1;
        if previous.is_some_and(|p| i == p + 1) {
            s += 6;
        }
        if word_start(i) {
            s += 10;
        }
        if i >= name_start {
            s += 2;
        }
        if j == 0 {
            first = i;
        }
        total += s;
        previous = Some(i);
    }
    // Among equals: shorter candidates, and matches that start sooner.
    Some(total * 100 - chars.len() as i64 - first.min(50) as i64)
}

/// The score of `candidate` for `query` (higher is better), or `None` when
/// it does not hold the query's characters in order. Case is ignored.
pub fn score(query: &str, candidate: &str) -> Option<i64> {
    let query = prepare_query(query);
    let (mut chars, mut lower) = (Vec::new(), Vec::new());
    score_prepared(&query, candidate, &mut chars, &mut lower)
}

/// The indices of `candidates` that match `query`, best first; ties keep
/// their order.
pub fn rank<'a>(query: &str, candidates: impl IntoIterator<Item = &'a str>) -> Vec<usize> {
    let query = prepare_query(query);
    if query.is_empty() {
        return candidates.into_iter().enumerate().map(|(i, _)| i).collect();
    }
    let (mut chars, mut lower) = (Vec::new(), Vec::new());
    let mut scored: Vec<(i64, usize)> = candidates
        .into_iter()
        .enumerate()
        .filter_map(|(i, c)| score_prepared(&query, c, &mut chars, &mut lower).map(|s| (s, i)))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_characters_in_order_ignoring_case() {
        assert!(score("rdm", "README.md").is_some());
        assert!(score("mdr", "README.md").is_none());
        assert!(score("", "anything").is_some());
        assert!(score("x", "").is_none());
    }

    #[test]
    fn file_names_and_word_starts_rank_first() {
        let files = ["docs/notes/plan.md", "src/planner/x.md", "plan.md", "explanation.md"];
        let ranked = rank("plan", files);
        assert_eq!(files[ranked[0]], "plan.md");
        assert_eq!(files[ranked[1]], "docs/notes/plan.md");
        assert_eq!(files[ranked[2]], "src/planner/x.md");
        let files = ["getting-started.md", "guide/setup.md"];
        assert_eq!(files[rank("gs", files)[0]], "getting-started.md");
    }
}
