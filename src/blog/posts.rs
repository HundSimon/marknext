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

/// The most posts listed.
const LIMIT: usize = 5000;

/// One post.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Post {
    pub path: PathBuf,
    pub title: String,
    /// `2026-12-09`, or empty when it has none.
    pub date: String,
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
    let mut date = get(keys.date).map(|d| time::day_of(&d.text())).unwrap_or_default();
    if date.is_empty() {
        // Jekyll and Docusaurus date a post by its name.
        date = time::day_of(&stem);
    }
    Post {
        draft: site.is_draft(path, fm.as_ref()),
        tags: get(keys.tags).map(|t| t.list()).unwrap_or_default(),
        categories: keys.categories.and_then(get).map(|c| c.list()).unwrap_or_default(),
        path: path.to_path_buf(),
        title,
        date,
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
    posts.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())));
    posts
}

/// Every tag the posts use, the most used first.
pub fn tags(posts: &[Post]) -> Vec<(String, usize)> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for post in posts {
        for tag in &post.tags {
            *counts.entry(tag.as_str()).or_default() += 1;
        }
    }
    let mut list: Vec<(String, usize)> = counts.into_iter().map(|(t, n)| (t.to_owned(), n)).collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    list
}

/// Whether `post` is one `filter` asks for: words in its title, `#tag`
/// for a tag, `draft` for drafts.
pub fn matches(post: &Post, filter: &str) -> bool {
    filter.split_whitespace().all(|term| {
        let term = term.to_lowercase();
        if let Some(tag) = term.strip_prefix('#') {
            post.tags.iter().chain(&post.categories).any(|t| t.to_lowercase().contains(tag))
        } else if term == "draft" || term == "drafts" {
            post.draft || post.title.to_lowercase().contains(&term)
        } else {
            post.title.to_lowercase().contains(&term) || post.date.contains(&term)
        }
    })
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
        assert!(matches(&posts[1], "#go fir"));
        assert!(!matches(&posts[0], "#go"));
        assert!(matches(&posts[2], "draft"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn front_matter_is_split_from_the_text() {
        let (fm, rest) = split_front_matter("+++\ntitle = \"a\"\n+++\nbody\n").unwrap();
        assert_eq!(fm.get("title").unwrap().text(), "a");
        assert_eq!(rest, "body\n");
        assert!(split_front_matter("---\nunclosed\n").is_none());
        assert!(split_front_matter("# no").is_none());
    }
}
