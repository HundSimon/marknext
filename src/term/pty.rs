//! Pseudo-terminals: a program started on the slave side, the app holding
//! the master. No crate: the few system calls are declared here.
//!
//! On Linux and macOS it is `/dev/ptmx` and a new session whose
//! controlling terminal is the slave. On Windows it is a pseudoconsole
//! (ConPTY, Windows 10 1809 and later) with two pipes: the program's input
//! and its output.

use std::{ffi::OsString, fs::File, io, path::PathBuf};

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
pub struct PtyMaster {
    inner: sys::Master,
}

impl PtyMaster {
    /// A handle to read the program's output from. Once the program side
    /// is closed a read ends (0 bytes) or fails: see [`is_hangup`].
    pub fn reader(&self) -> io::Result<File> {
        self.inner.reader()
    }

    /// A handle to write the program's input to.
    pub fn writer(&self) -> io::Result<File> {
        self.inner.writer()
    }

    /// Tells the program the terminal's new size (on Unix the kernel sends
    /// it `SIGWINCH`).
    pub fn resize(&self, size: PtySize) -> io::Result<()> {
        self.inner.resize(size)
    }

    /// Ends the program as closing its terminal window would: a hangup on
    /// Unix, closing the pseudoconsole on Windows.
    pub fn hang_up(&self) {
        self.inner.hang_up();
    }
}

/// The program started in a pseudo-terminal.
pub struct PtyChild {
    inner: sys::Child,
}

impl PtyChild {
    /// Its process id.
    pub fn id(&self) -> u32 {
        self.inner.id()
    }

    /// Waits for it to end: its exit code, `None` when a signal ended it.
    pub fn wait(&mut self) -> io::Result<Option<i32>> {
        self.inner.wait()
    }
}

/// Starts `command` on a new pseudo-terminal of `size`. On Unix it leads a
/// new session whose controlling terminal that is.
pub fn spawn(command: &PtyCommand, size: PtySize) -> io::Result<(PtyMaster, PtyChild)> {
    let (inner, child) = sys::spawn(command, size)?;
    Ok((PtyMaster { inner }, PtyChild { inner: child }))
}

/// Asks the process group `pid` leads to end: SIGTERM to a program started
/// with `process_group(0)` and what it started; on Windows the process
/// tree, through `taskkill`.
pub fn terminate_group(pid: u32) {
    sys::terminate_group(pid);
}

/// Whether a read error means the program's side closed: `EIO` on Linux,
/// a broken pipe on Windows.
pub fn is_hangup(error: &io::Error) -> bool {
    error.raw_os_error() == Some(sys::HANGUP) || error.kind() == io::ErrorKind::BrokenPipe
}

/// One argument as Windows programs split their command line (the
/// Microsoft C runtime's rules): quoted when it has spaces or quotes, with
/// the backslashes before a quote doubled.
#[cfg_attr(not(windows), allow(dead_code))]
fn quote_windows_arg(arg: &str, out: &mut String) {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\x0b', '"']) {
        out.push_str(arg);
        return;
    }
    out.push('"');
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
}

