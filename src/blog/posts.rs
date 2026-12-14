//! A site's posts with what their front matter says: for the posts list,
//! links between posts and tag suggestions.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use super::{
    Site,
    frontmatter::{FrontMatter, Format},
    time,
};
use crate::matching::{Closeness, Query, is_japanese};

/// The most posts listed.
const LIMIT: usize = 5000;

/// One post.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Post {
    pub path: PathBuf,
    pub title: String,
    /// `2026-12-09`, or empty when it has none.
    pub date: String,
    /// The moment of its date, time included, in milliseconds after the
    /// epoch: what the list is sorted by.
    pub moment: Option<i64>,
    pub draft: bool,
    pub tags: Vec<String>,
    pub categories: Vec<String>,
}

/// The front matter at the top of `text` and the text after it.
pub fn split_front_matter(text: &str) -> Option<(FrontMatter, &str)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let fence = if text.starts_with("---") {
        Format::Yaml.fence()
    } else if text.starts_with("+++") {
        Format::Toml.fence()
    } else {
        return None;
    };
    let first_end = text.find('\n')?;
    if text[..first_end].trim_end() != fence {
        return None;
    }
    let mut at = first_end + 1;
    while at <= text.len() {
        let end = text[at..].find('\n').map_or(text.len(), |e| at + e);
        let line = text[at..end].trim_end();
        if line == fence || (fence == "---" && line == "...") {
            let fm = FrontMatter::parse(&text[..end].replace("\r\n", "\n"))?;
            let rest = if end < text.len() { &text[end + 1..] } else { "" };
            return Some((fm, rest));
        }
        if end == text.len() {
            break;
        }
        at = end + 1;
    }
    None
}

fn is_post_file(path: &Path) -> bool {
    let markdown = path.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "md" | "markdown" | "mdx"));
    // A section's list page is not a post.
    markdown && path.file_stem().is_none_or(|s| s != "_index")
}

fn walk(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if depth > 8 || found.len() >= LIMIT {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') || name == "node_modules" {
            continue;
        }
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            walk(&path, depth + 1, found);
        } else if is_post_file(&path) {
            found.push(path);
        }
    }
}

/// What `path`'s text says about the post.
pub fn read(site: &Site, path: &Path, text: &str) -> Post {
    let fm = split_front_matter(text).map(|(fm, _)| fm);
    let keys = site.keys(fm.as_ref());
    let get = |key: &str| fm.as_ref().and_then(|f| f.get(key));
    let stem = if super::is_bundle(path) { path.parent().and_then(Path::file_name) } else { path.file_stem() };
    let stem = stem.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let title = get(keys.title).map(|t| t.text()).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| stem.clone());
    // Jekyll and Docusaurus date a post by its name.
    let dated = get(keys.date).map(|d| d.text()).filter(|d| time::style_of(d).is_some()).unwrap_or(stem);
    Post {
        draft: site.is_draft(path, fm.as_ref()),
        tags: get(keys.tags).map(|t| t.list()).unwrap_or_default(),
        categories: keys.categories.and_then(get).map(|c| c.list()).unwrap_or_default(),
        path: path.to_path_buf(),
        title,
        date: time::day_of(&dated),
        moment: time::moment_of(&dated),
    }
}

/// The site's posts, the newest first. Hugo and Zola list everything in
/// their content folder; the others their posts and drafts folders.
pub fn scan(site: &Site) -> Vec<Post> {
    let mut files = Vec::new();
    let top = match site.kind {
        super::Kind::Hugo | super::Kind::Zola => &site.content,
        _ => &site.posts,
    };
    walk(top, 0, &mut files);
    if let Some(drafts) = &site.drafts {
        walk(drafts, 0, &mut files);
    }
    files.sort();
    files.dedup();
    let mut posts: Vec<Post> = files
        .iter()
        .filter_map(|path| {
            let text = fs::read_to_string(path).ok()?;
            Some(read(site, path, &text))
        })
        .collect();
    sort(&mut posts);
    posts
}

