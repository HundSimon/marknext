//! What a right click in the document is on, and what its menu does there.
//!
//! The click leaves a selection it is in alone; anywhere else it moves the
//! caret there first (an image is selected whole), so that the menu acts on
//! what was clicked. The copy a menu makes is the one Ctrl+C makes: the
//! editor's own cannot be asked for from outside it.

use std::path::{Path, PathBuf};

use nsh_base::rich_editor::{
    formats::{DomSerializer, slice_to_text},
    model::{Node, ResolvedPos, Slice},
    state::{NodeSelection, Selection, TextSelection},
};
use nsh_core::{Points, element::ClipboardItem, geometry::Point};
use serde_json::Value;

use super::{Document, assets, front, views};

/// What is under the pointer, or at the caret when a key asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Under {
    Selection,
    Link { href: String },
    Image { pos: usize, src: String },
    /// Text, with nothing selected.
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pointed {
    pub under: Under,
    pub in_table: bool,
}

fn image_src(node: &Node) -> Option<String> {
    (node.ty().name() == "image").then(|| node.attrs().get("src").and_then(Value::as_str).unwrap_or_default().to_owned())
}

/// Which side of a position is meant: what was clicked is on one of them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Before,
    After,
    Either,
}

fn link_at(at: &ResolvedPos, side: Side) -> Option<String> {
    let before = at.node_before().filter(|_| side != Side::After);
    let after = at.node_after().filter(|_| side != Side::Before);
    before
        .into_iter()
        .chain(after)
        .flat_map(|n| n.marks().to_vec())
        .find(|m| m.ty().name() == "link")
        .and_then(|m| m.attrs().get("href").and_then(Value::as_str).map(str::to_owned))
}

/// The HTML of a copied slice, with how far it is open on each side, so
/// that a paste into the document puts the same nodes back
/// (ProseMirror's `data-pm-slice`).
fn slice_html(serializer: &DomSerializer, slice: &Slice) -> String {
    let html = serializer.serialize_fragment(&slice.content);
    // Rows alone are no table to other programs.
    let (html, wrapped) = if html.starts_with("<tr") { (format!("<table><tbody>{html}</tbody></table>"), " -2") } else { (html, "") };
    let name_end = html.find(|c: char| c == '>' || c == '/' || c.is_whitespace());
    match name_end {
        Some(at) if html.starts_with('<') => {
            let data = format!(" data-pm-slice=\"{} {}{wrapped} []\"", slice.open_start, slice.open_end);
            format!("{}{data}{}", &html[..at], &html[at..])
        }
        _ => html,
    }
}

impl Document {
    /// What a right click at `page` is on, or what is at the selection
    /// when a key asked (`None`). `None` over the front matter's fields,
    /// which have menus of their own.
    pub fn point_at(&self, page: Option<Point<Points>>) -> Option<Pointed> {
        let side = match page {
            Some(page) => self.move_to(page)?,
            None => Side::Either,
        };
        let state = self.session.state();
        let selection = state.selection();
        let image = selection.as_node().and_then(|n| image_src(n.node()));
        let under = if let Some(src) = image {
            Under::Image { pos: selection.from(), src }
        } else if !selection.empty() {
            Under::Selection
        } else if let Some(href) = link_at(selection.resolved_head(), side) {
            Under::Link { href }
        } else {
            Under::Text
        };
        Some(Pointed { under, in_table: self.in_table() })
    }

    /// Puts the caret at `page`, or selects the image there, unless it is
    /// in the selection. Which side of the caret was clicked.
    fn move_to(&self, page: Point<Points>) -> Option<Side> {
        let state = self.session.state();
        let doc = state.doc();
        let pos = self.session.pos_at_page_coords(page)?;
        if front::end(doc).is_some_and(|end| pos < end) && !self.in_front_matter() {
            return None;
        }
        let inside = |pos: usize| {
            self.session.page_node_rect(pos).is_some_and(|r| {
                let (x, y) = (page.x - r.origin.x, page.y - r.origin.y);
                x >= Points(0.0) && x <= r.size.width && y >= Points(0.0) && y <= r.size.height
            })
        };
        let image = [Some(pos), pos.checked_sub(1)]
            .into_iter()
            .flatten()
            .find(|&at| doc.node_at(at).is_some_and(|n| image_src(&n).is_some()) && inside(at));
        let current = state.selection();
        if !current.empty() && current.from() <= pos && pos <= current.to() {
            return Some(Side::Either);
        }
        let side = match self.session.page_coords_at_pos(pos) {
            Some(caret) if page.x < caret.origin.x => Side::Before,
            _ => Side::After,
        };
        let selection = match image {
            Some(at) => NodeSelection::create(doc, at),
            None => match doc.resolve(pos) {
                Ok(at) if at.parent().ty().is_textblock() => TextSelection::create(doc, pos, None),
                Ok(at) => Selection::near(&at, 1),
                Err(_) => return None,
            },
        };
        let mut tr = state.tr();
        tr.set_selection(selection);
        tr.set_meta("addToHistory", Value::Bool(false));
        match state.apply(tr) {
            Ok(next) => self.session.update_state(next),
            Err(e) => log::warn!("{e:?}"),
        }
        Some(side)
    }

    /// The selection as Ctrl+C copies it; `None` when nothing is selected.
    pub fn copied(&self) -> Option<ClipboardItem> {
        let state = self.session.state();
        if state.selection().empty() {
            return None;
        }
        let mut slice = state.selection().content();
        for plugin in state.plugins() {
            slice = plugin.transform_copied(&state, slice);
        }
        let mut item = ClipboardItem::default();
        item.text = state.some_prop(|p| p.clipboard_text_serializer(&state, &slice)).unwrap_or_else(|| slice_to_text(&slice));
        item.html = Some(slice_html(&DomSerializer::from_schema(state.schema()), &slice));
        Some(item)
    }

    /// The file an image's `src` shows; `None` for one on the web, or when
    /// it is not there.
    pub fn image_file(&self, src: &str) -> Option<PathBuf> {
        let path = self.path().and_then(|p| std::path::absolute(p).ok());
        let file = self
            .site()
            .and_then(|s| s.image_file(path.as_deref(), src))
            .or_else(|| assets::path_of_url(&views::resolve(src, path.as_deref().and_then(Path::parent))));
        file.filter(|f| f.is_file())
    }

    /// The file or folder a link to `href` from the document means, with
    /// any `#heading` left out; `None` when it is no path or is not there.
    pub fn linked_file(&self, href: &str) -> Option<PathBuf> {
        let path = href.split(['#', '?']).next().filter(|p| !p.is_empty())?;
        let folder = self.path().and_then(|p| std::path::absolute(p).ok())?.parent()?.to_path_buf();
        // As written, then with its %20s read.
        let read = assets::path_of_url(&format!("file://{path}"));
        std::iter::once(PathBuf::from(path)).chain(read).map(|p| folder.join(p)).find(|p| p.exists())
    }

    /// The document's file is now at `path`: another name for the same
    /// file, with the edits and their history as they were.
    pub fn renamed(&self, path: PathBuf) {
        let stamp = super::Stamp::of(&path);
        let mut inner = self.lock();
        inner.set_path(Some(path));
        inner.stamp = stamp;
    }
}
