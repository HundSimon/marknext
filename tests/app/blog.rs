//! Writing for a blog: the post's fields, the posts list, new posts,
//! links between posts, shortcodes and publishing, on small sites made
//! for each test.

use std::{path::PathBuf, time::Duration};

use nsh_app_marknext::startup;
use nsh_testing::Headless;

use crate::{TempDir, shows, start_headless, until};

/// A site of `files` (`path=text`), opened at `open`.
struct Site {
    app: Headless,
    root: PathBuf,
    _dir: TempDir,
}

impl Site {
    fn new(tag: &str, files: &[(&str, &str)], open: &str) -> Site {
        let dir = TempDir::new(tag);
        let root = dir.path().join("site");
        for (name, text) in files {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let args = startup::Args { file: Some(root.join(open)), help: false, config_dir: None };
        let mut app = start_headless(args, dir.path().join("data"), true);
        app.wait_for("Ready").unwrap();
        Site { app, root, _dir: dir }
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root.join(path)).unwrap_or_default()
    }

    /// Waits for background work (the posts list) until `done` holds.
    fn until(&mut self, done: impl FnMut(&Headless) -> bool) -> bool {
        until(&mut self.app, Duration::from_secs(5), done)
    }

    fn command(&mut self, name: &str) {
        self.app.press_key("ctrl+shift+p").unwrap();
        self.app.settle();
        self.app.type_text("id:palette", name).unwrap();
        self.app.settle();
        self.app.press_key("enter").unwrap();
        self.app.settle();
    }

    fn texts(&self) -> Vec<String> {
        self.app.screen().texts().into_iter().map(str::to_owned).collect()
    }
}

fn hugo(tag: &str) -> Site {
    Site::new(
        tag,
        &[
            ("hugo.toml", "baseURL = 'https://example.org/'\n"),
            ("content/posts/hello.md", "---\ntitle: Hello\ndate: 2026-01-02T10:00:00+08:00\ndraft: true\ntags:\n  - rust\n---\n\nFirst words here.\n"),
            ("content/posts/older.md", "---\ntitle: Older post\ndate: 2025-05-06\ntags: [rust, go]\n---\n\nOld.\n"),
        ],
        "content/posts/hello.md",
    )
}

#[test]
fn a_hugo_post_shows_its_fields_and_words() {
    let mut site = hugo("blog-fields");
    // Collapsed header shows the hero title, Draft pill, short date, inline #tag, and Details toggle.
    assert!(shows(&site.app, "Draft"), "{:?}", site.texts());
    assert!(shows(&site.app, "2026-01-02 10:00"), "{:?}", site.texts());
    assert!(shows(&site.app, "#rust"), "{:?}", site.texts());
    assert!(shows(&site.app, "Details"), "{:?}", site.texts());
    assert_eq!(site.app.screen().count("id:post-details"), Ok(0));
    assert!(shows(&site.app, "3 words · 1 min read"), "{:?}", site.texts());
    // Compact collapsed header stays concise above the document body.
    let header = site.app.screen().layout("id:post-fields").unwrap().expect("post-fields lays out");
    assert!(header.bounds.size.height.0 <= 120.0, "collapsed header too tall: {header:?}");

    // The fields stand in the front matter's place: its text does not show,
    // and there is no panel header over them.
    let texts = site.texts();
    assert!(!texts.iter().any(|t| t.contains("title: Hello")), "{texts:?}");
    for gone in ["Hugo post", "Publish", "Hide fields"] {
        assert!(!shows(&site.app, gone), "{gone}: {texts:?}");
    }

    // Hero title edits directly without opening Details.
    site.app.type_text("id:post-title", " again").unwrap();
    site.app.fast_forward(Duration::from_millis(1100)).unwrap();
    assert!(site.read("content/posts/hello.md").starts_with("---\ntitle: Hello again\n"), "{}", site.read("content/posts/hello.md"));

    // Clicking the inline #tags preview opens Details, where site tag suggestions appear.
    site.app.press("id:post-meta-tags").unwrap();
    site.app.settle();
    assert_eq!(site.app.screen().count("id:post-details"), Ok(1));
    assert!(shows(&site.app, "Less"), "{:?}", site.texts());
    assert!(site.until(|a| a.screen().count("id:tags-go") == Ok(1)), "{:?}", site.texts());

    site.app.press("id:tags-go").unwrap();
    site.app.settle();
    // Adding a tag live-updates the inline #tags strip above.
    assert!(shows(&site.app, "#go"), "{:?}", site.texts());

    // Toggling the Draft pill flips to Published in place without closing Details.
    site.app.press("id:post-draft").unwrap();
    site.app.settle();
    assert!(shows(&site.app, "Published"), "{:?}", site.texts());
    assert_eq!(site.app.screen().count("id:post-details"), Ok(1));

    // Clicking Now updates the date without closing Details.
    site.app.press("id:post-date-now").unwrap();
    site.app.settle();
    assert_eq!(site.app.screen().count("id:post-details"), Ok(1));

    site.app.fast_forward(Duration::from_millis(1100)).unwrap();
    let text = site.read("content/posts/hello.md");
    assert!(text.contains("draft: false\ntags:\n  - rust\n  - go\n---\n\nFirst words here.\n"), "{text}");
}

