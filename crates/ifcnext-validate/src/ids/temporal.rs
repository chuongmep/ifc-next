//! Order of dates, times and durations as XSD defines it, for the bounds of
//! an IDS restriction (`xs:date` from `2024-01-01`). IFC holds them as text in
//! the same ISO 8601 form (`IfcDate`, `IfcDateTime`, `IfcTime`, `IfcDuration`).

use std::cmp::Ordering;

const DAY: f64 = 86_400.0;
/// The widest time zone: a value without one may be this far off UTC.
const WIDEST_ZONE: f64 = 14.0 * 3600.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Temporal {
    Date,
    DateTime,
    Time,
    Duration,
}

/// A value on the scale of its type.
enum Point {
    /// Seconds, in UTC when `zoned`.
    Instant { seconds: f64, zoned: bool },
    Duration { months: i64, seconds: f64 },
}

impl Temporal {
    /// The type of an XSD base (`xs:date`), if it is one of these.
    pub fn of(base: &str) -> Option<Temporal> {
        match base.rsplit(':').next()? {
            "date" => Some(Temporal::Date),
            "dateTime" => Some(Temporal::DateTime),
            "time" => Some(Temporal::Time),
            "duration" => Some(Temporal::Duration),
            _ => None,
        }
    }

    /// The type of an IFC data type (`IFCDATE`), if it is one of these.
    pub fn of_ifc(ty: &str) -> Option<Temporal> {
        match ty {
            "IFCDATE" => Some(Temporal::Date),
            "IFCDATETIME" => Some(Temporal::DateTime),
            "IFCTIME" => Some(Temporal::Time),
            "IFCDURATION" => Some(Temporal::Duration),
            _ => None,
        }
    }

    /// How a value of this type is written, for messages.
    pub fn example(self) -> &'static str {
        match self {
            Temporal::Date => "a date (write 2024-12-31)",
            Temporal::DateTime => "a date and time (write 2024-12-31T18:30:00)",
            Temporal::Time => "a time (write 18:30:00)",
            Temporal::Duration => "a duration (write P1Y6M or PT8H)",
        }
    }

    pub fn is_valid(self, s: &str) -> bool {
        self.point(s).is_some()
    }

    /// The order of `a` and `b`; `None` when one is not of this type, or when
    /// the order is not known (a month against 30 days, or a time zone given
    /// on one side only and less than 14 hours between them).
    pub fn order(self, a: &str, b: &str) -> Option<Ordering> {
        match (self.point(a)?, self.point(b)?) {
            (Point::Instant { seconds: x, zoned: p }, Point::Instant { seconds: y, zoned: q }) => {
                if p != q && (x - y).abs() <= WIDEST_ZONE {
                    return None;
                }
                x.partial_cmp(&y)
            }
            (Point::Duration { months: m, seconds: s }, Point::Duration { months: n, seconds: t }) => {
                // XSD: added to each of these dates, the order must be the same
                let after = |(year, month): (i64, i64), months: i64, seconds: f64| {
                    let month = year * 12 + month - 1 + months;
                    days(month.div_euclid(12), month.rem_euclid(12) + 1, 1) as f64 * DAY + seconds
                };
                let mut orders = [(1696, 9), (1697, 2), (1903, 3), (1903, 7)].map(|start| after(start, m, s).partial_cmp(&after(start, n, t))).into_iter();
                let first = orders.next()?;
                orders.all(|o| o == first).then_some(first)?
            }
            _ => None,
        }
    }

    /// `s` on the scale; XSD drops the white space around it.
    fn point(self, s: &str) -> Option<Point> {
        let s = s.trim();
        if self == Temporal::Duration {
            return duration(s);
        }
        let (s, zone) = split_zone(s)?;
        let seconds = match self {
            Temporal::Date => date(s)?,
            Temporal::Time => time(s)?,
            _ => {
                let (day, clock) = s.split_once('T')?;
                date(day)? + time(clock)?
            }
        };
        Some(Point::Instant { seconds: seconds - zone.unwrap_or(0.0), zoned: zone.is_some() })
    }
}

/// A number of exactly `len` digits.
fn digits(s: &str, len: usize) -> Option<i64> {
    (s.len() == len && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok())?
}

/// The text before the time zone (`Z`, `+01:00`), and the zone in seconds.
fn split_zone(s: &str) -> Option<(&str, Option<f64>)> {
    if let Some(s) = s.strip_suffix('Z') {
        return Some((s, Some(0.0)));
    }
    let Some((head, zone)) = s.len().checked_sub(6).and_then(|at| s.split_at_checked(at)) else { return Some((s, None)) };
    let sign = match zone.as_bytes()[0] {
        b'+' => 1.0,
        // not the last hyphen of a date: that one has no `:` after it
        b'-' if zone.contains(':') => -1.0,
        _ => return Some((s, None)),
    };
    let (hours, minutes) = zone[1..].split_once(':')?;
    let seconds = (digits(hours, 2)? * 3600 + digits(minutes, 2).filter(|m| *m < 60)? * 60) as f64;
    (seconds <= WIDEST_ZONE).then_some((head, Some(sign * seconds)))
}

/// `2024-12-31` in seconds.
fn date(s: &str) -> Option<f64> {
    let mut parts = s.split('-');
    let (year, month, day) = (digits(parts.next()?, 4)?, digits(parts.next()?, 2)?, digits(parts.next()?, 2)?);
    let ok = parts.next().is_none() && (1..=12).contains(&month) && day >= 1 && day <= days(year, month + 1, 1) - days(year, month, 1);
    ok.then(|| days(year, month, day) as f64 * DAY)
}