/// The newest first; a day's posts by their time, then by title.
fn sort(posts: &mut [Post]) {
    posts.sort_by(|a, b| b.moment.cmp(&a.moment).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())));
}

/// `posts` with `post` in place of the listed post of its path, in order
/// again; `None` when that post is not listed or says the same.
pub fn replaced(posts: &[Post], post: Post) -> Option<Vec<Post>> {
    let at = posts.iter().position(|p| p.path == post.path)?;
    if posts[at] == post {
        return None;
    }
    let mut posts = posts.to_vec();
    posts[at] = post;
    sort(&mut posts);
    Some(posts)
}

/// Every tag the posts use, the most used first.
pub fn tags(posts: &[Post]) -> Vec<(String, usize)> {
    counted(posts.iter().flat_map(|p| &p.tags))
}

/// Every category the posts use, the most used first.
pub fn categories(posts: &[Post]) -> Vec<(String, usize)> {
    counted(posts.iter().flat_map(|p| &p.categories))
}

/// Each of `terms` with how often it comes, the most first.
fn counted<'a>(terms: impl Iterator<Item = &'a String>) -> Vec<(String, usize)> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for term in terms {
        *counts.entry(term.as_str()).or_default() += 1;
    }
    let mut list: Vec<(String, usize)> = counts.into_iter().map(|(t, n)| (t.to_owned(), n)).collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    list
}

/// A list field's text (terms with commas between) split for completion:
/// the text before the last term, and that term.
fn split_last(typed: &str) -> (&str, &str) {
    let start = typed.rfind(',').map_or(0, |at| at + 1);
    let lead = typed[start..].len() - typed[start..].trim_start().len();
    let (before, last) = typed.split_at(start + lead);
    (before, last.trim_end())
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The term being typed at the end of `typed`: empty after a comma, or
/// when the last term is one of `known` already.
pub fn partial<'a>(known: &[(String, usize)], typed: &'a str) -> &'a str {
    let (_, last) = split_last(typed);
    if known.iter().any(|(t, _)| same(t, last)) { "" } else { last }
}

/// The terms of `known` (the most used first) to offer while `typed` is
/// written: those it lacks, narrowed to the ones holding the term being
/// typed, those starting with it first, then those typed that way on a
/// keyboard (`zhongwen` or `zw` for 中文). While a term is being typed, the
/// first is what Tab puts in its place.
pub fn suggest(known: &[(String, usize)], typed: &str) -> Vec<(String, usize)> {
    let partial = partial(known, typed).to_lowercase();
    let query = Query::new(&partial);
    let japanese = known.iter().any(|(t, _)| is_japanese(t));
    // No close spellings: Tab would put a known term in place of a new one.
    let holds = |term: &str| partial.is_empty() || query.rate(&term.chars().collect::<Vec<_>>(), Closeness::Initials, japanese).is_some();
    let done: Vec<&str> = typed.split(',').map(str::trim).filter(|t| !t.is_empty()).collect();
    let mut found: Vec<(String, usize)> = known
        .iter()
        .filter(|(t, _)| !done.iter().any(|d| same(d, t)) && holds(t))
        .cloned()
        .collect();
    // Stable: the most used first among those starting with it, then the rest.
    found.sort_by_key(|(t, _)| {
        let term = t.to_lowercase();
        (!term.starts_with(&partial), !term.contains(&partial))
    });
    found
}

/// `typed` with `term` in place of the term being typed (after the others
/// when none is), and a comma to go on: what Tab or a press on a
/// suggestion makes of the field.
pub fn complete(known: &[(String, usize)], typed: &str, term: &str) -> String {
    let head = if partial(known, typed).is_empty() {
        let kept = typed.trim_end();
        match kept {
            "" => String::new(),
            k if k.ends_with(',') => format!("{k} "),
            k => format!("{k}, "),
        }
    } else {
        let (before, _) = split_last(typed);
        if before.is_empty() || before.ends_with(' ') { before.to_owned() } else { format!("{before} ") }
    };
    format!("{head}{term}, ")
}

