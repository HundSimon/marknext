//! How some nodes show in the editor: images from paths relative to the
//! document, and math blocks typeset.
//!
//! A math block is a raw block holding its source (`$$ … $$`). While the
//! caret is elsewhere it shows the formula, typeset by nsh's text view;
//! a press on it, or the caret coming in with the arrows, shows the source
//! to edit with the formula under it, as Typora does. The [`editing`]
//! plugin marks the math block the caret is in. Front matter shows as the
//! fields the window makes ([`super::front`]), and as its source while the
//! caret is in it.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::Arc,
};

use nsh_base::{
    MarkdownOptions,
    rich_editor::{
        model::Node,
        state::{Decoration, DecorationKind, DecorationSet, EditorState, Plugin, PluginKey, PluginSpec, TextSelection},
        view::{NodeView, NodeViewCx, NodeViews},
    },
    text_view,
};
use nsh_core::prelude::*;
use serde_json::{Value, json};

use crate::markdown::{RAW_BLOCK, raw_kind};

/// The class the math block the caret is in gets.
const EDITING: &str = "marknext-editing ring-1 ring-border";

/// The look of front matter's source while it is edited as text: the
/// block itself has none, as its fields are part of the page.
const FRONT_MATTER_SOURCE: &str = "px-4 py-3 rounded-md bg-(--code) font-mono text-sm leading-6 text-muted-foreground";

/// The URL an image's `src` shows, for the document as it is when asked.
pub type Resolve = Arc<dyn Fn(&str) -> String + Send + Sync>;

/// The node views of a document whose images `resolve` finds.
pub fn node_views(resolve: Resolve) -> NodeViews {
    NodeViews::new().with("image", Arc::new(ImageView { resolve })).with(RAW_BLOCK, Arc::new(RawView))
}

/// A `file://` URL of `path`, its bytes outside the unreserved set escaped.
pub fn file_url(path: &Path) -> String {
    file_url_of(&path.to_string_lossy(), cfg!(windows))
}

