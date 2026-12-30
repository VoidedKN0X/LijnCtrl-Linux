// SPDX-License-Identifier: GPL-3.0-only
//! Belgian time, as De Lijn's times are (Departures.kt BRUSSELS). De Lijn sends local times without
//! an offset; they're Belgian time, and LijnCtrl always shows them that way, wherever the phone is.
//! Belgium follows the EU summer-time rule (last Sunday of March to last Sunday of October, at 01:00
//! UTC), so no time-zone database is needed.

use crate::i18n::{language, t};

/// Seconds since 1970 (UTC).
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Milliseconds since 1970 (UTC).
pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The civil date of a day number.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Monday = 0 … Sunday = 6.
fn weekday(days: i64) -> u32 {
    ((days + 3).rem_euclid(7)) as u32
}

/// The last Sunday of a month, as a day number.
fn last_sunday(y: i64, m: u32) -> i64 {
    let first_next = if m == 12 { days_from_civil(y + 1, 1, 1) } else { days_from_civil(y, m + 1, 1) };
    let last = first_next - 1;
    last - ((weekday(last) as i64 + 1) % 7)
}

/// Belgium's offset from UTC (seconds) at the UTC moment `utc`.
pub fn brussels_offset(utc: i64) -> i64 {
    let (y, _, _) = civil_from_days(utc.div_euclid(86400));
    let start = last_sunday(y, 3) * 86400 + 3600;
    let end = last_sunday(y, 10) * 86400 + 3600;
    if utc >= start && utc < end { 7200 } else { 3600 }
}

/// A calendar day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    pub y: i64,
    pub m: u32,
    pub d: u32,
}

impl Date {
    pub fn days(self) -> i64 {
        days_from_civil(self.y, self.m, self.d)
    }
    pub fn from_days(n: i64) -> Self {
        let (y, m, d) = civil_from_days(n);
        Self { y, m, d }
    }
    pub fn plus(self, n: i64) -> Self {
        Self::from_days(self.days() + n)
    }
    /// Monday = 0 … Sunday = 6.
    pub fn weekday(self) -> u32 {
        weekday(self.days())
    }
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.get(..10)?;
        let y: i64 = s.get(0..4)?.parse().ok()?;
        let m: u32 = s.get(5..7)?.parse().ok()?;
        let d: u32 = s.get(8..10)?.parse().ok()?;
        if s.as_bytes()[4] != b'-' || s.as_bytes()[7] != b'-' || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return None;
        }
        Some(Self { y, m, d })
    }
    /// Midnight of this day in Belgium.
    pub fn start(self) -> i64 {
        local_to_utc(self.days() * 86400)
    }
}

impl std::fmt::Display for Date {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.y, self.m, self.d)
    }
}

