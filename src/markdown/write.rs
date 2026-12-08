//! Editor nodes into Markdown, in the spelling their attributes recorded,
//! with as few escapes as still read back the same.
//!
//! [`write_block`] writes a block with minimal escaping, reads the result
//! back and compares; when that reads differently it writes again with
//! every Markdown character escaped.

use markdown::to_mdast;
use nsh_base::rich_editor::model::{Mark, Node, Schema};
use serde_json::Value;

use super::{
    options,
    read::{Definitions, Reader, collect_definitions, normalize_label},
    schema::{RAW_BLOCK, RAW_INLINE, STYLE_ATTRS},
};

/// Writes `node` as Markdown (no trailing newline). `definitions` are the
/// document's link definitions, for reference-style links.
pub fn write_block(schema: &Schema, node: &Node, definitions: &Definitions, definitions_text: &str) -> String {
    for care in [Care::Minimal, Care::Careful] {
        let text = Writer { definitions, care }.block(node);
        if reads_back(schema, &text, node, definitions_text) {
            return text;
        }
    }
    let text = Writer { definitions, care: Care::Conservative }.block(node);
    if !reads_back(schema, &text, node, definitions_text) {
        log::warn!("a {} block does not read back the same after writing", node.ty().name());
    }
    text
}

/// Whether `text` reads as `node` again (spelling aside).
fn reads_back(schema: &Schema, text: &str, node: &Node, definitions_text: &str) -> bool {
    let full = format!("{text}\n\n{definitions_text}");
    let Ok(root) = to_mdast(&full, &options()) else { return false };
    let mut definitions = Definitions::new();
    collect_definitions(&root, &mut definitions);
    let reader = Reader { schema, text: &full, definitions: &definitions };
    let mut nodes: Vec<Node> = reader.blocks(root.children().map(Vec::as_slice).unwrap_or(&[]));
    let definition = |n: &Node| n.ty().name() == RAW_BLOCK && matches!(n.attrs().get("kind").and_then(Value::as_str), Some("definition" | "footnote"));
    nodes.retain(|n| !definition(n));
    nodes.len() == 1 && same(&nodes[0], node)
}

fn attrs_match(a: &nsh_base::rich_editor::model::Attrs, b: &nsh_base::rich_editor::model::Attrs) -> bool {
    fn keep<'a>((k, v): (&'a String, &'a Value)) -> Option<(&'a String, &'a Value)> {
        (!STYLE_ATTRS.contains(&k.as_str()) && !v.is_null()).then_some((k, v))
    }
    a.iter().filter_map(keep).eq(b.iter().filter_map(keep))
}

fn marks_match(a: &[Mark], b: &[Mark]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.ty.name() == y.ty.name() && attrs_match(&x.attrs, &y.attrs))
}

/// Structural equality that ignores spelling attributes.
pub fn same(a: &Node, b: &Node) -> bool {
    a.ty().name() == b.ty().name()
        && a.text() == b.text()
        && attrs_match(a.attrs(), b.attrs())
        && marks_match(a.marks(), b.marks())
        && a.child_count() == b.child_count()
        && (0..a.child_count()).all(|i| same(a.child(i), b.child(i)))
}

fn attr<'n>(node: &'n Node, name: &str) -> Option<&'n str> {
    node.attrs().get(name).and_then(Value::as_str)
}

fn mark_attr<'m>(mark: &'m Mark, name: &str) -> Option<&'m str> {
    mark.attrs.get(name).and_then(Value::as_str)
}

