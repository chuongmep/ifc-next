//! Working calendars: the hours of each weekday and the days that differ,
//! from the `IfcWorkCalendar`s of the model, else P6's standard week.

use super::datetime::{DateTime, HoursPer, MAX_HOURS};
use super::tables::format_hours;
use std::collections::BTreeMap;
use std::ops::Range;

pub(super) const MINUTES_PER_DAY: i64 = 1440;

/// The working hours of a day, as minutes since midnight: in order, apart.
pub(super) type Shifts = Vec<Range<i64>>;

/// P6's standard day: 08:00 to 12:00 and 13:00 to 17:00.
pub(super) fn standard_day() -> Shifts {
    vec![480..720, 780..1020]
}

fn minutes_of(shifts: &[Range<i64>]) -> i64 {
    shifts.iter().map(|s| s.end - s.start).sum()
}

#[derive(Clone, Debug)]
pub(super) struct Calendar {
    pub(super) name: String,
    /// Monday to Sunday.
    week: [Shifts; 7],
    /// Days since 1970-01-01 with other hours than their weekday (none: a holiday).
    exceptions: BTreeMap<i64, Shifts>,
}

impl Calendar {
    /// 5 days of 8 hours.
    pub(super) fn standard() -> Calendar {
        let day = |i| if i < 5 { standard_day() } else { vec![] };
        Calendar { name: "Standard 5 Day Workweek".into(), week: std::array::from_fn(day), exceptions: BTreeMap::new() }
    }

    /// A calendar with these hours; `None` when no weekday has any.
    pub(super) fn new(name: String, week: [Shifts; 7]) -> Option<Calendar> {
        week.iter().any(|day| !day.is_empty()).then(|| Calendar { name, week, exceptions: BTreeMap::new() })
    }

    /// Take `closed` out of the hours of day `day` (all of them: a holiday).
    pub(super) fn close(&mut self, day: i64, closed: &[Range<i64>]) {
        let mut open: Shifts = self.shifts(day).to_vec();
        for c in closed {
            open = open.into_iter().flat_map(|s| [s.start..s.end.min(c.start), s.start.max(c.end)..s.end]).filter(|s| s.start < s.end).collect();
        }
        if open == self.week[weekday(day)] {
            self.exceptions.remove(&day);
        } else {
            self.exceptions.insert(day, open);
        }
    }

    /// The hours of a day.
    fn shifts(&self, day: i64) -> &[Range<i64>] {
        self.exceptions.get(&day).unwrap_or(&self.week[weekday(day)])
    }

    fn week_minutes(&self) -> i64 {
        self.week.iter().map(|day| minutes_of(day)).sum()
    }

    /// How many hours a day, a week, a month and a year of work have. A day is the most common
    /// one (the longest of several): a short Friday or the end of a night shift is not a day less.
    pub(super) fn hours_per(&self) -> HoursPer {
        let lengths: Vec<i64> = self.week.iter().map(|day| minutes_of(day)).filter(|m| *m > 0).collect();
        let day = lengths.iter().copied().max_by_key(|m| (lengths.iter().filter(|x| *x == m).count(), *m)).unwrap_or(0);
        let week = self.week_minutes() as f64 / 60.0;
        // P6's defaults on its standard week: 172 hours a month, 2000 a year
        HoursPer { day: day as f64 / 60.0, week, month: week * 4.3, year: week * 50.0 }
    }

    /// The first working moment at or after `at`; the end of a working day is kept, as for a
    /// finish milestone.
    pub(super) fn to_work_time(&self, at: DateTime) -> DateTime {
        let today = self.shifts(at.days);
        if today.last().is_some_and(|s| s.end == at.minutes) {
            return at;
        }
        if let Some(s) = today.iter().find(|s| at.minutes < s.end) {
            return DateTime { days: at.days, minutes: at.minutes.max(s.start) };
        }
        // ends: every week has working hours, and the exceptions are few
        let next = (at.days + 1..).find_map(|days| Some(DateTime { days, minutes: self.shifts(days).first()?.start }));
        next.unwrap_or(at)
    }

    /// The moment this many work hours after `from` (moved to working time first).
    /// `hours` must be finite.
    pub(super) fn plus_work_hours(&self, from: DateTime, hours: f64) -> DateTime {
        let start = self.to_work_time(from);
        let mut left = (hours.min(MAX_HOURS) * 60.0).round() as i64;
        if left <= 0 {
            return start;
        }
        let (mut day, mut minutes) = (start.days, start.minutes);
        loop {
            for s in self.shifts(day).iter().filter(|s| s.end > minutes) {
                let begin = s.start.max(minutes);
                if left <= s.end - begin {
                    return DateTime { days: day, minutes: begin + left };
                }
                left -= s.end - begin;
            }
            (day, minutes) = (day + 1, 0);
            // whole weeks at once, up to the next exception
            let week = self.week_minutes();
            let until_exception = self.exceptions.range(day..).next().map_or(i64::MAX, |(d, _)| (d - day) / 7);
            let weeks = ((left - 1) / week).min(until_exception);
            day += weeks * 7;
            left -= weeks * week;
        }
    }

