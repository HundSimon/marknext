//! A program in a pseudo-terminal, shown in nsh's `Terminal`.
//!
//! The program starts once the view knows its size (its first `Resize`).
//! Its output is read on nsh's blocking threads, one chunk at a time, and
//! written to the view on the engine thread; typed input is written to
//! the pseudo-terminal as it comes. When the program ends, Enter starts it
//! again.

use std::{
    cell::{Cell, RefCell},
    fs::File,
    io::{Read, Write},
    rc::Rc,
};

use nsh_base::{Terminal, TerminalApi, TerminalEmulatorFactory, TerminalSize, terminal};
#[cfg(target_arch = "wasm32")]
use crate::platform::blocking;
use nsh_core::{element::ComponentRef, prelude::*};

use super::{
    emulator::{AgentEmulator, Palette, Shared},
    pty::{self, PtyChild, PtyCommand, PtyMaster, PtySize},
};

/// The largest chunk of output read at once.
const CHUNK: usize = 64 * 1024;

struct Live {
    master: PtyMaster,
    writer: File,
}

/// Where a session's program is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Starting,
    Running,
    /// Ended, with its exit code (`None`: a signal ended it).
    Exited(Option<i32>),
}

/// A running (or ended) program and its view. Clones share it.
#[derive(Clone)]
pub struct Session {
    command: Rc<PtyCommand>,
    live: Rc<RefCell<Option<Live>>>,
    size: Rc<Cell<Option<PtySize>>>,
    pub terminal: ComponentRef<Terminal>,
    pub shared: Shared,
    pub state: Signal<State>,
}

impl Session {
    pub fn new(command: PtyCommand) -> Session {
        Session {
            command: Rc::new(command),
            live: Rc::new(RefCell::new(None)),
            size: Rc::new(Cell::new(None)),
            terminal: component_ref::<Terminal>(),
            shared: Shared::default(),
            state: signal(State::Starting),
        }
    }

    /// Writes `bytes` to the program, as if typed.
    pub fn write(&self, bytes: &[u8]) {
        let failed = self.live.borrow_mut().as_mut().and_then(|l| l.writer.write_all(bytes).err());
        if let Some(e) = failed {
            log::warn!("terminal input: {e}");
        }
    }

    /// Writes `text` as a paste: wrapped in bracketed-paste markers when
    /// the program asked for them, so it is taken as text, not keys.
    pub fn paste(&self, text: &str) {
        if self.shared.bracketed_paste.get() {
            let text = text.replace("\x1b[201~", "");
            self.write(format!("\x1b[200~{text}\x1b[201~").as_bytes());
        } else {
            self.write(text.replace('\n', "\r").as_bytes());
        }
    }

    pub fn focus(&self) {
        if let Some(api) = self.terminal.api::<TerminalApi>() {
            api.focus();
        }
    }

    /// Ends the program as closing its terminal would: a hangup.
    pub fn close(&self) {
        if let Some(live) = self.live.borrow_mut().take() {
            live.master.hang_up();
        }
    }

    fn output(&self, bytes: &[u8]) {
        if let Some(api) = self.terminal.api::<TerminalApi>() {
            api.write_bytes(bytes);
        }
    }

    fn start(&self) {
        let Some(size) = self.size.get() else { return };
        let spawned = pty::spawn(&self.command, size).and_then(|(master, child)| {
            let reader = master.reader()?;
            let writer = master.writer()?;
            Ok((master, child, reader, writer))
        });
        let (master, child, reader, writer) = match spawned {
            Ok(parts) => parts,
            Err(e) => {
                self.output(format!("\r\ncould not start {:?}: {e}\r\n", self.command.program).as_bytes());
                self.state.set(State::Exited(None));
                return;
            }
        };
        *self.live.borrow_mut() = Some(Live { master, writer });
        self.state.set(State::Running);
        let session = self.clone();
        spawn(async move {
            pump(reader, &|bytes| session.output(bytes)).await;
            // The program's side is closed: let the pseudo-terminal go,
            // then collect the exit status.
            session.live.borrow_mut().take();
            let code = wait(child).await;
            let note = match code {
                Some(code) => format!("\r\n[exited with code {code}; press Enter to start again]\r\n"),
                None => "\r\n[ended; press Enter to start again]\r\n".to_owned(),
            };
            session.output(note.as_bytes());
            session.state.set(State::Exited(code));
        });
    }

    fn resized(&self, cols: u32, rows: u32) {
        // A view with no room yet reports a sliver: programs would redraw
        // for it, so it waits for a real size.
        if cols < 2 || rows < 2 {
            return;
        }
        let size = PtySize { cols: cols.min(u16::MAX as u32) as u16, rows: rows.min(u16::MAX as u32) as u16 };
        self.size.set(Some(size));
        let resized = self.live.borrow().as_ref().map(|l| l.master.resize(size));
        match resized {
            Some(Err(e)) => log::warn!("terminal resize: {e}"),
            Some(Ok(())) => {}
            None if self.state.get_untracked() == State::Starting => self.start(),
            None => {}
        }
    }

    fn typed(&self, data: &str) {
        if self.live.borrow().is_some() {
            self.write(data.as_bytes());
        } else if matches!(self.state.get_untracked(), State::Exited(_)) && data.contains('\r') {
            self.output(b"\x1bc");
            self.start();
        }
    }

    /// The view, with the emulator agents need. `palette` is what color
    /// queries get; `text_size` is the font size in points.
    pub fn view(&self, palette: Palette, text_size: Signal<f32>, test_id: String) -> impl IntoElement {
        let shared = self.shared.clone();
        provide_context(TerminalEmulatorFactory::new(move |size: TerminalSize, scrollback| {
            Box::new(AgentEmulator::new(size, scrollback, palette, shared.clone()))
        }));
        let (on_resize, on_data) = (self.clone(), self.clone());
        // nsh's terminal works out its columns and rows when its frame
        // changes, not when its font does: each new text size moves the
        // bottom edge by a pixel so the grid is measured again.
        let nudge = signal(false);
        effect(move || {
            text_size.get();
            nudge.update(|n| *n = !*n);
        });
        terminal()
            .component_ref(&self.terminal)
            .test_id(&test_id)
            .flex_1()
            .pb(move || px(if nudge.get() { 1.0 } else { 0.0 }))
            .font_size(move || Points(text_size.get()))
            .line_height(move || Points(crate::ui::agent_line_height(text_size.get())))
            .on_resize(move |event: &nsh_base::TerminalEvent| {
                if let nsh_base::TerminalEvent::Resize(cols, rows) = *event {
                    on_resize.resized(cols, rows);
                }
            })
            .on_data(move |data: &SharedString| on_data.typed(data))
    }
}

/// Copies the program's output to the view until its side closes. A chunk
/// may end inside a character or an escape sequence; `write_bytes` takes
/// it as is.
async fn pump(reader: File, output: &impl Fn(&[u8])) {
    let mut held = Some((reader, vec![0u8; CHUNK]));
    while let Some((mut r, mut b)) = held.take() {
        let Ok((r, b, read)) = blocking(move || {
            let read = r.read(&mut b);
            (r, b, read)
        })
        .await
        else {
            return;
        };
        match read {
            Ok(0) => return,
            Ok(n) => output(&b[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) if pty::is_hangup(&e) => return,
            Err(e) => {
                log::warn!("terminal output: {e}");
                return;
            }
        }
        held = Some((r, b));
    }
}

async fn wait(mut child: PtyChild) -> Option<i32> {
    blocking(move || child.wait()).await.ok().and_then(Result::ok).flatten()
}
