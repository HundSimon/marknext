//! nsh's `VtEmulator` with what agent TUIs ask for and it does not answer.
//!
//! The milestone 0 spike (`docs/spike.md`) found Codex and opencode asking
//! for the terminal's colors (OSC 10, 11, 12) to pick a light or dark
//! theme, for mode reports (DECRQM) and for the terminal's name
//! (XTVERSION), and all three wrapping redraws in synchronized output
//! (mode 2026). This wrapper answers those queries and holds a
//! synchronized redraw until it ends, so the view never shows half a
//! frame. It also tracks bracketed paste (mode 2004), which the app needs
//! to send context to an agent as a paste.
//!
//! Mouse reporting and focus events need the view to send them, which
//! nsh's `Terminal` does not; they stay out.

use std::{cell::Cell, rc::Rc};

use nsh_base::{TerminalCursor, TerminalEmulator, TerminalEmulatorEvent, TerminalLine, TerminalModes, TerminalSize, VtEmulator};

/// The most a synchronized redraw may hold before it is shown anyway.
const SYNC_LIMIT: usize = 4 * 1024 * 1024;
/// An escape sequence longer than this is not one we answer.
const SEQUENCE_LIMIT: usize = 64;

/// Colors to report, as 8-bit RGB.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub foreground: [u8; 3],
    pub background: [u8; 3],
    pub cursor: [u8; 3],
}

/// What the app reads from and updates on a running terminal.
#[derive(Debug, Clone, Default)]
pub struct Shared {
    /// The program turned bracketed paste on.
    pub bracketed_paste: Rc<Cell<bool>>,
    /// Live colors answered to OSC 10/11/12 queries (updated on theme change).
    pub palette: Rc<Cell<Palette>>,
}

pub struct AgentEmulator {
    inner: VtEmulator,
    shared: Shared,
    /// An escape sequence cut off at the end of the last chunk.
    partial: Vec<u8>,
    /// Output held during a synchronized redraw.
    held: Option<Vec<u8>>,
    replies: Vec<Vec<u8>>,
}

fn hex(c: u8) -> String {
    // X11 colors take 16 bits per channel: `rr` repeated.
    format!("{c:02x}{c:02x}")
}

impl AgentEmulator {
    pub fn new(size: TerminalSize, scrollback: usize, palette: Palette, shared: Shared) -> AgentEmulator {
        shared.palette.set(palette);
        AgentEmulator { inner: VtEmulator::new(size, scrollback), shared, partial: Vec::new(), held: None, replies: Vec::new() }
    }

    fn pass(&mut self, bytes: &[u8]) {
        match &mut self.held {
            Some(held) => {
                held.extend_from_slice(bytes);
                if held.len() > SYNC_LIMIT {
                    let held = self.held.take().unwrap_or_default();
                    self.inner.feed(&held);
                }
            }
            None => self.inner.feed(bytes),
        }
    }

    fn begin_sync(&mut self) {
        if self.held.is_none() {
            self.held = Some(Vec::new());
        }
    }

    fn end_sync(&mut self) {
        if let Some(held) = self.held.take() {
            self.inner.feed(&held);
        }
    }

    fn color_reply(&self, which: u8, terminator: &[u8]) -> Vec<u8> {
        let palette = self.shared.palette.get();
        let [r, g, b] = match which {
            10 => palette.foreground,
            11 => palette.background,
            _ => palette.cursor,
        };
        let mut reply = format!("\x1b]{which};rgb:{}/{}/{}", hex(r), hex(g), hex(b)).into_bytes();
        reply.extend_from_slice(terminator);
        reply
    }

