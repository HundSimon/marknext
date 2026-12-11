//! Milestone 0 spike: how CLI agents render in nsh's built-in emulator.
//!
//! Starts each installed agent in an empty folder on our PTY, as the agent
//! panel would with the first model it lists and its first effort, sends no
//! input (only the emulator's answers to queries), and after a few seconds
//! prints which terminal features it asked for and the screen nsh's
//! `VtEmulator` shows. Run by hand:
//!
//! ```sh
//! cargo test --test app agents_in_the_built_in_emulator -- --ignored --nocapture
//! ```

use std::{
    collections::BTreeSet,
    io::{Read, Write},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use nsh_app_marknext::{
    agent::cli::{self, Choice, Cli, Place},
    term::pty::{self, PtyCommand, PtySize},
};
use nsh_base::{TerminalEmulator, TerminalEmulatorEvent, TerminalSize, VtEmulator};

use crate::TempDir;

/// The control sequences a program sent, by kind.
#[derive(Default)]
struct Requests {
    /// `CSI ? Pm h` / `l`: DEC private modes set or reset.
    private_modes: BTreeSet<String>,
    /// `CSI > ...`, `CSI < ...`, `CSI = ...` and `CSI ? u`: keyboard
    /// protocol and other extended queries.
    extended: BTreeSet<String>,
    /// OSC numbers.
    osc: BTreeSet<String>,
    /// DCS strings (first bytes).
    dcs: BTreeSet<String>,
}

impl Requests {
    fn scan(&mut self, bytes: &[u8]) {
        let mut i = 0;
        while i + 1 < bytes.len() {
            if bytes[i] != 0x1b {
                i += 1;
                continue;
            }
            match bytes[i + 1] {
                b'[' => {
                    let start = i + 2;
                    let mut j = start;
                    while j < bytes.len() && !(0x40..=0x7e).contains(&bytes[j]) {
                        j += 1;
                    }
                    if j >= bytes.len() {
                        return;
                    }
                    let params = String::from_utf8_lossy(&bytes[start..j]).into_owned();
                    let fin = bytes[j] as char;
                    match params.chars().next() {
                        Some('?') if fin == 'h' || fin == 'l' => {
                            for mode in params[1..].split(';') {
                                self.private_modes.insert(format!("{mode}{fin}"));
                            }
                        }
                        Some('?' | '>' | '<' | '=') => {
                            self.extended.insert(format!("CSI {params}{fin}"));
                        }
                        _ => {}
                    }
                    i = j + 1;
                }
                b']' => {
                    let start = i + 2;
                    let end = bytes[start..]
                        .iter()
                        .position(|&b| b == b';' || b == 0x07 || b == 0x1b)
                        .map_or(bytes.len(), |p| start + p);
                    self.osc.insert(String::from_utf8_lossy(&bytes[start..end]).into_owned());
                    i = end;
                }
                b'P' => {
                    let start = i + 2;
                    let end = (start + 12).min(bytes.len());
                    self.dcs.insert(String::from_utf8_lossy(&bytes[start..end]).escape_debug().to_string());
                    i = end;
                }
                _ => i += 2,
            }
        }
    }
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
        .unwrap_or(false)
}

fn run(agent: &'static Cli) {
    let command = agent.panel_command();
    let program = command[0].as_str();
    let model = agent.known_models().into_iter().next().or_else(|| agent.list_models(&command).into_iter().next());
    let choice = Choice { model, effort: agent.efforts.first().map(|e| (*e).to_owned()) };
    let launch = cli::launch(&command, &choice, Place::Panel);
    let size = PtySize { cols: 100, rows: 30 };
    let dir = TempDir::new(&format!("agent-spike-{program}"));
    let mut command = PtyCommand::new(&launch.command[0])
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .cwd(dir.path());
    for arg in &launch.command[1..] {
        command = command.arg(arg);
    }
    for (name, value) in &launch.env {
        command = command.env(name, value);
    }
    let (master, mut child) = pty::spawn(&command, size).unwrap();
    let mut reader = master.reader().unwrap();
    let mut writer = master.writer().unwrap();
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    thread::spawn(move || {
        let mut buf = [0u8; 65536];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });

    let mut emulator = VtEmulator::new(TerminalSize::new(size.cols, size.rows), 1000);
    let mut requests = Requests::default();
    let mut total = 0usize;
    let mut chunks = 0usize;
    let started = Instant::now();
    let mut first_output = None;
    while started.elapsed() < Duration::from_secs(8) {
        let Ok(chunk) = rx.recv_timeout(Duration::from_millis(100)) else { continue };
        first_output.get_or_insert(started.elapsed());
        total += chunk.len();
        chunks += 1;
        requests.scan(&chunk);
        emulator.feed(&chunk);
        for event in emulator.take_events() {
            if let TerminalEmulatorEvent::Reply(reply) = event {
                let _ = writer.write_all(&reply);
            }
        }
    }
    master.hang_up();
    let _ = child.wait();
    drop(master);

    println!("\n================ {program} ================");
    println!("started as {:?} with {:?}", launch.command, launch.env);
    println!("first output after {first_output:?}; {total} bytes in {chunks} chunks");
    println!("private modes: {:?}", requests.private_modes);
    println!("extended CSI: {:?}", requests.extended);
    println!("OSC: {:?}", requests.osc);
    println!("DCS: {:?}", requests.dcs);
    println!("--- screen ---");
    let count = emulator.line_count();
    for index in count.saturating_sub(size.rows as usize)..count {
        let line = emulator.line(index).text();
        println!("|{}", line.trim_end());
    }
}

#[test]
#[ignore = "starts the CLI agents installed on this machine"]
fn agents_in_the_built_in_emulator() {
    for agent in cli::KNOWN {
        if on_path(&agent.panel_command()[0]) {
            run(agent);
        } else {
            println!("{}: not on PATH", agent.name);
        }
    }
}
