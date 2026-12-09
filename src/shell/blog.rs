//! Writing for a blog: the front matter fields over the document, the
//! posts list in the sidebar, and the commands that make, link and publish
//! posts. All of it follows the site the document is in ([`crate::blog`]);
//! a document in no site with front matter still gets the fields.

use std::path::{Path, PathBuf};

use nsh_base::{CommandItem, TreeApi, TreeEntry, TreeItem, input, theme, tree};
use nsh_core::prelude::*;

use super::{Ctx, PaletteMode, Sidebar};
use crate::{
    agent::profiles::Profile,
    blog::{
        self, Keys, Site,
        frontmatter::{Field, Format, FrontMatter},
        posts::{self, Post},
        time,
    },
};

/// Each generator the blog features know, for messages.
const KNOWN: &str = "Hugo, Hexo, Jekyll, Zola, Astro, Eleventy or Docusaurus";

/// `"a, b ,c"` as `["a", "b", "c"]`.
fn terms(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned).collect()
}

impl Ctx {
    /// The site of the document, else of the open folder.
    pub(super) fn blog_site(&self) -> Option<Site> {
        self.document.site().or_else(|| self.workspace.get_untracked().as_deref().and_then(Site::of))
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
        let text = self.document.front_matter_text();
        let present = !text.is_empty();
        if present != self.fm_present.get_untracked() {
            self.fm_present.set(present);
        }
        if *self.fm_seen.borrow() != text {
            *self.fm_seen.borrow_mut() = text;
            self.fm_mount.update(|n| *n += 1);
        }
        self.count_words();
    }

