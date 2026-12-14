//! Writing for a blog: the front matter as fields at the top of the page
//! (in its raw block's place, [`crate::doc::front`]), the posts list in the
//! sidebar, and the commands that make, link and publish posts. All of it
//! follows the site the document is in ([`crate::blog`]); a document in no
//! site with front matter still gets the fields.

use std::{
    cell::Cell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use nsh_base::{CommandItem, TreeApi, TreeEntry, TreeItem, button, input, rich_editor::view::NodeViewCx, theme, tree};
#[cfg(target_arch = "wasm32")]
use crate::platform::blocking;
use nsh_core::{
    color::{Hsla, rgba},
    element::{AdaptiveColor, KeyOptions, KeyScope},
    keymap::{OverFocused, When},
    prelude::*,
};

use super::{
    Ctx, PaletteMode, Sidebar,
    files::file_entries,
    menus::{Entry, RowMenus},
};
use crate::{
    doc::Document,
    agent::profiles::Profile,
    blog::{
        self, Keys, Site,
        frontmatter::{self, Field, Format, FrontMatter},
        posts::{self, Post},
        time,
    },
    doc::front,
    ui,
};

/// Each generator the blog features know, for messages.
const KNOWN: &str = "Hugo, Hexo, Jekyll, Zola, Astro, Eleventy or Docusaurus";

/// `"a, b ,c"` as `["a", "b", "c"]`.
fn terms(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned).collect()
}

impl Ctx {
    /// The site of the document, else of the open folder (cached when the
    /// workspace changes, never probing the filesystem per keystroke).
    pub(super) fn blog_site(&self) -> Option<Site> {
        self.document.site().or_else(|| self.workspace_site.borrow().clone())
    }

    /// Re-mounts the front matter fields only when the front matter node
    /// changed other than through them. Pointer-equal nodes skip reading text.
    pub(super) fn sync_front_matter(&self) {
        let node = self.document.front_matter_node();
        let same_node = match (&*self.fm_node.borrow(), &node) {
            (None, None) => true,
            (Some(a), Some(b)) => a.ptr_eq(b),
            _ => false,
        };
        if same_node {
            return;
        }
        *self.fm_node.borrow_mut() = node.clone();
        *self.fm_seen.borrow_mut() = node.map(|n| n.text_content()).unwrap_or_default();
        self.fm_mount.update(|n| *n += 1);
    }

    /// Brings the blog state in line with the document: its site and
    /// posts, the fields (made again when the front matter changed other
    /// than through them), and the word count.
    pub(super) fn update_blog(&self) {
        let site = self.blog_site();
        if site != self.site.get_untracked() {
            self.site.set(site);
            self.scan_posts();
        }
        self.sync_front_matter();
        self.update_listed_post();
        self.count_words();
    }

    /// Shows the open post in the posts list as it is saved: its title,
    /// date, tags and draft mark. Unsaved edits wait for the save.
    fn update_listed_post(&self) {
        if self.document.is_dirty() {
            return;
        }
        let Some(site) = self.site.get_untracked() else { return };
        let Some(path) = self.document.path().and_then(|p| std::path::absolute(p).ok()) else { return };
        let text = self.document.front_matter().map(|fm| fm.text() + "\n").unwrap_or_default();
        let post = posts::read(&site, &path, &text);
        if let Some(list) = self.posts.with_untracked(|list| posts::replaced(list, post)) {
            self.posts.set(list);
        }
    }

    pub(super) fn count_words(&self) {
        let (words, minutes) = self.document.word_stats();
        let shown = match (words, minutes) {
            (0, _) => String::new(),
            (1, _) => "1 word".to_owned(),
            (w, m) => format!("{w} words · {m} min read"),
        };
        if shown != self.words.get_untracked() {
            self.words.set(shown);
        }
    }

    /// Reads the site's posts again, off the UI thread.
    pub(super) fn scan_posts(&self) {
        let Some(site) = self.site.get_untracked() else {
            self.posts.set(Vec::new());
            return;
        };
        let (posts, current) = (self.posts, self.site);
        spawn(async move {
            let found = blocking({
                let site = site.clone();
                move || posts::scan(&site)
            })
            .await;
            if let Ok(found) = found
                && current.get_untracked().as_ref() == Some(&site)
                && found != posts.get_untracked()
            {
                posts.set(found);
            }
        });
    }

    /// The keys the document's front matter uses.
    fn keys(&self) -> Keys {
        let fm = self.document.front_matter();
        match self.site.get_untracked() {
            Some(site) => site.keys(fm.as_ref()),
            None => Keys::plain(),
        }
    }

    /// Sets `key` of the front matter (made when there is none), or takes
    /// it out with `None`, as one undoable edit.
    pub(super) fn set_field(&self, key: &str, value: Option<Field>) {
        if self.source_mode.get_untracked() {
            return;
        }
        let format = self.site.get_untracked().map_or(Format::Yaml, |s| s.format());
        let mut fm = self.document.front_matter().unwrap_or_else(|| FrontMatter::empty(format));
        fm.set(key, value.as_ref());
        // The fields already show it: no need to make them again.
        *self.fm_seen.borrow_mut() = fm.text();
        match self.document.set_front_matter(&fm) {
            Ok(()) => {
                *self.fm_node.borrow_mut() = self.document.front_matter_node();
                self.edited();
            }
            Err(e) => self.say(e),
        }
    }

    /// The site, for commands that need one; says when there is none.
    fn with_site(&self) -> Option<Site> {
        let site = self.blog_site().or_else(|| self.document.find_site());
        if site.is_none() {
            self.say(format!("No blog here: open a file or folder of a {KNOWN} site"));
        }
        site
    }

    pub(super) fn new_post_palette(&self) {
        if self.with_site().is_some() {
            self.open_palette(PaletteMode::NewPost);
        }
    }

    pub(super) fn link_post_palette(&self) {
        if self.source_mode.get_untracked() {
            self.say("Linking works in the rich text view (Toggle Source Mode)");
            return;
        }
        if self.with_site().is_some() {
            self.scan_posts();
            self.open_palette(PaletteMode::LinkPost);
        }
    }

    pub(super) fn shortcode_palette(&self) {
        if self.source_mode.get_untracked() {
            self.say("Shortcodes go in from the rich text view (Toggle Source Mode)");
            return;
        }
        let Some(site) = self.with_site() else { return };
        let codes = site.shortcodes();
        if codes.is_empty() {
            self.say(format!("{} has no shortcodes of its own, and the site defines none", site.kind.name()));
            return;
        }
        *self.shortcodes.borrow_mut() = codes;
        self.open_palette(PaletteMode::Shortcodes);
    }