    /// Work minutes of the days in `days`.
    fn minutes_in(&self, days: Range<i64>) -> i64 {
        let weeks = (days.end - days.start) / 7;
        let rest = days.start + weeks * 7..days.end;
        let usual = |day: i64| minutes_of(&self.week[weekday(day)]);
        let changed: i64 = self.exceptions.range(days).map(|(day, shifts)| minutes_of(shifts) - usual(*day)).sum();
        weeks * self.week_minutes() + rest.map(usual).sum::<i64>() + changed
    }

    /// Work hours between two moments; an end at 00:00 (a date without a time) counts its whole day.
    pub(super) fn work_hours_between(&self, from: DateTime, to: DateTime) -> f64 {
        let to = if to.minutes == 0 { DateTime { days: to.days, minutes: MINUTES_PER_DAY } } else { to };
        if to <= from {
            return 0.0;
        }
        let done = |at: DateTime| -> i64 { self.shifts(at.days).iter().map(|s| (at.minutes.min(s.end) - s.start).max(0)).sum() };
        (self.minutes_in(from.days..to.days) - done(from) + done(to)) as f64 / 60.0
    }

    /// A finish at 00:00 (a date without a time) as the end of that working day, which
    /// [`Calendar::work_hours_between`] counts whole.
    pub(super) fn end_of_work_day(&self, at: DateTime) -> DateTime {
        if at.minutes != 0 {
            return at;
        }
        let end = |shifts: &[Range<i64>]| shifts.last().map(|s| s.end);
        let usual = || self.week.iter().filter_map(|day| end(day)).max();
        DateTime { days: at.days, minutes: end(self.shifts(at.days)).or_else(usual).unwrap_or(0) }
    }

    /// The hours as P6 keeps them (`clndr_data`): the weekdays from Sunday, then the exceptions
    /// by their day number (1 is 1900-01-01, as in spreadsheets).
    pub(super) fn data(&self) -> String {
        let days: Vec<String> = (0..7).map(|i| format!("(0||{}(){})", i + 1, shifts_data(&self.week[(i + 6) % 7]))).collect();
        let exceptions: Vec<String> = self.exceptions.iter().enumerate().map(|(i, (day, shifts))| format!("(0||{i}(d|{}){})", day + 25_569, shifts_data(shifts))).collect();
        let exceptions = if exceptions.is_empty() { String::new() } else { format!(" {}", exceptions.join(" ")) };
        format!("(0||CalendarData()( (0||DaysOfWeek()( {})) (0||VIEW(ShowTotal|Y)()) (0||Exceptions()({exceptions}))))", days.join(" "))
    }

