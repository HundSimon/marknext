//! Front matter read and changed a line at a time, YAML (`---`) or TOML
//! (`+++`), so everything the app does not touch keeps its spelling,
//! order and comments.
//!
//! Only the shapes blog front matter uses are understood: scalars
//! (strings, booleans, dates, numbers), lists of strings (inline `[a, b]`
//! or YAML's `- a` lines) and, in TOML, keys of one table (`[taxonomies]`,
//! named `taxonomies.tags`). A value of another shape reads as its text,
//! and setting it writes it again in one of those shapes.

/// How the front matter is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Yaml,
    Toml,
}

impl Format {
    pub fn fence(self) -> &'static str {
        match self {
            Format::Yaml => "---",
            Format::Toml => "+++",
        }
    }
}

/// A value of the front matter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Field {
    Text(String),
    Bool(bool),
    /// A date or date and time, written bare where the format has dates.
    Date(String),
    /// A number, written bare (`weight = 10`).
    Number(String),
    List(Vec<String>),
}

impl Field {
    /// The value as one line of text: a list's items with `, ` between.
    pub fn text(&self) -> String {
        match self {
            Field::Text(s) | Field::Date(s) | Field::Number(s) => s.clone(),
            Field::Bool(b) => b.to_string(),
            Field::List(items) => items.join(", "),
        }
    }

    /// The value as a list: a text value is one item (a list written as
    /// `tags: one` in YAML).
    pub fn list(&self) -> Vec<String> {
        match self {
            Field::List(items) => items.clone(),
            Field::Text(s) | Field::Date(s) | Field::Number(s) if !s.trim().is_empty() => vec![s.trim().to_owned()],
            _ => Vec::new(),
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Field::Bool(b) => *b,
            Field::Text(s) => matches!(s.trim(), "true" | "yes" | "on"),
            _ => false,
        }
    }
}

/// Front matter as lines between its fences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontMatter {
    pub format: Format,
    open: String,
    close: String,
    lines: Vec<String>,
}

/// Splits `text` at the commas of an inline list, outside quotes.
fn split_list(inner: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in inner.chars() {
        match quote {
            Some(q) => {
                current.push(c);
                if escaped {
                    escaped = false;
                } else if c == '\\' && q == '"' {
                    escaped = true;
                } else if c == q {
                    quote = None;
                }
            }
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                current.push(c);
            }
            None if c == ',' => items.push(std::mem::take(&mut current)),
            None => current.push(c),
        }
    }
    items.push(current);
    items.into_iter().map(|i| unquote(i.trim())).filter(|i| !i.is_empty()).collect()
}

/// A quoted string's text; anything else as it is.
fn unquote(value: &str) -> String {
    let value = value.trim();
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        let inner = &value[1..value.len() - 1];
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => {}
            }
        }
        return out;
    }
    if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
        return value[1..value.len() - 1].replace("''", "'");
    }
    value.to_owned()
}

/// `value` without a ` # comment` after it, outside quotes.
fn strip_comment(value: &str) -> &str {
    let mut quote: Option<char> = None;
    let bytes: Vec<char> = value.chars().collect();
    let mut at = 0;
    for (i, &c) in bytes.iter().enumerate() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' && (i == 0 || bytes[i - 1].is_whitespace()) => {
                return value[..at].trim_end();
            }
            None => {}
        }
        at += c.len_utf8();
    }
    value.trim_end()
}

/// Whether `value`, as written, is a number (`10`, `-1.5`, `1_000`).
pub fn is_number(value: &str) -> bool {
    let digits = value.strip_prefix(['-', '+']).unwrap_or(value);
    digits.starts_with(|c: char| c.is_ascii_digit()) && digits.replace('_', "").parse::<f64>().is_ok()
}

/// Whether `value` looks like a TOML date or date-time.
fn looks_like_date(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() >= 10 && b[..4].iter().all(u8::is_ascii_digit) && b[4] == b'-' && b[5..7].iter().all(u8::is_ascii_digit) && b[7] == b'-' && b[8..10].iter().all(u8::is_ascii_digit)
}

