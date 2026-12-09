//! Writing for a blog: the front matter as fields at the top of the page
//! (in its raw block's place, [`crate::doc::front`]), the posts list in the
//! sidebar, and the commands that make, link and publish posts. All of it
//! follows the site the document is in ([`crate::blog`]); a document in no
//! site with front matter still gets the fields.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
};

use nsh_base::{CommandItem, TreeApi, TreeEntry, TreeItem, button, input, rich_editor::view::NodeViewCx, theme, tree};
use nsh_core::{
    element::{KeyOptions, KeyScope},
    keymap::{OverFocused, When},
    prelude::*,
};

use super::{Ctx, PaletteMode, Sidebar};
use crate::{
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
        self.count_words();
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

/// The width of the fields' labels.
const LABEL_WIDTH: f32 = 78.0;

/// A one-line field of the form.
fn field() -> nsh_base::Input {
    input()
        .submit_behavior(SubmitBehavior::Submit)
        .flex_1()
        .min_w(px(0.0))
        .h(px(28.0))
        .px_2()
        .text_sm()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
}

/// A small button of the form.
fn small_button(label: impl Into<SharedString>, id: &str, on_press: impl Fn() + 'static) -> impl IntoElement {
    ui::push_button(label, id, false, || false, on_press)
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

/// A row with a text field for `key`.
fn text_row(ctx: &Ctx, name: impl Into<SharedString>, key: impl Into<String>, value: String, placeholder: impl Into<String>, writes: Writes) -> View {
    let (ctx, key) = (ctx.clone(), key.into());
    let field_ref = element_ref();
    let id = format!("post-{key}");
    row().child(label(name, Some(field_ref))).child(
        field()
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
fn list_row(ctx: &Ctx, name: &'static str, key: &'static str, value: Vec<String>, known: fn(&[Post]) -> Vec<(String, usize)>) -> View {
    // The field's text, which the form controls so completion can set it
    // whole (the caret then at its end).
    let typed = signal(value.join(", "));
    let focused = signal(false);
    let field_ref = element_ref();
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
    let input = field()
        .value(move || typed.get())
        .placeholder("Comma between them")
        .element_ref(&field_ref)
        .test_id(&format!("post-{key}"))
        .on_focus(move || focused.set(true))
        .on_blur(move || focused.set(false))
        .on_change(move |v: &str| {
            typed.set(v.to_owned());
            on_change.set_field(key, Some(Field::List(terms(v))));
        });
    // The terms the post lacks, the most used first, narrowed by the one
    // being typed; the one Tab takes is marked.
    let chips = {
        let put = put.clone();
        move || {
            let typed_now = typed.get_untracked();
            let (completing, list) = suggestions.get();
            if list.is_empty() {
                return view().into_element();
            }
            let mut chips = row().flex_wrap().pl(px(LABEL_WIDTH + 8.0));
            for (i, (term, count)) in list.into_iter().take(8).enumerate() {
                let next = known_terms.with_untracked(|known| posts::complete(known, &typed_now, &term));
                let tab = completing && i == 0;
                let mut chip = button()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .h(px(22.0))
                    .rounded(move || theme().radius)
                    .bg(move || theme().muted)
                    .hover(|s| s.bg(theme().accent))
                    .active(|s| s.opacity(0.75))
                    .focus_visible(|s| s.border_color(theme().ring))
                    .test_id(&format!("{key}-{term}"))
                    .accessibility_label(Some(SharedString::from(format!("Add {term}"))))
                    .on_press({
                        let put = put.clone();
                        move || put(next.clone())
                    })
                    .child(text(format!("{term} {count}")).text_xs());
                if tab {
                    chip = chip
                        .border_1()
                        .border_color(move || theme().primary)
                        .child(text("Tab").text_xs().text_color(move || theme().muted_foreground));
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
        return Some(row().child(label(key, None)).child(text(shown).text_xs().truncate().flex_1().text_color(move || theme().muted_foreground)));
    }
    Some(match value {
        Field::Bool(on) => {
            let (ctx, id, name) = (ctx.clone(), format!("post-{key}"), key.clone());
            row().child(label(name, None)).child(ui::toggle_button(on.to_string(), &id, None, move || on, move || {
                ctx.set_field(&key, Some(Field::Bool(!on)));
                ctx.fm_mount.update(|n| *n += 1);
            }))
        }
        Field::List(items) => text_row(ctx, key.clone(), key, items.join(", "), "Comma between them", Writes::List),
        Field::Date(date) => text_row(ctx, key.clone(), key, date, "", Writes::Date),
        Field::Number(number) => text_row(ctx, key.clone(), key, number, "", Writes::Number),
        Field::Text(value) => text_row(ctx, key.clone(), key, value, "", Writes::Text),
    })
}

/// What front matter shows as in the page ([`front::set_form`]): its
/// fields, made again when it changes other than through them.
pub(super) fn front_matter_form(ctx: &Ctx) -> front::Form {
    let ctx = ctx.clone();
    Rc::new(move |_: &NodeViewCx| {
        let ctx = ctx.clone();
        let generation = std::cell::Cell::new(0u64);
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

/// The post's fields: title, date and draft, slug, tags, categories and
/// description in the keys its generator reads, then its other keys.
fn fields(ctx: &Ctx, site: Option<&Site>, generation: u64) -> AnyElement {
    let fm = ctx.document.front_matter();
    let keys = ctx.keys();
    let get = |key: &str| fm.as_ref().and_then(|f| f.get(key));
    let path = ctx.document.path().and_then(|p| std::path::absolute(p).ok());
    let draft = match (site, &path) {
        (Some(site), Some(path)) => site.is_draft(path, fm.as_ref()),
        _ => keys.draft.and_then(get).is_some_and(|v| v.truthy()),
    };

    let date_row = {
        let date_key = keys.date;
        let value = get(date_key).map(|v| v.text()).unwrap_or_default();
        let style = time::style_of(&value).unwrap_or(site.map_or(time::Style::Day, |s| s.kind.date_style()));
        let now = ctx.clone();
        let mut date_row = text_row(ctx, "Date", date_key, value, time::format(&time::now(), style), Writes::Date).child(small_button("Now", "post-date-now", move || {
            now.set_field(date_key, Some(Field::Date(time::format(&time::now(), style))));
            now.fm_mount.update(|n| *n += 1);
        }));
        match keys.draft {
            Some(draft_key) => {
                let toggle = ctx.clone();
                date_row = date_row.child(ui::toggle_button(
                    if draft { "Draft: on" } else { "Draft: off" },
                    "post-draft",
                    None,
                    move || draft,
                    move || {
                        toggle.set_field(draft_key, Some(Field::Bool(!draft)));
                        toggle.fm_mount.update(|n| *n += 1);
                    },
                ));
            }
            None if draft => date_row = date_row.child(text("In the drafts folder").text_xs().text_color(move || theme().muted_foreground)),
            None => {}
        }
        date_row
    };

    let text_of = |key: &str| get(key).map(|v| v.text()).unwrap_or_default();
    let list_of = |key: &str| get(key).map(|v| v.list()).unwrap_or_default();
    let mut form = view()
        .key(format!("post-fields-{generation}"))
        .gap_2()
        .pb_4()
        .border_b_1()
        .border_color(move || theme().border)
        .test_id("post-fields")
        // A press between the fields is the form's, not the text's: the
        // editor would take it as a click in the front matter.
        .on_press(|_: &PressEvent| {})
        .child(text_row(ctx, "Title", keys.title, text_of(keys.title), "Title", Writes::Text))
        .child(date_row);
    if let Some(slug) = keys.slug {
        form = form.child(text_row(ctx, "Slug", slug, text_of(slug), "From the file name when empty", Writes::TextOrNone));
    }
    form = form.child(list_row(ctx, "Tags", keys.tags, list_of(keys.tags), posts::tags));
    if let Some(categories) = keys.categories {
        form = form.child(list_row(ctx, "Categories", categories, list_of(categories), posts::categories));
    }
    form = form.child(text_row(
        ctx,
        "Description",
        keys.description,
        text_of(keys.description),
        "For listings and search engines",
        Writes::TextOrNone,
    ));
    if let Some(fm) = &fm {
        let shown = [Some(keys.title), Some(keys.date), keys.draft, keys.slug, Some(keys.tags), keys.categories, Some(keys.description)];
        for key in fm.keys() {
            if !shown.contains(&Some(key.as_str()))
                && let Some(other) = other_row(ctx, fm, key)
            {
                form = form.child(other);
            }
        }
        if fm.has_more() {
            form = form.child(
                text("More is in the text: Edit Front Matter as Text in the palette shows it").text_xs().text_color(move || theme().muted_foreground),
            );
        }
    }
    form.into_element()
}

/// The posts list of the sidebar, filtered by what is typed over it.
pub(super) fn posts_list(ctx: &Ctx) -> impl Fn() -> AnyElement + 'static {
    let ctx = ctx.clone();
    move || {
        let (posts, filter, site) = (ctx.posts, ctx.post_filter, ctx.site);
        // Pre-format each post's subtitle once per scan so row rendering is O(1).
        let details = computed(move || {
            posts.with(|list| {
                list.iter()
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
                        (SharedString::from(format!("post:{}", p.path.display())), SharedString::from(parts.join(" · ")))
                    })
                    .collect::<HashMap<SharedString, SharedString>>()
            })
        });
        // Filter once per query/post change; shared by the tree and empty state.
        let filtered_items = computed(move || {
            let query = filter.get();
            posts.with(|list| {
                list.iter()
                    .filter(|p| posts::matches(p, &query))
                    .map(|p| TreeItem::new(format!("post:{}", p.path.display()), p.title.clone()))
                    .collect::<Vec<_>>()
            })
        });
        let render = move |entry: &TreeEntry| {
            let detail = details.with_untracked(|map| map.get(&entry.id).cloned().unwrap_or_default());
            view()
                .gap_0p5()
                .child(text(entry.label.clone()).text_sm().truncate())
                .child(text(detail).text_xs().truncate().text_color(move || theme().muted_foreground))
        };
        let open = ctx.clone();
        let on_filter = ctx.clone();
        let empty_message = computed(move || match (site.with(Option::is_some), posts.with(Vec::is_empty)) {
            (false, _) => Some(format!("Not in a blog: open a {KNOWN} site")),
            (true, true) => Some("No posts yet: New Post".to_owned()),
            _ if filtered_items.with(Vec::is_empty) => Some("No posts match".to_owned()),
            _ => None,
        });
        view()
            .flex_1()
            .child(
                view().px_2().pt_2().pb_1().child(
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
            .child(when(
                move || empty_message.with(Option::is_some),
                move || {
                    text(move || empty_message.get().unwrap_or_default())
                        .text_xs()
                        .px_3()
                        .py_2()
                        .text_color(move || theme().muted_foreground)
                },
            ))
            .child(
                tree()
                    .items(move || filtered_items.get())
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
