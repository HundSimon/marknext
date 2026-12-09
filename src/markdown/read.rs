//! Markdown syntax trees into editor nodes, with the spelling of each
//! construct taken from the source bytes.

use std::collections::HashMap;

use markdown::mdast::{self, AlignKind, ReferenceKind};
use nsh_base::rich_editor::model::{Attrs, Fragment, Mark, Node, Schema};
use serde_json::Value;

use super::schema::{RAW_BLOCK, RAW_INLINE};

/// A link or image definition: `[label]: url "title"`.
#[derive(Debug, Clone)]
pub struct Definition {
    pub url: String,
    pub title: Option<String>,
}

/// Definitions by normalized label.
pub type Definitions = HashMap<String, Definition>;

/// Labels match case-insensitively with whitespace collapsed.
pub fn normalize_label(label: &str) -> String {
    label.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Collects every definition under `node`.
pub fn collect_definitions(node: &mdast::Node, into: &mut Definitions) {
    if let mdast::Node::Definition(d) = node {
        into.entry(normalize_label(&d.identifier))
            .or_insert(Definition { url: d.url.clone(), title: d.title.clone() });
    }
    for child in node.children().into_iter().flatten() {
        collect_definitions(child, into);
    }
}

fn attrs(pairs: &[(&str, Value)]) -> Attrs {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect()
}

fn opt(value: Option<&str>) -> Value {
    value.map_or(Value::Null, Value::from)
}

/// The kinds of raw blocks.
pub mod raw_kind {
    pub const FRONT_MATTER: &str = "frontMatter";
    pub const MATH: &str = "math";
    pub const HTML: &str = "html";
    pub const DEFINITION: &str = "definition";
    pub const FOOTNOTE: &str = "footnote";
    /// A site generator's template tags: a paragraph of shortcodes alone,
    /// or one in a line of text.
    pub const SHORTCODE: &str = "shortcode";
    /// The comment that ends a post's summary (`<!--more-->`).
    pub const SUMMARY: &str = "summary";
    pub const OTHER: &str = "other";

    /// Whether `html` is a summary divider of a generator.
    pub fn is_summary(html: &str) -> bool {
        let inner = html.trim().strip_prefix("<!--").and_then(|s| s.strip_suffix("-->")).map(str::trim);
        matches!(inner, Some("more" | "truncate" | "excerpt"))
    }
}

/// `source` with its backslash escapes taken out, as text.
fn unescape(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek().is_some_and(|n| n.is_ascii_punctuation()) {
            continue;
        }
        out.push(c);
    }
    out
}

pub struct Reader<'a> {
    pub schema: &'a Schema,
    /// The whole text the positions point into.
    pub text: &'a str,
    pub definitions: &'a Definitions,
}

