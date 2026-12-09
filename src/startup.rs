//! Command-line arguments, read once in `main` before the app starts.

use std::{ffi::OsString, path::PathBuf, sync::Mutex};

pub const USAGE: &str = "usage: marknext [FILE | FOLDER]\n\nOpens FILE (a Markdown file) or FOLDER, or the last session.\nWhile Marknext runs, this hands FILE or FOLDER to its window.";

/// What the command line asked for.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Args {
    /// The file or folder to open.
    pub file: Option<PathBuf>,
    /// `-h` / `--help`.
    pub help: bool,
    /// The folder `settings.json` and `keymap.json` are in, instead of
    /// the platform's config folder. Not read from the command line: tests
    /// give each run its own.
    pub config_dir: Option<PathBuf>,
}

impl Args {
    /// Reads the arguments after the program name.
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Args, String> {
        let mut out = Args::default();
        let mut only_paths = false;
        for arg in args {
            match arg.to_str() {
                Some("--") if !only_paths => only_paths = true,
                Some("-h" | "--help") if !only_paths => out.help = true,
                Some(flag) if !only_paths && flag.starts_with('-') && flag.len() > 1 => {
                    return Err(format!("unknown option {flag}"));
                }
                _ if out.file.is_some() => return Err("only one file can be opened".into()),
                _ => out.file = Some(PathBuf::from(arg)),
            }
        }
        Ok(out)
    }
}

static ARGS: Mutex<Args> = Mutex::new(Args { file: None, help: false, config_dir: None });

/// Records the arguments for the app root.
pub fn set(args: Args) {
    *ARGS.lock().unwrap_or_else(|e| e.into_inner()) = args;
}

/// The arguments `main` recorded (none in tests).
pub fn args() -> Args {
    ARGS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, String> {
        Args::parse(args.iter().map(OsString::from))
    }

    #[test]
    fn reads_a_file_and_flags() {
        assert_eq!(parse(&[]).unwrap(), Args::default());
        assert_eq!(parse(&["a.md"]).unwrap().file, Some(PathBuf::from("a.md")));
        assert!(parse(&["--help"]).unwrap().help);
        assert_eq!(parse(&["--", "-dash.md"]).unwrap().file, Some(PathBuf::from("-dash.md")));
        assert!(parse(&["-x"]).is_err());
        assert!(parse(&["a.md", "b.md"]).is_err());
    }
}
