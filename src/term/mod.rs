//! Terminals for shells and CLI agents: pseudo-terminals ([`pty`]) and the
//! bridge to nsh's `Terminal` view ([`session`]).

pub mod emulator;
pub mod pty;
pub mod session;