/// The posts `filter` asks for, in their order: words in the title, `#tag`
/// for a tag, `draft` for drafts. Words are found as typed or by how the
/// title is typed on a keyboard, and with a slip in them when no post
/// matches otherwise.
pub fn narrowed<'a>(posts: &'a [Post], filter: &str) -> Vec<&'a Post> {
    let terms: Vec<(String, Query)> = filter
        .split_whitespace()
        .map(|term| {
            let term = term.to_lowercase();
            let query = Query::new(term.strip_prefix('#').unwrap_or(&term));
            (term, query)
        })
        .collect();
    let japanese = !terms.is_empty() && posts.iter().any(|p| is_japanese(&p.title));
    let within = |limit: Closeness| -> Vec<&Post> {
        let holds = |text: &str, query: &Query| query.rate(&text.chars().collect::<Vec<_>>(), limit, japanese).is_some();
        let asked = |post: &Post| {
            terms.iter().all(|(term, query)| {
                if term.starts_with('#') {
                    query.is_empty() || post.tags.iter().chain(&post.categories).any(|t| holds(t, query))
                } else {
                    (post.draft && matches!(term.as_str(), "draft" | "drafts")) || post.date.contains(term) || holds(&post.title, query)
                }
            })
        };
        posts.iter().filter(|p| asked(p)).collect()
    };
    let found = within(Closeness::Initials);
    if found.is_empty() { within(Closeness::Near) } else { found }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blog::Kind;

    #[test]
    fn posts_are_read_and_listed_newest_first() {
        let dir = std::env::temp_dir().join(format!("marknext-posts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let write = |name: &str, text: &str| {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write("_posts/2026-01-02-first.md", "---\ntitle: First\ntags: [rust, go]\n---\n\nx");
        write("_posts/2026-03-04-second.md", "---\ntitle: Second\ndate: 2026-03-04 10:00:00 +0800\ntags:\n  - rust\n---\n");
        write("_drafts/idea.md", "no front matter");
        let site = Site::at(Kind::Jekyll, &dir);
        let posts = scan(&site);
        let titles: Vec<&str> = posts.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(titles, ["Second", "First", "idea"]);
        assert_eq!(posts[1].date, "2026-01-02");
        assert!(posts[2].draft && !posts[0].draft);
        assert_eq!(tags(&posts), vec![("rust".to_owned(), 2), ("go".to_owned(), 1)]);
        let narrow = |filter: &str| narrowed(&posts, filter).into_iter().map(|p| p.title.as_str()).collect::<Vec<_>>();
        assert_eq!(narrow(""), titles);
        assert_eq!(narrow("#go fir"), ["First"]);
        assert_eq!(narrow("#go"), ["First"]);
        assert_eq!(narrow("draft"), ["idea"]);
        assert_eq!(narrow("2026-03"), ["Second"]);
        assert_eq!(narrow("secnod"), ["Second"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_changed_post_takes_its_place_in_the_list() {
        let post = |path: &str, title: &str, moment: i64| Post { path: path.into(), title: title.into(), moment: Some(moment), ..Post::default() };
        let list = [post("a.md", "A", 2), post("b.md", "B", 1)];
        assert_eq!(replaced(&list, post("a.md", "A", 2)), None);
        assert_eq!(replaced(&list, post("c.md", "C", 3)), None);
        let titles = |l: Vec<Post>| l.into_iter().map(|p| p.title).collect::<Vec<_>>();
        assert_eq!(replaced(&list, post("a.md", "A2", 2)).map(titles), Some(vec!["A2".to_owned(), "B".to_owned()]));
        assert_eq!(replaced(&list, post("b.md", "B", 5)).map(titles), Some(vec!["B".to_owned(), "A".to_owned()]));
    }

    #[test]
    fn posts_of_one_day_are_listed_by_their_time() {
        let dir = std::env::temp_dir().join(format!("marknext-posts-time-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let posts = dir.join("content/posts");
        fs::create_dir_all(&posts).unwrap();
        // Named so that neither the titles nor the files are in the order wanted.
        for (name, date) in [
            ("a-morning", "2026-03-04T08:00:00+08:00"),
            ("b-evening", "2026-03-04T21:00:00+08:00"),
            ("c-noon", "2026-03-04T12:00:00+08:00"),
            ("d-day-before", "2026-03-03T23:00:00+08:00"),
        ] {
            fs::write(posts.join(format!("{name}.md")), format!("+++\ntitle = \"{name}\"\ndate = {date}\n+++\n")).unwrap();
        }
        let listed = scan(&Site::at(Kind::Hugo, &dir));
        let titles: Vec<&str> = listed.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(titles, ["b-evening", "c-noon", "a-morning", "d-day-before"]);
        assert_eq!(listed[0].date, "2026-03-04");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn posts_and_tags_are_found_by_how_they_are_typed() {
        let post = |title: &str, tag: &str| Post { title: title.to_owned(), tags: vec![tag.to_owned()], ..Post::default() };
        let posts = [post("北京旅行", "旅行"), post("Rust 笔记", "技术"), post("Trip notes", "travel")];
        let narrow = |filter: &str| narrowed(&posts, filter).into_iter().map(|p| p.title.as_str()).collect::<Vec<_>>();
        assert_eq!(narrow("beijing"), ["北京旅行"]);
        assert_eq!(narrow("rust bj"), ["Rust 笔记"]);
        assert_eq!(narrow("#jishu"), ["Rust 笔记"]);
        assert_eq!(narrow("lvxing"), ["北京旅行"]);
        let known = [("技术", 3), ("中文", 2), ("jsx", 1)].map(|(t, n)| (t.to_owned(), n));
        let offered = |typed: &str| suggest(&known, typed).into_iter().map(|(t, _)| t).collect::<Vec<_>>();
        assert_eq!(offered("zhongw"), ["中文"]);
        assert_eq!(offered("js"), ["jsx", "技术"]);
        assert_eq!(complete(&known, "jsx, zw", "中文"), "jsx, 中文, ");
    }

    #[test]
    fn front_matter_is_split_from_the_text() {
        let (fm, rest) = split_front_matter("+++\ntitle = \"a\"\n+++\nbody\n").unwrap();
        assert_eq!(fm.get("title").unwrap().text(), "a");
        assert_eq!(rest, "body\n");
        assert!(split_front_matter("---\nunclosed\n").is_none());
        assert!(split_front_matter("# no").is_none());
    }

    #[test]
    fn list_fields_complete_the_term_being_typed() {
        let known: Vec<(String, usize)> = [("rust", 3), ("go", 2), ("Golang", 1), ("中文", 1)].map(|(t, n)| (t.to_owned(), n)).to_vec();
        let names = |list: Vec<(String, usize)>| list.into_iter().map(|(t, _)| t).collect::<Vec<_>>();
        // Starting with the term first, then holding it; none it has.
        assert_eq!(names(suggest(&known, "rust, g")), ["go", "Golang"]);
        assert_eq!(names(suggest(&known, "rust, LAN")), ["Golang"]);
        assert_eq!(complete(&known, "rust, g", "go"), "rust, go, ");
        assert_eq!(complete(&known, "rust,g", "go"), "rust, go, ");
        assert_eq!(complete(&known, "g", "go"), "go, ");
        assert_eq!(complete(&known, "中", "中文"), "中文, ");
        // A known term is done: nothing is being typed, and a pick goes after it.
        assert_eq!(partial(&known, "rust"), "");
        assert_eq!(names(suggest(&known, "rust")), ["go", "Golang", "中文"]);
        assert_eq!(complete(&known, "rust", "go"), "rust, go, ");
        assert_eq!(complete(&known, "rust, ", "go"), "rust, go, ");
        assert_eq!(complete(&known, "", "go"), "go, ");
        assert_eq!(partial(&known, "rust, "), "");
        assert!(suggest(&known, "zz").is_empty());
        assert_eq!(names(categories(&[])), Vec::<String>::new());
    }
}