    pub(super) fn count_words(&self) {
        let (words, minutes) = blog::reading(&self.document.prose());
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
            Ok(()) => self.edited(),
            Err(e) => self.say(e),
        }
    }

    /// The site, for commands that need one; says when there is none.
    fn with_site(&self) -> Option<Site> {
        let site = self.blog_site();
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
        *self.fm_seen.borrow_mut() = fm.text();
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
            let moved = target.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::rename(&path, &target));
            if let Err(e) = moved {
                self.say(format!("Not moved to {}: {e}", target.display()));
                self.refresh();
                return;
            }
            // Hexo's asset folder goes with its post.
            let (assets, moved_assets) = (path.with_extension(""), target.with_extension(""));
            if site.asset_folders && assets.is_dir() && !moved_assets.exists() {
                let _ = std::fs::rename(&assets, &moved_assets);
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
        let profile = Profile { name: "Publish".into(), command, reference: String::new() };
        self.panel.open_in(&profile, &site.root);
        self.panel_shown.set(true);
        self.say(format!("Published {title}; running the publish command in the agent panel"));
    }

    fn toggle_fields(&self) {
        self.fm_open.update(|open| *open = !*open);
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
                crate::commands::fuzzy::rank(&query, labels.iter().map(String::as_str))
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
            "blog::ToggleFrontMatter" => self.toggle_fields(),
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

/// A field's label.
fn label(name: &'static str) -> impl IntoElement {
    text(name).text_xs().w(px(78.0)).text_color(move || theme().muted_foreground)
}

/// A one-line field of the panel.
fn field() -> nsh_base::Input {
    input()
        .submit_behavior(SubmitBehavior::Submit)
        .flex_1()
        .min_w(px(0.0))
        .h(px(26.0))
        .px_2()
        .text_sm()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
}

/// A small button of the panel.
fn small_button(label: impl Into<SharedString>, id: &str, on_press: impl Fn() + 'static) -> impl IntoElement {
    let label: SharedString = label.into();
    view()
        .px_2()
        .h(px(26.0))
        .justify_center()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .test_id(id)
        .on_press(move |_: &PressEvent| on_press())
        .child(text(label).text_xs())
}

fn row() -> View {
    view().flex_row().items_center().gap_2()
}

/// The front matter fields over the document, made again each time the
/// front matter changes from elsewhere.
pub(super) fn fields_panel(ctx: &Ctx) -> impl Fn() -> AnyElement + 'static {
    let ctx = ctx.clone();
    move || {
        ctx.fm_mount.get();
        let open = ctx.fm_open.get();
        let site = ctx.site.get();
        let present = ctx.fm_present.get();
        if (site.is_none() && !present) || ctx.source_mode.get() {
            return view().into_element();
        }
        let fm = ctx.document.front_matter();
        let keys = ctx.keys();
        let get = |key: &str| fm.as_ref().and_then(|f| f.get(key));
        let path = ctx.document.path().and_then(|p| std::path::absolute(p).ok());
        let draft = match (&site, &path) {
            (Some(site), Some(path)) => site.is_draft(path, fm.as_ref()),
            _ => keys.draft.and_then(get).is_some_and(|v| v.truthy()),
        };
        let what = match &site {
            Some(site) => format!("{} post", site.kind.name()),
            None => "Front matter".to_owned(),
        };
        let title_now = get(keys.title).map(|t| t.text()).unwrap_or_default();

        let header = {
            let (toggle, publish) = (ctx.clone(), ctx.clone());
            let mut header = row()
                .child(text(what).text_xs().font_weight(FontWeight::MEDIUM).text_color(move || theme().muted_foreground))
                .child(text(if draft { "Draft" } else { "" }).test_id("post-state").text_xs().text_color(move || theme().primary));
            if !open {
                header = header.child(text(title_now.clone()).text_xs().truncate().flex_1().text_color(move || theme().muted_foreground));
            } else {
                header = header.child(view().flex_1());
            }
            if site.is_some() && draft {
                header = header.child(small_button("Publish", "post-publish", move || publish.publish()));
            }
            header.child(small_button(if open { "Hide fields" } else { "Edit fields" }, "post-fields", move || toggle.toggle_fields()))
        };
        if !open {
            return view().pt_4().pb_1().test_id("post-fields-panel").child(header).into_element();
        }

        let text_field = |name: &'static str, key: &'static str, placeholder: &'static str, remove_empty: bool| {
            let ctx = ctx.clone();
            let value = get(key).map(|v| v.text()).unwrap_or_default();
            row().child(label(name)).child(
                field()
                    .default_value(value)
                    .placeholder(placeholder)
                    .test_id(&format!("post-{key}"))
                    .on_change(move |v: &str| {
                        let value = if v.trim().is_empty() && remove_empty { None } else { Some(Field::Text(v.to_owned())) };
                        ctx.set_field(key, value);
                    }),
            )
        };

        let date_row = {
            let (on_change, on_now) = (ctx.clone(), ctx.clone());
            let date_key = keys.date;
            let kind_style = site.as_ref().map_or(time::Style::Day, |s| s.kind.date_style());
            let value = get(date_key).map(|v| v.text()).unwrap_or_default();
            let style = time::style_of(&value).unwrap_or(kind_style);
            let mut date_row = row()
                .child(label("Date"))
                .child(
                    field().default_value(value).placeholder("2026-12-09").test_id("post-date").on_change(move |v: &str| {
                        let value = if v.trim().is_empty() { None } else { Some(Field::Date(v.trim().to_owned())) };
                        on_change.set_field(date_key, value);
                    }),
                )
                .child(small_button("Now", "post-date-now", move || {
                    on_now.set_field(date_key, Some(Field::Date(time::format(&time::now(), style))));
                    on_now.fm_mount.update(|n| *n += 1);
                }));
            match keys.draft {
                Some(draft_key) => {
                    let toggle = ctx.clone();
                    date_row = date_row.child(small_button(if draft { "Draft: on" } else { "Draft: off" }, "post-draft", move || {
                        toggle.set_field(draft_key, Some(Field::Bool(!draft)));
                        toggle.fm_mount.update(|n| *n += 1);
                    }));
                }
                None if draft => date_row = date_row.child(text("In the drafts folder").text_xs().text_color(move || theme().muted_foreground)),
                None => {}
            }
            date_row
        };

        let list_row = |name: &'static str, key: &'static str, suggest: bool| {
            let present: Vec<String> = get(key).map(|v| v.list()).unwrap_or_default();
            let typed = signal(present.join(", "));
            let on_change = ctx.clone();
            let input = field()
                .default_value(present.join(", "))
                .placeholder("Comma between them")
                .test_id(&format!("post-{key}"))
                .on_change(move |v: &str| {
                    typed.set(v.to_owned());
                    on_change.set_field(key, Some(Field::List(terms(v))));
                });
            let mut column = view().gap_1().child(row().child(label(name)).child(input));
            if suggest {
                // The site's tags the post lacks, the most used first,
                // narrowed by the one being typed.
                let ctx = ctx.clone();
                let chips = move || {
                    let typed_now = typed.get();
                    let list = posts::tags(&ctx.posts.get());
                    let mut done = terms(&typed_now);
                    // The last term is being typed unless a comma follows
                    // it or it is a tag already.
                    let last = done.last().cloned().unwrap_or_default();
                    let typing = !typed_now.trim_end().ends_with(',')
                        && !last.is_empty()
                        && !list.iter().any(|(t, _)| t.eq_ignore_ascii_case(&last));
                    let partial = if typing {
                        done.pop();
                        last.to_lowercase()
                    } else {
                        String::new()
                    };
                    let mut chips = row().flex_wrap().pl(px(86.0));
                    for (tag, count) in list
                        .into_iter()
                        .filter(|(t, _)| partial.is_empty() || t.to_lowercase().contains(&partial))
                        .filter(|(t, _)| !done.iter().any(|d| d.eq_ignore_ascii_case(t)))
                        .take(8)
                    {
                        let (ctx, done) = (ctx.clone(), done.clone());
                        let add = tag.clone();
                        chips = chips.child(
                            view()
                                .px_2()
                                .h(px(20.0))
                                .justify_center()
                                .rounded(move || theme().radius)
                                .bg(move || theme().muted)
                                .test_id(&format!("tag-{tag}"))
                                .on_press(move |_: &PressEvent| {
                                    let mut list = done.clone();
                                    list.push(add.clone());
                                    ctx.set_field(key, Some(Field::List(list)));
                                    ctx.fm_mount.update(|n| *n += 1);
                                })
                                .child(text(format!("{tag} {count}")).text_xs()),
                        );
                    }
                    chips.into_element()
                };
                column = column.child(dynamic(chips));
            }
            column
        };

        let mut body = view().gap_2().pt_2();
        body = body.child(text_field("Title", keys.title, "Title", false)).child(date_row);
        if let Some(slug) = keys.slug {
            body = body.child(text_field("Slug", slug, "From the file name when empty", true));
        }
        body = body.child(list_row("Tags", keys.tags, true));
        if let Some(categories) = keys.categories {
            body = body.child(list_row("Categories", categories, false));
        }
        body = body.child(text_field("Description", keys.description, "For listings and search engines", true));
        view()
            .pt_4()
            .pb_2()
            .border_b_1()
            .border_color(move || theme().border)
            .test_id("post-fields-panel")
            .child(header)
            .child(body)
            .into_element()
    }
}

