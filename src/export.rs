//! The document as a web page: its Markdown compiled to HTML by the
//! `markdown` crate (GFM tables, task lists, footnotes and strikethrough),
//! in one standalone file with its own stylesheet, light and dark.
//!
//! Front matter is left out. Math stays TeX, set apart in a monospace
//! style: typesetting it would take a script or a font the page does not
//! carry. Images keep their links, so a page written next to the document
//! finds them.

use markdown::{CompileOptions, Options};

const STYLE: &str = r#"
:root { color-scheme: light dark; --fg: #2b2723; --muted: #7a736b; --bg: #fcfbf8; --code: #f2f0eb; --border: #e5e2dc; --link: #2f5f9e; }
@media (prefers-color-scheme: dark) {
  :root { --fg: #e4e1dc; --muted: #a39c93; --bg: #1f1d1a; --code: #2a2825; --border: #3a3733; --link: #8fb4e8; }
}
body { margin: 0; background: var(--bg); color: var(--fg); font: 16px/1.75 system-ui, sans-serif; }
main { max-width: 46rem; margin: 0 auto; padding: 3rem 2rem 6rem; }
h1, h2, h3, h4, h5, h6 { line-height: 1.25; font-weight: 600; margin: 1.6em 0 0.6em; }
h1, h2 { padding-bottom: 0.3em; border-bottom: 1px solid var(--border); }
a { color: var(--link); }
code, pre { font-family: ui-monospace, monospace; font-size: 0.9em; background: var(--code); border-radius: 4px; }
code { padding: 0.1em 0.3em; }
pre { padding: 0.8em 1em; overflow-x: auto; }
pre code { padding: 0; background: none; }
blockquote { margin: 1em 0; padding-left: 1em; border-left: 4px solid var(--border); color: var(--muted); }
table { border-collapse: collapse; margin: 1em 0; }
th, td { border: 1px solid var(--border); padding: 0.3em 0.8em; }
th { background: var(--code); }
img { max-width: 100%; }
hr { border: 0; border-top: 1px solid var(--border); margin: 2em 0; }
.math-display { display: block; text-align: center; font-style: italic; }
.footnotes { font-size: 0.9em; color: var(--muted); }
li.task-list-item { list-style: none; }
"#;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A standalone page of `text` (Markdown) titled `title`.
pub fn html(text: &str, title: &str) -> Result<String, String> {
    let options = Options {
        parse: crate::markdown::options(),
        compile: CompileOptions {
            // The document's own HTML is its writer's: written as it is.
            allow_dangerous_html: true,
            gfm_tagfilter: true,
            ..CompileOptions::gfm()
        },
    };
    let body = markdown::to_html_with_options(text, &options).map_err(|e| e.to_string())?;
    Ok(format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n<main>\n{body}</main>\n</body>\n</html>\n",
        escape(title)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_page_with_tables_footnotes_and_tasks() {
        let text = "---\ntitle: x\n---\n\n# A <b>\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n- [x] done\n\nSee[^1] and $x^2$.\n\n[^1]: Note.\n";
        let page = html(text, "A & B").unwrap();
        assert!(page.contains("<title>A &amp; B</title>"));
        assert!(page.contains("<table>"));
        assert!(page.contains("type=\"checkbox\""));
        assert!(page.contains("footnote"));
        assert!(page.contains("math-inline"));
        assert!(!page.contains("title: x"), "front matter is left out");
    }
}