fn yaml_quote(value: &str, in_list: bool) -> String {
    let plain_words = ["true", "false", "yes", "no", "on", "off", "null", "~"];
    let needs = value.is_empty()
        || value != value.trim()
        || value.contains(": ")
        || value.ends_with(':')
        || value.contains(" #")
        || value.contains('\n')
        || value.starts_with(['[', ']', '{', '}', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`', '#', ',', '?', '-', ':'])
        || plain_words.contains(&value.to_lowercase().as_str())
        || value.parse::<f64>().is_ok()
        || (in_list && value.contains([',', '[', ']', '{', '}']));
    if needs { toml_string(value) } else { value.to_owned() }
}

/// A double-quoted string, as both YAML and TOML read it.
fn toml_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The key a line sets, with what follows its `:` or `=`.
fn key_of(line: &str, format: Format) -> Option<(String, &str)> {
    if line.starts_with([' ', '\t', '#', '-', '[']) || line.trim().is_empty() {
        return None;
    }
    let separator = match format {
        Format::Yaml => ':',
        Format::Toml => '=',
    };
    let (key, rest) = if let Some(quoted) = line.strip_prefix('"') {
        let end = quoted.find('"')?;
        let rest = quoted[end + 1..].trim_start().strip_prefix(separator)?;
        (quoted[..end].to_owned(), rest)
    } else {
        let at = line.find(separator)?;
        let key = line[..at].trim();
        if key.is_empty() || key.contains(' ') {
            return None;
        }
        // `title: a: b` keys `title`; a `:` in the key is not ours.
        if format == Format::Yaml && !(line[at + 1..].is_empty() || line[at + 1..].starts_with([' ', '\t'])) {
            return None;
        }
        (key.to_owned(), &line[at + 1..])
    };
    Some((key, rest))
}

impl FrontMatter {
    /// Reads a front matter block, fences included.
    pub fn parse(raw: &str) -> Option<FrontMatter> {
        let mut lines: Vec<&str> = raw.lines().collect();
        let open = lines.first()?.trim_end();
        let format = match open {
            "---" => Format::Yaml,
            "+++" => Format::Toml,
            _ => return None,
        };
        if lines.len() < 2 {
            return None;
        }
        let close = lines.pop()?.trim_end();
        if close != open && !(format == Format::Yaml && close == "...") {
            return None;
        }
        Some(FrontMatter {
            format,
            open: open.to_owned(),
            close: close.to_owned(),
            lines: lines[1..].iter().map(|l| (*l).to_owned()).collect(),
        })
    }

    /// Front matter with nothing in it yet.
    pub fn empty(format: Format) -> FrontMatter {
        FrontMatter { format, open: format.fence().to_owned(), close: format.fence().to_owned(), lines: Vec::new() }
    }

    pub fn text(&self) -> String {
        let mut out = self.open.clone();
        for line in &self.lines {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        out.push_str(&self.close);
        out
    }

    /// How many keys it sets at the top.
    pub fn len(&self) -> usize {
        self.lines.iter().filter(|l| key_of(l, self.format).is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The keys it sets, in order: the top's, then in TOML those of each
    /// table as `table.key`. A table of tables (`[[menu]]`) or a nested
    /// one (`[params.author]`) is not read ([`Self::has_more`]).
    pub fn keys(&self) -> Vec<String> {
        let mut keys = Vec::new();
        // The table the lines are in: the top (`Some(None)`), a named one,
        // or one not read (`None`).
        let mut table: Option<Option<String>> = Some(None);
        for line in &self.lines {
            if let Some(header) = self.header(line) {
                table = header.map(Some);
                continue;
            }
            let Some(current) = &table else { continue };
            if let Some((key, _)) = key_of(line, self.format) {
                keys.push(match current {
                    Some(name) => format!("{name}.{key}"),
                    None => key,
                });
            }
        }
        keys
    }

    /// The table a TOML header line opens: `Some(Some(name))` for one
    /// [`Self::keys`] reads, `Some(None)` for one it does not.
    fn header(&self, line: &str) -> Option<Option<String>> {
        let trimmed = line.trim();
        if self.format != Format::Toml || !trimmed.starts_with('[') {
            return None;
        }
        let name = trimmed.strip_prefix('[').and_then(|t| t.strip_suffix(']')).map(str::trim);
        Some(name.filter(|n| !n.is_empty() && !n.contains(['[', ']', '.', '"', '\''])).map(str::to_owned))
    }

    /// Whether it has tables [`Self::keys`] does not read (`[[menu]]`,
    /// `[params.author]`).
    pub fn has_more(&self) -> bool {
        self.lines.iter().any(|l| self.header(l).is_some_and(|name| name.is_none()))
    }

    /// Whether `key`'s value is one a field can show and write back: a
    /// line holding a scalar or a list, or a list on lines of its own. A
    /// nested map, a block of text or an inline table is not.
    pub fn editable(&self, key: &str) -> bool {
        let Some((start, end)) = self.entry(key) else { return false };
        let Some((_, rest)) = key_of(&self.lines[start], self.format) else { return false };
        let value = strip_comment(rest.trim());
        if value.starts_with(['{', '|', '>', '&', '*', '!']) || value.starts_with("\"\"\"") {
            return false;
        }
        if end == start + 1 {
            return true;
        }
        let more = &self.lines[start + 1..end];
        match self.format {
            Format::Yaml => {
                value.is_empty()
                    && more.iter().all(|l| {
                        let item = l.trim_start();
                        item.is_empty() || item.strip_prefix('-').is_some_and(|i| !strip_comment(i.trim()).contains(": "))
                    })
            }
            Format::Toml => value.starts_with('['),
        }
    }

    /// The lines (start, end exclusive) of the table `[name]`'s entries
    /// in TOML; the top table for `None`.
    fn table(&self, name: Option<&str>) -> Option<(usize, usize)> {
        let header = |l: &str| l.trim_start().starts_with('[');
        match name {
            None => Some((0, self.lines.iter().position(|l| header(l)).unwrap_or(self.lines.len()))),
            Some(name) => {
                let at = self.lines.iter().position(|l| {
                    let t = l.trim();
                    t.strip_prefix('[').and_then(|t| t.strip_suffix(']')).is_some_and(|t| t.trim() == name)
                })?;
                let end = self.lines[at + 1..].iter().position(|l| header(l)).map_or(self.lines.len(), |p| at + 1 + p);
                Some((at + 1, end))
            }
        }
    }

    /// The lines `key` takes: its own and those its value goes on to.
    fn entry(&self, key: &str) -> Option<(usize, usize)> {
        let (table, name) = match self.format {
            Format::Toml => match key.split_once('.') {
                Some((table, name)) => (Some(table), name),
                None => (None, key),
            },
            Format::Yaml => (None, key),
        };
        let (from, to) = self.table(table)?;
        let start = (from..to).find(|&i| key_of(&self.lines[i], self.format).is_some_and(|(k, _)| k == name))?;
        let mut end = start + 1;
        match self.format {
            Format::Yaml => {
                while end < to && (self.lines[end].starts_with([' ', '\t']) || self.lines[end].starts_with("- ") || self.lines[end] == "-") {
                    end += 1;
                }
            }
            Format::Toml => {
                let rest = key_of(&self.lines[start], self.format).map(|(_, r)| r.trim().to_owned()).unwrap_or_default();
                let opens = |s: &str| s.matches('[').count() as isize - s.matches(']').count() as isize;
                if rest.starts_with('[') {
                    let mut depth = opens(strip_comment(&rest));
                    while depth > 0 && end < to {
                        depth += opens(strip_comment(&self.lines[end]));
                        end += 1;
                    }
                } else if rest.starts_with("\"\"\"") && rest.matches("\"\"\"").count() == 1 {
                    while end < to && !self.lines[end].contains("\"\"\"") {
                        end += 1;
                    }
                    end = (end + 1).min(to);
                }
            }
        }
        Some((start, end))
    }

    /// The value of `key` (`table.key` for a TOML table's).
    pub fn get(&self, key: &str) -> Option<Field> {
        let (start, end) = self.entry(key)?;
        let (_, rest) = key_of(&self.lines[start], self.format)?;
        let more = &self.lines[start + 1..end];
        let value = strip_comment(rest.trim()).to_owned();
        let joined = || {
            let mut all = value.clone();
            for line in more {
                all.push(' ');
                all.push_str(strip_comment(line.trim()));
            }
            all
        };
        if value.starts_with('[') {
            let all = joined();
            let inner = all.trim().trim_start_matches('[');
            let inner = inner.rfind(']').map_or(inner, |at| &inner[..at]);
            return Some(Field::List(split_list(inner)));
        }
        match self.format {
            Format::Yaml if value.is_empty() => {
                let items: Vec<String> =
                    more.iter().filter_map(|l| l.trim_start().strip_prefix('-')).map(|i| unquote(strip_comment(i.trim()))).collect();
                if items.is_empty() && !more.is_empty() {
                    return Some(Field::Text(more.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ")));
                }
                Some(if items.is_empty() { Field::Text(String::new()) } else { Field::List(items) })
            }
            Format::Yaml if value.starts_with('|') || value.starts_with('>') => {
                let separator = if value.starts_with('|') { "\n" } else { " " };
                Some(Field::Text(more.iter().map(|l| l.trim()).collect::<Vec<_>>().join(separator)))
            }
            Format::Toml if value.starts_with("\"\"\"") => {
                let all: Vec<String> = std::iter::once(value.clone()).chain(more.iter().cloned()).collect();
                Some(Field::Text(all.join("\n").trim_matches('"').trim().to_owned()))
            }
            _ => Some(match value.as_str() {
                "true" => Field::Bool(true),
                "false" => Field::Bool(false),
                v if self.format == Format::Toml && looks_like_date(v) => Field::Date(v.to_owned()),
                v if is_number(v) => Field::Number(v.to_owned()),
                v => Field::Text(unquote(v)),
            }),
        }
    }

    /// The lines `key` is written on with `value`, in the style its old
    /// lines (`old`) had.
    fn written(&self, name: &str, value: &Field, old: &[String]) -> Vec<String> {
        let key = if name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-')) { name.to_owned() } else { toml_string(name) };
        match self.format {
            Format::Yaml => match value {
                Field::Text(s) => vec![format!("{key}: {}", yaml_quote(s, false))],
                Field::Date(s) | Field::Number(s) => vec![format!("{key}: {s}")],
                Field::Bool(b) => vec![format!("{key}: {b}")],
                Field::List(items) => {
                    let inline = old.first().and_then(|l| key_of(l, Format::Yaml)).is_some_and(|(_, r)| r.trim().starts_with('['));
                    if items.is_empty() {
                        return vec![format!("{key}: []")];
                    }
                    if inline {
                        let items: Vec<String> = items.iter().map(|i| yaml_quote(i, true)).collect();
                        return vec![format!("{key}: [{}]", items.join(", "))];
                    }
                    let indent = old
                        .iter()
                        .skip(1)
                        .find_map(|l| l.find('-').filter(|&at| l[..at].trim().is_empty()).map(|at| l[..at].to_owned()))
                        .unwrap_or_else(|| "  ".to_owned());
                    std::iter::once(format!("{key}:")).chain(items.iter().map(|i| format!("{indent}- {}", yaml_quote(i, false)))).collect()
                }
            },
            Format::Toml => vec![match value {
                Field::Text(s) => format!("{key} = {}", toml_string(s)),
                Field::Date(s) if looks_like_date(s) => format!("{key} = {s}"),
                Field::Date(s) => format!("{key} = {}", toml_string(s)),
                Field::Number(s) => format!("{key} = {s}"),
                Field::Bool(b) => format!("{key} = {b}"),
                Field::List(items) => {
                    format!("{key} = [{}]", items.iter().map(|i| toml_string(i)).collect::<Vec<_>>().join(", "))
                }
            }],
        }
    }

    /// Sets `key` to `value`, or takes it out with `None`. A key already
    /// there is rewritten where it stands; a new one goes after the
    /// others of its table.
    pub fn set(&mut self, key: &str, value: Option<&Field>) {
        let name = match self.format {
            Format::Toml => key.split_once('.').map_or(key, |(_, n)| n),
            Format::Yaml => key,
        };
        if let Some((start, end)) = self.entry(key) {
            let old: Vec<String> = self.lines[start..end].to_vec();
            let new = value.map(|v| self.written(name, v, &old)).unwrap_or_default();
            if new != old {
                self.lines.splice(start..end, new);
            }
            return;
        }
        let Some(value) = value else { return };
        let new = self.written(name, value, &[]);
        let table = match self.format {
            Format::Toml => key.split_once('.').map(|(t, _)| t),
            Format::Yaml => None,
        };
        match self.table(table) {
            Some((from, to)) => {
                // After the table's last non-blank line.
                let at = (from..to).rev().find(|&i| !self.lines[i].trim().is_empty()).map_or(from, |i| i + 1);
                self.lines.splice(at..at, new);
            }
            None => {
                if self.lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    self.lines.push(String::new());
                }
                self.lines.push(format!("[{}]", table.unwrap_or_default()));
                self.lines.extend(new);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_values_read_in_their_shapes() {
        let fm = FrontMatter::parse(
            "---\ntitle: \"Hello: world\" # note\ndate: 2026-01-02T03:04:05+08:00\ndraft: true\ntags:\n  - rust\n  - 'it''s'\ncategories: [a, \"b, c\"]\nsummary: >\n  one\n  two\n---",
        )
        .unwrap();
        assert_eq!(fm.get("title"), Some(Field::Text("Hello: world".into())));
        assert_eq!(fm.get("date").unwrap().text(), "2026-01-02T03:04:05+08:00");
        assert_eq!(fm.get("draft"), Some(Field::Bool(true)));
        assert_eq!(fm.get("tags"), Some(Field::List(vec!["rust".into(), "it's".into()])));
        assert_eq!(fm.get("categories"), Some(Field::List(vec!["a".into(), "b, c".into()])));
        assert_eq!(fm.get("summary"), Some(Field::Text("one two".into())));
        assert_eq!(fm.get("missing"), None);
        assert_eq!(fm.len(), 6);
    }

    #[test]
    fn yaml_edits_touch_only_their_lines() {
        let text = "---\n# kept\ntitle: Old\ntags:\n- a\nextra: x\n---";
        let mut fm = FrontMatter::parse(text).unwrap();
        fm.set("title", Some(&Field::Text("New: title".into())));
        fm.set("tags", Some(&Field::List(vec!["a".into(), "b".into()])));
        fm.set("draft", Some(&Field::Bool(false)));
        assert_eq!(fm.text(), "---\n# kept\ntitle: \"New: title\"\ntags:\n- a\n- b\nextra: x\ndraft: false\n---");
        fm.set("extra", None);
        fm.set("tags", Some(&Field::List(Vec::new())));
        assert_eq!(fm.text(), "---\n# kept\ntitle: \"New: title\"\ntags: []\ndraft: false\n---");
        // Setting a value it already has changes nothing.
        let mut same = FrontMatter::parse(text).unwrap();
        same.set("title", Some(&Field::Text("Old".into())));
        assert_eq!(same.text(), text);
    }

    #[test]
    fn toml_reads_and_writes_tables() {
        let text = "+++\ntitle = \"A \\\"q\\\"\"\ndate = 2026-01-02\ndraft = false\n\n[taxonomies]\ntags = [\n  \"x\",\n  \"y\",\n]\n+++";
        let mut fm = FrontMatter::parse(text).unwrap();
        assert_eq!(fm.get("title"), Some(Field::Text("A \"q\"".into())));
        assert_eq!(fm.get("date"), Some(Field::Date("2026-01-02".into())));
        assert_eq!(fm.get("taxonomies.tags"), Some(Field::List(vec!["x".into(), "y".into()])));
        fm.set("taxonomies.tags", Some(&Field::List(vec!["z".into()])));
        fm.set("slug", Some(&Field::Text("s".into())));
        fm.set("taxonomies.categories", Some(&Field::List(vec!["c".into()])));
        fm.set("date", Some(&Field::Date("2026-02-03T04:05:06+01:00".into())));
        assert_eq!(
            fm.text(),
            "+++\ntitle = \"A \\\"q\\\"\"\ndate = 2026-02-03T04:05:06+01:00\ndraft = false\nslug = \"s\"\n\n[taxonomies]\ntags = [\"z\"]\ncategories = [\"c\"]\n+++"
        );
        let mut bare = FrontMatter::parse("+++\ntitle = \"t\"\n+++").unwrap();
        bare.set("extra.tags", Some(&Field::List(vec!["a".into()])));
        assert_eq!(bare.text(), "+++\ntitle = \"t\"\n\n[extra]\ntags = [\"a\"]\n+++");
    }

    #[test]
    fn new_front_matter_and_odd_input() {
        let mut fm = FrontMatter::empty(Format::Yaml);
        fm.set("title", Some(&Field::Text("true".into())));
        assert_eq!(fm.text(), "---\ntitle: \"true\"\n---");
        assert!(FrontMatter::parse("--\nx: y\n--").is_none());
        assert!(FrontMatter::parse("---").is_none());
        let fm = FrontMatter::parse("---\nurl: http://x.y/z\ntags: solo\n---").unwrap();
        assert_eq!(fm.get("url"), Some(Field::Text("http://x.y/z".into())));
        assert_eq!(fm.get("tags").unwrap().list(), vec!["solo".to_owned()]);
    }

    #[test]
    fn keys_are_listed_with_what_a_field_can_edit() {
        let yaml = "---\ntitle: T\nweight: 10\nversion: \"2\"\ntoc: true\ncover:\n  image: a.png\ndescription: |\n  Two\n  lines\naliases:\n  - /old\nlinks:\n  - name: x\n---";
        let mut fm = FrontMatter::parse(yaml).unwrap();
        assert_eq!(fm.keys(), ["title", "weight", "version", "toc", "cover", "description", "aliases", "links"]);
        let editable: Vec<String> = fm.keys().into_iter().filter(|k| fm.editable(k)).collect();
        assert_eq!(editable, ["title", "weight", "version", "toc", "aliases"]);
        assert!(!fm.has_more());
        // A number stays one; a quoted number stays a string.
        assert_eq!(fm.get("weight"), Some(Field::Number("10".into())));
        assert_eq!(fm.get("version"), Some(Field::Text("2".into())));
        fm.set("weight", Some(&Field::Number("-2.5".into())));
        assert!(fm.text().contains("\nweight: -2.5\n"), "{}", fm.text());

        let toml = "+++\ntitle = 'T'\n[extra]\ntoc = true\n[[menu.main]]\nname = 'x'\n[params.author]\nname = 'y'\n+++";
        let fm = FrontMatter::parse(toml).unwrap();
        assert_eq!(fm.keys(), ["title", "extra.toc"]);
        assert!(fm.has_more());
        assert_eq!(fm.get("extra.toc"), Some(Field::Bool(true)));
        assert!(is_number("1_000") && !is_number("2026-01-02") && !is_number("Infinity") && !is_number("-"));
    }
}
