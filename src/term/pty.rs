//! Pseudo-terminals: a program started on the slave side, the app holding
//! the master. No crate: the few C library calls are declared here.
//!
//! Unix only for now; Windows (ConPTY) comes with the cross-platform
//! milestone (`docs/PLAN.md`).

use std::{
    ffi::OsString,
    fs::File,
    io,
    path::PathBuf,
    process::{Child, Command, Stdio},
};

/// A terminal's size in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PtySize {
    pub cols: u16,
    pub rows: u16,
}

impl Default for PtySize {
    fn default() -> Self {
        Self { cols: 80, rows: 24 }
    }
}

/// What to run in a pseudo-terminal.
#[derive(Debug, Clone, Default)]
pub struct PtyCommand {
    pub program: OsString,
    pub args: Vec<OsString>,
    /// Variables set on top of the app's environment.
    pub env: Vec<(OsString, OsString)>,
    pub cwd: Option<PathBuf>,
}

impl PtyCommand {
    pub fn new(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
            ..Self::default()
        }
    }

    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    pub fn cwd(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cwd = Some(dir.into());
        self
    }
}

/// The master side of a pseudo-terminal. Dropping every handle to it
/// (this and the clones from [`PtyMaster::reader`] and
/// [`PtyMaster::writer`]) hangs up the program's session.
#[derive(Debug)]
pub struct PtyMaster {
    file: File,
}

impl PtyMaster {
    /// A handle to read the program's output from. On Linux a read fails
    /// with `EIO` once the program side is closed: see [`is_hangup`].
    pub fn reader(&self) -> io::Result<File> {
        self.file.try_clone()
    }

    /// A handle to write the program's input to.
    pub fn writer(&self) -> io::Result<File> {
        self.file.try_clone()
    }

    /// Tells the program the terminal's new size (the kernel sends it
    /// `SIGWINCH`).
    pub fn resize(&self, size: PtySize) -> io::Result<()> {
        sys::set_size(&self.file, size)
    }
}

/// Starts `command` on a new pseudo-terminal of `size`, as the leader of a
/// new session whose controlling terminal it is.
pub fn spawn(command: &PtyCommand, size: PtySize) -> io::Result<(PtyMaster, Child)> {
    let (master, slave) = sys::open()?;
    sys::set_size(&master, size)?;
    let mut cmd = Command::new(&command.program);
    cmd.args(&command.args)
        .envs(command.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));
    if let Some(cwd) = &command.cwd {
        cmd.current_dir(cwd);
    }
    sys::make_session_leader(&mut cmd);
    let child = cmd.spawn()?;
    // `cmd` still holds the slave's descriptors; dropping it closes ours, so
    // the master sees the hangup when the program's side closes.
    drop(cmd);
    Ok((PtyMaster { file: master }, child))
}

/// Hangs up the program `pid` started in a pseudo-terminal, as closing the
/// terminal window would.
pub fn hang_up(pid: u32) {
    sys::hang_up(pid);
}

/// Asks the process group `pid` leads to end (SIGTERM): a program started
/// with `process_group(0)` and what it started.
pub fn terminate_group(pid: u32) {
    sys::terminate_group(pid);
}

/// Whether a read error means the program's side closed (Linux's `EIO`).
pub fn is_hangup(error: &io::Error) -> bool {
    error.raw_os_error() == Some(sys::EIO)
}

#[cfg(unix)]
mod sys {
    use std::{
        ffi::{CStr, c_char, c_int, c_ulong},
        fs::{File, OpenOptions},
        io,
        os::{
            fd::AsRawFd,
            unix::{fs::OpenOptionsExt, process::CommandExt},
        },
        process::Command,
    };

    use super::PtySize;

    pub(super) const EIO: i32 = 5;