/// The app's environment with `overrides` over it, as Windows wants it:
/// sorted by name ignoring case, names compared ignoring case.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_environment(base: impl Iterator<Item = (OsString, OsString)>, overrides: &[(OsString, OsString)]) -> Vec<(OsString, OsString)> {
    let key = |k: &OsString| k.to_string_lossy().to_uppercase();
    let mut vars: Vec<(OsString, OsString)> = base.collect();
    for (k, v) in overrides {
        vars.retain(|(old, _)| key(old) != key(k));
        vars.push((k.clone(), v.clone()));
    }
    vars.sort_by_key(|(k, _)| key(k));
    vars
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
        process::{Command, Stdio},
    };

    use super::{PtyCommand, PtySize};

    /// What a read of the master fails with once the slave is closed.
    pub(super) const HANGUP: i32 = 5; // EIO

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

    /// From the macOS SDK's `<sys/fcntl.h>` and `<sys/ttycom.h>`, the same
    /// on Intel and Apple silicon.
    #[cfg(target_os = "macos")]
    mod consts {
        pub const O_NOCTTY: i32 = 0x20000;
        /// `_IOW('t', 103, struct winsize)`
        pub const TIOCSWINSZ: u64 = 0x8008_7467;
        /// `_IO('t', 97)`
        pub const TIOCSCTTY: u64 = 0x2000_7461;
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    compile_error!("pseudo-terminals are written for Linux, macOS and Windows");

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
        fn signal(signum: c_int, handler: usize) -> usize;
    }

    /// SIGHUP: what a closing terminal sends its session.
    const SIGHUP: c_int = 1;
    const SIGTERM: c_int = 15;
    /// `SIG_DFL` on Linux and macOS.
    const SIG_DFL: usize = 0;

    pub(super) struct Master {
        file: File,
        pid: u32,
    }

    impl Master {
        pub(super) fn reader(&self) -> io::Result<File> {
            self.file.try_clone()
        }

        pub(super) fn writer(&self) -> io::Result<File> {
            self.file.try_clone()
        }

        pub(super) fn resize(&self, size: PtySize) -> io::Result<()> {
            set_size(&self.file, size)
        }

        /// Sends the hangup a closed terminal would to the session the
        /// program leads (it and what it started).
        pub(super) fn hang_up(&self) {
            // The program leads its own session and process group, so the
            // negative pid reaches the whole group.
            unsafe {
                kill(-(self.pid as c_int), SIGHUP);
            }
        }
    }

    pub(super) struct Child(std::process::Child);

    impl Child {
        pub(super) fn id(&self) -> u32 {
            self.0.id()
        }

        pub(super) fn wait(&mut self) -> io::Result<Option<i32>> {
            self.0.wait().map(|status| status.code())
        }
    }

    pub(super) fn terminate_group(pid: u32) {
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

    pub(super) fn spawn(command: &PtyCommand, size: PtySize) -> io::Result<(Master, Child)> {
        let (master, slave) = open()?;
        set_size(&master, size)?;
        let mut cmd = Command::new(&command.program);
        cmd.args(&command.args)
            .envs(command.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        if let Some(cwd) = &command.cwd {
            cmd.current_dir(cwd);
        }
        // SAFETY: runs in the child between fork and exec, calling only the
        // async-signal-safe `signal`, `setsid` and `ioctl`; stdin is the slave
        // by then. Resetting SIGHUP to SIG_DFL keeps `hang_up` working even
        // when the parent process inherited SIG_IGN (common under desktop
        // launchers and background runners).
        unsafe {
            cmd.pre_exec(|| {
                signal(SIGHUP, SIG_DFL);
                check(setsid())?;
                check(ioctl(0, consts::TIOCSCTTY as c_ulong, 0 as c_int))
            });
        }
        let child = cmd.spawn()?;
        // `cmd` still holds the slave's descriptors; dropping it closes
        // ours, so the master sees the hangup when the program's side
        // closes.
        drop(cmd);
        Ok((Master { file: master, pid: child.id() }, Child(child)))
    }

    /// Opens a master and its slave. Both are close-on-exec (std's
    /// default); the child gets the slave as its standard streams.
    fn open() -> io::Result<(File, File)> {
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

    fn set_size(master: &File, size: PtySize) -> io::Result<()> {
        let ws = Winsize {
            ws_row: size.rows,
            ws_col: size.cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: TIOCSWINSZ reads one `winsize` from the pointer.
        check(unsafe { ioctl(master.as_raw_fd(), consts::TIOCSWINSZ as c_ulong, &ws) })
    }
}

#[cfg(windows)]
mod sys {
    use std::{
        ffi::{OsStr, c_void},
        fs::File,
        io,
        mem::{size_of, zeroed},
        os::windows::{
            ffi::OsStrExt,
            io::{FromRawHandle, OwnedHandle, AsRawHandle},
        },
        path::Path,
        ptr::{null, null_mut},
        sync::{Arc, Mutex},
    };

    use super::{PtyCommand, PtySize, quote_windows_arg, windows_environment};

    /// ERROR_BROKEN_PIPE: what a read of the output pipe fails with once
    /// the pseudoconsole is closed.
    pub(super) const HANGUP: i32 = 109;

    type Handle = *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Coord {
        x: i16,
        y: i16,
    }

    #[repr(C)]
    struct StartupInfoW {
        cb: u32,
        reserved: *mut u16,
        desktop: *mut u16,
        title: *mut u16,
        x: u32,
        y: u32,
        x_size: u32,
        y_size: u32,
        x_count_chars: u32,
        y_count_chars: u32,
        fill_attribute: u32,
        flags: u32,
        show_window: u16,
        reserved2_len: u16,
        reserved2: *mut u8,
        std_input: Handle,
        std_output: Handle,
        std_error: Handle,
    }

    #[repr(C)]
    struct StartupInfoExW {
        startup_info: StartupInfoW,
        attribute_list: *mut c_void,
    }

    #[repr(C)]
    struct ProcessInformation {
        process: Handle,
        thread: Handle,
        process_id: u32,
        thread_id: u32,
    }

    const PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: usize = 0x0002_0016;
    const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
    const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
    const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
    const INFINITE: u32 = 0xFFFF_FFFF;
    const WAIT_OBJECT_0: u32 = 0;
    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreatePipe(read: *mut Handle, write: *mut Handle, attributes: *const c_void, size: u32) -> i32;
        fn CreatePseudoConsole(size: Coord, input: Handle, output: Handle, flags: u32, console: *mut Handle) -> i32;
        fn ResizePseudoConsole(console: Handle, size: Coord) -> i32;
        fn ClosePseudoConsole(console: Handle);
        fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> i32;
        fn UpdateProcThreadAttribute(
            list: *mut c_void,
            flags: u32,
            attribute: usize,
            value: *const c_void,
            size: usize,
            previous: *mut c_void,
            returned: *mut usize,
        ) -> i32;
        fn DeleteProcThreadAttributeList(list: *mut c_void);
        fn CreateProcessW(
            application: *const u16,
            command_line: *mut u16,
            process_attributes: *const c_void,
            thread_attributes: *const c_void,
            inherit_handles: i32,
            flags: u32,
            environment: *const c_void,
            cwd: *const u16,
            startup: *const StartupInfoW,
            info: *mut ProcessInformation,
        ) -> i32;
        fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        fn GetExitCodeProcess(handle: Handle, code: *mut u32) -> i32;
    }

    fn check(ok: i32) -> io::Result<()> {
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    fn check_hresult(hr: i32) -> io::Result<()> {
        if hr < 0 { Err(io::Error::other(format!("pseudoconsole error {:#010x}", hr as u32))) } else { Ok(()) }
    }

    fn coord(size: PtySize) -> Coord {
        Coord { x: size.cols.min(i16::MAX as u16) as i16, y: size.rows.min(i16::MAX as u16) as i16 }
    }

    fn wide(text: &OsStr) -> Vec<u16> {
        text.encode_wide().chain(Some(0)).collect()
    }

    /// The pseudoconsole, closed once: by a hangup, when the program
    /// ends, or when the last handle goes.
    struct Console(Mutex<Option<usize>>);

    impl Console {
        fn close(&self) {
            let handle = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(handle) = handle {
                // SAFETY: the handle came from CreatePseudoConsole and is
                // closed once (taken out above).
                unsafe { ClosePseudoConsole(handle as Handle) };
            }
        }
    }

    impl Drop for Console {
        fn drop(&mut self) {
            self.close();
        }
    }

    pub(super) struct Master {
        input: File,
        output: File,
        console: Arc<Console>,
    }

    impl Master {
        pub(super) fn reader(&self) -> io::Result<File> {
            self.output.try_clone()
        }

        pub(super) fn writer(&self) -> io::Result<File> {
            self.input.try_clone()
        }

        pub(super) fn resize(&self, size: PtySize) -> io::Result<()> {
            match *self.console.0.lock().unwrap_or_else(|e| e.into_inner()) {
                // SAFETY: an open pseudoconsole's handle.
                Some(handle) => check_hresult(unsafe { ResizePseudoConsole(handle as Handle, coord(size)) }),
                None => Ok(()),
            }
        }

        /// Closes the pseudoconsole, which ends the programs attached to
        /// it. Before Windows 11 24H2 the close waits for its output to be
        /// read, so it runs on a thread of its own.
        pub(super) fn hang_up(&self) {
            let console = self.console.clone();
            std::thread::spawn(move || console.close());
        }
    }

    pub(super) struct Child {
        process: OwnedHandle,
        pid: u32,
    }

    impl Child {
        pub(super) fn id(&self) -> u32 {
            self.pid
        }

        pub(super) fn wait(&mut self) -> io::Result<Option<i32>> {
            let handle = self.process.as_raw_handle();
            // SAFETY: an open process handle; `code` is writable.
            unsafe {
                if WaitForSingleObject(handle, INFINITE) != WAIT_OBJECT_0 {
                    return Err(io::Error::last_os_error());
                }
                let mut code = 0u32;
                check(GetExitCodeProcess(handle, &mut code))?;
                Ok(Some(code as i32))
            }
        }
    }

    pub(super) fn terminate_group(pid: u32) {
        let _ = crate::platform::command("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }

    fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
        let (mut read, mut write) = (null_mut(), null_mut());
        // SAFETY: both pointers are writable; no security attributes.
        unsafe {
            check(CreatePipe(&mut read, &mut write, null(), 0))?;
            Ok((OwnedHandle::from_raw_handle(read), OwnedHandle::from_raw_handle(write)))
        }
    }

    /// The command line, and the program to start when it is not the
    /// first word: a batch file (`claude.cmd`, as npm installs it) runs
    /// in `cmd.exe`.
    fn command_line(command: &PtyCommand) -> (Option<Vec<u16>>, Vec<u16>) {
        let named = command.program.to_string_lossy().into_owned();
        let program = crate::platform::which(&named).unwrap_or_else(|| named.clone().into());
        let mut line = String::new();
        quote_windows_arg(&program.to_string_lossy(), &mut line);
        for arg in &command.args {
            line.push(' ');
            quote_windows_arg(&arg.to_string_lossy(), &mut line);
        }
        let batch = program
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        if batch {
            let shell = std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into());
            // `/s` takes the outer quotes off and keeps the rest as it is.
            let line = format!("\"{}\" /d /s /c \"{line}\"", shell.to_string_lossy());
            return (None, wide(OsStr::new(&line)));
        }
        let application = Path::new(&program).is_absolute().then(|| wide(program.as_os_str()));
        (application, wide(OsStr::new(&line)))
    }

    fn environment(command: &PtyCommand) -> Vec<u16> {
        let mut block = Vec::new();
        for (key, value) in windows_environment(std::env::vars_os(), &command.env) {
            block.extend(key.encode_wide());
            block.push(u16::from(b'='));
            block.extend(value.encode_wide());
            block.push(0);
        }
        block.push(0);
        block
    }

    pub(super) fn spawn(command: &PtyCommand, size: PtySize) -> io::Result<(Master, Child)> {
        // The program reads `input_read` and writes `output_write`; the app
        // holds the other ends.
        let (input_read, input_write) = pipe()?;
        let (output_read, output_write) = pipe()?;
        let mut handle: Handle = null_mut();
        // SAFETY: both pipe ends are open; `handle` is writable.
        check_hresult(unsafe {
            CreatePseudoConsole(coord(size), input_read.as_raw_handle(), output_write.as_raw_handle(), 0, &mut handle)
        })?;
        let console = Arc::new(Console(Mutex::new(Some(handle as usize))));

        // A list of one attribute: the pseudoconsole.
        let mut list_size = 0usize;
        // SAFETY: asks the size only; fails with "insufficient buffer".
        unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut list_size) };
        let mut list = vec![0usize; list_size.div_ceil(size_of::<usize>())];
        let list_ptr = list.as_mut_ptr().cast::<c_void>();
        // SAFETY: `list` has the size asked for; the pseudoconsole handle
        // outlives the list, which is deleted below.
        unsafe {
            check(InitializeProcThreadAttributeList(list_ptr, 1, 0, &mut list_size))?;
            let updated = UpdateProcThreadAttribute(
                list_ptr,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                handle as *const c_void,
                size_of::<Handle>(),
                null_mut(),
                null_mut(),
            );
            if updated == 0 {
                let error = io::Error::last_os_error();
                DeleteProcThreadAttributeList(list_ptr);
                return Err(error);
            }
        }

        // SAFETY: plain data, all zeros is valid.
        let mut startup: StartupInfoExW = unsafe { zeroed() };
        startup.startup_info.cb = size_of::<StartupInfoExW>() as u32;
        // No standard handles of the app's: the program's are the console's.
        startup.startup_info.flags = STARTF_USESTDHANDLES;
        startup.startup_info.std_input = INVALID_HANDLE_VALUE;
        startup.startup_info.std_output = INVALID_HANDLE_VALUE;
        startup.startup_info.std_error = INVALID_HANDLE_VALUE;
        startup.attribute_list = list_ptr;

        let (application, mut line) = command_line(command);
        let environment = environment(command);
        let cwd = command.cwd.as_ref().map(|d| wide(d.as_os_str()));
        // SAFETY: zeroed out-parameter, filled by CreateProcessW.
        let mut info: ProcessInformation = unsafe { zeroed() };
        // SAFETY: every pointer is valid for the call: NUL-terminated wide
        // strings, a double-NUL environment block, the startup info.
        let created = unsafe {
            let created = CreateProcessW(
                application.as_ref().map_or(null(), |a| a.as_ptr()),
                line.as_mut_ptr(),
                null(),
                null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                environment.as_ptr().cast(),
                cwd.as_ref().map_or(null(), |d| d.as_ptr()),
                &startup.startup_info,
                &mut info,
            );
            let result = check(created);
            DeleteProcThreadAttributeList(list_ptr);
            result
        };
        // The console holds its own copies of the program's pipe ends.
        drop((input_read, output_write));
        created?;
        // SAFETY: CreateProcessW succeeded, so both handles are open and ours.
        let (process, thread) = unsafe { (OwnedHandle::from_raw_handle(info.process), OwnedHandle::from_raw_handle(info.thread)) };
        drop(thread);

        // The output pipe stays open as long as the console does, even
        // after the program ends: close the console then, so a read ends.
        let waiter = process.try_clone()?;
        let closing = console.clone();
        std::thread::spawn(move || {
            // SAFETY: an open process handle, ours.
            unsafe { WaitForSingleObject(waiter.as_raw_handle(), INFINITE) };
            closing.close();
        });

        let master = Master { input: File::from(input_write), output: File::from(output_read), console };
        Ok((master, Child { process, pid: info.process_id }))
    }
}

/// The browser starts no programs: every spawn fails, so the agent panel
/// says why instead of showing a terminal.
#[cfg(not(any(unix, windows)))]
mod sys {
    use std::{fs::File, io};

    use super::{PtyCommand, PtySize};

    pub(super) const HANGUP: i32 = 5;

    fn unsupported<T>() -> io::Result<T> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "no terminals in the browser"))
    }

    pub(super) enum Master {}

    impl Master {
        pub(super) fn reader(&self) -> io::Result<File> {
            match *self {}
        }
        pub(super) fn writer(&self) -> io::Result<File> {
            match *self {}
        }
        pub(super) fn resize(&self, _: PtySize) -> io::Result<()> {
            match *self {}
        }
        pub(super) fn hang_up(&self) {
            match *self {}
        }
    }

    pub(super) enum Child {}

    impl Child {
        pub(super) fn id(&self) -> u32 {
            match *self {}
        }
        pub(super) fn wait(&mut self) -> io::Result<Option<i32>> {
            match *self {}
        }
    }

    pub(super) fn terminate_group(_: u32) {}

    pub(super) fn spawn(_: &PtyCommand, _: PtySize) -> io::Result<(Master, Child)> {
        unsupported()
    }
}

