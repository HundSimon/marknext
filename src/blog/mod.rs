//! Blogs built with static site generators: which one a file belongs to,
//! and the conventions each one has for front matter, drafts, images,
//! links between posts, the summary divider and new posts.
//!
//! A site is found by walking up from the file to the first folder with a
//! generator's marks (its config file and folders). Hugo, Hexo, Jekyll,
//! Zola, Astro, Eleventy and Docusaurus are known; a file in none of them
//! is a plain document, and the blog features stay out of its way.

pub mod frontmatter;
pub mod posts;
pub mod shortcodes;
pub mod time;

use std::{
    fs,
    path::{Path, PathBuf},
};

use chrono::{DateTime, FixedOffset};

use frontmatter::{Field, Format, FrontMatter};
use shortcodes::Shortcode;

/// A static site generator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Hugo,
    Hexo,
    Jekyll,
    Zola,
    Astro,
    Eleventy,
    Docusaurus,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Hugo => "Hugo",
            Kind::Hexo => "Hexo",
            Kind::Jekyll => "Jekyll",
            Kind::Zola => "Zola",
            Kind::Astro => "Astro",
            Kind::Eleventy => "Eleventy",
            Kind::Docusaurus => "Docusaurus",
        }
    }

    /// How a new date is written when the site has none to copy.
    pub fn date_style(self) -> time::Style {
        match self {
            Kind::Hugo | Kind::Zola => time::Style::Rfc3339,
            Kind::Hexo => time::Style::Spaced,
            Kind::Jekyll => time::Style::SpacedOffset,
            Kind::Astro | Kind::Eleventy | Kind::Docusaurus => time::Style::Day,
        }
    }

    /// Drafts are a folder of their own (`_drafts`), not a key.
    pub fn draft_folder(self) -> bool {
        matches!(self, Kind::Hexo | Kind::Jekyll)
    }
}

/// The front matter keys a site's posts use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keys {
    pub title: &'static str,
    pub date: &'static str,
    /// `None` where drafts are a folder.
    pub draft: Option<&'static str>,
    pub tags: &'static str,
    pub categories: Option<&'static str>,
    pub description: &'static str,
    pub slug: Option<&'static str>,
}

impl Keys {
    /// The keys of a document in no known site: the common ones.
    pub fn plain() -> Keys {
        Keys { title: "title", date: "date", draft: Some("draft"), tags: "tags", categories: Some("categories"), description: "description", slug: None }
    }
}

/// A site and the folders that matter to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub kind: Kind,
    pub root: PathBuf,
    /// The folder pages are written under (Hugo's and Zola's `content`):
    /// links between posts are relative to it.
    pub content: PathBuf,
    /// Where posts go.
    pub posts: PathBuf,
    /// Where drafts go, for generators with a drafts folder.
    pub drafts: Option<PathBuf>,
    /// The folders served at the site's root, where `/images/a.png` is.
    pub public: Vec<PathBuf>,
    /// Hexo's `post_asset_folder`: each post's images in a folder named
    /// after it.
    pub asset_folders: bool,
    /// Jekyll's `excerpt_separator`.
    pub excerpt: Option<String>,
}

fn first_existing(root: &Path, candidates: &[&str], fallback: &str) -> PathBuf {
    candidates.iter().map(|c| root.join(c)).find(|p| p.is_dir()).unwrap_or_else(|| root.join(fallback))
}

/// A top-level `key: value` of a YAML config.
fn yaml_setting(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let rest = l.strip_prefix(key)?.trim_start().strip_prefix(':')?;
        let value = rest.split(" #").next().unwrap_or("").trim().trim_matches(['"', '\'']);
        (!value.is_empty()).then(|| value.replace("\\n", "\n"))
    })
}

/// The generator whose project is `dir`, if any.
fn kind_at(dir: &Path) -> Option<Kind> {
    let has = |name: &str| dir.join(name).exists();
    let read = |name: &str| fs::read_to_string(dir.join(name)).unwrap_or_default();
    if ["hugo.toml", "hugo.yaml", "hugo.yml", "hugo.json"].iter().any(|n| has(n)) || dir.join("config/_default").is_dir() {
        return Some(Kind::Hugo);
    }
    if has("config.toml") && dir.join("content").is_dir() {
        let zola = read("config.toml").lines().any(|l| l.trim_start().starts_with("base_url"));
        return Some(if zola { Kind::Zola } else { Kind::Hugo });
    }
    if ["config.yaml", "config.yml", "config.json"].iter().any(|n| has(n))
        && dir.join("content").is_dir()
        && ["archetypes", "layouts", "themes"].iter().any(|n| dir.join(n).is_dir())
    {
        return Some(Kind::Hugo);
    }
    if has("_config.yml") || has("_config.yaml") {
        let hexo = dir.join("scaffolds").is_dir() || dir.join("source/_posts").is_dir() || read("package.json").contains("\"hexo\"");
        return Some(if hexo { Kind::Hexo } else { Kind::Jekyll });
    }
    if ["astro.config.mjs", "astro.config.js", "astro.config.ts", "astro.config.mts", "astro.config.cjs"].iter().any(|n| has(n)) {
        return Some(Kind::Astro);
    }
    if ["docusaurus.config.js", "docusaurus.config.ts", "docusaurus.config.mjs"].iter().any(|n| has(n)) {
        return Some(Kind::Docusaurus);
    }
    if [".eleventy.js", ".eleventy.cjs", "eleventy.config.js", "eleventy.config.mjs", "eleventy.config.cjs", "eleventy.config.ts"].iter().any(|n| has(n)) {
        return Some(Kind::Eleventy);
    }
    None
}