#[test]
fn tab_puts_in_the_tag_being_typed() {
    let mut site = hugo("blog-tab");
    site.app.press("id:post-details-toggle").unwrap();
    site.app.settle();
    assert!(site.until(|a| a.screen().count("id:tags-go") == Ok(1)), "{:?}", site.texts());
    site.app.type_text("id:post-tags", ", g").unwrap();
    site.app.settle();
    // The one Tab takes is marked with a keycap.
    assert!(shows(&site.app, "Tab"), "{:?}", site.texts());
    site.app.press_key("tab").unwrap();
    site.app.settle();
    assert!(!shows(&site.app, "Tab"), "{:?}", site.texts());
    site.app.fast_forward(Duration::from_millis(1100)).unwrap();
    let text = site.read("content/posts/hello.md");
    assert!(text.contains("tags:\n  - rust\n  - go\n---\n"), "{text}");
    // Typing goes on after the comma Tab left.
    site.app.type_text("id:post-tags", "web").unwrap();
    site.app.fast_forward(Duration::from_millis(1100)).unwrap();
    let text = site.read("content/posts/hello.md");
    assert!(text.contains("tags:\n  - rust\n  - go\n  - web\n---\n"), "{text}");
}

#[test]
fn the_caret_stays_out_of_the_front_matter() {
    let mut site = hugo("blog-caret");
    // The caret starts after it, and Ctrl+Home, Up and Backspace keep it there.
    site.app.type_text("label:Document", "A").unwrap();
    site.app.press_key("ctrl+home").unwrap();
    site.app.press_key("up").unwrap();
    site.app.press_key("backspace").unwrap();
    site.app.type_text("label:Document", "B").unwrap();
    site.app.press_key("ctrl+s").unwrap();
    site.app.settle();
    let text = site.read("content/posts/hello.md");
    assert!(text.ends_with("tags:\n  - rust\n---\n\nBAFirst words here.\n"), "{text}");
    assert!(shows(&site.app, "Draft"), "{:?}", site.texts());
}

#[test]
fn the_front_matter_is_edited_as_text_from_the_palette() {
    let mut site = hugo("blog-text");
    site.app.type_text("label:Document", "").unwrap();
    site.command("Edit Front Matter as Text");
    // Its text shows in place of the fields, the caret on its first key.
    assert!(site.until(|a| a.screen().texts().iter().any(|t| t.contains("title: Hello"))), "{:?}", site.texts());
    assert!(!shows(&site.app, "Details"), "{:?}", site.texts());
    site.app.type_text("label:Document", "slug: s\nsub").unwrap();
    // Leaving it shows the fields again, made from what was typed: a key
    // they have no field of their own for gets a row inside Details.
    site.app.press_key("ctrl+end").unwrap();
    site.app.settle();
    assert!(site.until(|a| shows(a, "Draft")), "{:?}", site.texts());
    site.app.press("id:post-details-toggle").unwrap();
    site.app.settle();
    assert!(shows(&site.app, "subtitle"), "{:?}", site.texts());
    site.app.press_key("ctrl+s").unwrap();
    site.app.settle();
    let text = site.read("content/posts/hello.md");
    assert!(text.starts_with("---\nslug: s\nsubtitle: Hello\ndate: "), "{text}");
}

