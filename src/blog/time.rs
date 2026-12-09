//! The local time, written the way a site's dates already are.

use chrono::{DateTime, FixedOffset, Utc};

/// The time now in the system's time zone (UTC where the offset cannot
/// be read).
pub fn now() -> DateTime<FixedOffset> {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    at(secs)
}

/// `secs` after the epoch in the system's time zone.
pub fn at(secs: i64) -> DateTime<FixedOffset> {
    let utc = DateTime::<Utc>::from_timestamp(secs, 0).unwrap_or_default();
    let offset = FixedOffset::east_opt(local_offset(secs)).unwrap_or_else(|| FixedOffset::east_opt(0).expect("zero is an offset"));
    utc.with_timezone(&offset)
}

#[cfg(unix)]
fn local_offset(secs: i64) -> i32 {
    let time: libc::time_t = secs as libc::time_t;
    // SAFETY: `localtime_r` fills the `tm` it is given and keeps no
    // pointer to it.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&time, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff as i32
    }
}

#[cfg(not(unix))]
fn local_offset(_: i64) -> i32 {
    0
}

/// How dates are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// `2026-12-09T14:30:00+08:00` (Hugo, Zola).
    Rfc3339,
    /// `2026-12-09`.
    Day,
    /// `2026-12-09 14:30:00` (Hexo).
    Spaced,
    /// `2026-12-09 14:30:00 +0800` (Jekyll).
    SpacedOffset,
}

/// The style `existing` is written in, if it is a date.
pub fn style_of(existing: &str) -> Option<Style> {
    let s = existing.trim().trim_matches(['"', '\'']);
    let b = s.as_bytes();
    let day = b.len() >= 10 && b[..4].iter().all(u8::is_ascii_digit) && b[4] == b'-' && b[7] == b'-';
    if !day {
        return None;
    }
    Some(match b.get(10) {
        None => Style::Day,
        Some(b'T') => Style::Rfc3339,
        Some(b' ') if s[11..].contains([' ', '+']) || s.ends_with('Z') => Style::SpacedOffset,
        Some(b' ') => Style::Spaced,
        _ => Style::Day,
    })
}

pub fn format(time: &DateTime<FixedOffset>, style: Style) -> String {
    match style {
        Style::Rfc3339 => time.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        Style::Day => time.format("%Y-%m-%d").to_string(),
        Style::Spaced => time.format("%Y-%m-%d %H:%M:%S").to_string(),
        Style::SpacedOffset => time.format("%Y-%m-%d %H:%M:%S %z").to_string(),
    }
}

/// The first ten characters of a date (`2026-12-09`), for sorting and
/// showing; empty when it is not one.
pub fn day_of(value: &str) -> String {
    let s = value.trim().trim_matches(['"', '\'']);
    if style_of(s).is_some() { s[..10].to_owned() } else { String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_written_like_the_ones_there() {
        let time = DateTime::parse_from_rfc3339("2026-12-09T14:30:05+08:00").unwrap();
        assert_eq!(format(&time, style_of("2025-01-01T00:00:00Z").unwrap()), "2026-12-09T14:30:05+08:00");
        assert_eq!(format(&time, style_of("2025-01-01").unwrap()), "2026-12-09");
        assert_eq!(format(&time, style_of("2025-01-01 10:00:00").unwrap()), "2026-12-09 14:30:05");
        assert_eq!(format(&time, style_of("2025-01-01 10:00:00 +0100").unwrap()), "2026-12-09 14:30:05 +0800");
        assert_eq!(style_of("yesterday"), None);
        assert_eq!(day_of("'2025-03-04 10:00'"), "2025-03-04");
        assert!(now().timestamp() > 0);
    }
}