impl Site {
    /// The site at `root`, made by `kind`.
    pub fn at(kind: Kind, root: &Path) -> Site {
        let root = root.to_path_buf();
        let config = |names: &[&str]| names.iter().find_map(|n| fs::read_to_string(root.join(n)).ok()).unwrap_or_default();
        let mut site = Site {
            kind,
            content: root.clone(),
            posts: root.clone(),
            drafts: None,
            public: vec![root.clone()],
            asset_folders: false,
            excerpt: None,
            root: root.clone(),
        };
        match kind {
            Kind::Hugo => {
                site.content = root.join("content");
                site.posts = first_existing(&root, &["content/posts", "content/post", "content/blog", "content/articles"], "content/posts");
                site.public = vec![root.join("static")];
            }
            Kind::Zola => {
                site.content = root.join("content");
                site.posts = first_existing(&root, &["content/blog", "content/posts", "content/post"], "content");
                site.public = vec![root.join("static")];
            }
            Kind::Hexo => {
                site.content = root.join("source");
                site.posts = root.join("source/_posts");
                site.drafts = Some(root.join("source/_drafts"));
                site.public = vec![root.join("source")];
                let text = config(&["_config.yml", "_config.yaml"]);
                site.asset_folders = yaml_setting(&text, "post_asset_folder").as_deref() == Some("true");
            }
            Kind::Jekyll => {
                site.posts = root.join("_posts");
                site.drafts = Some(root.join("_drafts"));
                site.excerpt = yaml_setting(&config(&["_config.yml", "_config.yaml"]), "excerpt_separator");
            }
            Kind::Astro => {
                site.content = first_existing(&root, &["src/content"], "src");
                site.posts = first_existing(
                    &root,
                    &["src/content/blog", "src/content/posts", "src/content/post", "src/data/blog", "src/pages/blog", "src/pages/posts"],
                    "src/content/blog",
                );
                site.public = vec![root.join("public")];
            }
            Kind::Eleventy => {
                site.posts = first_existing(&root, &["src/posts", "src/blog", "posts", "blog", "content/blog", "content/posts", "src/content/blog"], "posts");
                site.public = vec![root.clone(), root.join("src"), root.join("public")];
            }
            Kind::Docusaurus => {
                site.posts = root.join("blog");
                site.public = vec![root.join("static")];
            }
        }
        site
    }

    /// The site `path` (a file or folder) is in: the nearest folder up
    /// from it that a generator made, below the home folder.
    pub fn of(path: &Path) -> Option<Site> {
        let path = std::path::absolute(path).ok()?;
        let start = if path.is_dir() { path.as_path() } else { path.parent()? };
        let home = crate::platform::home();
        for dir in start.ancestors().take(16) {
            if home.as_deref() == Some(dir) {
                break;
            }
            if let Some(kind) = kind_at(dir) {
                return Some(Site::at(kind, dir));
            }
        }
        None
    }

    /// The keys its posts use. `front_matter`, a post's, decides between
    /// spellings a generator leaves open (Astro's `pubDate` or `date`).
    pub fn keys(&self, front_matter: Option<&FrontMatter>) -> Keys {
        let has = |key: &str| front_matter.is_some_and(|f| f.get(key).is_some());
        let mut keys = Keys::plain();
        match self.kind {
            Kind::Hugo => keys.slug = Some("slug"),
            Kind::Zola => {
                keys.tags = "taxonomies.tags";
                keys.categories = Some("taxonomies.categories");
                keys.slug = Some("slug");
            }
            Kind::Hexo | Kind::Jekyll => keys.draft = None,
            Kind::Astro => {
                keys.date = if has("date") && !has("pubDate") { "date" } else { "pubDate" };
                keys.categories = None;
            }
            Kind::Eleventy => keys.categories = None,
            Kind::Docusaurus => {
                keys.categories = None;
                keys.slug = Some("slug");
            }
        }
        keys
    }

    /// The front matter format new posts get: TOML for Zola, else what
    /// the site's template (Hugo's archetype) uses, else YAML.
    pub fn format(&self) -> Format {
        if self.kind == Kind::Zola {
            return Format::Toml;
        }
        match self.template() {
            Some((_, text)) if text.trim_start().starts_with("+++") => Format::Toml,
            _ => Format::Yaml,
        }
    }