#[cfg(test)]
mod windows_tests {
    use super::*;

    fn quoted(args: &[&str]) -> String {
        let mut line = String::new();
        for (i, arg) in args.iter().enumerate() {
            if i > 0 {
                line.push(' ');
            }
            quote_windows_arg(arg, &mut line);
        }
        line
    }

    #[test]
    fn arguments_are_quoted_as_the_c_runtime_splits_them() {
        assert_eq!(quoted(&["claude", "--model", "x"]), "claude --model x");
        assert_eq!(quoted(&[r"C:\Program Files\a.exe", ""]), r#""C:\Program Files\a.exe" """#);
        assert_eq!(quoted(&[r#"say "hi""#]), r#""say \"hi\"""#);
        assert_eq!(quoted(&[r"ends in\ "]), r#""ends in\ ""#);
        assert_eq!(quoted(&[r"dir\"]), r"dir\");
        assert_eq!(quoted(&[r"a b\"]), r#""a b\\""#);
    }

    #[test]
    fn the_environment_takes_overrides_ignoring_case_and_is_sorted() {
        let base = [("Path", "C:\\bin"), ("TERM", "dumb"), ("APPDATA", "x")].map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let overrides = [(OsString::from("term"), OsString::from("xterm-256color"))];
        let vars = windows_environment(base.into_iter(), &overrides);
        let names: Vec<_> = vars.iter().map(|(k, v)| format!("{}={}", k.to_string_lossy(), v.to_string_lossy())).collect();
        assert_eq!(names, ["APPDATA=x", "Path=C:\\bin", "term=xterm-256color"]);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::{Read, Write};

    use super::*;

    /// Reads until `out` contains `needle` (or the program's side closes).
    fn read_until(reader: &mut File, out: &mut Vec<u8>, needle: &str) {
        let mut buf = [0u8; 4096];
        while !String::from_utf8_lossy(out).contains(needle) {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(e) if is_hangup(&e) => break,
                Err(e) => panic!("read: {e}"),
            }
        }
    }

    /// Reads the rest of the program's output until its side closes.
    fn read_remaining(reader: &mut File, out: &mut Vec<u8>) -> String {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(e) if is_hangup(&e) => break,
                Err(e) => panic!("read: {e}"),
            }
        }
        String::from_utf8_lossy(out).into_owned()
    }

    /// Everything the program prints until its side closes.
    fn read_all(master: &PtyMaster) -> String {
        let mut reader = master.reader().unwrap();
        let mut out = Vec::new();
        read_remaining(&mut reader, &mut out)
    }

    fn sh(script: &str) -> PtyCommand {
        PtyCommand::new("/bin/sh").arg("-c").arg(script)
    }

    #[test]
    fn the_program_sees_a_terminal_of_the_size_given() {
        let command = sh("stty size; tty; echo \"term=$TERM\"").env("TERM", "xterm-256color");
        let (master, mut child) = spawn(&command, PtySize { cols: 100, rows: 30 }).unwrap();
        let out = read_all(&master);
        assert_eq!(child.wait().unwrap(), Some(0));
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
        assert_eq!(child.wait().unwrap(), Some(0));
        assert!(out.contains("got:hello"), "{out:?}");
    }

    #[test]
    fn a_resize_reaches_the_program() {
        let (master, mut child) = spawn(&sh("echo ready; read line; stty size"), PtySize::default()).unwrap();
        let mut reader = master.reader().unwrap();
        let mut out = Vec::new();
        read_until(&mut reader, &mut out, "ready");
        master.resize(PtySize { cols: 20, rows: 10 }).unwrap();
        master.writer().unwrap().write_all(b"\r").unwrap();
        let out = read_remaining(&mut reader, &mut out);
        assert_eq!(child.wait().unwrap(), Some(0));
        assert!(out.contains("10 20"), "{out:?}");
    }

    #[test]
    fn a_hangup_ends_the_program() {
        let (master, mut child) = spawn(&sh("echo ready; exec sleep 30"), PtySize::default()).unwrap();
        let mut reader = master.reader().unwrap();
        let mut out = Vec::new();
        read_until(&mut reader, &mut out, "ready");
        master.hang_up();
        read_remaining(&mut reader, &mut out);
        assert_eq!(child.wait().unwrap(), None);
    }

    #[test]
    fn the_program_runs_in_the_directory_given() {
        let dir = std::env::temp_dir();
        let (master, mut child) = spawn(&sh("pwd -P").cwd(&dir), PtySize::default()).unwrap();
        let out = read_all(&master);
        assert_eq!(child.wait().unwrap(), Some(0));
        let want = dir.canonicalize().unwrap();
        assert!(out.contains(want.to_str().unwrap()), "{out:?}");
    }
}
