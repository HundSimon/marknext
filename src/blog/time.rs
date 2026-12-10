//! The local time, written the way a site's dates already are.

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveTime, Utc};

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

/// The first ten characters of a date (`2026-12-09`), for showing;
/// empty when it is not one.
pub fn day_of(value: &str) -> String {
    let s = value.trim().trim_matches(['"', '\'']);
    if style_of(s).is_some() { s[..10].to_owned() } else { String::new() }
}

/// The moment a date names, in milliseconds after the epoch, for sorting.
/// A day alone is its midnight, and a time without an offset is in the
/// system's time zone.
pub fn moment_of(value: &str) -> Option<i64> {
    let s = value.trim().trim_matches(['"', '\'']);
    let day = NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()?;
    let rest = s[10..].trim_start_matches(['T', 't', ' ']);
    let (time, zone) = NaiveTime::parse_and_remainder(rest, "%H:%M:%S%.f")
        .or_else(|_| NaiveTime::parse_and_remainder(rest, "%H:%M"))
        .unwrap_or((NaiveTime::MIN, ""));
    let written = day.and_time(time).and_utc();
    let offset = offset_of(zone.trim()).unwrap_or_else(|| local_offset(written.timestamp()));
    Some(written.timestamp_millis() - i64::from(offset) * 1000)
}

/// The seconds east of UTC that `Z`, `+08:00`, `+0800` or `+8` stands for.
fn offset_of(zone: &str) -> Option<i32> {
    if zone.eq_ignore_ascii_case("z") || zone.eq_ignore_ascii_case("utc") {
        return Some(0);
    }
    let (sign, digits) = match zone.strip_prefix('-') {
        Some(digits) => (-1, digits),
        None => (1, zone.strip_prefix('+')?),
    };
    let (hours, minutes) = match digits.split_once(':') {
        Some(parts) => parts,
        None if digits.len() > 2 => digits.split_at_checked(digits.len() - 2)?,
        None => (digits, "0"),
    };
    let (hours, minutes) = (hours.parse::<u8>().ok()?, minutes.parse::<u8>().ok()?);
    Some(sign * (i32::from(hours) * 3600 + i32::from(minutes) * 60))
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

    #[test]
    fn moments_keep_the_time_and_the_offset() {
        let noon = moment_of("2026-12-09T12:00:00Z");
        assert_eq!(noon, Some(DateTime::parse_from_rfc3339("2026-12-09T12:00:00Z").unwrap().timestamp_millis()));
        for same in ["2026-12-09T20:00:00+08:00", "2026-12-09 20:00:00 +0800", "'2026-12-09 20:00 +8'", "2026-12-09T08:30:00.000-03:30"] {
            assert_eq!(moment_of(same), noon, "{same}");
        }
        assert!(moment_of("2026-12-09 14:30:01") > moment_of("2026-12-09 14:30:00"));
        assert!(moment_of("2026-12-09 14:30") > moment_of("2026-12-09"));
        assert_eq!(moment_of("2026-12-09"), moment_of("2026-12-09 00:00:00"));
        assert_eq!(moment_of("2026-01-02-first"), moment_of("2026-01-02"));
        assert_eq!(moment_of("yesterday"), None);
        assert_eq!(moment_of("2026-12-你好"), None);
    }
}