    /// The template new posts start from: Hugo's archetype for the posts'
    /// section (else its default), Hexo's draft scaffold (else its post
    /// scaffold).
    fn template(&self) -> Option<(PathBuf, String)> {
        let candidates: Vec<PathBuf> = match self.kind {
            Kind::Hugo => {
                let section = self.posts.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                vec![self.root.join(format!("archetypes/{section}.md")), self.root.join("archetypes/default.md")]
            }
            Kind::Hexo => vec![self.root.join("scaffolds/draft.md"), self.root.join("scaffolds/post.md")],
            _ => Vec::new(),
        };
        candidates.into_iter().find_map(|p| fs::read_to_string(&p).ok().map(|t| (p, t)))
    }

    /// Whether `path` is in the drafts folder.
    pub fn in_drafts(&self, path: &Path) -> bool {
        self.drafts.as_ref().is_some_and(|d| path.starts_with(d))
    }

    /// Whether the post at `path` with `front_matter` is a draft.
    pub fn is_draft(&self, path: &Path, front_matter: Option<&FrontMatter>) -> bool {
        if self.in_drafts(path) {
            return true;
        }
        let Some(fm) = front_matter else { return false };
        let draft = self.keys(Some(fm)).draft.and_then(|k| fm.get(k)).is_some_and(|v| v.truthy());
        let unpublished = fm.get("published").is_some_and(|v| matches!(v, Field::Bool(false)));
        draft || unpublished
    }

    /// What marks the end of a post's summary, if the generator has one.
    pub fn summary_marker(&self, path: &Path) -> Option<String> {
        let mdx = path.extension().is_some_and(|e| e == "mdx");
        match self.kind {
            Kind::Hugo => Some("<!--more-->".into()),
            Kind::Hexo | Kind::Zola => Some("<!-- more -->".into()),
            Kind::Jekyll => Some(self.excerpt.clone().unwrap_or_else(|| "<!--more-->".into())),
            Kind::Docusaurus if mdx => Some("{/* truncate */}".into()),
            Kind::Docusaurus => Some("<!-- truncate -->".into()),
            Kind::Astro | Kind::Eleventy => None,
        }
    }

    /// Where an image for the post at `doc` goes, and how it is linked.
    pub fn image_target(&self, doc: &Path) -> ImageTarget {
        let folder = doc.parent().map(Path::to_path_buf).unwrap_or_default();
        let slug = post_slug(doc);
        let bundle = is_bundle(doc);
        match self.kind {
            Kind::Hugo | Kind::Zola if bundle => ImageTarget { dir: folder.clone(), base: folder, prefix: String::new() },
            Kind::Hugo | Kind::Zola => {
                let public = self.public[0].clone();
                ImageTarget { dir: public.join("images").join(&slug), base: public, prefix: "/".into() }
            }
            Kind::Hexo if self.asset_folders => {
                let stem = doc.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(slug);
                let dir = folder.join(stem);
                ImageTarget { dir: dir.clone(), base: dir, prefix: String::new() }
            }
            Kind::Hexo => {
                let public = self.public[0].clone();
                ImageTarget { dir: public.join("images").join(&slug), base: public, prefix: "/".into() }
            }
            Kind::Jekyll => ImageTarget { dir: self.root.join("assets/images").join(&slug), base: self.root.clone(), prefix: "/".into() },
            Kind::Astro | Kind::Eleventy | Kind::Docusaurus => ImageTarget::beside(doc),
        }
    }

    /// The file an image link `src` in the post at `doc` shows, where the
    /// generator would find it: `/images/a.png` in the folder served at
    /// the root, `a.png` in Hexo's asset folder.
    pub fn image_file(&self, doc: Option<&Path>, src: &str) -> Option<PathBuf> {
        if let Some(rest) = src.strip_prefix('/') {
            let rest = rest.split(['?', '#']).next().unwrap_or(rest);
            return self.public.iter().map(|p| p.join(rest)).find(|p| p.is_file());
        }
        let doc = doc?;
        let folder = doc.parent()?;
        if self.kind == Kind::Hexo && !folder.join(src).exists() {
            let stem = doc.file_stem()?;
            let path = folder.join(stem).join(src);
            return path.is_file().then_some(path);
        }
        None
    }

    /// A Markdown link from the post at `from` to the post at `to`, in the
    /// form the generator resolves.
    pub fn link(&self, from: &Path, to: &Path, title: &str) -> String {
        let label = title.replace('[', "\\[").replace(']', "\\]");
        let stem = to.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match self.kind {
            Kind::Hugo => format!("[{label}]({{{{< ref \"{}\" >}}}})", slashed_from(&self.content, to)),
            Kind::Zola => format!("[{label}](@/{})", slashed_from(&self.content, to)),
            Kind::Hexo => {
                let quoted = if title.contains('\'') { format!("\"{}\"", title.replace('"', "")) } else { format!("'{title}'") };
                format!("{{% post_link {stem} {quoted} %}}")
            }
            Kind::Jekyll => format!("[{label}]({{% post_url {stem} %}})"),
            _ => {
                let relative = relative_path(from.parent().unwrap_or(Path::new("")), to);
                format!("[{label}]({})", relative.replace(' ', "%20"))
            }
        }
    }

