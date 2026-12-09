//! Markdown that survives editing: opening and saving a file changes no
//! bytes, and an edit rewrites only the top-level blocks it touched.
//!
//! Reading parses the file once with `markdown-rs` and turns each
//! top-level block into editor nodes ([`read`]), recording how the source
//! spelled each construct. Constructs the schema cannot model become raw
//! source ([`schema::RAW_BLOCK`], [`schema::RAW_INLINE`]). A [`Source`]
//! remembers which nodes came from which bytes and the text between
//! blocks.
//!
//! Writing walks the document's current top-level nodes. Nodes equal to
//! ones read (the same `Arc`, or structurally equal, which also catches
//! undo) write their original bytes, and the gap between two untouched
//! neighbors is copied as it was. Only other nodes go through the writer
//! ([`write`]). The BOM, line endings and the final newline are kept.

mod read;
mod schema;
mod write;

use markdown::{Constructs, ParseOptions};
use nsh_base::rich_editor::model::{Fragment, Node, Schema};
use serde_json::Value;

pub use self::{
    read::raw_kind,
    schema::{RAW_BLOCK, RAW_INLINE, command, plugins, schema},
    write::same,
};
use self::read::{Definitions, Reader, collect_definitions};

/// One stretch of the file and the top-level nodes read from it.
#[derive(Debug, Clone)]
struct Chunk {
    nodes: Vec<Node>,
    text: String,
    /// The text between this chunk and the next (blank lines).
    gap_after: String,
}

/// How the document's nodes map back to the file's bytes.
#[derive(Debug, Clone, Default)]
pub struct Source {
    bom: bool,
    crlf: bool,
    /// Whitespace before the first block.
    prefix: String,
    chunks: Vec<Chunk>,
    /// Whitespace after the last block, with the final newline.
    suffix: String,
}

impl Source {
    /// Points the map at `doc`'s nodes, for a document whose top-level
    /// blocks equal the ones read (the same blocks, kept from an earlier
    /// document where they did not change).
    pub fn retarget(&mut self, doc: &Node) {
        let mut index = 0;
        for chunk in &mut self.chunks {
            for node in &mut chunk.nodes {
                if let Some(held) = doc.maybe_child(index)
                    && held == node
                {
                    *node = held.clone();
                }
                index += 1;
            }
        }
    }

    /// Each top-level node written, with the lines (from 1, inclusive)
    /// its chunk spans in the text this source was made with.
    pub fn lines(&self) -> Vec<(Node, usize, usize)> {
        let count = |s: &str| s.matches('\n').count();
        let mut line = 1 + count(&self.prefix);
        let mut out = Vec::new();
        for chunk in &self.chunks {
            let end = line + count(&chunk.text);
            out.extend(chunk.nodes.iter().map(|n| (n.clone(), line, end)));
            line = end + count(&chunk.gap_after);
        }
        out
    }

    fn eol(&self) -> &'static str {
        if self.crlf { "\r\n" } else { "\n" }
    }
}

pub(crate) fn options() -> ParseOptions {
    ParseOptions {
        constructs: Constructs {
            frontmatter: true,
            math_flow: true,
            math_text: true,
            ..Constructs::gfm()
        },
        ..ParseOptions::gfm()
    }
}