    /// Makes a post called `title` and opens it.
    pub(super) fn new_post(&self, title: &str, bundle: bool) {
        let Some(site) = self.with_site() else { return };
        if !self.leave_document() {
            return;
        }
        let beside = self.document.path().and_then(|p| std::path::absolute(p).ok());
        let (path, text) = site.new_post(title, beside.as_deref(), bundle, &time::now());
        let made = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| crate::doc::disk::write_atomic(&path, text.as_bytes()));
        if let Err(e) = made {
            self.say(format!("{}: {e}", path.display()));
            return;
        }
        self.open_path(path.clone());
        self.document.start_writing();
        self.index_files();
        self.scan_posts();
        let shown = path.strip_prefix(&site.root).map(crate::platform::slashed).unwrap_or_else(|_| path.display().to_string());
        let draft = if site.kind.draft_folder() { "in the drafts folder" } else { "as a draft" };
        self.say(format!("Made {shown} {draft}: Publish Post when it is ready"));
        self.focus_document();
    }

    /// Links the post `index` of the list at the caret.
    pub(super) fn link_post(&self, index: usize) {
        let (Some(site), Some(post)) = (self.blog_site(), self.posts.get_untracked().get(index).cloned()) else { return };
        let from = self.document.path().and_then(|p| std::path::absolute(p).ok()).unwrap_or_else(|| site.posts.join("untitled.md"));
        let link = site.link(&from, &post.path, &post.title);
        self.focus_document();
        match self.document.insert_inline(&link) {
            Ok(()) => {
                self.edited();
                self.say(format!("Linked {}", post.title));
            }
            Err(e) => self.say(e),
        }
    }

    pub(super) fn insert_shortcode(&self, index: usize) {
        let Some(code) = self.shortcodes.borrow().get(index).cloned() else { return };
        self.focus_document();
        match self.document.insert_tag(&code.snippet) {
            Ok(()) => {
                self.edited();
                self.say(format!("Put in {}", code.name));
            }
            Err(e) => self.say(e),
        }
    }

    pub(super) fn insert_summary(&self) {
        if self.source_mode.get_untracked() {
            self.say("The divider goes in from the rich text view (Toggle Source Mode)");
            return;
        }
        let path = self.document.path().unwrap_or_default();
        let marker = match self.blog_site() {
            Some(site) => match site.summary_marker(&path) {
                Some(marker) => marker,
                None => {
                    self.say(format!("{} has no summary divider: it takes the description or the first paragraph", site.kind.name()));
                    return;
                }
            },
            None => "<!--more-->".to_owned(),
        };
        match self.document.insert_summary(&marker) {
            Ok(()) => {
                self.edited();
                let note = match self.blog_site() {
                    Some(site) if site.kind == blog::Kind::Jekyll && site.excerpt.is_none() => {
                        " (Jekyll uses it once _config.yml sets excerpt_separator: <!--more-->)"
                    }
                    _ => "",
                };
                self.say(format!("The summary ends at {marker}{note}"));
            }
            Err(e) => self.say(e),
        }
        self.focus_document();
    }

    /// Makes the post public: no longer a draft (moved out of the drafts
    /// folder where drafts are a folder), dated now, then the site's
    /// publish command, if it has one, in the agent panel.
    pub(super) fn publish(&self) {
        self.sync_source();
        let Some(site) = self.with_site() else { return };
        let Some(path) = self.document.path().and_then(|p| std::path::absolute(p).ok()) else {
            self.say("Save the post first");
            return;
        };
        let now = time::now();
        let mut fm = self.document.front_matter().unwrap_or_else(|| FrontMatter::empty(site.format()));
        let keys = site.keys(Some(&fm));
        if let Some(draft) = keys.draft
            && fm.get(draft).is_some()
        {
            fm.set(draft, Some(&Field::Bool(false)));
        }
        if fm.get("published").is_some_and(|v| matches!(v, Field::Bool(false))) {
            fm.set("published", None);
        }
        let style = fm.get(keys.date).and_then(|d| time::style_of(&d.text())).unwrap_or(site.kind.date_style());
        fm.set(keys.date, Some(&Field::Date(time::format(&now, style))));
        if let Err(e) = self.document.set_front_matter(&fm) {
            self.say(e);
            return;
        }
        if let Err(e) = self.document.save() {
            self.say(e);
            return;
        }
        let title = keys_title(&fm, &keys, &path);
        let mut published = path.clone();
        if let Some(target) = site.published_path(&path, &now) {
            if target.exists() {
                self.say(format!("Not moved: {} is already there", target.display()));
                self.refresh();
                return;
            }
            if let Err(e) = site.move_post(&path, &target) {
                self.say(format!("Not moved: {e}"));
                self.refresh();
                return;
            }
            self.open_path(target.clone());
            self.index_files();
            published = target;
        }
        self.scan_posts();
        self.refresh();
        let shown = published.strip_prefix(&site.root).map(crate::platform::slashed).unwrap_or_else(|_| published.display().to_string());
        if self.publish_command.is_empty() {
            self.say(format!("Published {title} ({shown}). To deploy too, set \"blog\": {{ \"publish\": [...] }} in settings.json"));
            return;
        }
        let command: Vec<String> = self
            .publish_command
            .iter()
            .map(|part| part.replace("{title}", &title).replace("{file}", &shown).replace("{path}", &published.display().to_string()))
            .collect();
        let profile = Profile { name: "Publish".into(), command, reference: String::new(), choice: Default::default() };
        self.panel.open_in(&profile, &site.root);
        self.panel_shown.set(true);
        self.say(format!("Published {title}; running the publish command in the agent panel"));
    }

    fn focus_posts(&self) {
        if let Some(api) = self.posts_ref.api::<TreeApi>() {
            api.focus();
        }
    }

    /// Makes the post at `path` a draft, or no longer one, by its front
    /// matter: the open document's as an edit that can be undone.
    fn mark_draft(&self, path: &Path, draft: bool) {
        let Some(site) = self.blog_site() else { return };
        let open = self.is_open(path);
        if open {
            self.sync_source();
        }
        let document = if open { Ok(self.document.clone()) } else { Document::open(path.to_path_buf()) };
        let marked = document.and_then(|document| {
            let mut fm = document.front_matter().unwrap_or_else(|| FrontMatter::empty(site.format()));
            let Some(key) = site.keys(Some(&fm)).draft else { return Ok(()) };
            if draft || fm.get(key).is_some() {
                fm.set(key, Some(&Field::Bool(draft)));
            }
            if !draft && matches!(fm.get("published"), Some(Field::Bool(false))) {
                fm.set("published", None);
            }
            document.set_front_matter(&fm)?;
            document.save().map(drop)
        });
        match marked {
            Ok(()) => self.say(if draft { "Marked as a draft" } else { "Marked as ready" }),
            Err(e) => self.say(e),
        }
        self.scan_posts();
        self.refresh();
    }

    /// Edit Front Matter as Text: its source in place of its fields (made
    /// first when the document has none), or its fields again.
    fn toggle_front_matter_text(&self) {
        if self.source_mode.get_untracked() {
            self.say("In source mode the front matter is the text's first lines");
            return;
        }
        if self.document.in_front_matter() {
            self.document.leave_front_matter();
        } else {
            let format = self.site.get_untracked().map_or(Format::Yaml, |s| s.format());
            if let Err(e) = self.document.edit_front_matter(|| FrontMatter::empty(format)) {
                self.say(e);
                return;
            }
            self.say("Editing the front matter as text: it shows as fields again once the caret leaves it");
        }
        self.edited();
        self.focus_document();
    }
}