    /// A new post called `title`: its file and text. `beside`, the open
    /// document, picks the section (Hugo's `content/notes`) when it is in
    /// one. `bundle` makes it a folder with `index.md` (Hugo, Zola), so its
    /// images sit beside it.
    pub fn new_post(&self, title: &str, beside: Option<&Path>, bundle: bool, now: &DateTime<FixedOffset>) -> (PathBuf, String) {
        let slug = slugify(title);
        let slug = if slug.is_empty() { format!("post-{}", now.format("%Y%m%d-%H%M%S")) } else { slug };
        let section = beside.and_then(|doc| {
            let parent = if is_bundle(doc) { doc.parent()?.parent()? } else { doc.parent()? };
            let inside = match self.kind {
                Kind::Hugo | Kind::Zola => parent.starts_with(&self.content) && parent != self.content,
                Kind::Hexo | Kind::Jekyll => false,
                _ => parent.starts_with(&self.posts),
            };
            inside.then(|| parent.to_path_buf())
        });
        let dir = match (self.kind.draft_folder(), section) {
            (true, _) => self.drafts.clone().unwrap_or_else(|| self.posts.clone()),
            (false, Some(section)) => section,
            (false, None) => self.posts.clone(),
        };
        let name = match self.kind {
            Kind::Docusaurus => format!("{}-{slug}", now.format("%Y-%m-%d")),
            _ => slug,
        };
        let bundle = bundle && matches!(self.kind, Kind::Hugo | Kind::Zola);
        let path = (1..)
            .map(|n| if n == 1 { name.clone() } else { format!("{name}-{n}") })
            .map(|n| if bundle { dir.join(n).join("index.md") } else { dir.join(format!("{n}.md")) })
            .find(|p| !p.exists() && !(bundle && p.parent().is_some_and(Path::exists)))
            .expect("some name is free");
        (path, self.new_text(title, now))
    }

    fn new_text(&self, title: &str, now: &DateTime<FixedOffset>) -> String {
        let date = time::format(now, self.kind.date_style());
        let (front_matter, body) = match self.template() {
            Some((_, template)) => {
                // Template expressions give way to plain values; the keys
                // that matter are set below, written properly.
                let filled = fill_template(&template, title, &date);
                match posts::split_front_matter(&filled) {
                    Some((fm, body)) => (fm, body.to_owned()),
                    None => (FrontMatter::empty(self.format()), filled),
                }
            }
            None => (FrontMatter::empty(self.format()), String::new()),
        };
        let mut fm = front_matter;
        let keys = self.keys(Some(&fm));
        fm.set(keys.title, Some(&Field::Text(title.to_owned())));
        let style = fm.get(keys.date).and_then(|d| time::style_of(&d.text())).unwrap_or(self.kind.date_style());
        fm.set(keys.date, Some(&Field::Date(time::format(now, style))));
        if let Some(draft) = keys.draft {
            fm.set(draft, Some(&Field::Bool(true)));
        }
        if fm.get(keys.tags).is_none() {
            fm.set(keys.tags, Some(&Field::List(Vec::new())));
        }
        let body = body.trim_start_matches(['\n', '\r']).trim_end();
        if body.is_empty() { format!("{}\n\n", fm.text()) } else { format!("{}\n\n{body}\n", fm.text()) }
    }

    /// Where the draft at `path` goes when it is published, for
    /// generators with a drafts folder; `None` when it stays.
    pub fn published_path(&self, path: &Path, now: &DateTime<FixedOffset>) -> Option<PathBuf> {
        if !self.in_drafts(path) {
            return None;
        }
        let name = path.file_name()?.to_string_lossy().into_owned();
        let name = match self.kind {
            Kind::Jekyll if !has_date_prefix(&name) => format!("{}-{name}", now.format("%Y-%m-%d")),
            _ => name,
        };
        let target = self.posts.join(name);
        Some(target)
    }

