use std::{fs, path::PathBuf};

use nsh_base::rich_editor::{
    model::Fragment,
    state::{EditorState, EditorStateConfig},
};

use super::*;

fn corpus() -> Vec<(String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/md");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    files
        .into_iter()
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), fs::read_to_string(&p).unwrap()))
        .collect()
}

/// The document as the editor holds it, after its plugins had their say.
fn through_editor(schema: &Schema, doc: Node) -> Node {
    let state = EditorState::create(EditorStateConfig::new(schema.clone()).doc(doc).plugins(plugins())).unwrap();
    state.doc().clone()
}

fn with_block(doc: &Node, index: usize, replacement: Option<Node>) -> Node {
    let mut blocks: Vec<Node> = doc.content().iter().cloned().collect();
    match replacement {
        Some(node) => blocks[index] = node,
        None => {
            blocks.remove(index);
        }
    }
    doc.copy(Fragment::from(blocks))
}

fn paragraph(schema: &Schema, text: &str) -> Node {
    schema.node("paragraph", None, Fragment::from(schema.text(text, Vec::new())), Vec::new()).unwrap()
}

#[test]
fn every_corpus_file_round_trips_byte_for_byte() {
    let schema = schema();
    for (name, text) in corpus() {
        let (doc, source) = parse(&schema, &text).unwrap();
        let doc = through_editor(&schema, doc);
        let (out, next) = serialize(&doc, &source);
        assert_eq!(out, text, "{name} changed on a plain save");
        let (again, _) = serialize(&doc, &next);
        assert_eq!(again, text, "{name} changed on a second save");
    }
}

#[test]
fn an_edit_rewrites_only_its_block() {
    let schema = schema();
    for (name, text) in corpus() {
        let (doc, source) = parse(&schema, &text).unwrap();
        // The first paragraph read from the file.
        let Some(index) = doc.content().iter().position(|n| n.ty().name() == "paragraph") else { continue };
        let chunk = source.chunks.iter().find(|c| c.nodes[0] == *doc.child(index)).unwrap();
        let edited = with_block(&doc, index, Some(paragraph(&schema, "Rewritten.")));
        let (out, next) = serialize(&edited, &source);
        let expected = text.replacen(&chunk.text, "Rewritten.", 1);
        assert_eq!(out, expected, "{name}: the edit reached other blocks");

        // Reading the result back and saving it changes nothing more.
        let (doc2, source2) = parse(&schema, &out).unwrap();
        assert_eq!(serialize(&doc2, &source2).0, out, "{name}: not stable after the edit");
        // Nor does saving the edited document again.
        assert_eq!(serialize(&edited, &next).0, out, "{name}: a second save differs");
    }
}

#[test]
fn deleting_and_inserting_blocks_keeps_their_neighbors() {
    let schema = schema();
    let text = "# A\n\n\n\nB paragraph.\n\nC paragraph.\n";
    let (doc, source) = parse(&schema, text).unwrap();
    assert_eq!(serialize(&with_block(&doc, 1, None), &source).0, "# A\n\nC paragraph.\n");

    let mut blocks: Vec<Node> = doc.content().iter().cloned().collect();
    blocks.insert(2, paragraph(&schema, "New."));
    let (out, _) = serialize(&doc.copy(Fragment::from(blocks)), &source);
    assert_eq!(out, "# A\n\n\n\nB paragraph.\n\nNew.\n\nC paragraph.\n");
}

#[test]
fn constructs_outside_the_schema_stay_as_raw_source() {
    let schema = schema();
    let (_, text) = corpus().into_iter().find(|(n, _)| n == "front-matter.md").unwrap();
    let (doc, _) = parse(&schema, &text).unwrap();
    let first = doc.child(0);
    assert_eq!(first.ty().name(), RAW_BLOCK);
    assert_eq!(first.attrs().get("kind").and_then(Value::as_str), Some("frontMatter"));
    assert!(first.text_content().starts_with("---\nname: skill"));
}

#[test]
fn crlf_files_write_new_blocks_with_crlf() {
    let schema = schema();
    let text = "# T\r\n\r\nOld.\r\n";
    let (doc, source) = parse(&schema, text).unwrap();
    let mut blocks: Vec<Node> = doc.content().iter().cloned().collect();
    blocks.push(paragraph(&schema, "New."));
    let (out, _) = serialize(&doc.copy(Fragment::from(blocks)), &source);
    assert_eq!(out, "# T\r\n\r\nOld.\r\n\r\nNew.\r\n");
}

#[test]
fn an_empty_file_stays_empty_and_takes_text() {
    let schema = schema();
    let (doc, source) = parse(&schema, "").unwrap();
    let doc = through_editor(&schema, doc);
    assert_eq!(serialize(&doc, &source).0, "");
    let typed = with_block(&doc, 0, Some(paragraph(&schema, "Hello")));
    assert_eq!(serialize(&typed, &source).0, "Hello\n");
}

