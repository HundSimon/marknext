//! What differs between Linux, macOS and Windows outside the PTY: the home
//! and config folders, finding a program on `PATH`, the default shell, and
//! keeping helper programs from opening console windows on Windows.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// The user's home folder.
pub fn home() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// The folder the config folders go in: `$XDG_CONFIG_HOME` when set, else
/// `%APPDATA%` on Windows and `~/.config` elsewhere.
pub fn config_base() -> Option<PathBuf> {
    let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    if xdg.is_some() {
        return xdg;
    }
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(PathBuf::from).filter(|p| p.is_absolute());
    }
    home().map(|h| h.join(".config"))
}

/// `path` with symlinks and `..` resolved, as `canonicalize` gives it but
/// without the `\\?\` prefix it puts on Windows paths, so it compares
/// equal to the same path reached another way. As it is when it does not
/// exist.
pub fn canonical(path: &Path) -> PathBuf {
    let real = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    plain(&real.to_string_lossy()).map_or(real, PathBuf::from)
}

/// The plain form of a verbatim Windows path (`\\?\C:\a`, `\\?\UNC\host\share`).
fn plain(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    if let Some(unc) = rest.strip_prefix(r"UNC\") {
        return Some(format!(r"\\{unc}"));
    }
    (rest.as_bytes().get(1) == Some(&b':')).then(|| rest.to_owned())
}

/// A relative path as shown to people and agents: parts joined with `/`
/// on every system.
pub fn slashed(path: &Path) -> String {
    if path.is_absolute() {
        return path.display().to_string();
    }
    path.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// The endings Windows tries for a program named without one.
fn extensions() -> Vec<String> {
    if !cfg!(windows) {
        return vec![String::new()];
    }
    let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned());
    std::iter::once(String::new()).chain(pathext.split(';').filter(|e| !e.is_empty()).map(str::to_lowercase)).collect()
}

/// Where `program` is: itself when it is a path, else the first match on
/// `PATH`. On Windows `claude` also finds `claude.exe` and `claude.cmd`.
pub fn which(program: &str) -> Option<PathBuf> {
    let path = Path::new(program);
    if program.is_empty() {
        return None;
    }
    if path.components().count() > 1 || path.is_absolute() {
        return path.is_file().then(|| path.to_path_buf());
    }
    let has_extension = path.extension().is_some();
    let extensions = extensions();
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).find_map(|dir| {
        extensions
            .iter()
            .filter(|e| e.is_empty() || !has_extension)
            .map(|e| dir.join(format!("{program}{e}")))
            .find(|candidate| candidate.is_file())
    })
}

/// The shell the agent panel starts: `$SHELL` (or `/bin/sh`), and on
/// Windows PowerShell, the newer one when it is installed.
pub fn default_shell() -> String {
    if cfg!(windows) {
        return if which("pwsh").is_some() { "pwsh.exe" } else { "powershell.exe" }.to_owned();
    }
    std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".to_owned())
}

/// A command for a helper program (git, rg, an AI CLI). On Windows it
/// starts without a console window, which a windowed app's console
/// programs would otherwise each open.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// The browser has no blocking threads: `f` runs at once, on the caller's
/// thread, and the returned future is ready.
#[cfg(target_arch = "wasm32")]
pub fn blocking<R>(f: impl FnOnce() -> R) -> std::future::Ready<Result<R, ()>> {
    std::future::ready(Ok(f()))
}

/// Pastes into the text that has the keyboard focus, as the system's own
/// Paste does.
#[cfg(not(target_os = "linux"))]
pub fn paste() {
    nsh_core::element::desktop::perform_menu_role(nsh_core::desktop::MenuRole::Paste);
}

/// Pastes into the text that has the keyboard focus, as Ctrl+V does. The
/// menu role cannot: GTK leaves a text view's paste action off until the
/// view's own menu has shown.
#[cfg(target_os = "linux")]
pub fn paste() {
    use gtk4::prelude::*;
    drop(nsh_core::element::run_on_main_thread(|| {
        // Tests run without GTK.
        if !gtk4::is_initialized_main_thread() {
            return;
        }
        let window = gtk4::Window::list_toplevels().into_iter().filter_map(|w| w.downcast::<gtk4::Window>().ok()).find(|w| w.is_active());
        let focus = window.and_then(|w| GtkWindowExt::focus(&w));
        if let Some(view) = focus.and_downcast::<gtk4::TextView>() {
            view.emit_paste_clipboard();
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_found_on_the_path() {
        #[cfg(unix)]
        {
            assert!(which("sh").is_some_and(|p| p.is_absolute()));
            assert_eq!(which("/bin/sh"), Some(PathBuf::from("/bin/sh")));
        }
        assert_eq!(which("surely-no-such-program-here"), None);
        assert_eq!(plain(r"\\?\C:\Users\a.md").as_deref(), Some(r"C:\Users\a.md"));
        assert_eq!(plain(r"\\?\UNC\host\share\a.md").as_deref(), Some(r"\\host\share\a.md"));
        assert_eq!(plain("/home/a.md"), None);
        assert_eq!(slashed(&Path::new("sub").join("other.md")), "sub/other.md");
        assert_eq!(which(""), None);
    }
}
