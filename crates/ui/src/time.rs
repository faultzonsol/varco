//! Moments as people say them, in the computer's own time zone.

use jiff::{Timestamp, Unit, Zoned, civil::Date, tz::TimeZone};

fn local(seconds: i64) -> Option<Zoned> {
    Some(Timestamp::from_second(seconds).ok()?.to_zoned(TimeZone::system()))
}

fn day(date: Date, today: Date) -> String {
    match date.until((Unit::Day, today)).map(|span| span.get_days()) {
        Ok(0) => "Today".into(),
        Ok(1) => "Yesterday".into(),
        Ok(2..=6) => date.strftime("%A").to_string(),
        _ if date.year() == today.year() => date.strftime("%-d %B").to_string(),
        _ => date.strftime("%-d %B %Y").to_string(),
    }
}

fn short_at(at: &Zoned, today: Date) -> String {
    match at.date().until((Unit::Day, today)).map(|span| span.get_days()) {
        Ok(0) => at.strftime("%H:%M").to_string(),
        Ok(1) => "Yesterday".into(),
        Ok(2..=6) => at.strftime("%a").to_string(),
        _ if at.year() == today.year() => at.strftime("%-d %b").to_string(),
        _ => at.strftime("%-d %b %Y").to_string(),
    }
}

/// For a list: `14:02`, `Yesterday`, `Tue`, `28 Dec`, `3 Mar 2025`. Empty for a time nobody gave.
pub fn short(seconds: i64) -> String {
    match local(seconds) {
        Some(at) if seconds > 0 => short_at(&at, Zoned::now().date()),
        _ => String::new(),
    }
}

/// The day alone, for a heading: `Today`, `Tuesday`, `28 December`.
pub fn heading(seconds: i64) -> String {
    local(seconds).map(|at| day(at.date(), Zoned::now().date())).unwrap_or_default()
}

/// `14:02`
pub fn clock(seconds: i64) -> String {
    local(seconds).map(|at| at.strftime("%H:%M").to_string()).unwrap_or_default()
}

/// `Today, 14:02`, `Tuesday, 14:02`, `28 December, 14:02`. Empty for a time nobody gave.
pub fn long(seconds: i64) -> String {
    if seconds > 0 { format!("{}, {}", heading(seconds), clock(seconds)) } else { String::new() }
}

/// `28 December 2026, 14:02`
pub fn full(seconds: i64) -> String {
    match local(seconds) {
        Some(at) if seconds > 0 => at.strftime("%-d %B %Y, %H:%M").to_string(),
        _ => String::new(),
    }
}

/// Whether two moments fall on one day.
pub fn same_day(a: i64, b: i64) -> bool {
    local(a).map(|z| z.date()) == local(b).map(|z| z.date())
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn nearer_days_have_shorter_names() {
        let today = date(2026, 12, 30);
        let at = |d: Date| d.at(9, 5, 0, 0).to_zoned(TimeZone::UTC).unwrap();
        for (then, list, heading) in [
            (date(2026, 12, 30), "09:05", "Today"),
            (date(2026, 12, 29), "Yesterday", "Yesterday"),
            (date(2026, 12, 25), "Fri", "Friday"),
            (date(2026, 12, 23), "23 Dec", "23 December"),
            (date(2025, 3, 3), "3 Mar 2025", "3 March 2025"),
            (date(2026, 12, 31), "31 Dec", "31 December"),
        ] {
            assert_eq!((short_at(&at(then), today).as_str(), day(then, today).as_str()), (list, heading));
        }
        assert_eq!((short(0), full(0)), (String::new(), String::new()));
    }
}
