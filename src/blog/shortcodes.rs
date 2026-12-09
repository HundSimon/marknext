//! Template tags in Markdown: Hugo's shortcodes (`{{< name >}}`,
//! `{{% name %}}`), Liquid and Nunjucks tags (Jekyll, Hexo, Eleventy:
//! `{% name %}`, `{{ value }}`) and Zola's (`{{ name() }}`). The editor
//! keeps them as written: escaping a `<` or `_` in one would break the
//! site.
//!
//! [`spans`] finds them in text; the Markdown reader turns each into raw
//! source, and a paragraph of nothing else into a raw block.

/// The byte ranges of the template tags in `text`. A link whose target is
/// a tag (`[Post]({{< ref "post.md" >}})`) is one range with it. A tag does
/// not run across a blank line.
pub fn spans(text: &str) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while let Some(found) = text[at..].find('{') {
        let start = at + found;
        let rest = &text[start..];
        let (open, close) = if rest.starts_with("{{<") {
            ("{{<", ">}}")
        } else if rest.starts_with("{{%") {
            ("{{%", "%}}")
        } else if rest.starts_with("{%") {
            ("{%", "%}")
        } else if rest.starts_with("{{") {
            ("{{", "}}")
        } else {
            at = start + 1;
            continue;
        };
        let body = &text[start + open.len()..];
        let Some(end) = body.find(close).map(|e| start + open.len() + e + close.len()) else {
            at = start + open.len();
            continue;
        };
        let inside = &text[start..end];
        let blank = inside.split('\n').skip(1).any(|line| line.trim().is_empty()) && inside.contains('\n');
        // `{{ }}` with nothing in it, or a tag over a blank line, is not one.
        if blank || inside[open.len()..inside.len() - close.len()].trim().is_empty() {
            at = start + open.len();
            continue;
        }
        let (mut from, mut to) = (start, end);
        if text[..start].ends_with("](") && text[end..].starts_with(')') {
            let line_start = text[..start].rfind('\n').map_or(0, |n| n + 1);
            let label = &text[line_start..start - 2];
            if let Some(open_bracket) = label.rfind('[') {
                let after = line_start + open_bracket;
                if !text[after + 1..start - 2].contains(']') && out.last().is_none_or(|&(_, e)| e <= after) {
                    from = after;
                    to = end + 1;
                }
            }
        }
        out.push((from, to));
        at = to;
    }
    out
}

/// Whether `text` is template tags and white space alone.
pub fn only_tags(text: &str) -> bool {
    let found = spans(text);
    if found.is_empty() {
        return false;
    }
    let mut at = 0;
    for (from, to) in found {
        if !text[at..from].trim().is_empty() {
            return false;
        }
        at = to;
    }
    text[at..].trim().is_empty()
}

/// A shortcode or tag the site has, for Insert Shortcode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcode {
    pub name: String,
    /// What is put in; `|` marks where the caret goes.
    pub snippet: String,
    /// Where it comes from: "built in", "site", or a theme's name.
    pub origin: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<&str> {
        spans(text).into_iter().map(|(a, b)| &text[a..b]).collect()
    }

    #[test]
    fn tags_of_every_kind_are_found() {
        assert_eq!(found("a {{< figure src=\"x.png\" >}} b"), ["{{< figure src=\"x.png\" >}}"]);
        assert_eq!(found("{{% notice %}}hi{{% /notice %}}"), ["{{% notice %}}", "{{% /notice %}}"]);
        assert_eq!(found("{% post_link hello 'Hi' %} and {{ site.url }}"), ["{% post_link hello 'Hi' %}", "{{ site.url }}"]);
        assert_eq!(found("{{ youtube(id=\"x\") }}"), ["{{ youtube(id=\"x\") }}"]);
        assert_eq!(found("{{<x>}}"), ["{{<x>}}"]);
        assert_eq!(found("{{}} { a } {{ unclosed"), Vec::<&str>::new());
        assert_eq!(found("{{< a\n\nb >}}"), Vec::<&str>::new());
    }

    #[test]
    fn links_to_tags_are_taken_whole() {
        assert_eq!(found("See [the post]({{< ref \"p.md\" >}}) now"), ["[the post]({{< ref \"p.md\" >}})"]);
        assert_eq!(found("[A]({% post_url 2026-01-01-a %})"), ["[A]({% post_url 2026-01-01-a %})"]);
    }

    #[test]
    fn a_paragraph_of_tags_alone() {
        assert!(only_tags("{{< youtube abc >}}"));
        assert!(only_tags("{% blockquote %}\n{% endblockquote %}"));
        assert!(!only_tags("Watch {{< youtube abc >}}"));
        assert!(!only_tags("plain"));
    }
}