    #[cfg(target_os = "linux")]
    mod consts {
        #[cfg(not(any(
            target_arch = "x86_64",
            target_arch = "x86",
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "riscv64",
            target_arch = "loongarch64"
        )))]
        compile_error!("check TIOCSWINSZ and TIOCSCTTY for this architecture");
        pub const O_NOCTTY: i32 = 0o400;
        pub const TIOCSWINSZ: u64 = 0x5414;
        pub const TIOCSCTTY: u64 = 0x540E;
    }

    #[cfg(target_os = "macos")]
    mod consts {
        pub const O_NOCTTY: i32 = 0x20000;
        pub const TIOCSWINSZ: u64 = 0x8008_7467;
        pub const TIOCSCTTY: u64 = 0x2000_7461;
    }

    #[repr(C)]
    struct Winsize {
        ws_row: u16,
        ws_col: u16,
        ws_xpixel: u16,
        ws_ypixel: u16,
    }

    unsafe extern "C" {
        fn grantpt(fd: c_int) -> c_int;
        fn unlockpt(fd: c_int) -> c_int;
        fn ptsname_r(fd: c_int, buf: *mut c_char, len: usize) -> c_int;
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
        fn setsid() -> c_int;
        fn kill(pid: c_int, signal: c_int) -> c_int;
    }

    /// SIGHUP: what a closing terminal sends its session.
    const SIGHUP: c_int = 1;

    /// Sends the hangup a closed terminal would to the session `pid`
    /// leads (the program and what it started).
    pub(super) fn hang_up(pid: u32) {
        // The program leads its own session and process group, so the
        // negative pid reaches the whole group.
        unsafe {
            kill(-(pid as c_int), SIGHUP);
        }
    }

    pub(super) fn terminate_group(pid: u32) {
        const SIGTERM: c_int = 15;
        unsafe {
            kill(-(pid as c_int), SIGTERM);
        }
    }

    fn check(ret: c_int) -> io::Result<()> {
        match ret {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }

    /// Opens a master and its slave. Both are close-on-exec (std's
    /// default); the child gets the slave as its standard streams.
    pub(super) fn open() -> io::Result<(File, File)> {
        let master = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(consts::O_NOCTTY)
            .open("/dev/ptmx")?;
        let fd = master.as_raw_fd();
        let mut name = [0 as c_char; 128];
        // SAFETY: `fd` is an open master; `name` is writable for its length.
        unsafe {
            check(grantpt(fd))?;
            check(unlockpt(fd))?;
            match ptsname_r(fd, name.as_mut_ptr(), name.len()) {
                0 => {}
                -1 => return Err(io::Error::last_os_error()),
                errno => return Err(io::Error::from_raw_os_error(errno)),
            }
        }
        // SAFETY: `ptsname_r` succeeded, so `name` holds a NUL-terminated path.
        let path = unsafe { CStr::from_ptr(name.as_ptr()) }
            .to_str()
            .map_err(io::Error::other)?
            .to_owned();
        let slave = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(consts::O_NOCTTY)
            .open(path)?;
        Ok((master, slave))
    }

    pub(super) fn set_size(master: &File, size: PtySize) -> io::Result<()> {
        let ws = Winsize {
            ws_row: size.rows,
            ws_col: size.cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: TIOCSWINSZ reads one `winsize` from the pointer.
        check(unsafe { ioctl(master.as_raw_fd(), consts::TIOCSWINSZ as c_ulong, &ws) })
    }

    pub(super) fn make_session_leader(cmd: &mut Command) {
        // SAFETY: runs in the child between fork and exec, calling only the
        // async-signal-safe `setsid` and `ioctl`; stdin is the slave by then.
        unsafe {
            cmd.pre_exec(|| {
                check(setsid())?;
                check(ioctl(0, consts::TIOCSCTTY as c_ulong, 0 as c_int))
            });
        }
    }
}

#[cfg(not(unix))]
mod sys {
    use std::{fs::File, io, process::Command};

    use super::PtySize;

    pub(super) const EIO: i32 = -1;

    fn unsupported<T>() -> io::Result<T> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "no pseudo-terminals here yet"))
    }

    pub(super) fn open() -> io::Result<(File, File)> {
        unsupported()
    }

    pub(super) fn set_size(_: &File, _: PtySize) -> io::Result<()> {
        unsupported()
    }

    pub(super) fn make_session_leader(_: &mut Command) {}

    pub(super) fn hang_up(_: u32) {}
    pub(super) fn terminate_group(_: u32) {}
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        io::{Read, Write},
        thread,
        time::Duration,
    };

    use super::*;

    /// Everything the program prints until its side closes.
    fn read_all(master: &PtyMaster) -> String {
        let mut reader = master.reader().unwrap();
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(e) if is_hangup(&e) => break,
                Err(e) => panic!("read: {e}"),
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn sh(script: &str) -> PtyCommand {
        PtyCommand::new("/bin/sh").arg("-c").arg(script)
    }

    #[test]
    fn the_program_sees_a_terminal_of_the_size_given() {
        let command = sh("stty size; tty; echo \"term=$TERM\"").env("TERM", "xterm-256color");
        let (master, mut child) = spawn(&command, PtySize { cols: 100, rows: 30 }).unwrap();
        let out = read_all(&master);
        assert!(child.wait().unwrap().success());
        assert!(out.contains("30 100"), "{out:?}");
        assert!(out.contains("/dev/"), "{out:?}");
        assert!(!out.contains("not a tty"), "{out:?}");
        assert!(out.contains("term=xterm-256color"), "{out:?}");
    }

    #[test]
    fn input_reaches_the_program() {
        let (master, mut child) = spawn(&sh("read line; echo \"got:$line\""), PtySize::default()).unwrap();
        master.writer().unwrap().write_all(b"hello\r").unwrap();
        let out = read_all(&master);
        assert!(child.wait().unwrap().success());
        assert!(out.contains("got:hello"), "{out:?}");
    }

    #[test]
    fn a_resize_reaches_the_program() {
        let (master, mut child) = spawn(&sh("sleep 0.3; stty size"), PtySize::default()).unwrap();
        thread::sleep(Duration::from_millis(50));
        master.resize(PtySize { cols: 20, rows: 10 }).unwrap();
        let out = read_all(&master);
        assert!(child.wait().unwrap().success());
        assert!(out.contains("10 20"), "{out:?}");
    }

    #[test]
    fn the_program_runs_in_the_directory_given() {
        let dir = std::env::temp_dir();
        let (master, mut child) = spawn(&sh("pwd -P").cwd(&dir), PtySize::default()).unwrap();
        let out = read_all(&master);
        assert!(child.wait().unwrap().success());
        let want = dir.canonicalize().unwrap();
        assert!(out.contains(want.to_str().unwrap()), "{out:?}");
    }
}