#[test]
fn a_post_of_front_matter_alone_gets_fields_and_a_line_to_write_on() {
    let mut site = Site::new(
        "blog-bare",
        &[
            ("hugo.toml", "baseURL = 'https://example.org/'\n"),
            ("content/posts/new.md", "+++\ntitle = ''\ndate = 2024-08-20T18:55:03+08:00\ndraft = true\nweight = 10\ntoc = true\n[params]\nlayout = 'wide'\n[[menu.main]]\nname = 'x'\n+++\n"),
        ],
        "content/posts/new.md",
    );
    assert!(site.until(|a| shows(a, "Draft")), "{:?}", site.texts());
    assert!(shows(&site.app, "# Add tags"), "{:?}", site.texts());
    site.app.press("id:post-details-toggle").unwrap();
    site.app.settle();
    // Keys the form has no field of its own for get rows of their own inside Details.
    for row in ["weight", "toc", "params.layout", "More is in the text: Edit Front Matter as Text in the palette shows it", "Edit as text"] {
        assert!(shows(&site.app, row), "{row}: {:?}", site.texts());
    }
    site.app.type_text("id:post-weight", "5").unwrap();
    site.app.press("id:post-toc").unwrap();
    site.app.type_text("label:Document", "Hello").unwrap();
    site.app.press_key("ctrl+s").unwrap();
    site.app.settle();
    let text = site.read("content/posts/new.md");
    assert_eq!(
        text,
        "+++\ntitle = ''\ndate = 2024-08-20T18:55:03+08:00\ndraft = true\nweight = 105\ntoc = false\n[params]\nlayout = 'wide'\n[[menu.main]]\nname = 'x'\n+++\n\nHello\n"
    );
}

#[test]
fn new_posts_are_made_from_the_palette_and_listed() {
    let mut site = hugo("blog-new");
    site.command("New Post");
    site.app.type_text("id:palette", "My Second Post").unwrap();
    site.app.settle();
    site.app.press_key("enter").unwrap();
    site.app.settle();
    let text = site.read("content/posts/my-second-post.md");
    assert!(text.starts_with("---\ntitle: My Second Post\ndate: "), "{text}");
    assert!(text.contains("\ndraft: true\ntags: []\n---\n"), "{text}");
    assert!(site.until(|a| shows(a, "my-second-post.md")), "{:?}", site.texts());

    site.command("Show Posts");
    assert!(site.until(|a| shows(a, "Older post")), "{:?}", site.texts());
    assert!(shows(&site.app, "My Second Post"), "{:?}", site.texts());
}

#[test]
fn the_posts_list_shows_a_new_title_once_it_is_saved() {
    let mut site = hugo("blog-list-title");
    site.command("Show Posts");
    assert!(site.until(|a| a.screen().count("id:posts >> text:Hello") == Ok(1)), "{:?}", site.texts());

    site.app.type_text("id:post-title", " again").unwrap();
    site.app.fast_forward(Duration::from_millis(1100)).unwrap();
    assert!(site.read("content/posts/hello.md").starts_with("---\ntitle: Hello again\n"));
    assert_eq!(site.app.screen().count("id:posts >> text:Hello again"), Ok(1), "{:?}", site.texts());
    assert_eq!(site.app.screen().count("id:posts >> text:Hello"), Ok(0), "{:?}", site.texts());
}

#[test]
fn double_brackets_link_another_post() {
    let mut site = hugo("blog-link");
    site.app.type_text("label:Document", "").unwrap();
    site.app.press_key("ctrl+end").unwrap();
    site.app.type_text("label:Document", " See [[").unwrap();
    assert!(site.until(|a| shows(a, "Older post  ·  2025-05-06")), "{:?}", site.texts());
    site.app.type_text("id:palette", "old").unwrap();
    site.app.settle();
    site.app.press_key("enter").unwrap();
    site.app.settle();
    site.app.press_key("ctrl+s").unwrap();
    site.app.settle();
    let text = site.read("content/posts/hello.md");
    assert!(text.ends_with("First words here. See [Older post]({{< ref \"posts/older.md\" >}})\n"), "{text}");
}