    /// The columns of the `CALENDAR` table that say how long a day, a week, ... is.
    pub(super) fn hour_columns(&self) -> [(&'static str, String); 4] {
        let per = self.hours_per();
        [("day_hr_cnt", format_hours(per.day)), ("week_hr_cnt", format_hours(per.week)), ("month_hr_cnt", format_hours(per.month)), ("year_hr_cnt", format_hours(per.year))]
    }
}

/// `()` or `( (0||0(s|08:00|f|12:00)()) ...)`.
fn shifts_data(shifts: &[Range<i64>]) -> String {
    if shifts.is_empty() {
        return "()".into();
    }
    let time = |m: i64| format!("{:02}:{:02}", m / 60 % 24, m % 60);
    let shifts: Vec<String> = shifts.iter().enumerate().map(|(i, s)| format!("(0||{i}(s|{}|f|{})())", time(s.start), time(s.end))).collect();
    format!("( {})", shifts.join(" "))
}

/// Monday = 0 .. Sunday = 6.
pub(super) fn weekday(day: i64) -> usize {
    // 1970-01-01 was a Thursday
    (day + 3).rem_euclid(7) as usize
}

/// Shifts in order, with those that touch or overlap joined.
pub(super) fn joined(mut shifts: Shifts) -> Shifts {
    shifts.sort_by_key(|s| s.start);
    let mut out: Shifts = Vec::new();
    for s in shifts {
        match out.last_mut() {
            Some(last) if s.start <= last.end => last.end = last.end.max(s.end),
            _ => out.push(s),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime {
        DateTime::parse(s).unwrap()
    }

    #[test]
    fn standard_week() {
        let c = Calendar::standard();
        let mon = at("2024-01-15T08:00");
        let plus = |from: DateTime, h: f64| c.plus_work_hours(from, h).xer();
        assert_eq!(plus(mon, 8.0), "2024-01-15 17:00");
        assert_eq!(plus(mon, 40.0), "2024-01-19 17:00");
        assert_eq!(plus(mon, 48.0), "2024-01-22 17:00"); // over the weekend
        assert_eq!(plus(mon, 4.0), "2024-01-15 12:00");
        assert_eq!(plus(mon, 6.0), "2024-01-15 15:00");
        assert_eq!(plus(at("2024-01-20T08:00"), 8.0), "2024-01-22 17:00"); // from a Saturday
        assert_eq!(c.work_hours_between(mon, at("2024-01-19T17:00")), 40.0);
        assert_eq!(c.work_hours_between(mon, at("2024-01-22T17:00")), 48.0);
        // the time of day counts
        let afternoon = at("2024-01-15T13:00");
        assert_eq!(plus(afternoon, 8.0), "2024-01-16 12:00");
        assert_eq!(plus(at("2024-01-15T17:00"), 1.0), "2024-01-16 09:00");
        assert_eq!(c.work_hours_between(afternoon, at("2024-01-16T12:00")), 8.0);
        assert_eq!(c.work_hours_between(mon, at("2024-01-19")), 40.0); // a date: its whole day
        // starts move onto working time; 17:00 stays (a finish milestone)
        let work_time = |s: &str| c.to_work_time(at(s)).xer();
        assert_eq!(work_time("2026-12-13T08:00"), "2026-12-14 08:00"); // Sunday
        assert_eq!(work_time("2024-01-15T12:30"), "2024-01-15 13:00");
        assert_eq!(work_time("2024-01-15T17:00"), "2024-01-15 17:00");
        assert_eq!(work_time("2024-01-19T18:00"), "2024-01-22 08:00");
        // long spans week by week: 1,000 years of work days
        assert!(c.plus_work_hours(mon, MAX_HOURS) > mon);
        assert_eq!(c.work_hours_between(mon, at("9999-12-31T17:00")) % 8.0, 0.0);
        // as P6 itself writes it
        assert_eq!(c.data(), "(0||CalendarData()( (0||DaysOfWeek()( (0||1()()) (0||2()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||3()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||4()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||5()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||6()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||7()()))) (0||VIEW(ShowTotal|Y)()) (0||Exceptions()())))");
        let per = c.hours_per();
        assert_eq!((per.day, per.week, per.month, per.year), (8.0, 40.0, 172.0, 2000.0));
    }

    #[test]
    fn holidays_and_short_days() {
        let mut c = Calendar::standard();
        let day = |s: &str| at(s).days;
        c.close(day("2024-01-16"), std::slice::from_ref(&(0..MINUTES_PER_DAY))); // Tuesday
        c.close(day("2024-01-17"), std::slice::from_ref(&(600..900))); // Wednesday 10:00 to 15:00
        c.close(day("2024-01-20"), std::slice::from_ref(&(0..MINUTES_PER_DAY))); // a Saturday is closed anyway
        assert_eq!(c.exceptions.len(), 2);
        let mon = at("2024-01-15T08:00");
        assert_eq!(c.plus_work_hours(mon, 9.0).xer(), "2024-01-17 09:00");
        assert_eq!(c.plus_work_hours(mon, 11.0).xer(), "2024-01-17 16:00");
        assert_eq!(c.plus_work_hours(mon, 28.0).xer(), "2024-01-19 17:00");
        assert_eq!(c.plus_work_hours(mon, 68.0).xer(), "2024-01-26 17:00", "a whole week after the exceptions");
        assert_eq!(c.work_hours_between(mon, at("2024-01-26T17:00")), 68.0);
        assert_eq!(c.work_hours_between(mon, at("2024-01-17T15:30")), 10.5);
        assert!(c.data().contains("(0||Exceptions()( (0||0(d|45307)()) (0||1(d|45308)( (0||0(s|08:00|f|10:00)()) (0||1(s|15:00|f|17:00)())))))"), "{}", c.data());
    }

    #[test]
    fn round_the_clock() {
        let c = Calendar::new("24/7".into(), std::array::from_fn(|_| std::iter::once(0..MINUTES_PER_DAY).collect())).unwrap();
        assert_eq!(c.plus_work_hours(at("2024-01-15T06:00"), 48.0).xer(), "2024-01-17 06:00");
        assert_eq!(c.work_hours_between(at("2024-01-15T06:00"), at("2024-01-17T06:00")), 48.0);
        assert!(c.data().contains("(0||1()( (0||0(s|00:00|f|00:00)())))"), "{}", c.data());
        assert!(Calendar::new("none".into(), Default::default()).is_none());
    }
}
