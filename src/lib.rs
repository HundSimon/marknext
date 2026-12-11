//! Marknext: a minimal WYSIWYG Markdown editor with CLI agents beside the
//! document. `docs/PLAN.md` has the design.

pub mod agent;
pub mod blog;
pub mod commands;
pub mod doc;
#[cfg(target_os = "linux")]
pub mod ime;
pub mod logger;
pub mod markdown;
pub mod matching;
pub mod platform;
pub mod settings;
mod shell;
pub mod startup;
pub mod term;
pub mod export;
mod ui;
pub mod workspace;

use nsh_core::{
    desktop::{TitleBarOptions, TitleBarStyle, WindowAttributes},
    element::desktop::window as app_window,
    prelude::*,
};

/// The app's UI set.
#[native_module("marknext/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// The root: the main window, which draws its own slim title bar.
#[component]
pub fn App() -> impl IntoElement {
    let mut title_bar = TitleBarOptions::default();
    title_bar.style = TitleBarStyle::Hidden;
    title_bar.height = Some(px(36.0));
    let mut attributes = WindowAttributes::default();
    attributes.title_bar = Some(title_bar);
    app_window().id("main").attributes(attributes).content(shell::shell)
}
