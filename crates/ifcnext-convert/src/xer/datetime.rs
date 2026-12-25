//! Dates, times and durations.

use ifcnext_write::calendar::{civil_from_days, days_from_civil};

/// How many hours a day, a week, a month and a year count.
#[derive(Clone, Copy, Debug)]
pub(super) struct HoursPer {
    pub(super) day: f64,
    pub(super) week: f64,
    pub(super) month: f64,
    pub(super) year: f64,
}

/// Elapsed time: wall-clock hours.
pub(super) const ELAPSED: HoursPer = HoursPer { day: 24.0, week: 168.0, month: 730.0, year: 8760.0 };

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

    /// This moment plus wall-clock hours (elapsed time).
    pub(super) fn plus_elapsed_hours(self, hours: f64) -> DateTime {
        let total = self.days * 1440 + self.minutes + (hours.min(MAX_HOURS) * 60.0).round() as i64;
        DateTime { days: total.div_euclid(1440), minutes: total.rem_euclid(1440) }
    }

    /// Now (UTC), to the minute.
    pub(super) fn now() -> DateTime {
        let secs = crate::clock::unix_secs();
        DateTime { days: secs.div_euclid(86_400), minutes: secs.rem_euclid(86_400) / 60 }
    }
}

/// An ISO 8601 duration (`P3D`, `PT4H30M`, `P1W`, `-P1D`). How many work hours it has
/// depends on the calendar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Duration {
    years: f64,
    months: f64,
    weeks: f64,
    days: f64,
    hours: f64,
}

impl Duration {
    pub(super) fn of_hours(hours: f64) -> Duration {
        Duration { hours, ..Duration::default() }
    }

    /// `None` when malformed. Negative with a leading `-`.
    pub(super) fn parse(s: &str) -> Option<Duration> {
        let s = s.trim();
        let (sign, rest) = match s.strip_prefix('-') {
            Some(r) => (-1.0, r.strip_prefix('P')?),
            None => (1.0, s.strip_prefix('P')?),
        };
        let mut d = Duration::default();
        let mut num = String::new();
        let mut time = false;
        let mut any = false;
        for c in rest.chars() {
            match c {
                'T' => time = true,
                '0'..='9' | '.' | ',' => num.push(if c == ',' { '.' } else { c }),
                _ => {
                    let n = sign * num.parse::<f64>().ok()?;
                    num.clear();
                    any = true;
                    match (c, time) {
                        ('Y', false) => d.years += n,
                        ('M', false) => d.months += n,
                        ('W', false) => d.weeks += n,
                        ('D', false) => d.days += n,
                        ('H', true) => d.hours += n,
                        ('M', true) => d.hours += n / 60.0,
                        ('S', true) => d.hours += n / 3600.0,
                        _ => return None,
                    }
                }
            }
        }
        (any && num.is_empty()).then_some(d)
    }

    /// The hours; `None` when they are not finite or more than [`MAX_HOURS`].
    pub(super) fn hours(self, per: HoursPer) -> Option<f64> {
        let hours = self.years * per.year + self.months * per.month + self.weeks * per.week + self.days * per.day + self.hours;
        (hours.is_finite() && hours.abs() <= MAX_HOURS).then_some(hours)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        let d = DateTime::parse("2024-01-15T08:30:00").unwrap();
        assert_eq!(d.xer(), "2024-01-15 08:30");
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
    fn durations() {
        let hours = |s: &str, per: HoursPer| Duration::parse(s).and_then(|d| d.hours(per));
        let work = HoursPer { day: 8.0, week: 40.0, month: 172.0, year: 2000.0 };
        assert_eq!(hours("P5D", work), Some(40.0));
        assert_eq!(hours("P1W", work), Some(40.0));
        assert_eq!(hours("PT4H30M", work), Some(4.5));
        assert_eq!(hours("P1DT2H", work), Some(10.0));
        assert_eq!(hours("P2D", ELAPSED), Some(48.0));
        assert_eq!(hours("P0,5D", work), Some(4.0));
        assert_eq!(hours("5D", work), None);
        assert_eq!(hours("P", work), None);
        assert_eq!(hours("P5X", work), None);
        // the sign is kept; too long or not a number is missing (no endless calendar walk)
        assert_eq!(hours("-P1D", work), Some(-8.0));
        assert_eq!(hours("P99999999999D", work), None);
        assert_eq!(hours(&format!("P{}D", "9".repeat(400)), work), None);
        // elapsed time is wall-clock time
        assert_eq!(DateTime::parse("2024-01-15T08:00").unwrap().plus_elapsed_hours(48.0).xer(), "2024-01-17 08:00");
    }
}
