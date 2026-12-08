//! The editor's schema: nsh's starter and table kits, two types for source
//! kept as written, and attributes that remember how Markdown spelled a
//! construct (`*` or `_`, `-` or `*`, ATX or setext) so an edited block is
//! written back in the file's own style.

use std::sync::OnceLock;

use nsh_base::rich_editor::{
    extensions::{
        extension::{Extension, ExtensionManager, GlobalAttributes},
        kit,
        markdown::markdown as markdown_plugins,
        starter,
    },
    model::{AttrSpec, DomOutputSpec, MarkSpec, NodeSpec, Schema},
    commands::BoxCommand,
    state::Plugin,
};
use serde_json::Value;

/// Block source the schema cannot model: front matter, math blocks, raw
/// HTML, link and footnote definitions. Shown and edited as monospace text.
pub const RAW_BLOCK: &str = "rawBlock";
/// Inline source the schema cannot model (inline math, inline HTML,
/// footnote references): a mark over its literal text.
pub const RAW_INLINE: &str = "rawInline";

/// Attributes that only record spelling. Two documents that differ in
/// these alone say the same thing.
pub const STYLE_ATTRS: &[&str] = &["marker", "bullet", "delimiter", "spread", "setext", "fence", "meta", "style", "reference", "referenceKind", "autolink", "align", "compact"];

fn style_attr() -> AttrSpec {
    let mut spec = AttrSpec::default();
    spec.default = Some(Value::Null);
    spec.rendered = false;
    spec
}

fn attrs(names: &[&str]) -> Vec<(String, AttrSpec)> {
    names.iter().map(|n| ((*n).to_owned(), style_attr())).collect()
}

fn global(types: &[&str], names: &[&str]) -> GlobalAttributes {
    GlobalAttributes::new(types.iter().map(|t| (*t).to_owned()).collect(), attrs(names))
}

fn raw_block() -> NodeSpec {
    // A code block's shape: text only, no marks, monospace.
    let (_, mut spec) = starter::nodes::code_block();
    spec.to_dom = Some(DomOutputSpec::tag("pre").attr("data-type", RAW_BLOCK).child(DomOutputSpec::tag("code").hole()));
    spec.parse_dom = Vec::new();
    let mut kind = style_attr();
    kind.default = Some(Value::from("other"));
    spec.attrs = vec![("kind".into(), kind), ("language".into(), style_attr())];
    spec
}

fn raw_inline() -> MarkSpec {
    let mut spec = MarkSpec::default();
    spec.inclusive = false;
    spec.code = true;
    spec.excludes = Some("_".into());
    spec.to_dom = Some(DomOutputSpec::tag("code").attr("data-type", RAW_INLINE).hole());
    // What the source is ("math", "footnote", "html", "other"), for its look.
    let mut kind = style_attr();
    kind.default = Some(Value::from("other"));
    spec.attrs = vec![("kind".into(), kind)];
    spec
}

fn marknext() -> Extension {
    Extension::new("marknext")
        .add_extensions(|_| vec![Extension::node(RAW_BLOCK, |_| raw_block()), Extension::mark(RAW_INLINE, |_| raw_inline())])
        .add_global_attributes(|_| {
            vec![
                global(&["bold", "italic", "horizontalRule"], &["marker"]),
                global(&["bulletList", "taskList"], &["bullet", "spread"]),
                global(&["orderedList"], &["delimiter", "spread"]),
                global(&["heading"], &["setext"]),
                global(&["codeBlock"], &["fence", "meta"]),
                global(&["hardBreak"], &["style"]),
                global(&["link", "image"], &["reference", "referenceKind", "autolink"]),
                global(&["table"], &["align", "compact"]),
            ]
        })
}

fn manager() -> &'static ExtensionManager {
    static MANAGER: OnceLock<ExtensionManager> = OnceLock::new();
    MANAGER.get_or_init(|| {
        ExtensionManager::with_core(vec![kit::starter_kit(), kit::table_kit(), marknext()]).expect("the editor's extensions are valid")
    })
}

/// The editor's schema.
pub fn schema() -> Schema {
    manager().schema().clone()
}

/// The editor's plugins: key bindings, input rules, history and the rest.
pub fn plugins() -> Vec<Plugin> {
    let mut plugins = markdown_plugins(Default::default());
    plugins.extend(manager().plugins());
    plugins
}

/// One of the editor's commands by its Tiptap name (`toggleBold`,
/// `toggleHeading` with `{ "level": 2 }`).
pub fn command(name: &str, args: &Value) -> Option<BoxCommand> {
    let manager = manager();
    match manager.commands().make(name, args, manager.schema()) {
        Ok(command) => Some(command),
        Err(e) => {
            log::warn!("editor command {name}: {e}");
            None
        }
    }
}

#[cfg(test)]
pub fn command_names() -> Vec<String> {
    manager().commands().names()
}
