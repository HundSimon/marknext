//! The document being edited: its file, its `RichEditor` session, and
//! reading and writing it.
//!
//! Milestone 0 reads and writes with nsh's own `MarkdownFormat`; the
//! lossless format (`src/markdown/`, milestone 1) replaces it.

use std::{fs, io, path::PathBuf};

use nsh_base::rich_editor::{
    extensions::{markdown::markdown, starter},
    formats::{DocFormat, MarkdownFormat, MarkdownNames},
    state::{EditorState, EditorStateConfig},
    view::{EditorSession, NodeViews},
};

/// A document: where it lives and the live editor over it.
#[derive(Clone)]
pub struct Document {
    pub path: Option<PathBuf>,
    pub session: EditorSession,
}

fn format() -> MarkdownFormat {
    MarkdownFormat::new(MarkdownNames::default())
}

impl Document {
    /// A document holding `markdown`, kept at `path`.
    pub fn from_markdown(path: Option<PathBuf>, markdown_text: &str) -> Result<Document, String> {
        let schema = starter::schema();
        let doc = format()
            .parse(&schema, markdown_text)
            .map_err(|e| e.to_string())?;
        let mut plugins = markdown(Default::default());
        plugins.extend(starter::plugins(&schema));
        let state = EditorState::create(EditorStateConfig::new(schema).doc(doc).plugins(plugins))
            .map_err(|e| format!("{e:?}"))?;
        Ok(Document {
            path,
            session: EditorSession::new(state, NodeViews::new()),
        })
    }

    /// Reads `path`; a file that does not exist yet opens empty.
    pub fn open(path: PathBuf) -> Result<Document, String> {
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        Document::from_markdown(Some(path), &text)
    }

    /// The document as Markdown.
    pub fn markdown(&self) -> Result<String, String> {
        format()
            .serialize(self.session.state().doc())
            .map_err(|e| e.to_string())
    }

    /// Writes the document to its file.
    pub fn save(&self) -> Result<PathBuf, String> {
        let path = self.path.clone().ok_or("the document has no file yet")?;
        let text = self.markdown()?;
        fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(path)
    }
}
