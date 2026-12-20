//! Dates, times and durations on the calendar the file writes: 8 hours a day, 5 days a week.

use ifcnext_write::calendar::{civil_from_days, days_from_civil};

pub(super) const DAY_HOURS: f64 = 8.0;
pub(super) const WEEK_HOURS: f64 = 40.0;
pub(super) const MONTH_HOURS: f64 = 172.0;
pub(super) const YEAR_HOURS: f64 = 2000.0;

/// The longest duration or lag read, in hours: 1,000 years of work days. Longer
/// values (and ones that are not finite numbers) are treated as missing.
pub(super) const MAX_HOURS: f64 = 2_000_000.0;

/// A date and time to the minute (no time zone: P6 has none).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct DateTime {
    /// Days since 1970-01-01.
    pub(super) days: i64,
    /// Minutes since midnight.
    pub(super) minutes: i64,
}

/// Days in a month of the proleptic Gregorian calendar.
fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Minutes into the working day (08:00 to 12:00, 13:00 to 17:00) as work hours done.
fn worked_by(minutes: i64) -> f64 {
    let m = minutes as f64;
    if m <= 480.0 {
        0.0
    } else if m <= 720.0 {
        (m - 480.0) / 60.0
    } else if m <= 780.0 {
        4.0
    } else if m <= 1020.0 {
        4.0 + (m - 780.0) / 60.0
    } else {
        DAY_HOURS
    }
}

/// Work days in `[from, to)` (days since 1970-01-01), in constant time.
fn work_days_between(from: i64, to: i64) -> i64 {
    if to <= from {
        return 0;
    }
    let n = to - from;
    let mut count = n / 7 * 5;
    for d in from + n / 7 * 7..to {
        if (DateTime { days: d, minutes: 0 }).is_work_day() {
            count += 1;
        }
    }
    count
}

impl DateTime {
    /// A checked date: years 1 to 9999, a day that exists, a time of day up to 24:00.
    pub(super) fn checked(y: i64, m: i64, d: i64, h: i64, mi: i64) -> Option<DateTime> {
        if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=days_in_month(y, m)).contains(&d) || !(0..=24).contains(&h) || !(0..60).contains(&mi) || (h == 24 && mi > 0) {
            return None;
        }
        let (days, minutes) = (days_from_civil(y, m, d), h * 60 + mi);
        // 24:00 is the next day's 00:00
        Some(if minutes == 1440 { DateTime { days: days + 1, minutes: 0 } } else { DateTime { days, minutes } })
    }

    /// ISO 8601: `YYYY-MM-DD`, optionally `THH[:MM[:SS[.fff]]]` and a zone (ignored).
    pub(super) fn parse(s: &str) -> Option<DateTime> {
        let s = s.trim();
        let num = |a: usize, b: usize| s.get(a..b).filter(|x| x.bytes().all(|c| c.is_ascii_digit())).and_then(|x| x.parse::<i64>().ok());
        if s.as_bytes().get(4) != Some(&b'-') || s.as_bytes().get(7) != Some(&b'-') {
            return None;
        }
        let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
        let (mut h, mut mi) = (0, 0);
        if matches!(s.as_bytes().get(10), Some(b'T') | Some(b' ')) {
            h = num(11, 13)?;
            if s.as_bytes().get(13) == Some(&b':') {
                mi = num(14, 16)?;
            }
        }
        DateTime::checked(y, m, d, h, mi)
    }

    /// The first working moment at or after this one (08:00 to 12:00 or 13:00 to 17:00 of a
    /// work day; 17:00 itself is kept, the end of a day, as for a finish milestone).
    pub(super) fn to_work_time(self) -> DateTime {
        let mut d = self;
        if d.minutes > 1020 {
            d = DateTime { days: d.days + 1, minutes: 480 };
        } else if d.minutes < 480 {
            d.minutes = 480;
        } else if (720..780).contains(&d.minutes) {
            d.minutes = 780;
        }
        while !d.is_work_day() {
            d = DateTime { days: d.days + 1, minutes: 480 };
        }
        d
    }

    /// `YYYY-MM-DD`.
    pub fn date(self) -> String {
        let (y, m, d) = civil_from_days(self.days + self.minutes.div_euclid(1440));
        format!("{y:04}-{m:02}-{d:02}")
    }

    /// XER's `YYYY-MM-DD HH:MM`.
    pub(super) fn xer(self) -> String {
        let mins = self.minutes.rem_euclid(1440);
        format!("{} {:02}:{:02}", self.date(), mins / 60, mins % 60)
    }

    /// Monday = 0 .. Sunday = 6.
    fn weekday(self) -> i64 {
        // 1970-01-01 was a Thursday
        (self.days + 3).rem_euclid(7)
    }

    fn is_work_day(self) -> bool {
        self.weekday() < 5
    }

    /// The moment this many work hours later on the 8-hour, 5-day calendar
    /// (08:00 to 12:00 and 13:00 to 17:00), counted from `self` (moved to working time first).
    /// `hours` must be finite and at most [`MAX_HOURS`] (see [`duration_hours`]).
    pub(super) fn plus_work_hours(self, hours: f64) -> DateTime {
        let start = self.to_work_time();
        if hours <= 0.0 {
            return start;
        }
        let k = worked_by(start.minutes) + hours.min(MAX_HOURS);
        let mut whole = (k / DAY_HOURS).floor() as i64;
        let mut rest = k - whole as f64 * DAY_HOURS;
        if rest < 1e-9 {
            whole -= 1; // ends at 17:00 of the last day
            rest = DAY_HOURS;
        }
        // `whole` work days after the start day: whole weeks at once, then day by day
        let mut day = start.days + whole / 5 * 7;
        let mut left = whole % 5;
        while left > 0 {
            day += 1;
            if (DateTime { days: day, minutes: 0 }).is_work_day() {
                left -= 1;
            }
        }
        let minutes = if rest <= 4.0 { 480 + (rest * 60.0).round() as i64 } else { 780 + ((rest - 4.0) * 60.0).round() as i64 };
        DateTime { days: day, minutes }
    }

    /// Work hours from `self` to `end` on the 8-hour, 5-day calendar; an end at
    /// 00:00 (a date without a time) counts its whole day.
    pub(super) fn work_hours_to(self, end: DateTime) -> f64 {
        let end = if end.minutes == 0 { DateTime { days: end.days, minutes: 1440 } } else { end };
        if end <= self {
            return 0.0;
        }
        let at = |d: DateTime| if d.is_work_day() { worked_by(d.minutes) } else { 0.0 };
        work_days_between(self.days, end.days) as f64 * DAY_HOURS - at(self) + at(DateTime { days: end.days, minutes: end.minutes })
    }

    /// This moment plus wall-clock hours (elapsed time).
    pub(super) fn plus_elapsed_hours(self, hours: f64) -> DateTime {
        let total = self.days * 1440 + self.minutes + (hours.min(MAX_HOURS) * 60.0).round() as i64;
        DateTime { days: total.div_euclid(1440), minutes: total.rem_euclid(1440) }
    }

    /// A finish at 00:00 (a date without a time) as 17:00 of that day, which
    /// [`DateTime::work_hours_to`] counts whole.
    pub(super) fn end_of_work_day(self) -> DateTime {
        if self.minutes == 0 {
            DateTime { days: self.days, minutes: 1020 }
        } else {
            self
        }
    }

    /// Now (UTC), to the minute.
    pub(super) fn now() -> DateTime {
        let secs = crate::clock::unix_secs();
        DateTime { days: secs.div_euclid(86_400), minutes: secs.rem_euclid(86_400) / 60 }
    }
}