/// The posts list of the sidebar, filtered by what is typed over it.
pub(super) fn posts_list(ctx: &Ctx) -> impl Fn() -> AnyElement + 'static {
    let ctx = ctx.clone();
    move || {
        let (posts, filter, site) = (ctx.posts, ctx.post_filter, ctx.site);
        let shown = move || {
            let filter = filter.get();
            posts.get().into_iter().enumerate().filter(|(_, p)| posts::matches(p, &filter)).collect::<Vec<(usize, Post)>>()
        };
        let items = move || {
            shown().into_iter().map(|(_, p)| TreeItem::new(format!("post:{}", p.path.display()), p.title.clone())).collect::<Vec<_>>()
        };
        let render = move |entry: &TreeEntry| {
            let path = entry.id.strip_prefix("post:").map(PathBuf::from);
            let post = path.and_then(|path| posts.with_untracked(|list| list.iter().find(|p| p.path == path).cloned()));
            let detail = post
                .map(|p| {
                    let mut parts = Vec::new();
                    if !p.date.is_empty() {
                        parts.push(p.date.clone());
                    }
                    if p.draft {
                        parts.push("draft".to_owned());
                    }
                    if !p.tags.is_empty() {
                        parts.push(p.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" "));
                    }
                    parts.join(" · ")
                })
                .unwrap_or_default();
            view()
                .gap_0p5()
                .child(text(entry.label.clone()).text_sm().truncate())
                .child(text(detail).text_xs().truncate().text_color(move || theme().muted_foreground))
        };
        let open = ctx.clone();
        let on_filter = ctx.clone();
        let empty = move || {
            let message = match (site.get(), posts.get().is_empty()) {
                (None, _) => format!("Not in a blog: open a {KNOWN} site"),
                (Some(_), true) => "No posts yet: New Post".to_owned(),
                _ if shown().is_empty() => "No posts match".to_owned(),
                _ => String::new(),
            };
            text(message).text_xs().px_3().py_2().text_color(move || theme().muted_foreground)
        };
        view()
            .flex_1()
            .child(
                view().px_2().pb_1().child(
                    field()
                        .default_value(filter.get_untracked())
                        .placeholder("Filter: words, #tag, draft")
                        .test_id("posts-filter")
                        .on_change(move |v: &str| on_filter.post_filter.set(v.to_owned()))
                        .on_submit(move |_: &str| {
                            if let Some(api) = on_filter.posts_ref.api::<TreeApi>() {
                                api.focus();
                            }
                        }),
                ),
            )
            .child(dynamic(empty))
            .child(
                tree()
                    .items(items)
                    .on_action(move |id: &SharedString| {
                        if let Some(path) = id.strip_prefix("post:") {
                            open.open_path(PathBuf::from(path));
                        }
                    })
                    .item_class("h-11 px-2 rounded-md justify-center selected:bg-accent focus-visible:ring-1 focus-visible:ring-ring")
                    .render_item(render)
                    .accessibility_label("Posts")
                    .component_ref(&ctx.posts_ref)
                    .test_id("posts")
                    .list_class("p-1")
                    .flex_1(),
            )
            .into_element()
    }
}