/// Reads `input` into a document of `schema` (from [`schema`]) and its
/// source map.
pub fn parse(schema: &Schema, input: &str) -> Result<(Node, Source), String> {
    let bom = input.starts_with('\u{feff}');
    let text = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut source = Source { bom, crlf: text.contains("\r\n"), ..Source::default() };
    let root = markdown::to_mdast(text, &options()).map_err(|e| e.to_string())?;
    let mut definitions = Definitions::new();
    collect_definitions(&root, &mut definitions);
    let reader = Reader { schema, text, definitions: &definitions };

    let mut previous_end = None;
    for block in root.children().into_iter().flatten() {
        let Some(position) = block.position() else { continue };
        let start = position.start.offset;
        // A list's or quote's span can take in its last line ending, which
        // belongs to the gap.
        let end = start + text[start..position.end.offset].trim_end_matches(['\n', '\r']).len();
        match previous_end {
            None => source.prefix = text[..start].to_owned(),
            Some(previous) => {
                let last: &mut Chunk = source.chunks.last_mut().expect("a chunk before");
                last.gap_after = text[previous..start].to_owned();
            }
        }
        source.chunks.push(Chunk { nodes: reader.block(block), text: text[start..end].to_owned(), gap_after: String::new() });
        previous_end = Some(end);
    }
    match previous_end {
        Some(end) => source.suffix = text[end..].to_owned(),
        None => source.prefix = text.to_owned(),
    }

    let mut nodes: Vec<Node> = source.chunks.iter().flat_map(|c| c.nodes.iter().cloned()).collect();
    // Text to write in: an empty paragraph (never written) in an empty
    // document, or after front matter with nothing under it (a new post).
    let only_front_matter = nodes.len() == 1
        && nodes[0].ty().name() == RAW_BLOCK
        && nodes[0].attrs().get("kind").and_then(Value::as_str) == Some(raw_kind::FRONT_MATTER);
    if nodes.is_empty() || only_front_matter {
        nodes.push(schema.node("paragraph", None, Fragment::empty(), Vec::new()).map_err(|e| format!("{e:?}"))?);
    }
    let doc = schema.node("doc", None, Fragment::from(nodes), Vec::new()).map_err(|e| format!("{e:?}"))?;
    Ok((doc, source))
}

/// Reads `input` as blocks to put into `doc`. Reference links and footnotes
/// in it resolve against `doc`'s definitions, as they will once it is saved
/// there: the parser only makes a link of a reference whose definition is in
/// the same text, so the definitions are read along and dropped after.
pub fn parse_blocks(doc: &Node, input: &str) -> Result<Vec<Node>, String> {
    let schema = doc.ty().schema();
    let (definitions, _) = definitions(doc);
    let alone = || parse(schema, input).map(|(parsed, _)| parsed.content().iter().cloned().collect::<Vec<_>>());
    let mut nodes = if definitions.is_empty() {
        alone()?
    } else {
        let added = parse(schema, &definitions)?.0.child_count();
        let mut both: Vec<Node> = parse(schema, &format!("{}\n\n{definitions}", input.trim_end()))?.0.content().iter().cloned().collect();
        let kept = both.len().saturating_sub(added);
        // Input that leaves a block open (an unclosed fence) swallows them.
        if both[kept..].iter().all(|n| n.ty().name() == RAW_BLOCK) {
            both.truncate(kept);
            both
        } else {
            alone()?
        }
    };
    nodes.retain(|n| !is_empty_paragraph(n));
    Ok(nodes)
}

/// Whether the nodes of `chunk` stand at `blocks[at..]`.
fn matches(chunk: &Chunk, blocks: &[Node], at: usize) -> bool {
    !chunk.nodes.is_empty()
        && blocks.len() >= at + chunk.nodes.len()
        && chunk.nodes.iter().zip(&blocks[at..]).all(|(a, b)| a == b)
}

fn is_empty_paragraph(node: &Node) -> bool {
    node.ty().name() == "paragraph" && node.child_count() == 0
}

/// The document's link and footnote definitions: their text, and the
/// link definitions parsed. Blocks are read with them, as in the file.
fn definitions(doc: &Node) -> (String, Definitions) {
    let mut text = String::new();
    for node in doc.content().iter() {
        let kind = node.attrs().get("kind").and_then(Value::as_str);
        if node.ty().name() == RAW_BLOCK && matches!(kind, Some(raw_kind::DEFINITION | raw_kind::FOOTNOTE)) {
            text.push_str(&node.text_content());
            text.push_str("\n\n");
        }
    }
    let mut definitions = Definitions::new();
    if let Ok(root) = markdown::to_mdast(&text, &options()) {
        collect_definitions(&root, &mut definitions);
    }
    (text, definitions)
}