/// `18:30:00.5` in seconds.
fn time(s: &str) -> Option<f64> {
    let mut parts = s.split(':');
    let (hours, minutes, rest) = (digits(parts.next()?, 2)?, digits(parts.next()?, 2)?, parts.next()?);
    let whole = digits(rest.split('.').next()?, 2)?;
    let seconds = (hours * 3600 + minutes * 60) as f64 + decimal(rest)?;
    // 24:00:00 is the end of the day
    (parts.next().is_none() && minutes < 60 && whole < 60 && seconds <= DAY).then_some(seconds)
}

/// `12` or `12.5`, no sign and no exponent.
fn decimal(s: &str) -> Option<f64> {
    let (int, fraction) = s.split_once('.').unwrap_or((s, "0"));
    let ok = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (ok(int) && ok(fraction)).then(|| s.parse().ok())?
}

/// `P1Y2M3DT4H5M6.5S`, with a sign or not.
fn duration(s: &str) -> Option<Point> {
    let (sign, s) = match s.strip_prefix('-') {
        Some(s) => (-1, s),
        None => (1, s.strip_prefix('+').unwrap_or(s)),
    };
    let s = s.strip_prefix('P')?;
    let (day_part, time_part) = match s.split_once('T') {
        Some((_, "")) => return None,
        Some((d, t)) => (d, t),
        None if s.is_empty() => return None,
        None => (s, ""),
    };
    let [years, months, days] = amounts(day_part, ['Y', 'M', 'D'])?;
    let [hours, minutes, seconds] = amounts(time_part, ['H', 'M', 'S'])?;
    // only seconds have a fraction; the limit keeps the sums exact
    let whole = |x: f64| (x.fract() == 0.0 && x < 1e9).then_some(x as i64);
    let months = whole(years)? * 12 + whole(months)?;
    let seconds = (whole(days)? * 86_400 + whole(hours)? * 3600 + whole(minutes)? * 60) as f64 + seconds;
    Some(Point::Duration { months: sign * months, seconds: sign as f64 * seconds })
}

/// The amounts before each of `units`, in that order; 0 for one left out.
fn amounts(mut s: &str, units: [char; 3]) -> Option<[f64; 3]> {
    let mut out = [0.0; 3];
    for (amount, unit) in out.iter_mut().zip(units) {
        if let Some((number, rest)) = s.split_once(unit) {
            *amount = decimal(number)?;
            s = rest;
        }
    }
    s.is_empty().then_some(out)
}

/// Days from 1970-01-01 in the Gregorian calendar; month 13 is the next January.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let (year, month) = if month > 12 { (year + 1, month - 12) } else { (year, month) };
    // the year starts in March, so that the leap day is its last
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let of_era = y.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;
    use Ordering::*;

    #[test]
    fn what_is_valid() {
        let cases = [
            (Temporal::Date, vec!["2024-02-29", "2024-12-31Z", "2024-12-31+01:00", "2024-12-31-05:00", " 2024-12-31\n"], vec!["2023-02-29", "2024-13-01", "2024-00-10", "24-01-01", "2024-1-1", "31.12.2024", "2024-12-31T00:00:00", "2024-12-31+15:00", "", "é024-12-31"]),
            (Temporal::DateTime, vec!["2024-12-31T18:30:00", "2024-12-31T18:30:00.25Z", "2024-12-31T24:00:00"], vec!["2024-12-31", "2024-12-31T18:30", "2024-12-31 18:30:00", "2024-12-31T25:00:00"]),
            (Temporal::Time, vec!["00:00:00", "23:59:59.999", "08:00:00+07:00", "08:00:00-07:00"], vec!["8:00:00", "08:00", "08:60:00", "08:00:60", "24:00:01"]),
            (Temporal::Duration, vec!["P1Y", "P1Y2M3DT4H5M6.5S", "-P3D", "PT0S"], vec!["P", "PT", "P1DT", "1Y", "P1.5Y", "P1D2M", "PT5", "P1H", "P-1D"]),
        ];
        for (ty, good, bad) in cases {
            for s in good {
                assert!(ty.is_valid(s), "{ty:?} {s}");
            }
            for s in bad {
                assert!(!ty.is_valid(s), "{ty:?} {s}");
            }
        }
    }

    #[test]
    fn order() {
        let cases = [
            (Temporal::Date, "2024-02-28", "2024-03-01", Some(Less)),
            (Temporal::Date, "2023-12-31", "2024-01-01", Some(Less)),
            (Temporal::DateTime, "2024-12-31T24:00:00", "2025-01-01T00:00:00", Some(Equal)),
            (Temporal::DateTime, "2024-01-01T08:00:00+07:00", "2024-01-01T02:00:00Z", Some(Less)),
            (Temporal::DateTime, "2024-01-01T08:00:00", "2024-01-01T09:00:00Z", None),
            (Temporal::DateTime, "2024-01-01T08:00:00", "2024-01-03T09:00:00Z", Some(Less)),
            (Temporal::Time, "09:00:00.5", "09:00:00", Some(Greater)),
            (Temporal::Duration, "P1Y", "P12M", Some(Equal)),
            (Temporal::Duration, "PT36H", "P1DT12H", Some(Equal)),
            (Temporal::Duration, "P1M", "P30D", None),
            (Temporal::Duration, "P1M", "P27D", Some(Greater)),
            (Temporal::Duration, "P1M", "P32D", Some(Less)),
            (Temporal::Duration, "-P1D", "PT0S", Some(Less)),
            (Temporal::Date, "2024-01-01", "tomorrow", None),
        ];
        for (ty, a, b, wanted) in cases {
            assert_eq!(ty.order(a, b), wanted, "{a} against {b}");
        }
        assert_eq!((days(1970, 1, 1), days(2000, 3, 1), days(1969, 12, 31)), (0, 11_017, -1));
    }
}