#[test]
fn reference_links_read_as_links() {
    let schema = schema();
    let (doc, _) = parse(&schema, "See [docs][d].\n\n[d]: https://example.com\n").unwrap();
    let para = doc.child(0);
    let linked = para.content().iter().any(|n| n.marks().iter().any(|m| m.ty.name() == "link"));
    assert!(linked, "{para}");
}


/// Every block of the corpus, written fresh, reads back the same; most
/// come out as the file spelled them.
#[test]
fn the_writer_reproduces_corpus_blocks() {
    let schema = schema();
    let mut differing = Vec::new();
    let mut total = 0;
    for (name, text) in corpus() {
        let (doc, source) = parse(&schema, &text).unwrap();
        let (definitions_text, definitions) = definitions(&doc);
        for chunk in &source.chunks {
            for node in &chunk.nodes {
                total += 1;
                let written = write::write_block(&schema, node, &definitions, &definitions_text);
                if node.ty().name() == RAW_BLOCK {
                    assert_eq!(written, node.text_content());
                    continue;
                }
                let (again, _) = parse(&schema, &format!("{written}\n\n{definitions_text}")).unwrap();
                assert!(same(again.child(0), node), "{name}: {written:?} reads back as {}, not {node}", again.child(0));
                if written != chunk.text.replace("\r\n", "\n") {
                    let read = chunk.text.replace("\r\n", "\n");
                    let from = read.chars().zip(written.chars()).take_while(|(a, b)| a == b).count().saturating_sub(20);
                    let cut = |s: &str| s.chars().skip(from).take(80).collect::<String>();
                    differing.push(format!("{name}:\n  read:    {:?}\n  written: {:?}", cut(&read), cut(&written)));
                }
            }
        }
    }
    println!("{} of {total} blocks written differently:\n{}", differing.len(), differing.join("\n"));
}

#[test]
fn the_format_commands_exist() {
    let names = schema::command_names();
    for name in ["toggleBold", "toggleItalic", "toggleStrike", "toggleCode", "toggleCodeBlock", "toggleBlockquote", "toggleBulletList", "toggleOrderedList", "toggleTaskList", "insertTable", "setHorizontalRule", "setParagraph", "toggleHeading"] {
        assert!(names.iter().any(|n| n == name), "{name} missing from {names:?}");
    }
}

#[test]
fn lines_give_each_block_its_place_in_the_text() {
    let text = "---\na: 1\n---\n\n# Title\n\n* one\n* two\n\n\nlast\n";
    let (doc, source) = parse(&schema(), text).unwrap();
    let (_, written) = serialize(&doc, &source);
    let lines: Vec<(String, usize, usize)> =
        written.lines().into_iter().map(|(n, s, e)| (n.ty().name().to_owned(), s, e)).collect();
    assert_eq!(
        lines,
        [(RAW_BLOCK.to_owned(), 1, 3), ("heading".to_owned(), 5, 5), ("bulletList".to_owned(), 7, 8), ("paragraph".to_owned(), 11, 11)]
    );
}

#[test]
fn template_tags_are_kept_as_written() {
    let schema = schema();
    let (_, text) = corpus().into_iter().find(|(n, _)| n == "shortcodes.md").unwrap();
    let (doc, _) = parse(&schema, &text).unwrap();
    let kinds: Vec<String> = doc
        .content()
        .iter()
        .map(|n| match n.attrs().get("kind").and_then(Value::as_str) {
            Some(kind) if n.ty().name() == RAW_BLOCK => kind.to_owned(),
            _ => n.ty().name().to_owned(),
        })
        .collect();
    assert_eq!(
        kinds,
        // A paired tag around Markdown is a paragraph: its tags raw, the
        // text between them rich.
        ["frontMatter", "paragraph", "summary", "shortcode", "paragraph", "paragraph", "shortcode", "paragraph", "paragraph", "summary", "paragraph"]
    );
    // Written fresh, as an edit writes a block, every tag in a paragraph
    // comes out as it was: no escaped `<`, `_` or `*`.
    let (definitions_text, definitions) = definitions(&doc);
    let normalized = text.replace("\r\n", "\n");
    for index in [1, 4, 5, 7, 8, 10] {
        let node = doc.child(index);
        let written = write::write_block(&schema, node, &definitions, &definitions_text);
        assert!(normalized.contains(&written), "block {index} was written as {written:?}");
    }
    // A tag inside code stays code.
    let code = doc.child(8).content().iter().find(|n| n.marks().iter().any(|m| m.ty.name() == "code")).map(|n| n.text_content());
    assert_eq!(code.as_deref(), Some("{{ code }}"));
}