/// A moment as Belgian wall-clock time.
#[derive(Clone, Copy, Debug)]
pub struct Local {
    pub date: Date,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

pub fn local(utc: i64) -> Local {
    let l = utc + brussels_offset(utc);
    let days = l.div_euclid(86400);
    let s = l.rem_euclid(86400);
    Local { date: Date::from_days(days), hour: (s / 3600) as u32, minute: ((s % 3600) / 60) as u32, second: (s % 60) as u32 }
}

/// Belgian wall-clock seconds (as if UTC) to the real UTC moment.
pub fn local_to_utc(wall: i64) -> i64 {
    let guess = wall - 3600;
    wall - brussels_offset(guess)
}

/// Today in Belgium.
pub fn today() -> Date {
    local(now()).date
}

/// A Belgian day and clock time to UTC.
pub fn at(date: Date, hour: u32, minute: u32) -> i64 {
    local_to_utc(date.days() * 86400 + hour as i64 * 3600 + minute as i64 * 60)
}

/// De Lijn's local times: "2026-10-11" or "2026-10-11T14:32:00" (Belgian time, no offset).
pub fn parse_local(v: Option<&str>) -> Option<i64> {
    let v = v?.trim();
    if v.is_empty() {
        return None;
    }
    let date = Date::parse(v)?;
    if v.len() == 10 {
        return Some(date.start());
    }
    let time = v.get(11..19).or_else(|| v.get(11..16))?;
    let h: i64 = time.get(0..2)?.parse().ok()?;
    let m: i64 = time.get(3..5)?.parse().ok()?;
    let s: i64 = time.get(6..8).and_then(|x| x.parse().ok()).unwrap_or(0);
    Some(local_to_utc(date.days() * 86400 + h * 3600 + m * 60 + s))
}

/// RFC 3339 times as Transitous sends them ("2026-12-13T16:38:00Z", "…+01:00", with or without fractions).
pub fn parse_rfc3339(v: Option<&str>) -> Option<i64> {
    let v = v?.trim();
    let date = Date::parse(v)?;
    let rest = v.get(11..)?;
    let h: i64 = rest.get(0..2)?.parse().ok()?;
    let m: i64 = rest.get(3..5)?.parse().ok()?;
    let s: i64 = rest.get(6..8)?.parse().ok()?;
    let mut tail = &rest[8..];
    if let Some(x) = tail.strip_prefix('.') {
        let n = x.find(|c: char| !c.is_ascii_digit()).unwrap_or(x.len());
        tail = &x[n..];
    }
    let off = if tail.is_empty() || tail.eq_ignore_ascii_case("z") {
        0
    } else {
        let sign = if tail.starts_with('-') { -1 } else { 1 };
        let oh: i64 = tail.get(1..3)?.parse().ok()?;
        let om: i64 = tail.get(4..6).and_then(|x| x.parse().ok()).unwrap_or(0);
        sign * (oh * 3600 + om * 60)
    };
    Some(date.days() * 86400 + h * 3600 + m * 60 + s - off)
}

/// "2026-12-13T16:38:00Z" for Transitous.
pub fn rfc3339(utc: i64) -> String {
    let d = Date::from_days(utc.div_euclid(86400));
    let s = utc.rem_euclid(86400);
    format!("{d}T{:02}:{:02}:{:02}Z", s / 3600, (s % 3600) / 60, s % 60)
}

/// "14:32" in Belgian time.
pub fn clock(utc: i64) -> String {
    let l = local(utc);
    format!("{:02}:{:02}", l.hour, l.minute)
}

/// "14:32:05" in Belgian time.
pub fn clock_seconds(utc: i64) -> String {
    let l = local(utc);
    format!("{:02}:{:02}:{:02}", l.hour, l.minute, l.second)
}

fn month_short(m: u32) -> &'static str {
    let i = (m.clamp(1, 12) - 1) as usize;
    match language() {
        "nl" => ["jan", "feb", "mrt", "apr", "mei", "jun", "jul", "aug", "sep", "okt", "nov", "dec"][i],
        "fr" => ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."][i],
        "de" => ["Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.", "Dez."][i],
        _ => ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][i],
    }
}

fn month_long(m: u32) -> &'static str {
    let i = (m.clamp(1, 12) - 1) as usize;
    match language() {
        "nl" => ["januari", "februari", "maart", "april", "mei", "juni", "juli", "augustus", "september", "oktober", "november", "december"][i],
        "fr" => ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"][i],
        "de" => ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"][i],
        _ => ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"][i],
    }
}

/// Short weekday name (Monday = 0).
pub fn weekday_short(w: u32) -> &'static str {
    let i = (w % 7) as usize;
    match language() {
        "nl" => ["ma", "di", "wo", "do", "vr", "za", "zo"][i],
        "fr" => ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."][i],
        "de" => ["Mo.", "Di.", "Mi.", "Do.", "Fr.", "Sa.", "So."][i],
        _ => ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][i],
    }
}

/// Full weekday name, with a capital (Monday = 0).
pub fn weekday_long(w: u32) -> &'static str {
    let i = (w % 7) as usize;
    match language() {
        "nl" => ["Maandag", "Dinsdag", "Woensdag", "Donderdag", "Vrijdag", "Zaterdag", "Zondag"][i],
        "fr" => ["Lundi", "Mardi", "Mercredi", "Jeudi", "Vendredi", "Samedi", "Dimanche"][i],
        "de" => ["Montag", "Dienstag", "Mittwoch", "Donnerstag", "Freitag", "Samstag", "Sonntag"][i],
        _ => ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"][i],
    }
}

/// A date for the month to pick from: %A, %B, %-d and %Y, the names in the app's language. (GLib takes them from the C
/// library, which on postmarketOS only knows English.)
pub fn format_date(d: &gtk::glib::DateTime, pattern: &str) -> String {
    // (German writes a dot after the day: 30. Dezember.)
    let pattern = if language() == "de" { pattern.replace("%-d ", "%-d. ") } else { pattern.to_string() };
    pattern.replace("%A", weekday_long(d.day_of_week() as u32 - 1)).replace("%B", month_long(d.month() as u32)).replace("%-d", &d.day_of_month().to_string()).replace("%Y", &d.year().to_string())
}

/// "3 Oct" (German "3. Okt.").
pub fn day_label(d: Date) -> String {
    if language() == "de" { format!("{}. {}", d.d, month_short(d.m)) } else { format!("{} {}", d.d, month_short(d.m)) }
}

/// "3 Oct" for a moment.
pub fn day(utc: i64) -> String {
    day_label(local(utc).date)
}

/// "3 Oct 14:00", or just "14:00" for today.
pub fn day_time(utc: i64) -> String {
    let l = local(utc);
    if l.date == today() { clock(utc) } else { format!("{} {}", day_label(l.date), clock(utc)) }
}

