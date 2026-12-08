//! A program in a pseudo-terminal, shown in nsh's `Terminal`.
//!
//! The program starts once the view knows its size (its first `Resize`).
//! Its output is read on nsh's blocking threads, one chunk at a time, and
//! written to the view on the engine thread; typed input is written to
//! the pseudo-terminal as it comes.

use std::{
    fs::File,
    io::{Read, Write},
    process::Child,
};

use nsh_base::{Terminal, TerminalApi, terminal};
use nsh_core::{element::ComponentRef, prelude::*};

use super::pty::{self, PtyCommand, PtyMaster, PtySize};

/// The largest chunk of output read at once.
const CHUNK: usize = 64 * 1024;

struct Live {
    master: PtyMaster,
    writer: File,
}

/// A terminal running `command`. `on_exit` hears the program's exit code
/// (`None` when a signal ended it).
pub fn terminal_session(
    command: PtyCommand,
    terminal_ref: ComponentRef<Terminal>,
    on_exit: impl Fn(Option<i32>) + 'static,
) -> impl IntoElement {
    let live = stored(None::<Live>);
    let on_exit = std::rc::Rc::new(on_exit);
    let read_ref = terminal_ref.clone();
    terminal()
        .component_ref(&terminal_ref)
        .test_id("agent-terminal")
        .flex_1()
        .on_resize(move |event: &nsh_base::TerminalEvent| {
            let nsh_base::TerminalEvent::Resize(cols, rows) = *event else { return };
            let size = PtySize {
                cols: cols.clamp(1, u16::MAX as u32) as u16,
                rows: rows.clamp(1, u16::MAX as u32) as u16,
            };
            let resized = live.with(|live| live.as_ref().map(|l| l.master.resize(size)));
            match resized {
                Some(Err(e)) => log::warn!("terminal resize: {e}"),
                Some(Ok(())) => {}
                None => start(&command, size, live, read_ref.clone(), on_exit.clone()),
            }
        })
        .on_data(move |data: &SharedString| {
            let failed = live.with(|live| {
                live.as_mut()
                    .map(|l| l.writer.write_all(data.as_bytes()))
                    .and_then(Result::err)
            });
            if let Some(e) = failed {
                log::warn!("terminal input: {e}");
            }
        })
}

fn start(
    command: &PtyCommand,
    size: PtySize,
    live: Stored<Option<Live>>,
    terminal_ref: ComponentRef<Terminal>,
    on_exit: std::rc::Rc<dyn Fn(Option<i32>)>,
) {
    let output = move |bytes: &[u8]| {
        if let Some(api) = terminal_ref.api::<TerminalApi>() {
            api.write_bytes(bytes);
        }
    };
    let spawned = pty::spawn(command, size).and_then(|(master, child)| {
        let reader = master.reader()?;
        let writer = master.writer()?;
        Ok((master, child, reader, writer))
    });
    let (master, child, reader, writer) = match spawned {
        Ok(parts) => parts,
        Err(e) => {
            output(format!("\r\ncould not start {:?}: {e}\r\n", command.program).as_bytes());
            return;
        }
    };
    live.replace(Some(Live { master, writer }));
    spawn(async move {
        pump(reader, &output).await;
        // The program's side is closed: let the pseudo-terminal go, then
        // collect the exit status.
        live.replace(None);
        let code = wait(child).await;
        let note = match code {
            Some(code) => format!("\r\n[exited with code {code}]\r\n"),
            None => "\r\n[ended by a signal]\r\n".to_owned(),
        };
        output(note.as_bytes());
        on_exit(code);
    });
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

async fn wait(mut child: Child) -> Option<i32> {
    match blocking(move || child.wait()).await {
        Ok(Ok(status)) => status.code(),
        _ => None,
    }
}