/// Writes `doc` against the source it was read with, and returns the text
/// and the source map for the next write.
pub fn serialize(doc: &Node, source: &Source) -> (String, Source) {
    let blocks: Vec<Node> = doc.content().iter().cloned().collect();
    let eol = source.eol();
    let separator = format!("{eol}{eol}");
    let mut definitions_cache: Option<(String, Definitions)> = None;

    // Each block, or run of blocks read together, and the chunk it
    // stands for.
    struct Item {
        nodes: Vec<Node>,
        text: Option<String>,
        chunk: Option<usize>,
    }
    let mut items: Vec<Item> = Vec::new();
    let mut cursor = 0;
    let mut i = 0;
    while i < blocks.len() {
        let found = (cursor..(cursor + 3).min(source.chunks.len()))
            .chain(0..source.chunks.len())
            .find(|&j| matches(&source.chunks[j], &blocks, i));
        match found {
            Some(j) => {
                let chunk = &source.chunks[j];
                items.push(Item { nodes: chunk.nodes.clone(), text: Some(chunk.text.clone()), chunk: Some(j) });
                cursor = j + 1;
                i += chunk.nodes.len();
            }
            None => {
                if !is_empty_paragraph(&blocks[i]) {
                    items.push(Item { nodes: vec![blocks[i].clone()], text: None, chunk: None });
                }
                i += 1;
            }
        }
    }
    // A run of new blocks that stands exactly where as many chunks were
    // (an edit in place) takes their places, so the gaps around it stay.
    let mut k = 0;
    while k < items.len() {
        if items[k].chunk.is_some() {
            k += 1;
            continue;
        }
        let end = (k..items.len()).find(|&e| items[e].chunk.is_some()).unwrap_or(items.len());
        let before = if k == 0 { Some(0) } else { items[k - 1].chunk.map(|c| c + 1) };
        let after = if end == items.len() { Some(source.chunks.len()) } else { items[end].chunk };
        if let (Some(first), Some(limit)) = (before, after)
            && limit.checked_sub(first) == Some(end - k)
        {
            for (offset, item) in items[k..end].iter_mut().enumerate() {
                item.chunk = Some(first + offset);
            }
        }
        k = end;
    }

    let mut next = Source { bom: source.bom, crlf: source.crlf, prefix: source.prefix.clone(), ..Source::default() };
    for (k, item) in items.iter().enumerate() {
        let gap_after = match (item.chunk, items.get(k + 1).and_then(|n| n.chunk)) {
            _ if k + 1 == items.len() => String::new(),
            (Some(a), Some(b)) if a + 1 == b => source.chunks[a].gap_after.clone(),
            _ => separator.clone(),
        };
        let text = match &item.text {
            Some(text) => text.clone(),
            None => {
                let node = &item.nodes[0];
                let (definitions_text, definitions) = definitions_cache.get_or_insert_with(|| definitions(doc));
                let written = write::write_block(node.ty().schema(), node, definitions, definitions_text);
                if eol == "\n" { written } else { written.replace('\n', eol) }
            }
        };
        next.chunks.push(Chunk { nodes: item.nodes.clone(), text, gap_after });
    }

    // The file's own ending (final newline or not) stays; a file that had
    // no blocks gets a final newline once it has some.
    next.suffix = if source.chunks.is_empty() && !next.chunks.is_empty() { eol.to_owned() } else { source.suffix.clone() };

    let mut out = String::new();
    if next.bom {
        out.push('\u{feff}');
    }
    out.push_str(&next.prefix);
    for chunk in &next.chunks {
        out.push_str(&chunk.text);
        out.push_str(&chunk.gap_after);
    }
    out.push_str(&next.suffix);
    (out, next)
}

#[cfg(test)]
mod tests;