/// "13 December 2026" (a medium date for shared texts).
pub fn long_date(d: Date) -> String {
    match language() {
        "de" => format!("{}. {} {}", d.d, month_long(d.m), d.y),
        _ => format!("{} {} {}", d.d, month_long(d.m), d.y),
    }
}

/// "Today", "Tomorrow" or "Wed 16 Dec".
pub fn relative_day(d: Date) -> String {
    let today = today();
    if d == today {
        t("Today").into()
    } else if d == today.plus(1) {
        t("Tomorrow").into()
    } else {
        format!("{} {}", weekday_short(d.weekday()), day_label(d))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets() {
        // 2026-03-29 is the last Sunday of March: summer time from 01:00 UTC.
        let d = days_from_civil(2026, 3, 29) * 86400;
        assert_eq!(brussels_offset(d + 3599), 3600);
        assert_eq!(brussels_offset(d + 3600), 7200);
        let o = days_from_civil(2026, 10, 25) * 86400;
        assert_eq!(brussels_offset(o + 3599), 7200);
        assert_eq!(brussels_offset(o + 3600), 3600);
    }

    #[test]
    fn parse() {
        let t = parse_local(Some("2026-07-01T12:00:00")).unwrap();
        assert_eq!(t, days_from_civil(2026, 7, 1) * 86400 + 10 * 3600);
        assert_eq!(parse_rfc3339(Some("2026-07-01T10:00:00.123Z")), Some(t));
        assert_eq!(parse_rfc3339(Some("2026-07-01T12:00:00+02:00")), Some(t));
        assert_eq!(clock(t), "12:00");
        assert_eq!(rfc3339(t), "2026-07-01T10:00:00Z");
        assert_eq!(Date::from_days(days_from_civil(2024, 2, 29)).to_string(), "2024-02-29");
        assert_eq!(Date { y: 2026, m: 12, d: 13 }.weekday(), 6);
    }

    /// The two nights the clock changes, in Belgian time, as the departure board meets them.
    #[test]
    fn clock_changes() {
        let (spring, autumn) = (Date { y: 2026, m: 3, d: 29 }, Date { y: 2026, m: 10, d: 25 });
        // The days are 23 and 25 hours long; the days around them 24.
        assert_eq!(spring.plus(1).start() - spring.start(), 23 * 3600);
        assert_eq!(autumn.plus(1).start() - autumn.start(), 25 * 3600);
        assert_eq!(spring.start() - spring.plus(-1).start(), 24 * 3600);
        // The last minute of winter time, then the first of summer time: one minute apart.
        let a = parse_local(Some("2026-03-29T01:59:00")).unwrap();
        let b = parse_local(Some("2026-03-29T03:00:00")).unwrap();
        assert_eq!(b - a, 60);
        assert_eq!((clock(a), clock(b), clock(a + 60)), ("01:59".to_string(), "03:00".to_string(), "03:00".to_string()));
        // In autumn 02:00-02:59 comes twice; a written time in it means the second, winter-time one,
        // and both show as the same clock time.
        let before = parse_local(Some("2026-10-25T01:59:00")).unwrap();
        let again = parse_local(Some("2026-10-25T02:30:00")).unwrap();
        assert_eq!(again - before, 3600 + 31 * 60);
        assert_eq!((clock(before + 31 * 60), clock(again)), ("02:30".to_string(), "02:30".to_string()));
        assert_eq!(parse_local(Some("2026-10-25T03:00:00")).unwrap() - again, 30 * 60);
        // Back and forth keeps the moment, on both sides of both changes.
        for t in [a, b, before, again, spring.start(), autumn.plus(1).start()] {
            let l = local(t);
            let wall = l.date.days() * 86400 + (l.hour * 3600 + l.minute * 60 + l.second) as i64;
            assert_eq!(local_to_utc(wall), t, "{}", rfc3339(t));
        }
    }

    /// A trip after midnight: the next calendar day, also when the hour is written past 24.
    #[test]
    fn across_midnight() {
        let d = Date { y: 2026, m: 12, d: 31 };
        let late = at(d, 23, 58);
        assert_eq!(local(late).date, d);
        let next = local(late + 180);
        assert_eq!((next.date, next.hour, next.minute), (Date { y: 2027, m: 1, d: 1 }, 0, 1));
        assert_eq!(clock(late + 180), "00:01");
        assert_eq!(at(d, 25, 10), at(d.plus(1), 1, 10));
        assert_eq!(d.plus(1).to_string(), "2027-01-01");
        assert_eq!(parse_local(Some("2027-01-01")).unwrap(), d.plus(1).start());
        assert_eq!(parse_local(Some("2027-01-01T00:01")).unwrap(), late + 180);
    }
}