    /// Moves the post at `from` to `to` along with its asset folder, where
    /// the site keeps one per post. Both move or neither does, so a post
    /// never goes out without its images.
    pub fn move_post(&self, from: &Path, to: &Path) -> Result<(), String> {
        let failed = |to: &Path, e: std::io::Error| format!("{}: {e}", to.display());
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir).map_err(|e| failed(dir, e))?;
        }
        let (assets, moved_assets) = (from.with_extension(""), to.with_extension(""));
        let has_assets = self.asset_folders && assets.is_dir();
        if has_assets {
            if moved_assets.exists() {
                return Err(format!("the image folder {} is already there", moved_assets.display()));
            }
            std::fs::rename(&assets, &moved_assets).map_err(|e| failed(&moved_assets, e))?;
        }
        std::fs::rename(from, to).map_err(|e| {
            let mut message = failed(to, e);
            if has_assets && let Err(e) = std::fs::rename(&moved_assets, &assets) {
                message.push_str(&format!("; its images are left in {}: {e}", moved_assets.display()));
            }
            message
        })
    }

    /// The shortcodes (or tags) a post can use: the generator's own and
    /// the site's and its themes'.
    pub fn shortcodes(&self) -> Vec<Shortcode> {
        let built_in = |list: &[(&str, &str)]| -> Vec<Shortcode> {
            list.iter().map(|(n, s)| Shortcode { name: (*n).into(), snippet: (*s).into(), origin: "built in".into() }).collect()
        };
        let mut out = match self.kind {
            Kind::Hugo => built_in(&[
                ("figure", "{{< figure src=\"|\" alt=\"\" >}}"),
                ("details", "{{< details summary=\"Details\" >}}\n|\n{{< /details >}}"),
                ("highlight", "{{< highlight go >}}\n|\n{{< /highlight >}}"),
                ("youtube", "{{< youtube | >}}"),
                ("vimeo", "{{< vimeo | >}}"),
                ("gist", "{{< gist | >}}"),
                ("x", "{{< x user=\"\" id=\"|\" >}}"),
                ("instagram", "{{< instagram | >}}"),
                ("qr", "{{< qr text=\"|\" />}}"),
                ("param", "{{< param \"|\" >}}"),
                ("ref", "{{< ref \"|\" >}}"),
                ("relref", "{{< relref \"|\" >}}"),
            ]),
            Kind::Hexo => built_in(&[
                ("blockquote", "{% blockquote %}\n|\n{% endblockquote %}"),
                ("codeblock", "{% codeblock lang:js %}\n|\n{% endcodeblock %}"),
                ("pullquote", "{% pullquote %}\n|\n{% endpullquote %}"),
                ("raw", "{% raw %}\n|\n{% endraw %}"),
                ("asset_img", "{% asset_img | %}"),
                ("asset_link", "{% asset_link | %}"),
                ("post_link", "{% post_link | %}"),
                ("post_path", "{% post_path | %}"),
                ("iframe", "{% iframe | %}"),
                ("img", "{% img | %}"),
                ("link", "{% link | %}"),
                ("include_code", "{% include_code | %}"),
                ("youtube", "{% youtube | %}"),
                ("vimeo", "{% vimeo | %}"),
            ]),
            Kind::Jekyll => built_in(&[
                ("highlight", "{% highlight ruby %}\n|\n{% endhighlight %}"),
                ("raw", "{% raw %}\n|\n{% endraw %}"),
                ("post_url", "{% post_url | %}"),
                ("link", "{% link | %}"),
            ]),
            _ => Vec::new(),
        };
        let mut add_folder = |dir: PathBuf, origin: &str, make: &dyn Fn(&str, &str) -> String| {
            let Ok(entries) = fs::read_dir(&dir) else { return };
            let mut found: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
            found.sort();
            for path in found {
                let Some(name) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) else { continue };
                let name = name.split('.').next().unwrap_or(&name).to_owned();
                if out.iter().any(|s| s.name == name) {
                    continue;
                }
                let text = fs::read_to_string(&path).unwrap_or_default();
                out.push(Shortcode { snippet: make(&name, &text), name, origin: origin.to_owned() });
            }
        };
        let themes = |sub: &str| -> Vec<(PathBuf, String)> {
            let Ok(entries) = fs::read_dir(self.root.join("themes")) else { return Vec::new() };
            let mut list: Vec<(PathBuf, String)> =
                entries.flatten().map(|e| (e.path().join(sub), e.file_name().to_string_lossy().into_owned())).collect();
            list.sort();
            list
        };
        match self.kind {
            Kind::Hugo => {
                let make = |name: &str, text: &str| {
                    if text.contains(".Inner") { format!("{{{{< {name} >}}}}\n|\n{{{{< /{name} >}}}}") } else { format!("{{{{< {name} | >}}}}") }
                };
                for sub in ["layouts/_shortcodes", "layouts/shortcodes"] {
                    add_folder(self.root.join(sub), "site", &make);
                }
                for sub in ["layouts/_shortcodes", "layouts/shortcodes"] {
                    for (dir, theme) in themes(sub) {
                        add_folder(dir, &theme, &make);
                    }
                }
            }
            Kind::Zola => {
                let make = |name: &str, text: &str| {
                    if text.contains("body") { format!("{{% {name}() %}}\n|\n{{% end %}}") } else { format!("{{{{ {name}(|) }}}}") }
                };
                add_folder(self.root.join("templates/shortcodes"), "site", &make);
                for (dir, theme) in themes("templates/shortcodes") {
                    add_folder(dir, &theme, &make);
                }
            }
            Kind::Jekyll => {
                // Includes are named with their extension.
                let make = |name: &str, _: &str| format!("{{% include {name}.html | %}}");
                add_folder(self.root.join("_includes"), "site", &make);
            }
            _ => {}
        }
        out
    }
}

