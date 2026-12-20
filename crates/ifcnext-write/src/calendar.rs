//! Calendar dates from Unix time, for every ifcnext crate that writes one: the proleptic
//! Gregorian calendar, in UTC (H. Hinnant's algorithms).

/// Seconds in a day.
const DAY_SECONDS: i64 = 86_400;

/// A moment in UTC, to the second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UtcTime {
    /// Year (astronomical: 0 is 1 BC).
    pub year: i64,
    /// Month, 1 to 12.
    pub month: i64,
    /// Day of the month, 1 to 31.
    pub day: i64,
    /// Hour, 0 to 23.
    pub hour: i64,
    /// Minute, 0 to 59.
    pub minute: i64,
    /// Second, 0 to 59.
    pub second: i64,
}

impl UtcTime {
    /// The moment `secs` seconds after 1970-01-01T00:00:00Z (before it when negative).
    pub fn from_unix(secs: i64) -> UtcTime {
        let (year, month, day) = civil_from_days(secs.div_euclid(DAY_SECONDS));
        let rem = secs.rem_euclid(DAY_SECONDS);
        UtcTime { year, month, day, hour: rem / 3600, minute: rem / 60 % 60, second: rem % 60 }
    }

    /// `2026-12-13`
    pub fn date(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// `2026-12-13T10:00:00`, without a time zone.
    pub fn date_time(&self) -> String {
        format!("{}T{:02}:{:02}:{:02}", self.date(), self.hour, self.minute, self.second)
    }
}

/// Year, month (1 to 12) and day (1 to 31) of a count of days since 1970-01-01.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    // the year starts in March here, so that a leap day is its last day
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
    (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

/// Days since 1970-01-01 of a date: the inverse of [`civil_from_days`]. The date is not
/// checked: a day the month does not have counts on into the next month.
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_moments() {
        assert_eq!(UtcTime::from_unix(0).date_time(), "1970-01-01T00:00:00");
        assert_eq!(UtcTime::from_unix(-1).date_time(), "1969-12-31T23:59:59");
        assert_eq!(UtcTime::from_unix(951_782_400).date(), "2000-02-29");
        assert_eq!(UtcTime::from_unix(1_369_353_600).date_time(), "2013-05-24T00:00:00");
        assert_eq!(UtcTime::from_unix(4_107_542_399).date_time(), "2100-02-28T23:59:59");
        assert_eq!(UtcTime::from_unix(4_107_542_400).date(), "2100-03-01", "2100 is not a leap year");
    }

    #[test]
    fn days_and_dates_are_inverse() {
        let mut previous = civil_from_days(-800_001);
        for days in -800_000..800_000 {
            let date = civil_from_days(days);
            assert!(date > previous, "{previous:?} {date:?}");
            assert_eq!(days_from_civil(date.0, date.1, date.2), days);
            previous = date;
        }
    }
}