    /// Looks at one complete sequence: answers it or notes what it sets.
    fn sequence(&mut self, seq: &[u8]) {
        // CSI ? Pm h / l
        if let Some(body) = seq.strip_prefix(b"\x1b[?") {
            if let Some(modes) = body.strip_suffix(b"h") {
                self.modes(modes, true);
            } else if let Some(modes) = body.strip_suffix(b"l") {
                self.modes(modes, false);
            } else if let Some(mode) = body.strip_suffix(b"$p") {
                let mode = String::from_utf8_lossy(mode);
                let state = match mode.as_ref() {
                    "2026" => {
                        if self.held.is_some() { 1 } else { 2 }
                    }
                    "2004" => {
                        if self.shared.bracketed_paste.get() { 1 } else { 2 }
                    }
                    _ => 0,
                };
                self.replies.push(format!("\x1b[?{mode};{state}$y").into_bytes());
            }
            return;
        }
        // XTVERSION: CSI > q or CSI > 0 q
        if seq == b"\x1b[>q" || seq == b"\x1b[>0q" {
            self.replies.push(format!("\x1bP>|marknext {}\x1b\\", env!("CARGO_PKG_VERSION")).into_bytes());
            return;
        }
        // OSC 10 / 11 / 12 ; ?
        if let Some(body) = seq.strip_prefix(b"\x1b]") {
            let (body, terminator): (&[u8], &[u8]) = match body.strip_suffix(b"\x07") {
                Some(b) => (b, b"\x07"),
                None => (body.strip_suffix(b"\x1b\\").unwrap_or(body), b"\x1b\\"),
            };
            for (which, query) in [(10u8, &b"10;?"[..]), (11, &b"11;?"[..]), (12, &b"12;?"[..])] {
                if body == query {
                    let reply = self.color_reply(which, terminator);
                    self.replies.push(reply);
                }
            }
        }
    }

    fn modes(&mut self, modes: &[u8], set: bool) {
        for mode in modes.split(|&b| b == b';') {
            match mode {
                b"2026" if set => self.begin_sync(),
                b"2026" => self.end_sync(),
                b"2004" => self.shared.bracketed_paste.set(set),
                _ => {}
            }
        }
    }
}

/// The length of the escape sequence at the start of `bytes`: `Some(n)`
/// once complete, `None` while it may still go on.
fn sequence_len(bytes: &[u8]) -> Option<usize> {
    match bytes.get(1)? {
        b'[' => bytes.iter().skip(2).position(|b| (0x40..=0x7e).contains(b)).map(|p| p + 3),
        b']' | b'P' => {
            let mut i = 2;
            while i < bytes.len() {
                match bytes[i] {
                    0x07 => return Some(i + 1),
                    0x1b if bytes.get(i + 1) == Some(&b'\\') => return Some(i + 2),
                    0x1b if i + 1 == bytes.len() => return None,
                    _ => i += 1,
                }
            }
            None
        }
        _ => Some(2),
    }
}

impl TerminalEmulator for AgentEmulator {
    fn feed(&mut self, bytes: &[u8]) {
        let mut data = std::mem::take(&mut self.partial);
        data.extend_from_slice(bytes);
        let mut start = 0;
        let mut i = 0;
        while i < data.len() {
            if data[i] != 0x1b {
                i += 1;
                continue;
            }
            match sequence_len(&data[i..]) {
                Some(len) => {
                    let seq = &data[i..i + len];
                    let sync = seq.starts_with(b"\x1b[?") && seq.windows(4).any(|w| w == b"2026");
                    if sync && seq.ends_with(b"l") {
                        // The redraw ends after this sequence.
                        self.pass(&data[start..i + len]);
                        start = i + len;
                    } else if sync && seq.ends_with(b"h") {
                        // What came before shows now; the redraw is held.
                        self.pass(&data[start..i]);
                        start = i;
                    }
                    if len <= SEQUENCE_LIMIT {
                        let seq = data[i..i + len].to_vec();
                        self.sequence(&seq);
                    }
                    i += len;
                }
                None if data.len() - i <= SEQUENCE_LIMIT => {
                    // Cut off: keep it for the next chunk.
                    self.pass(&data[start..i]);
                    self.partial = data[i..].to_vec();
                    return;
                }
                None => i += 1,
            }
        }
        self.pass(&data[start..]);
    }

    fn resize(&mut self, size: TerminalSize) {
        self.inner.resize(size);
    }

    fn line_count(&self) -> usize {
        self.inner.line_count()
    }

