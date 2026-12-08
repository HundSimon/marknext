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
        assert_eq!(which(""), None);
    }
}