#[test]
fn shortcodes_and_the_summary_divider_go_in() {
    let mut site = hugo("blog-codes");
    site.app.type_text("label:Document", "").unwrap();
    site.app.press_key("ctrl+end").unwrap();
    site.app.press_key("ctrl+alt+m").unwrap();
    site.app.settle();
    site.app.press_key("ctrl+alt+t").unwrap();
    site.app.settle();
    site.app.type_text("id:palette", "youtube").unwrap();
    site.app.settle();
    site.app.press_key("enter").unwrap();
    site.app.settle();
    site.app.type_text("label:Document", "abc123").unwrap();
    site.app.press_key("ctrl+s").unwrap();
    site.app.settle();
    let text = site.read("content/posts/hello.md");
    assert!(text.ends_with("First words here.\n\n<!--more-->\n\n{{< youtube abc123 >}}\n"), "{text}");
}

#[test]
fn publishing_a_jekyll_draft_moves_it_into_the_posts() {
    let mut site = Site::new(
        "blog-publish",
        &[("_config.yml", "title: Blog\n"), ("_posts/2026-01-01-first.md", "---\ntitle: First\n---\n\nHi.\n"), ("_drafts/idea.md", "---\ntitle: An idea\n---\n\nThinking.\n")],
        "_drafts/idea.md",
    );
    assert!(site.until(|a| shows(a, "In the drafts folder")), "{:?}", site.texts());
    site.command("Publish Post");
    assert!(site.until(|a| a.screen().texts().iter().any(|t| t.starts_with("Published An idea"))), "{:?}", site.texts());
    assert!(!site.root.join("_drafts/idea.md").exists());
    let posts: Vec<PathBuf> = std::fs::read_dir(site.root.join("_posts")).unwrap().flatten().map(|e| e.path()).collect();
    let moved = posts.iter().find(|p| p.to_string_lossy().ends_with("-idea.md")).unwrap_or_else(|| panic!("{posts:?}"));
    let text = std::fs::read_to_string(moved).unwrap();
    assert!(text.starts_with("---\ntitle: An idea\ndate: "), "{text}");
    assert!(shows(&site.app, &moved.file_name().unwrap().to_string_lossy()), "{:?}", site.texts());
}

const HEXO_DRAFT: [(&str, &str); 4] = [
    ("_config.yml", "title: Blog\npost_asset_folder: true\n"),
    ("scaffolds/post.md", "---\ntitle: {{ title }}\n---\n"),
    ("source/_drafts/idea.md", "---\ntitle: An idea\n---\n\nThinking.\n"),
    ("source/_drafts/idea/a.png", "draft image"),
];

#[test]
fn publishing_a_hexo_draft_takes_its_images_along() {
    let mut site = Site::new("blog-publish-hexo", &HEXO_DRAFT, "source/_drafts/idea.md");
    site.command("Publish Post");
    assert!(site.until(|a| a.screen().texts().iter().any(|t| t.starts_with("Published An idea"))), "{:?}", site.texts());
    assert!(site.root.join("source/_posts/idea.md").is_file());
    assert_eq!(site.read("source/_posts/idea/a.png"), "draft image");
    assert!(!site.root.join("source/_drafts/idea").exists());
}

/// A post whose images cannot go with it stays a draft, and says so.
#[test]
fn a_hexo_draft_whose_images_cannot_move_is_not_published() {
    let files = [&HEXO_DRAFT[..], &[("source/_posts/idea/a.png", "another image")]].concat();
    let mut site = Site::new("blog-publish-blocked", &files, "source/_drafts/idea.md");
    site.command("Publish Post");
    assert!(site.until(|a| a.screen().texts().iter().any(|t| t.starts_with("Not moved: the image folder"))), "{:?}", site.texts());
    assert!(!site.texts().iter().any(|t| t.starts_with("Published An idea")), "{:?}", site.texts());
    assert!(site.root.join("source/_drafts/idea.md").is_file());
    assert!(!site.root.join("source/_posts/idea.md").exists());
    assert_eq!(site.read("source/_drafts/idea/a.png"), "draft image");
    assert_eq!(site.read("source/_posts/idea/a.png"), "another image");
}