/// Where an image goes and how its link is written: `prefix` and the
/// path from `base`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageTarget {
    pub dir: PathBuf,
    pub base: PathBuf,
    pub prefix: String,
}

impl ImageTarget {
    /// An `assets` folder beside the document, linked relatively: for
    /// documents in no site, and generators that read relative images.
    pub fn beside(doc: &Path) -> ImageTarget {
        let folder = doc.parent().map(Path::to_path_buf).unwrap_or_default();
        ImageTarget { dir: folder.join("assets"), base: folder, prefix: String::new() }
    }

    /// The link to `path`, which is under `base`.
    pub fn link(&self, path: &Path) -> Option<String> {
        let relative = path.strip_prefix(&self.base).ok()?;
        Some(format!("{}{}", self.prefix, crate::platform::slashed(relative)))
    }
}

/// Whether `doc` is a page bundle's page (`index.md`, `_index.md`).
pub fn is_bundle(doc: &Path) -> bool {
    doc.file_stem().is_some_and(|s| s == "index" || s == "_index")
}

fn has_date_prefix(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() > 11 && b[..4].iter().all(u8::is_ascii_digit) && b[4] == b'-' && b[7] == b'-' && b[10] == b'-'
}

/// A post's slug from its file: the bundle's folder for `index.md`, the
/// name without Jekyll's date in front.
pub fn post_slug(doc: &Path) -> String {
    let stem = if is_bundle(doc) { doc.parent().and_then(Path::file_name) } else { doc.file_stem() };
    let stem = stem.map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "post".into());
    let stem = if has_date_prefix(&stem) { stem[11..].to_owned() } else { stem };
    let slug = slugify(&stem);
    if slug.is_empty() { "post".into() } else { slug }
}

/// `title` as a file name and URL part: letters and digits (of any
/// script) in lower case, `-` for the rest.
pub fn slugify(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').chars().take(80).collect::<String>().trim_end_matches('-').to_owned()
}

/// `to` relative to the folder `from`, with `/` between parts.
fn relative_path(from: &Path, to: &Path) -> String {
    let from: Vec<_> = from.components().collect();
    let to_parts: Vec<_> = to.components().collect();
    let common = from.iter().zip(&to_parts).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = vec!["..".into(); from.len() - common];
    parts.extend(to_parts[common..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    let joined = parts.join("/");
    if joined.starts_with("..") { joined } else { format!("./{joined}") }
}

fn slashed_from(base: &Path, path: &Path) -> String {
    crate::platform::slashed(path.strip_prefix(base).unwrap_or(path))
}

/// A Hugo archetype or Hexo scaffold with its expressions filled in:
/// those naming the title or the date get them, the rest go.
fn fill_template(template: &str, title: &str, date: &str) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find("}}") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let expression = &rest[start + 2..start + end];
        let lower = expression.to_lowercase();
        if lower.contains("date") {
            out.push_str(date);
        } else if lower.contains("title") || lower.contains("name") || lower.contains("basename") {
            out.push_str(title);
        }
        rest = &rest[start + end + 2..];
    }
    out.push_str(rest);
    out
}

/// What Publish Post runs once the post is public: `blog.publish` in
/// settings.json, a program and its arguments, where `{title}`, `{file}`
/// (from the site's folder) and `{path}` stand for the post's. It runs in
/// the agent panel from the site's folder. Empty when there is none, with
/// what was wrong with it.
///
/// ```json
/// { "blog": { "publish": ["sh", "-c", "git add -A && git commit -m 'Publish {title}' && git push"] } }
/// ```
pub fn publish_command(settings: Option<&serde_json::Value>) -> (Vec<String>, Option<String>) {
    let Some(value) = settings.and_then(|s| s.get("blog")).and_then(|b| b.get("publish")) else { return (Vec::new(), None) };
    let command: Option<Vec<String>> =
        value.as_array().and_then(|list| list.iter().map(|v| v.as_str().map(str::to_owned)).collect()).filter(|c: &Vec<String>| !c.is_empty());
    match command {
        Some(command) => (command, None),
        None => (Vec::new(), Some("settings.json: \"blog\": { \"publish\" } should be a list of strings: a program and its arguments".to_owned())),
    }
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
}

/// Incremental word and reading-time counter matching [`reading`], so the
/// editor can count words directly over AST text nodes without copying the
/// whole document into a temporary `String`.
#[derive(Default)]
pub struct WordCounter {
    words: usize,
    ideographs: usize,
    in_word: bool,
}