impl Reader<'_> {
    fn source(&self, node: &mdast::Node) -> &str {
        node.position().map_or("", |p| &self.text[p.start.offset..p.end.offset])
    }

    fn node(&self, name: &str, attrs: Attrs, content: Vec<Node>) -> Option<Node> {
        self.schema.node(name, Some(attrs), Fragment::from(content), Vec::new()).ok()
    }

    pub fn raw_block(&self, kind: &str, language: Option<&str>, text: &str) -> Node {
        let text = text.replace("\r\n", "\n");
        let content = if text.is_empty() { Vec::new() } else { vec![self.schema.text(&text, Vec::new())] };
        self.node(RAW_BLOCK, attrs(&[("kind", Value::from(kind)), ("language", opt(language))]), content)
            .expect("a raw block takes text")
    }

    /// The nodes for one block-level syntax node.
    pub fn block(&self, node: &mdast::Node) -> Vec<Node> {
        let raw = |kind, language| vec![self.raw_block(kind, language, self.source(node))];
        let built = match node {
            mdast::Node::Yaml(_) => return raw(raw_kind::FRONT_MATTER, Some("yaml")),
            mdast::Node::Toml(_) => return raw(raw_kind::FRONT_MATTER, Some("toml")),
            mdast::Node::Math(_) => return raw(raw_kind::MATH, Some("latex")),
            mdast::Node::Html(h) if raw_kind::is_summary(&h.value) => return raw(raw_kind::SUMMARY, Some("html")),
            mdast::Node::Html(_) => return raw(raw_kind::HTML, Some("html")),
            mdast::Node::Paragraph(_) if crate::blog::shortcodes::only_tags(self.source(node)) => return raw(raw_kind::SHORTCODE, None),
            mdast::Node::Definition(_) => return raw(raw_kind::DEFINITION, None),
            mdast::Node::FootnoteDefinition(_) => return raw(raw_kind::FOOTNOTE, Some("markdown")),
            mdast::Node::Paragraph(p) => self.node("paragraph", Attrs::new(), self.inlines(&p.children, &[])),
            mdast::Node::Heading(h) => {
                let setext = !self.source(node).trim_start().starts_with('#');
                self.node(
                    "heading",
                    attrs(&[("level", Value::from(h.depth)), ("setext", Value::from(setext))]),
                    self.inlines(&h.children, &[]),
                )
            }
            mdast::Node::Blockquote(q) => self.node("blockquote", Attrs::new(), self.blocks(&q.children)),
            mdast::Node::Code(c) => {
                let source = self.source(node).trim_start_matches([' ', '\t']);
                let fence: String = match source.chars().next() {
                    Some(ch @ ('`' | '~')) => source.chars().take_while(|&c| c == ch).collect(),
                    _ => "indent".into(),
                };
                let content = self.text(&c.value, &[]);
                self.node(
                    "codeBlock",
                    attrs(&[("language", opt(c.lang.as_deref())), ("meta", opt(c.meta.as_deref())), ("fence", Value::from(fence))]),
                    content,
                )
            }
            mdast::Node::ThematicBreak(_) => {
                let marker: String = self.source(node).chars().filter(|c| !c.is_whitespace()).collect();
                self.node("horizontalRule", attrs(&[("marker", Value::from(marker))]), Vec::new())
            }
            mdast::Node::List(list) => self.list(node, list),
            mdast::Node::Table(table) => self.table(node, table),
            _ => None,
        };
        built.map_or_else(|| raw(raw_kind::OTHER, None), |n| vec![n])
    }

    pub fn blocks(&self, nodes: &[mdast::Node]) -> Vec<Node> {
        nodes.iter().flat_map(|n| self.block(n)).collect()
    }

    fn list(&self, node: &mdast::Node, list: &mdast::List) -> Option<Node> {
        let source = self.source(node).trim_start();
        let checked = |i: &mdast::Node| matches!(i, mdast::Node::ListItem(item) if item.checked.is_some());
        let tasks = list.children.iter().all(checked);
        // The schema has no list mixing tasks and plain items.
        if !tasks && list.children.iter().any(checked) {
            return None;
        }
        let mut items = Vec::new();
        for item in &list.children {
            let mdast::Node::ListItem(li) = item else { continue };
            let mut content = self.blocks(&li.children);
            if content.first().is_none_or(|n| n.ty().name() != "paragraph") {
                content.insert(0, self.node("paragraph", Attrs::new(), Vec::new())?);
            }
            let (name, attrs) = if tasks {
                ("taskItem", attrs(&[("checked", Value::from(li.checked.unwrap_or(false)))]))
            } else {
                ("listItem", Attrs::new())
            };
            items.push(self.node(name, attrs, content)?);
        }
        let spread = Value::from(list.spread);
        if list.ordered {
            let delimiter = source.trim_start_matches(|c: char| c.is_ascii_digit()).chars().next().unwrap_or('.');
            self.node(
                "orderedList",
                attrs(&[("start", Value::from(list.start.unwrap_or(1))), ("delimiter", Value::from(delimiter.to_string())), ("spread", spread)]),
                items,
            )
        } else {
            let bullet = source.chars().next().unwrap_or('-').to_string();
            let name = if tasks { "taskList" } else { "bulletList" };
            self.node(name, attrs(&[("bullet", Value::from(bullet)), ("spread", spread)]), items)
        }
    }

    fn table(&self, node: &mdast::Node, table: &mdast::Table) -> Option<Node> {
        let compact = self.source(node).lines().nth(1).is_some_and(|line| !line.trim().contains(' '));
        let align: Vec<Value> = table
            .align
            .iter()
            .map(|a| match a {
                AlignKind::Left => Value::from("left"),
                AlignKind::Right => Value::from("right"),
                AlignKind::Center => Value::from("center"),
                AlignKind::None => Value::Null,
            })
            .collect();
        let mut rows = Vec::new();
        for (r, row) in table.children.iter().enumerate() {
            let mdast::Node::TableRow(row) = row else { continue };
            let mut cells = Vec::new();
            for cell in &row.children {
                let mdast::Node::TableCell(cell) = cell else { continue };
                let paragraph = self.node("paragraph", Attrs::new(), self.inlines(&cell.children, &[]))?;
                let name = if r == 0 { "tableHeader" } else { "tableCell" };
                cells.push(self.node(name, Attrs::new(), vec![paragraph])?);
            }
            rows.push(self.node("tableRow", Attrs::new(), cells)?);
        }
        self.node("table", attrs(&[("align", Value::from(align)), ("compact", Value::from(compact))]), rows)
    }

    fn mark(&self, name: &str, attrs: Attrs) -> Option<Mark> {
        self.schema.mark(name, Some(attrs)).ok()
    }

    fn with(&self, marks: &[Mark], mark: Option<Mark>) -> Vec<Mark> {
        match mark {
            Some(mark) => mark.add_to_set(marks),
            None => marks.to_vec(),
        }
    }

    fn text(&self, text: &str, marks: &[Mark]) -> Vec<Node> {
        if text.is_empty() { Vec::new() } else { vec![self.schema.text(&text.replace("\r\n", "\n"), marks.to_vec())] }
    }

    fn raw_inline(&self, node: &mdast::Node, marks: &[Mark]) -> Vec<Node> {
        let kind = match node {
            mdast::Node::InlineMath(_) => "math",
            mdast::Node::FootnoteReference(_) => "footnote",
            mdast::Node::Html(_) => "html",
            _ => "other",
        };
        let marks = self.with(marks, self.mark(RAW_INLINE, attrs(&[("kind", Value::from(kind))])));
        self.text(&self.source(node).replace("\r\n", "\n"), &marks)
    }

    fn reference(&self, kind: &ReferenceKind, label: &str) -> [(&'static str, Value); 2] {
        let kind = match kind {
            ReferenceKind::Full => "full",
            ReferenceKind::Collapsed => "collapsed",
            ReferenceKind::Shortcut => "shortcut",
        };
        [("reference", Value::from(label)), ("referenceKind", Value::from(kind))]
    }

    pub fn inlines(&self, nodes: &[mdast::Node], marks: &[Mark]) -> Vec<Node> {
        let plain = |n: &mdast::Node| matches!(n, mdast::Node::Text(_) | mdast::Node::Html(_));
        let mut out = Vec::new();
        let mut i = 0;
        while i < nodes.len() {
            if plain(&nodes[i]) {
                let start = i;
                while i < nodes.len() && plain(&nodes[i]) {
                    i += 1;
                }
                self.plain_run(&nodes[start..i], marks, &mut out);
            } else {
                self.inline(&nodes[i], marks, &mut out);
                i += 1;
            }
        }
        out
    }

    /// Text and inline HTML side by side, with the template tags in them
    /// (`{{< ref "a.md" >}}`, which the parser reads as text and HTML)
    /// taken out as raw source.
    fn plain_run(&self, nodes: &[mdast::Node], marks: &[Mark], out: &mut Vec<Node>) {
        let ranges: Option<Vec<(usize, usize)>> = nodes.iter().map(|n| n.position().map(|p| (p.start.offset, p.end.offset))).collect();
        let found = ranges.as_ref().and_then(|r| {
            let (from, to) = (r.first()?.0, r.last()?.1);
            let found: Vec<(usize, usize)> =
                crate::blog::shortcodes::spans(&self.text[from..to]).into_iter().map(|(a, b)| (a + from, b + from)).collect();
            (!found.is_empty()).then_some(found)
        });
        let (Some(ranges), Some(found)) = (ranges, found) else {
            for node in nodes {
                self.inline(node, marks, out);
            }
            return;
        };
        // The nodes, or the parts of them, between `from` and `to`.
        let segment = |from: usize, to: usize, out: &mut Vec<Node>| {
            for (node, &(start, end)) in nodes.iter().zip(&ranges) {
                let (a, b) = (start.max(from), end.min(to));
                if a >= b {
                    continue;
                }
                if (a, b) == (start, end) {
                    self.inline(node, marks, out);
                } else if matches!(node, mdast::Node::Text(_)) {
                    out.extend(self.text(&unescape(&self.text[a..b]), marks));
                } else {
                    let html = self.with(marks, self.mark(RAW_INLINE, attrs(&[("kind", Value::from("html"))])));
                    out.extend(self.text(&self.text[a..b], &html));
                }
            }
        };
        let tag = self.with(marks, self.mark(RAW_INLINE, attrs(&[("kind", Value::from(raw_kind::SHORTCODE))])));
        let mut at = ranges[0].0;
        for (from, to) in found {
            segment(at, from, out);
            out.extend(self.text(&self.text[from..to], &tag));
            at = to;
        }
        segment(at, ranges[ranges.len() - 1].1, out);
    }

    fn inline(&self, node: &mdast::Node, marks: &[Mark], out: &mut Vec<Node>) {
        {
            match node {
                mdast::Node::Text(t) => out.extend(self.text(&t.value, marks)),
                mdast::Node::Emphasis(e) => {
                    let marker = self.source(node).chars().next().unwrap_or('*').to_string();
                    let marks = self.with(marks, self.mark("italic", attrs(&[("marker", Value::from(marker))])));
                    out.extend(self.inlines(&e.children, &marks));
                }
                mdast::Node::Strong(s) => {
                    let marker: String = self.source(node).chars().take(2).collect();
                    let marks = self.with(marks, self.mark("bold", attrs(&[("marker", Value::from(marker))])));
                    out.extend(self.inlines(&s.children, &marks));
                }
                mdast::Node::Delete(d) => {
                    let marks = self.with(marks, self.mark("strike", Attrs::new()));
                    out.extend(self.inlines(&d.children, &marks));
                }
                mdast::Node::InlineCode(c) => {
                    let marks = self.with(marks, self.mark("code", Attrs::new()));
                    out.extend(self.text(&c.value, &marks));
                }
                mdast::Node::Link(l) => {
                    let source = self.source(node);
                    let autolink = !source.starts_with('[');
                    let link = self.mark(
                        "link",
                        attrs(&[("href", Value::from(l.url.as_str())), ("title", opt(l.title.as_deref())), ("autolink", Value::from(autolink))]),
                    );
                    out.extend(self.inlines(&l.children, &self.with(marks, link)));
                }
                mdast::Node::LinkReference(l) => {
                    let Some(def) = self.definitions.get(&normalize_label(&l.identifier)) else {
                        out.extend(self.raw_inline(node, marks));
                        return;
                    };
                    let label = l.label.as_deref().unwrap_or(&l.identifier);
                    let mut a = attrs(&[("href", Value::from(def.url.as_str())), ("title", opt(def.title.as_deref()))]);
                    a.extend(self.reference(&l.reference_kind, label).map(|(k, v)| (k.to_owned(), v)));
                    let link = self.mark("link", a);
                    out.extend(self.inlines(&l.children, &self.with(marks, link)));
                }
                mdast::Node::Image(i) => {
                    let a = attrs(&[("src", Value::from(i.url.as_str())), ("alt", Value::from(i.alt.as_str())), ("title", opt(i.title.as_deref()))]);
                    if let Ok(image) = self.schema.node("image", Some(a), Fragment::empty(), marks.to_vec()) {
                        out.push(image);
                    }
                }
                mdast::Node::ImageReference(i) => {
                    let Some(def) = self.definitions.get(&normalize_label(&i.identifier)) else {
                        out.extend(self.raw_inline(node, marks));
                        return;
                    };
                    let label = i.label.as_deref().unwrap_or(&i.identifier);
                    let mut a = attrs(&[("src", Value::from(def.url.as_str())), ("alt", Value::from(i.alt.as_str())), ("title", opt(def.title.as_deref()))]);
                    a.extend(self.reference(&i.reference_kind, label).map(|(k, v)| (k.to_owned(), v)));
                    if let Ok(image) = self.schema.node("image", Some(a), Fragment::empty(), marks.to_vec()) {
                        out.push(image);
                    }
                }
                mdast::Node::Break(_) => {
                    let style = if self.source(node).starts_with('\\') { "backslash" } else { "spaces" };
                    if let Ok(br) = self.schema.node("hardBreak", Some(attrs(&[("style", Value::from(style))])), Fragment::empty(), marks.to_vec()) {
                        out.push(br);
                    }
                }
                // Inline math, inline HTML, footnote references and
                // anything else: the source as it is.
                _ => out.extend(self.raw_inline(node, marks)),
            }
        }
    }
}
