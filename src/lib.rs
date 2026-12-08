//! Marknext: a minimal WYSIWYG Markdown editor with CLI agents beside the
//! document. `docs/PLAN.md` has the design.

pub mod commands;
pub mod doc;
pub mod logger;
pub mod markdown;
pub mod settings;
mod shell;
pub mod startup;
pub mod term;

use nsh_core::{element::desktop::window as app_window, prelude::*};

/// The app's UI set.
#[native_module("marknext/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// The root: the main window's content.
#[component]
pub fn App() -> impl IntoElement {
    app_window().id("main").content(shell::shell)
}