    fn line(&self, index: usize) -> TerminalLine {
        self.inner.line(index)
    }

    fn cursor(&self) -> Option<TerminalCursor> {
        self.inner.cursor()
    }

    fn cursor_position(&self) -> TerminalCursor {
        self.inner.cursor_position()
    }

    fn take_events(&mut self) -> Vec<TerminalEmulatorEvent> {
        let mut events = self.inner.take_events();
        events.extend(self.replies.drain(..).map(TerminalEmulatorEvent::Reply));
        events
    }

    fn modes(&self) -> TerminalModes {
        self.inner.modes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emulator() -> (AgentEmulator, Shared) {
        let shared = Shared::default();
        let palette = Palette { foreground: [0xee, 0xee, 0xee], background: [0x1a, 0x1b, 0x1c], cursor: [0xff, 0, 0] };
        (AgentEmulator::new(TerminalSize::new(20, 4), 100, palette, shared.clone()), shared)
    }

    fn replies(e: &mut AgentEmulator) -> Vec<String> {
        e.take_events()
            .into_iter()
            .filter_map(|ev| match ev {
                TerminalEmulatorEvent::Reply(r) => Some(String::from_utf8_lossy(&r).into_owned()),
                _ => None,
            })
            .filter(|r| r.contains(']') || r.contains('$') || r.contains('|'))
            .collect()
    }

    fn screen(e: &AgentEmulator) -> String {
        (0..e.line_count()).map(|i| e.line(i).text().trim_end().to_owned()).collect::<Vec<_>>().join("\n").trim().to_owned()
    }

    #[test]
    fn color_queries_get_the_palette_with_their_own_terminator() {
        let (mut e, _) = emulator();
        e.feed(b"\x1b]11;?\x07\x1b]10;?\x1b\\");
        assert_eq!(replies(&mut e), vec!["\x1b]11;rgb:1a1a/1b1b/1c1c\x07", "\x1b]10;rgb:eeee/eeee/eeee\x1b\\"]);
    }

    #[test]
    fn a_query_cut_between_chunks_is_still_answered() {
        let (mut e, _) = emulator();
        e.feed(b"text\x1b]1");
        e.feed(b"1;?\x07more");
        assert_eq!(replies(&mut e), vec!["\x1b]11;rgb:1a1a/1b1b/1c1c\x07"]);
        assert_eq!(screen(&e), "textmore");
    }

    #[test]
    fn mode_reports_and_version() {
        let (mut e, shared) = emulator();
        e.feed(b"\x1b[?2004h\x1b[?2004$p\x1b[?2026$p\x1b[?1049$p\x1b[>0q");
        assert!(shared.bracketed_paste.get());
        let r = replies(&mut e);
        assert_eq!(&r[..3], ["\x1b[?2004;1$y", "\x1b[?2026;2$y", "\x1b[?1049;0$y"]);
        assert!(r[3].starts_with("\x1bP>|marknext "));
    }

    #[test]
    fn a_synchronized_redraw_shows_only_when_it_ends() {
        let (mut e, _) = emulator();
        e.feed(b"before\x1b[?2026h\r\nhalf");
        assert_eq!(screen(&e), "before");
        e.feed(b" frame\x1b[?2026l");
        assert_eq!(screen(&e), "before\nhalf frame");
    }

    #[test]
    fn live_palette_updates_reach_subsequent_color_queries() {
        let (mut e, shared) = emulator();
        e.feed(b"\x1b]11;?\x07");
        assert_eq!(replies(&mut e), vec!["\x1b]11;rgb:1a1a/1b1b/1c1c\x07"]);
        shared.palette.set(Palette { foreground: [0x11, 0x22, 0x33], background: [0xfa, 0xfb, 0xfc], cursor: [0x00, 0x00, 0x00] });
        e.feed(b"\x1b]11;?\x07\x1b]10;?\x07");
        assert_eq!(replies(&mut e), vec!["\x1b]11;rgb:fafa/fbfb/fcfc\x07", "\x1b]10;rgb:1111/2222/3333\x07"]);
    }
}