impl WordCounter {
    pub fn push(&mut self, text: &str) {
        for c in text.chars() {
            if c.is_whitespace() {
                self.in_word = false;
            } else if is_cjk(c) {
                self.ideographs += 1;
                self.in_word = false;
            } else if c.is_alphanumeric() {
                if !self.in_word {
                    self.words += 1;
                }
                self.in_word = true;
            } else if !matches!(c, '\'' | '’' | '-' | '_' | '.') {
                self.in_word = false;
            }
        }
    }

    /// Ends any word currently in progress (e.g. between blocks).
    pub fn break_word(&mut self) {
        self.in_word = false;
    }

    pub fn finish(self) -> (usize, usize) {
        let minutes = (self.words as f64 / 230.0 + self.ideographs as f64 / 400.0).ceil() as usize;
        (self.words + self.ideographs, minutes)
    }
}

/// How many words a text has and how long it takes to read, in minutes:
/// words between spaces, and each Chinese, Japanese or Korean character
/// as one, read at 230 and 400 a minute.
pub fn reading(text: &str) -> (usize, usize) {
    let mut counter = WordCounter::default();
    counter.push(text);
    counter.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str, files: &[&str]) -> Dir {
            let dir = std::env::temp_dir().join(format!("marknext-blog-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            for file in files {
                let (name, text) = file.split_once('=').unwrap_or((file, ""));
                let path = dir.join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                if name.ends_with('/') {
                    fs::create_dir_all(&path).unwrap();
                } else {
                    fs::write(path, text).unwrap();
                }
            }
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn generators_are_told_apart() {
        let cases: &[(&str, &[&str], Kind)] = &[
            ("hugo", &["hugo.toml", "content/posts/a.md"], Kind::Hugo),
            ("hugo-old", &["config.toml=baseURL = 'x'", "content/posts/a.md"], Kind::Hugo),
            ("zola", &["config.toml=base_url = \"x\"", "content/blog/a.md"], Kind::Zola),
            ("hexo", &["_config.yml", "scaffolds/post.md", "source/_posts/a.md"], Kind::Hexo),
            ("jekyll", &["_config.yml", "_posts/2026-01-01-a.md"], Kind::Jekyll),
            ("astro", &["astro.config.mjs", "src/content/blog/a.md"], Kind::Astro),
            ("eleventy", &["eleventy.config.js", "posts/a.md"], Kind::Eleventy),
            ("docusaurus", &["docusaurus.config.ts", "blog/a.md"], Kind::Docusaurus),
        ];
        for (tag, files, kind) in cases {
            let dir = Dir::new(tag, files);
            let file = dir.0.join(files.last().unwrap());
            let site = Site::of(&file).unwrap_or_else(|| panic!("{tag}: no site"));
            assert_eq!(site.kind, *kind, "{tag}");
            assert_eq!(site.root, dir.0, "{tag}");
        }
        let plain = Dir::new("plain", &["notes/a.md"]);
        assert_eq!(Site::of(&plain.0.join("notes/a.md")), None);
    }

    #[test]
    fn images_go_where_each_generator_serves_them() {
        let dir = Dir::new("images", &["hugo.toml", "content/posts/a.md", "content/posts/b/index.md", "static/"]);
        let site = Site::of(&dir.0.join("content/posts/a.md")).unwrap();
        let flat = site.image_target(&dir.0.join("content/posts/a.md"));
        assert_eq!(flat.dir, dir.0.join("static/images/a"));
        assert_eq!(flat.link(&flat.dir.join("x.png")).as_deref(), Some("/images/a/x.png"));
        let bundle = site.image_target(&dir.0.join("content/posts/b/index.md"));
        assert_eq!(bundle.link(&bundle.dir.join("x.png")).as_deref(), Some("x.png"));
        fs::create_dir_all(dir.0.join("static/images/a")).unwrap();
        fs::write(dir.0.join("static/images/a/x.png"), "").unwrap();
        assert_eq!(site.image_file(None, "/images/a/x.png"), Some(dir.0.join("static/images/a/x.png")));

        let jekyll = Site::at(Kind::Jekyll, &dir.0);
        let target = jekyll.image_target(&dir.0.join("_posts/2026-01-02-hello-world.md"));
        assert_eq!(target.link(&target.dir.join("x.png")).as_deref(), Some("/assets/images/hello-world/x.png"));
        let mut hexo = Site::at(Kind::Hexo, &dir.0);
        hexo.asset_folders = true;
        let target = hexo.image_target(&dir.0.join("source/_posts/hi.md"));
        assert_eq!((target.dir.clone(), target.link(&target.dir.join("x.png"))), (dir.0.join("source/_posts/hi"), Some("x.png".into())));
    }

    #[test]
    fn links_between_posts() {
        let root = Path::new("/s");
        let hugo = Site::at(Kind::Hugo, root);
        let (from, to) = (root.join("content/posts/a.md"), root.join("content/posts/b/index.md"));
        assert_eq!(hugo.link(&from, &to, "B [x]"), "[B \\[x\\]]({{< ref \"posts/b/index.md\" >}})");
        assert_eq!(Site::at(Kind::Zola, root).link(&from, &to, "B"), "[B](@/posts/b/index.md)");
        assert_eq!(Site::at(Kind::Hexo, root).link(&from, &root.join("source/_posts/b.md"), "It's"), "{% post_link b \"It's\" %}");
        assert_eq!(Site::at(Kind::Jekyll, root).link(&from, &root.join("_posts/2026-01-01-b.md"), "B"), "[B]({% post_url 2026-01-01-b %})");
        assert_eq!(Site::at(Kind::Astro, root).link(&root.join("a/x.md"), &root.join("b/y z.md"), "Y"), "[Y](../b/y%20z.md)");
        assert_eq!(relative_path(Path::new("/a"), Path::new("/a/b.md")), "./b.md");
    }

    #[test]
    fn new_posts_follow_the_site() {
        let now = DateTime::parse_from_rfc3339("2026-12-09T14:30:00+08:00").unwrap();
        let dir = Dir::new(
            "new",
            &[
                "hugo.toml",
                "content/notes/x.md",
                "content/posts/",
                "archetypes/default.md=+++\ntitle = '{{ replace .File.ContentBaseName \"-\" \" \" | title }}'\ndate = {{ .Date }}\ndraft = true\n+++\n\nBody\n",
            ],
        );
        let site = Site::of(&dir.0.join("content/posts")).unwrap();
        let (path, text) = site.new_post("Hello, World: It's 你好", None, false, &now);
        assert_eq!(path, dir.0.join("content/posts/hello-world-it-s-你好.md"));
        assert_eq!(text, "+++\ntitle = \"Hello, World: It's 你好\"\ndate = 2026-12-09T14:30:00+08:00\ndraft = true\ntags = []\n+++\n\nBody\n");
        let (path, _) = site.new_post("Hi", Some(&dir.0.join("content/notes/x.md")), true, &now);
        assert_eq!(path, dir.0.join("content/notes/hi/index.md"));

        let jekyll = Site::at(Kind::Jekyll, &dir.0);
        let (path, text) = jekyll.new_post("Hi", None, false, &now);
        assert_eq!(path, dir.0.join("_drafts/hi.md"));
        assert_eq!(text, "---\ntitle: Hi\ndate: 2026-12-09 14:30:00 +0800\ntags: []\n---\n\n");
        assert_eq!(jekyll.published_path(&path, &now), Some(dir.0.join("_posts/2026-12-09-hi.md")));
        assert_eq!(Site::at(Kind::Docusaurus, &dir.0).new_post("Hi", None, false, &now).0, dir.0.join("blog/2026-12-09-hi.md"));
    }

    #[test]
    fn a_post_and_its_images_move_together_or_not_at_all() {
        let dir = Dir::new("move", &["source/_drafts/a.md=A", "source/_drafts/a/1.png=image", "source/_drafts/gone/2.png=image"]);
        let mut site = Site::at(Kind::Hexo, &dir.0);
        site.asset_folders = true;
        let (drafts, posts) = (dir.0.join("source/_drafts"), dir.0.join("source/_posts"));
        assert_eq!(site.move_post(&drafts.join("a.md"), &posts.join("a.md")), Ok(()));
        assert!(posts.join("a.md").is_file() && posts.join("a/1.png").is_file());
        assert!(!drafts.join("a").exists());
        // The post itself cannot move: its images come back.
        assert!(site.move_post(&drafts.join("gone.md"), &posts.join("gone.md")).is_err());
        assert!(drafts.join("gone/2.png").is_file());
        assert!(!posts.join("gone").exists());
    }

    #[test]
    fn site_shortcodes_are_listed() {
        let dir = Dir::new("codes", &["hugo.toml", "content/", "layouts/shortcodes/note.html={{ .Inner }}", "themes/t/layouts/shortcodes/badge.html=x"]);
        let site = Site::of(&dir.0.join("content")).unwrap();
        let codes = site.shortcodes();
        let note = codes.iter().find(|c| c.name == "note").unwrap();
        assert_eq!((note.snippet.as_str(), note.origin.as_str()), ("{{< note >}}\n|\n{{< /note >}}", "site"));
        let badge = codes.iter().find(|c| c.name == "badge").unwrap();
        assert_eq!((badge.snippet.as_str(), badge.origin.as_str()), ("{{< badge | >}}", "t"));
        assert!(codes.iter().any(|c| c.name == "figure"));
    }

    #[test]
    fn words_and_reading_time() {
        assert_eq!(reading("Hello, world! It's a test-case."), (5, 1));
        assert_eq!(reading("你好世界 and more"), (6, 1));
        assert_eq!(reading(""), (0, 0));
        assert_eq!(slugify("  Rust & Go: 2026!  "), "rust-go-2026");
        assert_eq!(post_slug(Path::new("/s/_posts/2026-01-02-My Post.md")), "my-post");
    }
}