/// A post's title for messages: its front matter's, else its file's.
fn keys_title(fm: &FrontMatter, keys: &Keys, path: &Path) -> String {
    fm.get(keys.title).map(|t| t.text()).filter(|t| !t.is_empty()).unwrap_or_else(|| blog::post_slug(path))
}

impl Ctx {
    /// The palette's items in the blog's modes.
    pub(super) fn blog_items(&self, mode: PaletteMode) -> Vec<CommandItem> {
        match mode {
            PaletteMode::NewPost => {
                let title = self.query.get();
                let title = title.trim();
                if title.is_empty() {
                    return Vec::new();
                }
                let mut items = vec![CommandItem::new("blog:new:file", format!("New post: {title}")).group("Enter makes it")];
                let site = self.site.get_untracked().or_else(|| self.blog_site());
                if site.is_some_and(|s| matches!(s.kind, blog::Kind::Hugo | blog::Kind::Zola)) {
                    let bundle = CommandItem::new("blog:new:bundle", format!("New post as a folder with its images: {title}")).group("Enter makes it");
                    // A site written in bundles gets one first.
                    if self.document.path().is_some_and(|p| blog::is_bundle(&p)) {
                        items.insert(0, bundle);
                    } else {
                        items.push(bundle);
                    }
                }
                items
            }
            PaletteMode::LinkPost => {
                let query = self.query.get();
                let posts = self.posts.get();
                let here = self.document.path().and_then(|p| std::path::absolute(p).ok());
                let labels: Vec<String> = posts.iter().map(|p| p.title.clone()).collect();
                crate::matching::fuzzy::rank(&query, labels.iter().map(String::as_str))
                    .into_iter()
                    .filter(|&i| Some(&posts[i].path) != here.as_ref())
                    .take(200)
                    .map(|i| {
                        let post = &posts[i];
                        let mut label = post.title.clone();
                        if !post.date.is_empty() {
                            label.push_str(&format!("  ·  {}", post.date));
                        }
                        if post.draft {
                            label.push_str("  ·  draft");
                        }
                        CommandItem::new(format!("blog:link:{i}"), label)
                    })
                    .collect()
            }
            PaletteMode::Shortcodes => self
                .shortcodes
                .borrow()
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let shown = c.snippet.replace("\n|\n", " … ").replace('|', "");
                    CommandItem::new(format!("blog:code:{i}"), format!("{}  ·  {shown}", c.name)).group(c.origin.clone())
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Runs a blog command or palette item; false when `id` is not one.
    pub(super) fn run_blog(&self, id: &str) -> bool {
        if let Some(how) = id.strip_prefix("blog:new:") {
            let title = self.query.get_untracked().trim().to_owned();
            if !title.is_empty() {
                self.new_post(&title, how == "bundle");
            }
            return true;
        }
        if let Some(index) = id.strip_prefix("blog:link:").and_then(|i| i.parse().ok()) {
            self.link_post(index);
            return true;
        }
        if let Some(index) = id.strip_prefix("blog:code:").and_then(|i| i.parse().ok()) {
            self.insert_shortcode(index);
            return true;
        }
        match id {
            "blog::NewPost" => self.new_post_palette(),
            "blog::Publish" => self.publish(),
            "blog::LinkPost" => self.link_post_palette(),
            "blog::InsertShortcode" => self.shortcode_palette(),
            "blog::InsertSummary" => self.insert_summary(),
            "blog::ToggleFrontMatter" => self.toggle_front_matter_text(),
            "view::ShowPosts" => {
                if self.with_site().is_some() {
                    self.scan_posts();
                    self.show_sidebar(Sidebar::Posts);
                }
            }
            _ => return false,
        }
        true
    }
}

/// The width of the fields' labels inside the expanded Details drawer.
const LABEL_WIDTH: f32 = 76.0;

/// Maximum number of `#tag` pills shown inline in the collapsed meta strip.
const MAX_STRIP_TAGS: usize = 5;

use ui::clear_color;

fn adaptive_rgba(light: u32, dark: u32) -> AdaptiveColor {
    AdaptiveColor { light: Hsla::from(rgba(light)), dark: Hsla::from(rgba(dark)) }
}

/// Warm amber status dot for draft posts (tuned for light & dark surfaces).
fn draft_dot() -> AdaptiveColor {
    adaptive_rgba(0xd97706ff, 0xf59e0bff)
}

/// Calm sage status dot for published posts.
fn published_dot() -> AdaptiveColor {
    adaptive_rgba(0x16a34acc, 0x4ade80bb)
}

/// Muted neutral dot for inactive boolean keys.
fn inactive_bool_dot() -> AdaptiveColor {
    adaptive_rgba(0x78716c55, 0xa8a29e55)
}

/// Shortens an ISO/RFC3339 or spaced timestamp (`2026-12-09T15:48:53+08:00`)
/// to a compact form (`2026-12-09 15:48`) for the collapsed meta strip.
fn short_date(raw: &str) -> String {
    let s = raw.trim().trim_matches(['"', '\'']);
    if s.is_empty() {
        return String::new();
    }
    match time::style_of(s) {
        Some(time::Style::Rfc3339) if s.len() >= 16 => format!("{} {}", &s[..10], &s[11..16]),
        Some(time::Style::Spaced | time::Style::SpacedOffset) if s.len() >= 16 => s[..16].to_owned(),
        Some(time::Style::Day) if s.len() >= 10 => s[..10].to_owned(),
        _ => s.to_owned(),
    }
}

/// Soft filled borderless search input nested inside the Posts filter pill.
fn filter_field(focused: Signal<bool>) -> nsh_base::Input {
    input()
        .submit_behavior(SubmitBehavior::Submit)
        .flex_1()
        .min_w(px(0.0))
        .h(px(26.0))
        .px(px(2.0))
        .text_xs()
        .border_color(clear_color())
        .bg(clear_color())
        .on_focus(move || focused.set(true))
        .on_blur(move || focused.set(false))
}

/// Borderless hero title input at the top of the page.
fn title_field() -> nsh_base::Input {
    input()
        .submit_behavior(SubmitBehavior::Submit)
        .w_full()
        .min_w(px(0.0))
        .h(px(44.0))
        .px_0()
        .text_size(Points(26.0))
        .font_weight(FontWeight::SEMIBOLD)
        .border_color(clear_color())
        .bg(clear_color())
}

/// A quiet borderless inline field inside the expanded Details drawer.
/// Transparent at rest; gains a subtle surface tint on hover/focus.
fn inline_field(focused: Signal<bool>, mono: bool) -> nsh_base::Input {
    let mut field = input()
        .submit_behavior(SubmitBehavior::Submit)
        .flex_1()
        .min_w(px(0.0))
        .h(px(28.0))
        .px_2()
        .rounded(px(6.0))
        .border_1()
        .border_color(move || if focused.get() { theme().border } else { clear_color() })
        .bg(move || if focused.get() { theme().muted } else { clear_color() })
        .hover(|s| s.bg(theme().muted))
        .on_focus(move || focused.set(true))
        .on_blur(move || focused.set(false));
    if mono {
        field = field.text_xs().app_class("font-mono");
    } else {
        field = field.text_size(Points(13.0));
    }
    field
}

/// Which detail input to focus immediately after the Details drawer expands.
#[derive(Clone, Copy)]
enum PendingFocus {
    Date,
    Tags,
}

/// A status dot's color, read from the theme as it paints.
type DotColor = fn() -> AdaptiveColor;

/// A calm pill button with a 6px status dot (used for Draft/Published and
/// custom boolean front matter keys).
fn status_pill(
    id: impl AsRef<str>,
    a11y: impl Into<SharedString>,
    active: impl Fn() -> bool + Clone + 'static,
    labels: (&'static str, &'static str),
    dots: (DotColor, DotColor),
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let (active_label, inactive_label) = labels;
    let (active_dot, inactive_dot) = dots;
    let (selected, fill, dot_on, text_on, weight_on, label_on) = (
        active.clone(),
        active.clone(),
        active.clone(),
        active.clone(),
        active.clone(),
        active,
    );
    button()
        .on_press(on_press)
        .selected(selected)
        .test_id(id.as_ref())
        .accessibility_label(Some(a11y.into()))
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .h(px(24.0))
        .px(px(9.0))
        .rounded(px(12.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || if fill() { theme().muted } else { clear_color() })
        .hover(|s| s.bg(theme().accent))
        .active(|s| s.opacity(0.78))
        .focus_visible(|s| s.border_color(theme().ring))
        .child(
            view()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded(px(3.0))
                .bg(move || if dot_on() { active_dot() } else { inactive_dot() }),
        )
        .child(
            text(move || if label_on() { active_label } else { inactive_label })
                .text_xs()
                .app_class(move || SharedString::from(if weight_on() { "font-medium" } else { "font-normal" }))
                .text_color(move || if text_on() { theme().foreground } else { theme().muted_foreground }),
        )
}

fn row() -> View {
    view().flex_row().items_center().gap_2()
}

/// A field's label. A press on it goes to the field, as on an HTML label,
/// and never to the text under the form.
fn label(name: impl Into<SharedString>, field: Option<ElementRef>) -> impl IntoElement {
    let name: SharedString = name.into();
    view()
        .w(px(LABEL_WIDTH))
        .flex_shrink_0()
        .on_press(move |_: &PressEvent| {
            if let Some(field) = field {
                field.focus();
            }
        })
        .child(text(name).text_xs().truncate().text_color(move || theme().muted_foreground))
}

/// What a text field writes to its key.
#[derive(Clone, Copy)]
enum Writes {
    Text,
    /// Text; nothing takes the key out.
    TextOrNone,
    /// A date; nothing takes the key out.
    Date,
    /// A number while it is one, else text.
    Number,
    /// Terms with commas between.
    List,
}

fn written(writes: Writes, value: &str) -> Option<Field> {
    let trimmed = value.trim();
    match writes {
        Writes::Text => Some(Field::Text(value.to_owned())),
        Writes::TextOrNone => (!trimmed.is_empty()).then(|| Field::Text(value.to_owned())),
        Writes::Date => (!trimmed.is_empty()).then(|| Field::Date(trimmed.to_owned())),
        Writes::Number if frontmatter::is_number(trimmed) => Some(Field::Number(trimmed.to_owned())),
        Writes::Number => Some(Field::Text(value.to_owned())),
        Writes::List => Some(Field::List(terms(value))),
    }
}

/// A row with a quiet borderless text field for `key`.
fn text_row(
    ctx: &Ctx,
    name: impl Into<SharedString>,
    key: impl Into<String>,
    value: String,
    placeholder: impl Into<String>,
    writes: Writes,
    mono: bool,
) -> View {
    let (ctx, key) = (ctx.clone(), key.into());
    let focused = signal(false);
    let field_ref = element_ref();
    let id = format!("post-{key}");
    row().child(label(name, Some(field_ref))).child(
        inline_field(focused, mono)
            .default_value(value)
            .placeholder(placeholder.into())
            .element_ref(&field_ref)
            .test_id(&id)
            .on_change(move |v: &str| ctx.set_field(&key, written(writes, v))),
    )
}

/// A row for a list of terms (`key`), with the site's other terms (`known`
/// of its posts) offered under it. Tab puts in the first one while a term
/// is being typed.
fn list_row(
    ctx: &Ctx,
    name: &'static str,
    key: &'static str,
    typed: Signal<String>,
    field_ref: ElementRef,
    known: fn(&[Post]) -> Vec<(String, usize)>,
) -> View {
    let focused = signal(false);
    let posts = ctx.posts;
    // Aggregated once per post scan rather than twice per keystroke.
    let known_terms = computed(move || posts.with(|list| known(list)));
    let suggestions = computed(move || {
        let typed_now = typed.get();
        known_terms.with(|known| {
            let completing = !posts::partial(known, &typed_now).is_empty();
            let list = posts::suggest(known, &typed_now);
            (completing, list)
        })
    });
    // Puts `text` in the field and writes it, the field focused to go on
    // typing.
    let put = {
        let ctx = ctx.clone();
        move |text: String| {
            let end = text.encode_utf16().count() as u32;
            typed.set(text.clone());
            ctx.set_field(key, Some(Field::List(terms(&text))));
            field_ref.focus();
            field_ref.set_selection(end, end);
        }
    };
    let on_change = ctx.clone();
    let input = inline_field(focused, false)
        .value(move || typed.get())
        .placeholder("Comma between them")
        .element_ref(&field_ref)
        .test_id(&format!("post-{key}"))
        .on_change(move |v: &str| {
            typed.set(v.to_owned());
            on_change.set_field(key, Some(Field::List(terms(v))));
        });
    // The terms the post lacks, the most used first, narrowed by the one
    // being typed; the one Tab takes is marked with a keycap.
    let chips = {
        let put = put.clone();
        move || {
            let typed_now = typed.get_untracked();
            let (completing, list) = suggestions.get();
            if list.is_empty() {
                return view().into_element();
            }
            let mut chips = view().flex_row().items_center().flex_wrap().gap(px(6.0)).pl(px(LABEL_WIDTH + 8.0)).pt(px(2.0));
            for (i, (term, count)) in list.into_iter().take(8).enumerate() {
                let next = known_terms.with_untracked(|known| posts::complete(known, &typed_now, &term));
                let tab = completing && i == 0;
                let mut chip = button()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .px_2()
                    .h(px(22.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(move || if tab { theme().primary } else { theme().border })
                    .bg(move || if tab { theme().accent } else { clear_color() })
                    .hover(|s| s.bg(theme().accent))
                    .active(|s| s.opacity(0.75))
                    .focus_visible(|s| s.border_color(theme().ring))
                    .test_id(&format!("{key}-{term}"))
                    .accessibility_label(Some(SharedString::from(format!("Add {term} ({count})"))))
                    .on_press({
                        let put = put.clone();
                        move || put(next.clone())
                    })
                    .child(text(term).text_xs().text_color(move || theme().foreground))
                    .child(text(count.to_string()).text_xs().text_color(move || theme().muted_foreground).opacity(0.7));
                if tab {
                    chip = chip.child(ui::kbd("Tab"));
                }
                chips = chips.child(chip);
            }
            chips.into_element()
        }
    };
    // Tab is bound only while there is a term to put in: else it moves to
    // the next field.
    let can_complete = move || focused.get() && suggestions.with(|(completing, list)| *completing && !list.is_empty());
    let tab_completes = move || {
        let options = KeyOptions { scope: KeyScope::App, when: When::Always, over_focused: OverFocused::Always, ..KeyOptions::default() };
        let put = put.clone();
        on_key_with("tab", options, move |_| {
            let typed_now = typed.get_untracked();
            let first = suggestions.with_untracked(|(_, list)| list.first().map(|(t, _)| t.clone()));
            if let Some(term) = first {
                let next = known_terms.with_untracked(|known| posts::complete(known, &typed_now, &term));
                put(next);
            }
        });
        view()
    };
    view()
        .gap_1()
        .child(row().child(label(name, Some(field_ref))).child(input))
        .child(dynamic(chips))
        .child(when(can_complete, tab_completes))
}

/// A row for a key of the front matter the form has no field of its own
/// for: one in its shape, or its value as text when no field can write it.
fn other_row(ctx: &Ctx, fm: &FrontMatter, key: String) -> Option<View> {
    let value = fm.get(&key)?;
    if !fm.editable(&key) {
        let shown = value.text();
        return Some(
            row()
                .child(label(key, None))
                .child(text(shown).text_xs().app_class("font-mono").truncate().flex_1().px_2().text_color(move || theme().muted_foreground)),
        );
    }
    Some(match value {
        Field::Bool(initial) => {
            let (ctx, id, name) = (ctx.clone(), format!("post-{key}"), key.clone());
            let a11y = format!("Toggle {name}");
            let on = signal(initial);
            row().child(label(name, None)).child(status_pill(
                &id,
                a11y,
                move || on.get(),
                ("true", "false"),
                (|| theme().primary, inactive_bool_dot),
                move || {
                    let next = !on.get_untracked();
                    on.set(next);
                    ctx.set_field(&key, Some(Field::Bool(next)));
                },
            ))
        }
        Field::List(items) => text_row(ctx, key.clone(), key, items.join(", "), "Comma between them", Writes::List, false),
        Field::Date(date) => text_row(ctx, key.clone(), key, date, "", Writes::Date, true),
        Field::Number(number) => text_row(ctx, key.clone(), key, number, "", Writes::Number, true),
        Field::Text(value) => text_row(ctx, key.clone(), key, value, "", Writes::Text, false),
    })
}

/// What front matter shows as in the page ([`front::set_form`]): its
/// fields, made again when it changes other than through them.
pub(super) fn front_matter_form(ctx: &Ctx) -> front::Form {
    let ctx = ctx.clone();
    Rc::new(move |_: &NodeViewCx| {
        let ctx = ctx.clone();
        let generation = Cell::new(0u64);
        view()
            .child(dynamic(move || {
                ctx.fm_mount.get();
                let site = ctx.site.get();
                let next = generation.get().wrapping_add(1);
                generation.set(next);
                fields(&ctx, site.as_ref(), next)
            }))
            .into_element()
    })
}

/// The post's minimal page header: a borderless hero title, a single-line
/// metadata strip (draft pill, short date, inline `#tags`, and `Details ▾`),
/// and an expandable Details drawer for full metadata and extra keys.
fn fields(ctx: &Ctx, site: Option<&Site>, generation: u64) -> AnyElement {
    let fm = ctx.document.front_matter();
    let keys = ctx.keys();
    let get = |key: &str| fm.as_ref().and_then(|f| f.get(key));
    let path = ctx.document.path().and_then(|p| std::path::absolute(p).ok());
    let initial_draft = match (site, &path) {
        (Some(site), Some(path)) => site.is_draft(path, fm.as_ref()),
        _ => keys.draft.and_then(get).is_some_and(|v| v.truthy()),
    };

    let text_of = |key: &str| get(key).map(|v| v.text()).unwrap_or_default();
    let list_of = |key: &str| get(key).map(|v| v.list()).unwrap_or_default();

    let draft_state = signal(initial_draft);
    let date_text = signal(text_of(keys.date));
    let tags_text = signal(list_of(keys.tags).join(", "));
    let details_open = ctx.fm_details_open;
    let pending_focus = Rc::new(Cell::new(None::<PendingFocus>));
    let date_ref = element_ref();
    let tags_ref = element_ref();
    let date_style_default = site.map_or(time::Style::Day, |s| s.kind.date_style());

    // 1. Hero borderless title.
    let title_input = {
        let (on_change_ctx, on_submit_ctx) = (ctx.clone(), ctx.clone());
        let title_key = keys.title;
        title_field()
            .default_value(text_of(title_key))
            .placeholder("Untitled")
            .test_id("post-title")
            .on_change(move |v: &str| on_change_ctx.set_field(title_key, written(Writes::Text, v)))
            .on_submit(move |_: &str| on_submit_ctx.focus_document())
    };

    // 2. Single-line compact metadata strip.
    let mut strip = view().flex_row().flex_wrap().items_center().gap(px(8.0));

    match keys.draft {
        Some(draft_key) => {
            let toggle = ctx.clone();
            strip = strip.child(status_pill(
                "post-draft",
                "Toggle draft status",
                move || draft_state.get(),
                ("Draft", "Published"),
                (draft_dot, published_dot),
                move || {
                    let next = !draft_state.get_untracked();
                    draft_state.set(next);
                    toggle.set_field(draft_key, Some(Field::Bool(next)));
                },
            ));
        }
        None if initial_draft => {
            strip = strip.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .flex_shrink_0()
                    .h(px(24.0))
                    .px(px(9.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().muted)
                    .child(view().w(px(6.0)).h(px(6.0)).flex_shrink_0().rounded(px(3.0)).bg(draft_dot))
                    .child(text("In the drafts folder").text_xs().text_color(move || theme().muted_foreground)),
            );
        }
        None => {}
    }

    // Compact short date trigger -> opens Details and focuses the Date field.
    {
        let pending = pending_focus.clone();
        strip = strip.child(
            button()
                .on_press(move || {
                    if details_open.get_untracked() {
                        date_ref.focus();
                    } else {
                        pending.set(Some(PendingFocus::Date));
                        details_open.set(true);
                    }
                })
                .test_id("post-meta-date")
                .accessibility_label(Some(SharedString::from("Edit date")))
                .flex_row()
                .items_center()
                .flex_shrink_0()
                .h(px(24.0))
                .px(px(6.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(clear_color())
                .hover(|s| s.bg(theme().accent))
                .active(|s| s.opacity(0.75))
                .focus_visible(|s| s.border_color(theme().ring))
                .child(
                    text(move || {
                        let short = short_date(&date_text.get());
                        if short.is_empty() { "Set date".to_owned() } else { short }
                    })
                    .text_xs()
                    .app_class("font-mono")
                    .text_color(move || theme().muted_foreground),
                ),
        );
    }

    // Compact inline `#tags` preview (or `# Add tags` when empty) -> opens Details & focuses Tags.
    {
        let pending = pending_focus.clone();
        let tags_preview = move || {
            let items = terms(&tags_text.get());
            let open_tags = {
                let pending = pending.clone();
                move || {
                    if details_open.get_untracked() {
                        tags_ref.focus();
                    } else {
                        pending.set(Some(PendingFocus::Tags));
                        details_open.set(true);
                    }
                }
            };
            if items.is_empty() {
                return button()
                    .on_press(open_tags)
                    .test_id("post-meta-tags")
                    .accessibility_label(Some(SharedString::from("Add tags")))
                    .flex_row()
                    .items_center()
                    .flex_shrink_0()
                    .h(px(24.0))
                    .px(px(6.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(clear_color())
                    .hover(|s| s.bg(theme().accent))
                    .active(|s| s.opacity(0.75))
                    .focus_visible(|s| s.border_color(theme().ring))
                    .child(text("# Add tags").text_xs().text_color(move || theme().muted_foreground).opacity(0.75))
                    .into_element();
            }
            let total = items.len();
            let mut pills = button()
                .on_press(open_tags)
                .test_id("post-meta-tags")
                .accessibility_label(Some(SharedString::from("Edit tags")))
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(5.0))
                .px(px(4.0))
                .py(px(2.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(clear_color())
                .hover(|s| s.bg(theme().accent))
                .active(|s| s.opacity(0.75))
                .focus_visible(|s| s.border_color(theme().ring));
            for tag in items.into_iter().take(MAX_STRIP_TAGS) {
                pills = pills.child(
                    view()
                        .flex_row()
                        .items_center()
                        .h(px(20.0))
                        .px(px(6.0))
                        .rounded(px(5.0))
                        .bg(move || theme().muted)
                        .child(text(format!("#{tag}")).text_xs().text_color(move || theme().muted_foreground)),
                );
            }
            if total > MAX_STRIP_TAGS {
                pills = pills.child(
                    text(format!("+{}", total - MAX_STRIP_TAGS))
                        .text_xs()
                        .text_color(move || theme().muted_foreground)
                        .opacity(0.75),
                );
            }
            pills.into_element()
        };
        strip = strip.child(dynamic(tags_preview));
    }

    strip = strip.child(view().flex_1().min_w(px(4.0))).child(
        button()
            .on_press(move || details_open.update(|open| *open = !*open))
            .test_id("post-details-toggle")
            .accessibility_label(Some(SharedString::from("Toggle post details")))
            .flex_row()
            .items_center()
            .gap_1()
            .flex_shrink_0()
            .h(px(24.0))
            .px_2()
            .rounded(px(6.0))
            .border_1()
            .border_color(clear_color())
            .hover(|s| s.bg(theme().accent))
            .active(|s| s.opacity(0.75))
            .focus_visible(|s| s.border_color(theme().ring))
            .child(
                text(move || if details_open.get() { "Less" } else { "Details" })
                    .text_xs()
                    .text_color(move || theme().muted_foreground),
            )
            .child(
                text(move || if details_open.get() { "▴" } else { "▾" })
                    .text_xs()
                    .text_color(move || theme().muted_foreground)
                    .opacity(0.75),
            ),
    );

    // 3. Expandable Details drawer (mounted on demand).
    let details_drawer = {
        let ctx = ctx.clone();
        let pending = pending_focus.clone();
        move || {
            let fm = ctx.document.front_matter();
            let get = |key: &str| fm.as_ref().and_then(|f| f.get(key));
            let text_of = |key: &str| get(key).map(|v| v.text()).unwrap_or_default();
            let list_of = |key: &str| get(key).map(|v| v.list()).unwrap_or_default();

            let date_focused = signal(false);
            let date_key = keys.date;
            let on_date_change = ctx.clone();
            let on_now = ctx.clone();
            let date_row = row()
                .child(label("Date", Some(date_ref)))
                .child(
                    inline_field(date_focused, true)
                        .value(move || date_text.get())
                        .placeholder(time::format(&time::now(), date_style_default))
                        .element_ref(&date_ref)
                        .test_id(&format!("post-{date_key}"))
                        .on_change(move |v: &str| {
                            date_text.set(v.to_owned());
                            on_date_change.set_field(date_key, written(Writes::Date, v));
                        }),
                )
                .child(ui::quiet_button("Now", "post-date-now", "Set date to now", || false, move || {
                    let style = time::style_of(&date_text.get_untracked()).unwrap_or(date_style_default);
                    let now_str = time::format(&time::now(), style);
                    date_text.set(now_str.clone());
                    on_now.set_field(date_key, Some(Field::Date(now_str)));
                }));

            let mut drawer = view()
                .pt_3()
                .mt_1()
                .gap(px(6.0))
                .border_t_1()
                .border_color(move || theme().border)
                .test_id("post-details")
                .child(date_row);

            if let Some(slug) = keys.slug {
                drawer = drawer.child(text_row(&ctx, "Slug", slug, text_of(slug), "From the file name when empty", Writes::TextOrNone, true));
            }

            drawer = drawer.child(list_row(&ctx, "Tags", keys.tags, tags_text, tags_ref, posts::tags));

            if let Some(categories) = keys.categories {
                let categories_text = signal(list_of(categories).join(", "));
                let categories_ref = element_ref();
                drawer = drawer.child(list_row(&ctx, "Categories", categories, categories_text, categories_ref, posts::categories));
            }

            drawer = drawer.child(text_row(
                &ctx,
                "Description",
                keys.description,
                text_of(keys.description),
                "For listings and search engines",
                Writes::TextOrNone,
                false,
            ));

            let mut has_more = false;
            if let Some(fm) = &fm {
                let shown = [Some(keys.title), Some(keys.date), keys.draft, keys.slug, Some(keys.tags), keys.categories, Some(keys.description)];
                for key in fm.keys() {
                    if !shown.contains(&Some(key.as_str()))
                        && let Some(other) = other_row(&ctx, fm, key)
                    {
                        drawer = drawer.child(other);
                    }
                }
                has_more = fm.has_more();
            }

            let raw_ctx = ctx.clone();
            let mut footer = view().flex_row().items_center().gap_2().pt_1();
            if has_more {
                footer = footer.child(
                    text("More is in the text: Edit Front Matter as Text in the palette shows it")
                        .text_xs()
                        .flex_1()
                        .text_color(move || theme().muted_foreground),
                );
            } else {
                footer = footer.child(view().flex_1());
            }
            footer = footer.child(ui::quiet_button("Edit as text", "post-edit-raw", "Edit front matter as text", || false, move || {
                raw_ctx.toggle_front_matter_text();
            }));
            drawer = drawer.child(footer);

            if let Some(target) = pending.take() {
                let target_ref = match target {
                    PendingFocus::Date => date_ref,
                    PendingFocus::Tags => tags_ref,
                };
                set_timeout(Duration::ZERO, move || target_ref.focus());
            }

            drawer
        }
    };

    view()
        .key(format!("post-fields-{generation}"))
        .gap(px(6.0))
        .pb_4()
        .border_b_1()
        .border_color(move || theme().border)
        .test_id("post-fields")
        // A press between the fields is the form's, not the text's: the
        // editor would take it as a click in the front matter.
        .on_press(|_: &PressEvent| {})
        .child(title_input)
        .child(strip)
        .child(when(move || details_open.get(), details_drawer))
        .into_element()
}

/// Precomputed sidebar metadata for one post row.
#[derive(Clone, Default, PartialEq, Eq)]
struct PostMeta {
    date: SharedString,
    draft: bool,
    tags: SharedString,
}

/// The posts list of the sidebar, filtered by what is typed over it.
pub(super) fn posts_list(ctx: &Ctx) -> impl Fn() -> AnyElement + 'static {
    let ctx = ctx.clone();
    move || {
        let (posts, filter, site, selected) = (ctx.posts, ctx.post_filter, ctx.site, ctx.post_selected);
        let filter_focused = signal(false);
        // Pre-format each post's metadata once per scan so row rendering is O(1).
        let meta = computed(move || {
            posts.with(|list| {
                list.iter()
                    .map(|p| {
                        let tags = if p.tags.is_empty() {
                            SharedString::default()
                        } else {
                            SharedString::from(p.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" "))
                        };
                        (
                            SharedString::from(format!("post:{}", p.path.display())),
                            PostMeta { date: SharedString::from(p.date.clone()), draft: p.draft, tags },
                        )
                    })
                    .collect::<HashMap<SharedString, PostMeta>>()
            })
        });
        // Filter once per query/post change; shared by the tree and empty state.
        let filtered_items = computed(move || {
            let query = filter.get();
            posts.with(|list| {
                posts::narrowed(list, &query)
                    .into_iter()
                    .map(|p| TreeItem::new(format!("post:{}", p.path.display()), p.title.clone()))
                    .collect::<Vec<_>>()
            })
        });
        let menus = RowMenus::new();
        let menu_ctx = ctx.clone();
        let render = move |entry: &TreeEntry| {
            let (id, of) = (entry.id.clone(), entry.id.clone());
            let is_active = move || selected.with(|s| s.as_ref() == Some(&id));
            let title = text(entry.label.clone())
                .text_size(Points(13.0))
                .truncate()
                .app_class(move || SharedString::from(if is_active() { "font-medium" } else { "font-normal" }));
            // Its own computed: marking one post makes only its line again.
            let info = computed(move || meta.with(|map| map.get(&of).cloned().unwrap_or_default()));
            let row_view = view().gap(px(2.0)).min_w(px(0.0)).child(title).child(dynamic(move || post_details(info.get())));
            let (menu, of) = (menu_ctx.clone(), entry.id.clone());
            let entries = Rc::new(move || post_entries(&menu, &of));
            menus.row(&menu_ctx, entry.id.clone(), "h-12 px-2.5 rounded-md justify-center", entries, Ctx::focus_posts, row_view)
        };
        let open = ctx.clone();
        let on_filter = ctx.clone();
        let empty_message = computed(move || match (site.with(Option::is_some), posts.with(Vec::is_empty)) {
            (false, _) => Some(format!("Not in a blog: open a {KNOWN} site")),
            (true, true) => Some("No posts yet: New Post".to_owned()),
            _ if filtered_items.with(Vec::is_empty) => Some("No posts match".to_owned()),
            _ => None,
        });
        let listed = move || selected.get().filter(|id| filtered_items.with(|items| items.iter().any(|i| i.id == *id)));
        let space = ctx.clone();
        let space = Rc::new(move || if site.with(Option::is_some) { vec![Entry::command(&space, "New Post…", "blog::NewPost").leaving()] } else { Vec::new() });
        let list = view()
            .flex_1()
            .min_h(px(0.0))
            .child(
                view()
                    .px_4()
                    .pb_1()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .h(px(28.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(move || if filter_focused.get() { ui::sidebar_pill_border() } else { clear_color() })
                            .bg(move || if filter_focused.get() { ui::sidebar_hover() } else { clear_color() })
                            .hover(|s| s.bg(ui::sidebar_hover()))
                            .child(
                                filter_field(filter_focused)
                                    .value(move || filter.get())
                                    .placeholder("Filter posts…")
                                    .test_id("posts-filter")
                                    .on_change(move |v: &str| on_filter.post_filter.set(v.to_owned()))
                                    .on_submit(move |_: &str| {
                                        if let Some(api) = on_filter.posts_ref.api::<TreeApi>() {
                                            api.focus();
                                        }
                                    }),
                            )
                            .child(when(
                                move || !filter.with(String::is_empty),
                                move || {
                                    button()
                                        .on_press(move || filter.set(String::new()))
                                        .test_id("posts-filter-clear")
                                        .accessibility_label(Some(SharedString::from("Clear filter")))
                                        .flex_row()
                                        .items_center()
                                        .justify_center()
                                        .flex_shrink_0()
                                        .w(px(18.0))
                                        .h(px(18.0))
                                        .rounded(px(4.0))
                                        .hover(|s| s.bg(ui::sidebar_pill()))
                                        .active(|s| s.opacity(0.75))
                                        .focus_visible(|s| s.border_color(theme().ring))
                                        .child(text("×").text_xs().text_color(move || theme().muted_foreground))
                                },
                            )),
                    ),
            )
            .child(view().mx_4().mb_1().h(px(1.0)).bg(ui::sidebar_pill_border).opacity(0.65))
            .child(when(
                move || empty_message.with(Option::is_some),
                move || {
                    text(move || empty_message.get().unwrap_or_default())
                        .text_xs()
                        .px_6()
                        .py_3()
                        .text_color(move || theme().muted_foreground)
                },
            ))
            .child(
                tree()
                    .items(move || filtered_items.get())
                    .selected(move || selected.get())
                    .on_selected_change(move |id: &SharedString| selected.set(Some(id.clone())))
                    .on_action(move |id: &SharedString| {
                        if let Some(path) = id.strip_prefix("post:") {
                            open.open_path(PathBuf::from(path));
                        }
                    })
                    .item_class(ui::TREE_ROW)
                    .render_item(render)
                    .accessibility_label("Posts")
                    .component_ref(&ctx.posts_ref)
                    .test_id("posts")
                    .list_class("px-4 pt-1 pb-3 gap-0.5")
                    .flex_1(),
            );
        menus.around(&ctx, &ctx.posts_ref, listed, space, Ctx::focus_posts, list)
    }
}

/// The line under a post's title: its date, whether it is a draft, its tags.
fn post_details(info: PostMeta) -> Option<View> {
    if info.date.is_empty() && !info.draft && info.tags.is_empty() {
        return None;
    }
    let mut line = view().flex_row().items_center().gap(px(7.0)).min_w(px(0.0));
    if !info.date.is_empty() {
        line = line.child(text(info.date).text_xs().flex_shrink_0().text_color(move || theme().muted_foreground).opacity(0.85));
    }
    if info.draft {
        line = line.child(
            view()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .flex_shrink_0()
                .child(view().w(px(5.0)).h(px(5.0)).flex_shrink_0().rounded(px(2.5)).bg(draft_dot))
                .child(text("Draft").text_xs().text_color(move || theme().muted_foreground).opacity(0.85)),
        );
    }
    if !info.tags.is_empty() {
        let tags = text(info.tags).text_xs().truncate().flex_1().min_w(px(0.0));
        line = line.child(tags.text_color(move || theme().muted_foreground).opacity(0.7));
    }
    Some(line)
}

/// What can be done to the post of row `id`.
fn post_entries(ctx: &Ctx, id: &str) -> Vec<Entry> {
    let (Some(path), Some(site)) = (id.strip_prefix("post:").map(PathBuf::from), ctx.blog_site()) else { return Vec::new() };
    let Some(post) = ctx.posts.with_untracked(|posts| posts.iter().find(|p| p.path == path).cloned()) else { return Vec::new() };
    let mut entries = Vec::new();
    // Where drafts are a folder, Publish Post moves them out of it.
    if !site.kind.draft_folder() {
        let (marked, draft) = (path.clone(), !post.draft);
        entries.push(Entry::new(if draft { "Mark as Draft" } else { "Mark as Ready" }, move |ctx| ctx.mark_draft(&marked, draft)));
    }
    entries.push(Entry::new("Copy Link to Post", move |ctx| {
        let from = ctx.document.path().and_then(|p| std::path::absolute(p).ok()).unwrap_or_else(|| site.posts.join("untitled.md"));
        ctx.copy(&site.link(&from, &post.path, &post.title), "Copied a link to the post");
    }));
    entries.push(Entry::Line);
    // A bundle's page is always index.md: its folder has the name.
    // The file keys are the file tree's.
    entries.extend(file_entries(ctx, &path, !blog::is_bundle(&path)).into_iter().map(Entry::unkeyed));
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_date_formats_timestamps_compactly() {
        assert_eq!(short_date("2026-12-09T15:48:53+08:00"), "2026-12-09 15:48");
        assert_eq!(short_date("2026-12-09 15:48:53 +0800"), "2026-12-09 15:48");
        assert_eq!(short_date("2026-12-09 15:48:53"), "2026-12-09 15:48");
        assert_eq!(short_date("2026-12-09"), "2026-12-09");
        assert_eq!(short_date("'2025-03-04T09:05:00Z'"), "2025-03-04 09:05");
        assert_eq!(short_date("   "), "");
        assert_eq!(short_date("yesterday"), "yesterday");
    }
}