/// Prefixes every line of `text`: `first` on the first, `rest` on the
/// others; empty lines get the prefix without trailing spaces.
fn indent(text: &str, first: &str, rest: &str) -> String {
    text.split('\n')
        .enumerate()
        .map(|(i, line)| {
            let prefix = if i == 0 { first } else { rest };
            if line.is_empty() { prefix.trim_end().to_owned() } else { format!("{prefix}{line}") }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn longest_run(text: &str, ch: char) -> usize {
    let (mut best, mut run) = (0, 0);
    for c in text.chars() {
        run = if c == ch { run + 1 } else { 0 };
        best = best.max(run);
    }
    best
}

fn is_spaced(c: Option<char>) -> bool {
    c.is_none_or(char::is_whitespace)
}

/// How much a writer escapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Care {
    /// Only what would read as syntax, judged within one text run.
    Minimal,
    /// Also every character that can open syntax with what follows.
    Careful,
    /// Every Markdown character, and `*` for all emphasis.
    Conservative,
}

struct Writer<'a> {
    definitions: &'a Definitions,
    care: Care,
}

impl Writer<'_> {
    fn blocks(&self, node: &Node, tight: bool) -> String {
        let mut out = String::new();
        for i in 0..node.child_count() {
            let child = node.child(i);
            if i > 0 {
                let list_follows = matches!(child.ty().name(), "bulletList" | "orderedList" | "taskList");
                out.push_str(if tight && list_follows { "\n" } else { "\n\n" });
            }
            out.push_str(&self.block(child));
        }
        out
    }

    fn block(&self, node: &Node) -> String {
        match node.ty().name() {
            "paragraph" => self.inline(node),
            "heading" => {
                let level = node.attrs().get("level").and_then(Value::as_u64).unwrap_or(1).clamp(1, 6) as usize;
                let text = self.inline(node);
                let setext = node.attrs().get("setext").and_then(Value::as_bool) == Some(true);
                if setext && level <= 2 && !text.is_empty() && !text.contains('\n') {
                    let underline = if level == 1 { "=" } else { "-" };
                    let width = text.chars().count().max(3);
                    format!("{text}\n{}", underline.repeat(width))
                } else {
                    // A closing run of `#` would be read as the closing sequence.
                    let text = match text.strip_suffix('#') {
                        Some(rest) => format!("{rest}\\#"),
                        None => text,
                    };
                    format!("{} {}", "#".repeat(level), text.replace('\n', " "))
                }
            }
            "blockquote" => indent(&self.blocks(node, false), "> ", "> "),
            "codeBlock" => self.code_block(node),
            "horizontalRule" => attr(node, "marker").unwrap_or("---").to_owned(),
            "bulletList" | "taskList" | "orderedList" => self.list(node),
            "table" => self.table(node),
            RAW_BLOCK => node.text_content(),
            _ => node.text_content(),
        }
    }

    fn code_block(&self, node: &Node) -> String {
        let code = node.text_content();
        let language = attr(node, "language").filter(|l| !l.is_empty());
        let meta = attr(node, "meta").filter(|m| !m.is_empty());
        let fence = attr(node, "fence").unwrap_or("```");
        let blank_edge = code.starts_with('\n') || code.ends_with('\n') || code.trim().is_empty();
        if fence == "indent" && language.is_none() && meta.is_none() && !blank_edge {
            return indent(&code, "    ", "    ");
        }
        let ch = if fence.starts_with('~') { '~' } else { '`' };
        let len = fence.chars().filter(|&c| c == ch).count().max(3).max(longest_run(&code, ch) + 1);
        let fence: String = std::iter::repeat_n(ch, len).collect();
        let info = match (language, meta) {
            (Some(l), Some(m)) => format!("{l} {m}"),
            (Some(l), None) => l.to_owned(),
            (None, Some(m)) => m.to_owned(),
            (None, None) => String::new(),
        };
        if code.is_empty() { format!("{fence}{info}\n{fence}") } else { format!("{fence}{info}\n{code}\n{fence}") }
    }

    fn list(&self, node: &Node) -> String {
        let name = node.ty().name();
        let spread = node.attrs().get("spread").and_then(Value::as_bool) == Some(true);
        let start = node.attrs().get("start").and_then(Value::as_u64).unwrap_or(1);
        let delimiter = attr(node, "delimiter").unwrap_or(".");
        let bullet = attr(node, "bullet").unwrap_or("-");
        let mut items = Vec::new();
        for i in 0..node.child_count() {
            let item = node.child(i);
            let marker = if name == "orderedList" { format!("{}{delimiter}", start + i as u64) } else { bullet.to_owned() };
            let width = marker.chars().count() + 1;
            let mut first = format!("{marker} ");
            if name == "taskList" {
                let checked = item.attrs().get("checked").and_then(Value::as_bool) == Some(true);
                first.push_str(if checked { "[x] " } else { "[ ] " });
            }
            let body = self.blocks(item, !spread);
            items.push(indent(&body, &first, &" ".repeat(width)));
        }
        items.join(if spread { "\n\n" } else { "\n" })
    }

    fn table(&self, node: &Node) -> String {
        let align: Vec<Option<String>> = node
            .attrs()
            .get("align")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        let mut lines = Vec::new();
        for r in 0..node.child_count() {
            let row = node.child(r);
            let cells: Vec<String> = (0..row.child_count())
                .map(|c| {
                    let cell = row.child(c);
                    let text = (0..cell.child_count()).map(|p| self.inline(cell.child(p))).collect::<Vec<_>>().join(" ");
                    // A cell is one line: a line break in it is HTML's.
                    text.replace("\\\n", "<br>").replace("  \n", "<br>").replace('\n', " ").replace('|', "\\|")
                })
                .collect();
            lines.push(format!("| {} |", cells.join(" | ")));
            if r == 0 {
                let delimiters: Vec<&str> = (0..cells.len())
                    .map(|c| match align.get(c).and_then(Option::as_deref) {
                        Some("left") => ":---",
                        Some("right") => "---:",
                        Some("center") => ":---:",
                        _ => "---",
                    })
                    .collect();
                let compact = node.attrs().get("compact").and_then(Value::as_bool) == Some(true);
                if compact {
                    lines.push(format!("|{}|", delimiters.join("|")));
                } else {
                    lines.push(format!("| {} |", delimiters.join(" | ")));
                }
            }
        }
        lines.join("\n")
    }

    /// The delimiters a mark opens and closes with; `None` for marks that
    /// Markdown cannot spell, which are written as plain text.
    fn delimiters(&self, mark: &Mark, text: &str) -> Option<(String, String)> {
        let star = |marker: Option<&str>, default: &str| {
            let marker = marker.unwrap_or(default);
            if self.care == Care::Conservative { default.to_owned() } else { marker.to_owned() }
        };
        match mark.ty.name() {
            "bold" => {
                let m = star(mark_attr(mark, "marker"), "**");
                Some((m.clone(), m))
            }
            "italic" => {
                let m = star(mark_attr(mark, "marker"), "*");
                Some((m.clone(), m))
            }
            "strike" => Some(("~~".into(), "~~".into())),
            "link" => {
                let href = mark_attr(mark, "href").unwrap_or("");
                let title = mark_attr(mark, "title");
                let autolink = mark.attrs.get("autolink").and_then(Value::as_bool) == Some(true);
                if autolink && title.is_none() && text == href && href.contains(':') && !href.contains(['<', '>', ' ']) {
                    return Some(("<".into(), ">".into()));
                }
                if let Some(label) = mark_attr(mark, "reference")
                    && let Some(def) = self.definitions.get(&normalize_label(label))
                    && def.url == href
                    && def.title.as_deref() == title
                {
                    let close = match mark_attr(mark, "referenceKind") {
                        Some("collapsed") => "][]".to_owned(),
                        Some("shortcut") if normalize_label(text) == normalize_label(label) => "]".to_owned(),
                        _ => format!("][{label}]"),
                    };
                    return Some(("[".into(), close));
                }
                Some(("[".into(), format!("]({})", destination(href, title))))
            }
            _ => None,
        }
    }

    /// A textblock's inline content.
    fn inline(&self, node: &Node) -> String {
        let children: Vec<&Node> = (0..node.child_count()).map(|i| node.child(i)).collect();
        let mut out = String::new();
        let mut open: Vec<(Mark, String)> = Vec::new();
        let mut i = 0;
        while i < children.len() {
            let child = children[i];
            let wanted: Vec<Mark> = child
                .marks()
                .iter()
                .filter(|m| !matches!(m.ty.name(), "code" | RAW_INLINE) && m.ty.name() != "underline")
                .cloned()
                .collect();
            let keep = open.iter().zip(&wanted).take_while(|((a, _), b)| a == *b).count();
            // Spaces at the end of the last run go outside its closing
            // delimiters, which cannot follow whitespace.
            let trailing = if keep < open.len() { take_trailing_spaces(&mut out) } else { String::new() };
            while open.len() > keep {
                let (_, close) = open.pop().expect("an open mark");
                out.push_str(&close);
            }
            out.push_str(&trailing);
            // A run of the same new marks, for links' text and autolinks.
            let run_text: String = children[i..]
                .iter()
                .take_while(|c| wanted[keep..].iter().all(|m| c.marks().contains(m)))
                .map(|c| c.text().unwrap_or(""))
                .collect();
            if keep < wanted.len() {
                // Leading spaces go before the opening delimiters.
                if let Some(text) = child.text() {
                    let spaces: String = text.chars().take_while(|c| *c == ' ').collect();
                    if !spaces.is_empty() && spaces.len() < text.len() {
                        out.push_str(&spaces);
                    }
                }
                for mark in &wanted[keep..] {
                    match self.delimiters(mark, &run_text) {
                        Some((open_with, close)) => {
                            out.push_str(&open_with);
                            open.push((mark.clone(), close));
                        }
                        None => open.push((mark.clone(), String::new())),
                    }
                }
            }
            let autolink = open.last().is_some_and(|(_, close)| close == ">");
            self.leaf(child, &mut out, keep < wanted.len(), autolink);
            i += 1;
        }
        let trailing = if open.is_empty() { String::new() } else { take_trailing_spaces(&mut out) };
        while let Some((_, close)) = open.pop() {
            out.push_str(&close);
        }
        out.push_str(&trailing);
        out
    }

    fn leaf(&self, node: &Node, out: &mut String, just_opened: bool, autolink: bool) {
        match node.ty().name() {
            "hardBreak" => out.push_str(if attr(node, "style") == Some("spaces") { "  \n" } else { "\\\n" }),
            "image" => {
                let src = attr(node, "src").unwrap_or("");
                let alt = attr(node, "alt").unwrap_or("").replace('[', "\\[").replace(']', "\\]");
                let title = attr(node, "title");
                if let Some(label) = attr(node, "reference")
                    && let Some(def) = self.definitions.get(&normalize_label(label))
                    && def.url == src
                    && def.title.as_deref() == title
                {
                    match attr(node, "referenceKind") {
                        Some("collapsed") => out.push_str(&format!("![{alt}][]")),
                        Some("shortcut") => out.push_str(&format!("![{alt}]")),
                        _ => out.push_str(&format!("![{alt}][{label}]")),
                    }
                } else {
                    out.push_str(&format!("![{alt}]({})", destination(src, title)));
                }
            }
            _ => {
                let Some(text) = node.text() else { return };
                if node.marks().iter().any(|m| m.ty.name() == RAW_INLINE) || autolink {
                    out.push_str(text);
                } else if node.marks().iter().any(|m| m.ty.name() == "code") {
                    out.push_str(&code_span(text));
                } else {
                    let text = if just_opened { text.trim_start_matches(' ') } else { text };
                    let text = if text.is_empty() { node.text().unwrap_or("") } else { text };
                    self.escape(text, out);
                }
            }
        }
    }

    fn escape(&self, text: &str, out: &mut String) {
        let chars: Vec<char> = text.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            let prev = if i == 0 { out.chars().last() } else { Some(chars[i - 1]) };
            let next = chars.get(i + 1).copied();
            let at_line_start = prev.is_none_or(|p| p == '\n');
            if at_line_start && self.escape_line_start(&chars[i..]) {
                out.push('\\');
                out.push(c);
                continue;
            }
            let careful = self.care >= Care::Careful;
            let conservative = self.care == Care::Conservative;
            let later = |ch: char| chars[i + 1..].contains(&ch);
            let escape = match c {
                '\\' => conservative || next.is_none_or(|n| n.is_ascii_punctuation()),
                '`' => careful || later('`'),
                '*' => conservative || !(is_spaced(prev) && is_spaced(next)),
                '_' => {
                    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
                    conservative || !((word(prev) && word(next)) || (is_spaced(prev) && is_spaced(next)))
                }
                '[' => careful || later(']'),
                ']' => conservative,
                '<' => careful || next.is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '/' | '!' | '?')),
                '&' => conservative || is_entity(&chars[i + 1..]),
                '~' => careful || next == Some('~') || prev == Some('~'),
                '$' => careful || later('$'),
                '|' => conservative,
                _ => false,
            };
            if escape {
                out.push('\\');
            }
            out.push(c);
        }
    }

    /// Whether the line starting at `rest` would read as block syntax.
    fn escape_line_start(&self, rest: &[char]) -> bool {
        let line: String = rest.iter().take_while(|&&c| c != '\n').collect();
        let first = rest[0];
        let spaced_after = |n: usize| rest.get(n).is_none_or(|c| c.is_whitespace());
        match first {
            '#' => {
                let hashes = rest.iter().take_while(|&&c| c == '#').count();
                hashes <= 6 && spaced_after(hashes)
            }
            '>' => true,
            '-' | '+' | '*' => spaced_after(1) || line.trim().chars().all(|c| c == first || c == ' '),
            '=' => line.trim().chars().all(|c| c == '='),
            '0'..='9' => {
                let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
                // Escaping the delimiter is the usual form; the digit is
                // escaped here, which reads the same.
                digits <= 9 && matches!(rest.get(digits), Some('.' | ')')) && spaced_after(digits + 1)
            }
            _ => self.care == Care::Conservative && matches!(first, '|' | '~' | '`' | ':'),
        }
    }
}