/// Commands that show a dialog work from the palette too, which closes as
/// they start.
#[test]
fn open_file_and_open_folder_work_from_the_palette() {
    let mut site = Site::new("open-folder", &[("a/one.md", "# One\n"), ("b/two.md", "# Two\n"), ("b/three.md", "# Three\n")], "a/one.md");
    let b = site.root.join("b");
    site.app.on_pick_paths(vec![b.join("two.md")]).unwrap();
    site.command("Open File");
    assert!(site.until(|a| shows(a, "Two")), "{:?}", site.texts());
    site.app.on_pick_paths(vec![b]).unwrap();
    site.command("Open Folder");
    assert!(site.until(|a| shows(a, "three.md")), "{:?}", site.texts());
    assert!(site.texts().iter().any(|t| t.starts_with("Opened folder")), "{:?}", site.texts());
}

#[test]
fn a_document_in_no_blog_has_no_blog_fields() {
    let site = Site::new("blog-none", &[("notes/plain.md", "# Plain\n\nJust notes.\n")], "notes/plain.md");
    assert!(!shows(&site.app, "Edit fields") && !shows(&site.app, "Hide fields"), "{:?}", site.texts());
    assert!(shows(&site.app, "3 words · 1 min read"), "{:?}", site.texts());
}

#[test]
fn opening_another_post_reloads_front_matter_fields() {
    let mut site = Site::new(
        "blog-switch",
        &[
            ("hugo.toml", "baseURL = 'https://example.org/'\n"),
            (
                "content/posts/first.md",
                "---\ntitle: First Title\ndate: 2026-01-02\ndraft: true\nslug: first-slug\ntags: [rust]\ncategories: [dev]\ndescription: First desc\n---\n\nFirst body.\n",
            ),
            (
                "content/posts/second.md",
                "---\ntitle: Second Title\ndate: 2025-05-06\ndraft: false\nslug: second-slug\ntags: [go]\ncategories: [ops]\ndescription: Second desc\n---\n\nSecond body.\n",
            ),
        ],
        "content/posts/first.md",
    );
    assert!(shows(&site.app, "Draft"), "{:?}", site.texts());
    site.app.press("id:post-details-toggle").unwrap();
    site.app.settle();
    assert_eq!(site.app.screen().count("id:post-details"), Ok(1));

    let second = site.root.join("content/posts/second.md");
    site.app.on_pick_paths(vec![second]).unwrap();
    site.command("Open File");
    assert!(site.until(|a| shows(a, "second.md")), "{:?}", site.texts());
    // Opening another post resets Details back to collapsed and reloads its status.
    assert_eq!(site.app.screen().count("id:post-details"), Ok(0));
    assert!(shows(&site.app, "Published"), "expected Published in strip: {:?}", site.texts());
    assert!(shows(&site.app, "#go"), "expected #go in strip: {:?}", site.texts());

    site.app.press("id:post-details-toggle").unwrap();
    site.app.settle();

    // Appending to each field verifies the inputs loaded second.md's values
    // rather than retaining first.md's stale Input state.
    site.app.type_text("id:post-title", "!").unwrap();
    site.app.type_text("id:post-slug", "-2").unwrap();
    site.app.type_text("id:post-tags", ", zig").unwrap();
    site.app.type_text("id:post-categories", ", web").unwrap();
    site.app.type_text("id:post-description", "!").unwrap();
    site.app.fast_forward(Duration::from_millis(1100)).unwrap();

    let text = site.read("content/posts/second.md");
    assert!(text.contains("title: Second Title!\n"), "stale title: {text}");
    assert!(text.contains("date: 2025-05-06\n"), "stale date: {text}");
    assert!(text.contains("slug: second-slug-2\n"), "stale slug: {text}");
    assert!(text.contains("tags: [go, zig]\n"), "stale tags: {text}");
    assert!(text.contains("categories: [ops, web]\n"), "stale categories: {text}");
    assert!(text.contains("description: Second desc!\n"), "stale description: {text}");
}

#[test]
fn edit_as_text_button_in_details_enters_raw_front_matter() {
    let mut site = hugo("blog-edit-raw-btn");
    site.app.press("id:post-meta-date").unwrap();
    site.app.settle();
    assert_eq!(site.app.screen().count("id:post-details"), Ok(1));
    site.app.press("id:post-edit-raw").unwrap();
    assert!(site.until(|a| a.screen().texts().iter().any(|t| t.contains("title: Hello"))), "{:?}", site.texts());
}