/// `file_url` of a path's text; `windows` paths have drive letters and
/// `\` between parts (`C:\notes\a.png` is `file:///C:/notes/a.png`).
fn file_url_of(path: &str, windows: bool) -> String {
    let mut path = path.to_owned();
    if windows {
        path = path.replace('\\', "/");
        // A verbatim path (`\\?\C:\…`, as `canonicalize` gives) is a plain one here.
        if let Some(rest) = path.strip_prefix("//?/") {
            path = rest.to_owned();
        }
        if path.as_bytes().get(1) == Some(&b':') {
            path.insert(0, '/');
        }
    }
    let mut out = String::from("file://");
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Where an image's `src` points: URLs as they are, paths from the
/// document's folder.
pub fn resolve(src: &str, folder: Option<&Path>) -> String {
    if src.contains("://") || src.starts_with("data:") {
        return src.to_owned();
    }
    let path = Path::new(src);
    match folder {
        Some(_) if path.is_absolute() => file_url(path),
        Some(folder) => file_url(&folder.join(path)),
        None => src.to_owned(),
    }
}

struct ImageView {
    resolve: Resolve,
}

impl NodeView for ImageView {
    fn create(&self, cx: &NodeViewCx, _: &Node) -> AnyElement {
        let (current, selected) = (cx.node(), cx.selected());
        let resolve = self.resolve.clone();
        let meta = computed(move || {
            let node = current.get();
            let attrs = node.attrs();
            let src = attrs.get("src").and_then(Value::as_str).unwrap_or_default().to_owned();
            let alt = attrs.get("alt").and_then(Value::as_str).unwrap_or_default().to_owned();
            let url = resolve(&src);
            (src, alt, url)
        });
        let natural = signal(None::<(f32, f32)>);
        let failed = signal(false);
        let generation = std::rc::Rc::new(std::cell::Cell::new(0u64));
        {
            let generation = generation.clone();
            effect(move || {
                let (src, _, url) = meta.get();
                let next_gen = generation.get() + 1;
                generation.set(next_gen);
                natural.set(None);
                failed.set(false);
                if src.is_empty() {
                    return;
                }
                let generation = generation.clone();
                spawn(async move {
                    match image_size(url).await {
                        Ok(size) if generation.get() == next_gen => {
                            natural.set(Some((size.width.0 as f32, size.height.0 as f32)));
                        }
                        Err(_) if generation.get() == next_gen => failed.set(true),
                        _ => {}
                    }
                });
            });
        }
        // Its own size, narrowed to the text column's width (which can be
        // changed) with its proportions kept.
        let size = move || match natural.get() {
            Some((w, h)) if w > 0.0 && h > 0.0 => (w, w / h),
            _ => (0.0, 1.0),
        };
        view()
            .child(
                image(move || meta.with(|m| m.2.clone()))
                    .label(move || meta.with(|m| m.1.clone()))
                    .app_class(move || SharedString::from(if selected.get() { "ring-2 ring-ring" } else { "" }))
                    .w(move || px(size().0))
                    .max_w(relative(1.0))
                    .aspect_ratio(move || size().1),
            )
            .child(when(failed, move || {
                view()
                    .flex_row()
                    .items_center()
                    .px_2()
                    .py_1()
                    .rounded(move || nsh_base::theme().radius)
                    .bg(move || nsh_base::theme().muted)
                    .child(
                        text(move || meta.with(|m| format!("Image not found: {}", m.0)))
                            .text_xs()
                            .text_color(move || nsh_base::theme().muted_foreground),
                    )
            }))
            .into_element()
    }

    fn update(&self, _: &Node, _: &[Decoration]) -> bool {
        true
    }
}

struct RawView;

fn kind(node: &Node) -> Option<&str> {
    node.attrs().get("kind").and_then(Value::as_str)
}

/// Raw blocks that show something other than their source while the caret
/// is elsewhere: math typeset, front matter summed up in a line, the
/// summary divider as a rule.
fn folds(node: &Node) -> bool {
    matches!(kind(node), Some(raw_kind::MATH | raw_kind::FRONT_MATTER | raw_kind::SUMMARY))
}

/// What front matter says in one line: its title and how many keys it has.
fn front_matter_line(text: &str) -> String {
    match crate::blog::frontmatter::FrontMatter::parse(text) {
        Some(fm) => {
            let title = fm.get("title").map(|t| t.text()).filter(|t| !t.is_empty());
            let keys = match fm.len() {
                1 => "1 key".to_owned(),
                n => format!("{n} keys"),
            };
            match title {
                Some(title) => format!("Front matter · {title} · {keys}"),
                None => format!("Front matter · {keys}"),
            }
        }
        None => "Front matter".to_owned(),
    }
}

impl NodeView for RawView {
    fn create(&self, cx: &NodeViewCx, node: &Node) -> AnyElement {
        let content = cx.take_content();
        let source = view().flex_1();
        let source = match content {
            Some(content) => source.child(content),
            None => source,
        };
        if !folds(node) {
            return source.into_element();
        }
        let shown_kind = kind(node).unwrap_or_default().to_owned();
        let (current, decorations) = (cx.node(), cx.decorations());
        let editing = move || {
            decorations.get().iter().any(|d| match &d.kind {
                DecorationKind::Node { attrs } => attrs.get("class").and_then(Value::as_str) == Some(EDITING),
                _ => false,
            })
        };
        let options = MarkdownOptions { math: true, ..Default::default() };
        // A press on the formula puts the caret in its source.
        let (session, get_pos) = (cx.session.clone(), cx.get_pos());
        let edit = move |_: &PressEvent| {
            let Some(pos) = get_pos() else { return };
            let state = session.state();
            let mut tr = state.tr();
            tr.set_selection(TextSelection::create(state.doc(), pos + 1, None));
            let _ = session.dispatch(tr);
            session.focus();
        };
        let muted = move || nsh_base::theme().muted_foreground;
        // Front matter is its fields, from the window ([`super::front`]);
        // its source shows, as code, only while the caret is in it.
        if shown_kind == raw_kind::FRONT_MATTER
            && let Some(form) = super::front::form(cx)
        {
            return view()
                .child(source.app_class(move || SharedString::from(if editing() { FRONT_MATTER_SOURCE } else { "hidden" })))
                .child(view().app_class(move || SharedString::from(if editing() { "hidden" } else { "" })).child(form))
                .into_element();
        }
        let folded: AnyElement = match shown_kind.as_str() {
            raw_kind::FRONT_MATTER => view()
                .flex_row()
                .on_press(edit)
                .test_id("front-matter-line")
                .child(text(move || front_matter_line(&current.get().text_content())).text_xs().truncate().text_color(muted))
                .into_element(),
            raw_kind::SUMMARY => {
                let rule = || view().flex_1().h(px(1.0)).bg(move || nsh_base::theme().border);
                view()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .on_press(edit)
                    .child(rule())
                    .child(text("Summary ends here").text_xs().text_color(muted))
                    .child(rule())
                    .into_element()
            }
            _ => view()
                .items_center()
                .on_press(edit)
                .child(text_view().markdown(move || Some(SharedString::from(current.get().text_content()))).options(options))
                .into_element(),
        };
        // Math shows its formula under the source being edited; the others
        // show either.
        let math = shown_kind == raw_kind::MATH;
        let shown_as = if shown_kind == raw_kind::FRONT_MATTER { FRONT_MATTER_SOURCE } else { "" };
        view()
            .gap_2()
            .child(source.app_class(move || SharedString::from(if editing() { shown_as } else { "hidden" })))
            .child(view().app_class(move || SharedString::from(if math || !editing() { "" } else { "hidden" })).child(folded))
            .into_element()
    }

    fn editable_content_slot(&self) -> bool {
        true
    }

    /// A raw block keeps its element as its text changes: its kind, which
    /// decides its look, does not change.
    fn update(&self, _: &Node, _: &[Decoration]) -> bool {
        true
    }
}

/// Marks the raw block that folds (math, front matter, the summary
/// divider) the caret is in, so it shows its source.
struct Editing;

fn key() -> PluginKey {
    PluginKey::new("marknext-math-editing")
}

impl PluginSpec for Editing {
    fn key(&self) -> PluginKey {
        key()
    }

    fn decorations(&self, state: &EditorState) -> Option<DecorationSet> {
        let head = state.selection().resolved_head();
        let depth = (1..=head.depth).rev().find(|&d| {
            let node = head.node(d);
            node.ty().name() == RAW_BLOCK && folds(node)
        })?;
        let attrs = BTreeMap::from([("class".to_owned(), json!(EDITING))]);
        Some(DecorationSet::create(state.doc(), vec![Decoration::node(head.before(depth), head.after(depth), attrs)]))
    }
}

pub fn editing() -> Plugin {
    Arc::new(Editing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_images_resolve_from_the_documents_folder() {
        let folder = Path::new("/home/a b/notes");
        assert_eq!(resolve("assets/x.png", Some(folder)), "file:///home/a%20b/notes/assets/x.png");
        assert_eq!(resolve("/tmp/y.png", Some(folder)), "file:///tmp/y.png");
        assert_eq!(resolve("https://e.com/z.png", Some(folder)), "https://e.com/z.png");
        assert_eq!(resolve("x.png", None), "x.png");
        assert_eq!(file_url_of(r"C:\Users\a b\x.png", true), "file:///C:/Users/a%20b/x.png");
        assert_eq!(file_url_of(r"\\?\D:\n\y.png", true), "file:///D:/n/y.png");
    }
}