fn take_trailing_spaces(out: &mut String) -> String {
    let trimmed = out.trim_end_matches(' ').len();
    // A hard break's spaces belong to it.
    if out[..trimmed].ends_with('\n') || trimmed == out.len() {
        return String::new();
    }
    out.split_off(trimmed)
}

fn is_entity(rest: &[char]) -> bool {
    let name: String = rest.iter().take_while(|c| c.is_ascii_alphanumeric() || **c == '#').collect();
    !name.is_empty() && rest.get(name.chars().count()) == Some(&';')
}

fn code_span(text: &str) -> String {
    let fence = "`".repeat(longest_run(text, '`') + 1);
    let pad = text.starts_with('`') || text.ends_with('`') || (text.starts_with(' ') && text.ends_with(' ') && !text.trim().is_empty());
    if pad { format!("{fence} {text} {fence}") } else { format!("{fence}{text}{fence}") }
}

fn destination(url: &str, title: Option<&str>) -> String {
    let url = if url.is_empty() || url.contains([' ', '(', ')', '<', '>']) {
        format!("<{}>", url.replace('<', "\\<").replace('>', "\\>"))
    } else {
        url.to_owned()
    };
    match title {
        Some(t) => format!("{url} \"{}\"", t.replace('"', "\\\"")),
        None => url,
    }
}