/// An ISO 8601 duration (`P3D`, `PT4H30M`, `P1W`, `-P1D`) in hours: work time on
/// the 8-hour calendar, or elapsed (24 hours a day) when `elapsed`. Negative
/// with a leading `-`; `None` when malformed, not finite or longer than [`MAX_HOURS`].
pub(super) fn duration_hours(s: &str, elapsed: bool) -> Option<f64> {
    let s = s.trim();
    let (sign, rest) = match s.strip_prefix('-') {
        Some(r) => (-1.0, r.strip_prefix('P')?),
        None => (1.0, s.strip_prefix('P')?),
    };
    let (day, week, month, year) = if elapsed { (24.0, 168.0, 730.0, 8760.0) } else { (DAY_HOURS, WEEK_HOURS, MONTH_HOURS, YEAR_HOURS) };
    let mut hours = 0.0;
    let mut num = String::new();
    let mut time = false;
    let mut any = false;
    for c in rest.chars() {
        match c {
            'T' => time = true,
            '0'..='9' | '.' | ',' => num.push(if c == ',' { '.' } else { c }),
            _ => {
                let n: f64 = num.parse().ok()?;
                num.clear();
                any = true;
                hours += n * match (c, time) {
                    ('Y', false) => year,
                    ('M', false) => month,
                    ('W', false) => week,
                    ('D', false) => day,
                    ('H', true) => 1.0,
                    ('M', true) => 1.0 / 60.0,
                    ('S', true) => 1.0 / 3600.0,
                    _ => return None,
                };
            }
        }
    }
    (any && num.is_empty() && hours.is_finite() && hours <= MAX_HOURS).then_some(sign * hours)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        let d = DateTime::parse("2024-01-15T08:30:00").unwrap();
        assert_eq!(d.xer(), "2024-01-15 08:30");
        assert_eq!(d.weekday(), 0); // a Monday
        assert_eq!(DateTime::parse("2024-02-29").unwrap().xer(), "2024-02-29 00:00");
        assert_eq!(DateTime::parse("1999-12-31 23:59Z").unwrap().xer(), "1999-12-31 23:59");
        assert!(DateTime::parse("2024-13-01").is_none());
        assert!(DateTime::parse("junk").is_none());
        // days that do not exist, years out of range, hours without minutes
        assert!(DateTime::parse("2024-02-31").is_none());
        assert!(DateTime::parse("2023-02-29").is_none());
        assert!(DateTime::parse("2024-04-31T08:00").is_none());
        assert!(DateTime::checked(9_000_000_000_000_000_000, 1, 1, 0, 0).is_none());
        assert!(DateTime::checked(0, 1, 1, 0, 0).is_none());
        assert_eq!(DateTime::parse("2024-03-04T08").unwrap().xer(), "2024-03-04 08:00");
        assert_eq!(DateTime::parse("2024-03-04T24:00").unwrap().xer(), "2024-03-05 00:00");
    }

    #[test]
    fn work_hours() {
        let mon = DateTime::parse("2024-01-15T08:00").unwrap();
        assert_eq!(mon.plus_work_hours(8.0).xer(), "2024-01-15 17:00");
        assert_eq!(mon.plus_work_hours(40.0).xer(), "2024-01-19 17:00");
        assert_eq!(mon.plus_work_hours(48.0).xer(), "2024-01-22 17:00"); // over the weekend
        assert_eq!(mon.plus_work_hours(4.0).xer(), "2024-01-15 12:00");
        assert_eq!(mon.plus_work_hours(6.0).xer(), "2024-01-15 15:00");
        let sat = DateTime::parse("2024-01-20T08:00").unwrap();
        assert_eq!(sat.plus_work_hours(8.0).xer(), "2024-01-22 17:00");
        assert_eq!(mon.work_hours_to(DateTime::parse("2024-01-19T17:00").unwrap()), 40.0);
        assert_eq!(mon.work_hours_to(DateTime::parse("2024-01-22T17:00").unwrap()), 48.0);
        // the time of day counts
        let afternoon = DateTime::parse("2024-01-15T13:00").unwrap();
        assert_eq!(afternoon.plus_work_hours(8.0).xer(), "2024-01-16 12:00");
        assert_eq!(DateTime::parse("2024-01-15T17:00").unwrap().plus_work_hours(1.0).xer(), "2024-01-16 09:00");
        assert_eq!(afternoon.work_hours_to(DateTime::parse("2024-01-16T12:00").unwrap()), 8.0);
        assert_eq!(mon.work_hours_to(DateTime::parse("2024-01-19").unwrap()), 40.0); // a date: its whole day
        // starts move onto working time; 17:00 stays (a finish milestone)
        assert_eq!(DateTime::parse("2026-12-13T08:00").unwrap().to_work_time().xer(), "2026-12-14 08:00"); // Sunday
        assert_eq!(DateTime::parse("2024-01-15T12:30").unwrap().to_work_time().xer(), "2024-01-15 13:00");
        assert_eq!(DateTime::parse("2024-01-15T17:00").unwrap().to_work_time().xer(), "2024-01-15 17:00");
        assert_eq!(DateTime::parse("2024-01-19T18:00").unwrap().to_work_time().xer(), "2024-01-22 08:00");
        // elapsed time is wall-clock time
        assert_eq!(mon.plus_elapsed_hours(48.0).xer(), "2024-01-17 08:00");
        // long spans in constant time: 1,000 years of work days
        let far = mon.plus_work_hours(MAX_HOURS);
        assert!(far > mon && far.is_work_day());
        assert_eq!(mon.work_hours_to(DateTime::parse("9999-12-31T17:00").unwrap()) % DAY_HOURS, 0.0);
    }

    #[test]
    fn durations() {
        assert_eq!(duration_hours("P5D", false), Some(40.0));
        assert_eq!(duration_hours("P1W", false), Some(40.0));
        assert_eq!(duration_hours("PT4H30M", false), Some(4.5));
        assert_eq!(duration_hours("P1DT2H", false), Some(10.0));
        assert_eq!(duration_hours("P2D", true), Some(48.0));
        assert_eq!(duration_hours("P0,5D", false), Some(4.0));
        assert_eq!(duration_hours("5D", false), None);
        assert_eq!(duration_hours("P", false), None);
        assert_eq!(duration_hours("P5X", false), None);
        // the sign is kept; too long or not a number is missing (no endless calendar walk)
        assert_eq!(duration_hours("-P1D", false), Some(-8.0));
        assert_eq!(duration_hours("P99999999999D", false), None);
        assert_eq!(duration_hours(&format!("P{}D", "9".repeat(400)), false), None);
    }
}
