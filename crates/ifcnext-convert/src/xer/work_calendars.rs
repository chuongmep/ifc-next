//! The work calendars of a model (`IfcWorkCalendar`, IFC4 and IFC4X3) and what they are assigned to.

use super::calendar::{joined, standard_day, weekday, Calendar, Shifts, MINUTES_PER_DAY};
use super::datetime::DateTime;
use super::schedule::attribute::{recurrence_pattern, rel_assigns, time_period, work_calendar, work_time};
use super::schedule::{args, control_name, date_at, int_at, ref_at, refs_at, text_at};
use ifcnext::{FxMap, Model, Value};
use ifcnext_write::calendar::{civil_from_days, days_from_civil};
use std::ops::RangeInclusive;

/// Most days off read for one calendar: 40 years of weekends and holidays.
const MAX_DAYS_OFF: usize = 5_000;

/// What could not be written as a P6 calendar has it.
#[derive(Default)]
struct LeftOut {
    /// Working times with a recurrence other than days of the week.
    working_times: usize,
    /// Working times that end on a date: P6's week has no end.
    finish_dates: usize,
    exceptions: usize,
    without_hours: usize,
}

/// The calendars assigned to something, after `calendars`; the place in the list of the
/// calendar of each object. `period` is the time of the schedule, for holidays that come
/// back every year without a date to start or end.
pub(super) fn read(m: &Model, period: RangeInclusive<DateTime>, calendars: &mut Vec<Calendar>, warnings: &mut Vec<String>) -> FxMap<u64, usize> {
    let mut place_of: FxMap<u64, Option<usize>> = FxMap::default();
    let mut calendar_of = FxMap::default();
    let mut left_out = LeftOut::default();
    for relation in m.by_type("IFCRELASSIGNSTOCONTROL") {
        let a = relation.args().unwrap_or_default();
        let Some(control) = ref_at(&a, rel_assigns::RELATING_CONTROL).filter(|c| m.type_of(*c) == Some("IFCWORKCALENDAR")) else { continue };
        let place = *place_of.entry(control).or_insert_with(|| {
            calendars.push(read_calendar(m, control, &period, &mut left_out)?);
            Some(calendars.len() - 1)
        });
        let Some(place) = place else { continue };
        for object in refs_at(&a, rel_assigns::RELATED_OBJECTS) {
            calendar_of.entry(object).or_insert(place);
        }
    }
    let unassigned = m.by_type("IFCWORKCALENDAR").filter(|c| !place_of.contains_key(&c.id())).count();
    let mut warn = |n: usize, what: &str| {
        if n > 0 {
            warnings.push(format!("{n} {what}"));
        }
    };
    warn(unassigned, "work calendars were left out: they are assigned to no task and no work schedule (IfcRelAssignsToControl)");
    warn(left_out.without_hours, "work calendars were left out: they have no weekly working times");
    warn(left_out.working_times, "working times were left out: a P6 calendar repeats every week");
    warn(left_out.finish_dates, "working times end on a date: a P6 calendar has the same week all the time, so they are written without it");
    warn(left_out.exceptions, "exception times of work calendars were left out: their recurrence is not supported, or they have too many days");
    calendar_of
}

fn read_calendar(m: &Model, id: u64, period: &RangeInclusive<DateTime>, left_out: &mut LeftOut) -> Option<Calendar> {
    let a = args(m, id);
    let mut week: [Shifts; 7] = Default::default();
    for time in refs_at(&a, work_calendar::WORKING_TIMES) {
        let time = WorkTime::read(m, time);
        let every_week = time.pattern.as_ref().is_none_or(|p| p.is_every_time() && matches!(p.kind.as_str(), "DAILY" | "WEEKLY"));
        if !every_week {
            left_out.working_times += 1;
            continue;
        }
        left_out.finish_dates += usize::from(time.finish.is_some());
        let shifts = time.pattern.as_ref().map(|p| p.shifts.clone()).filter(|s| !s.is_empty()).unwrap_or_else(standard_day);
        for day in (0..7).filter(|day| time.pattern.as_ref().is_none_or(|p| p.has_weekday(*day))) {
            for s in &shifts {
                week[day].push(s.start..s.end.min(MINUTES_PER_DAY));
                // a night shift ends on the next day
                if s.end > MINUTES_PER_DAY {
                    week[(day + 1) % 7].push(0..s.end - MINUTES_PER_DAY);
                }
            }
        }
    }
    let Some(mut calendar) = Calendar::new(control_name(m, id), week.map(joined)) else {
        left_out.without_hours += 1;
        return None;
    };
    let mut days_off = 0;
    for time in refs_at(&a, work_calendar::EXCEPTION_TIMES) {
        let time = WorkTime::read(m, time);
        let Some(days) = time.days(period, MAX_DAYS_OFF - days_off) else {
            left_out.exceptions += 1;
            continue;
        };
        days_off += days.len();
        let hours = time.pattern.map(|p| p.shifts).unwrap_or_default();
        for day in days {
            if hours.is_empty() {
                calendar.close(day, std::slice::from_ref(&(0..MINUTES_PER_DAY)));
            } else {
                calendar.close(day, &hours);
            }
        }
    }
    Some(calendar)
}

/// An `IfcWorkTime`: when, from a day to a day.
struct WorkTime {
    pattern: Option<Pattern>,
    start: Option<i64>,
    finish: Option<i64>,
}

/// An `IfcRecurrencePattern`.
struct Pattern {
    kind: String,
    /// Days of the month.
    days: Vec<i64>,
    /// Monday is 1.
    weekdays: Vec<i64>,
    months: Vec<i64>,
    /// The first (1), second, ... or last (-1) of these weekdays in the month.
    position: Option<i64>,
    interval: Option<i64>,
    occurrences: Option<i64>,
    /// Hours of the day; an end after midnight is more than 24 hours.
    shifts: Shifts,
}

impl WorkTime {
    fn read(m: &Model, id: u64) -> WorkTime {
        let a = args(m, id);
        let day = |at: usize| date_at(m, &a, at).map(|d| d.days);
        WorkTime { pattern: ref_at(&a, work_time::RECURRENCE_PATTERN).map(|p| Pattern::read(m, p)), start: day(work_time::START), finish: day(work_time::FINISH) }
    }

    /// The days it has, at most `max`; `None` when there are more, or when the recurrence is not supported.
    fn days(&self, period: &RangeInclusive<DateTime>, max: usize) -> Option<Vec<i64>> {
        let Some(pattern) = &self.pattern else {
            // from a day to a day; one day alone when only one is given
            let start = self.start.or(self.finish)?;
            let finish = self.finish.unwrap_or(start);
            return (finish - start < max as i64).then(|| (start..=finish).collect());
        };
        if !pattern.is_every_time() || !pattern.is_supported() {
            return None;
        }
        // open ends: the years of the schedule, and two more
        let year = |d: &DateTime| civil_from_days(d.days).0;
        let start = self.start.unwrap_or_else(|| days_from_civil(year(period.start()), 1, 1));
        let finish = self.finish.unwrap_or_else(|| days_from_civil(year(period.end()) + 3, 1, 1) - 1);
        let days: Vec<i64> = (start..=finish).take(200 * 366).filter(|day| pattern.has(*day)).take(max + 1).collect();
        (days.len() <= max).then_some(days)
    }
}

impl Pattern {
    fn read(m: &Model, id: u64) -> Pattern {
        let a = args(m, id);
        let numbers = |at: usize| match a.get(at) {
            Some(Value::List(items)) => items.iter().filter_map(|v| v.as_int()).collect(),
            _ => Vec::new(),
        };
        let shifts = refs_at(&a, recurrence_pattern::TIME_PERIODS).into_iter().filter_map(|p| {
            let period = args(m, p);
            let start = minutes(&text_at(&period, time_period::START)?)?;
            let end = minutes(&text_at(&period, time_period::END)?)?;
            Some(if end > start { start..end } else { start..end + MINUTES_PER_DAY })
        });
        Pattern {
            kind: a.get(recurrence_pattern::TYPE).and_then(|v| v.as_enum()).unwrap_or_default().to_string(),
            days: numbers(recurrence_pattern::DAYS),
            weekdays: numbers(recurrence_pattern::WEEKDAYS),
            months: numbers(recurrence_pattern::MONTHS),
            position: int_at(&a, recurrence_pattern::POSITION),
            interval: int_at(&a, recurrence_pattern::INTERVAL),
            occurrences: int_at(&a, recurrence_pattern::OCCURRENCES),
            shifts: shifts.collect(),
        }
    }

    /// Whether it comes back every week, month, ... without a number of times.
    fn is_every_time(&self) -> bool {
        self.interval.unwrap_or(1) == 1 && self.occurrences.is_none()
    }

    fn is_supported(&self) -> bool {
        match self.kind.as_str() {
            "DAILY" => true,
            "WEEKLY" => !self.weekdays.is_empty(),
            "MONTHLY_BY_DAY_OF_MONTH" => !self.days.is_empty(),
            "YEARLY_BY_DAY_OF_MONTH" => !self.days.is_empty() && !self.months.is_empty(),
            "MONTHLY_BY_POSITION" => !self.weekdays.is_empty() && self.position.is_some(),
            "YEARLY_BY_POSITION" => !self.weekdays.is_empty() && self.position.is_some() && !self.months.is_empty(),
            _ => false,
        }
    }

    /// Whether it has this weekday (Monday = 0).
    fn has_weekday(&self, day: usize) -> bool {
        self.kind != "WEEKLY" || self.weekdays.contains(&(day as i64 + 1))
    }

    /// Whether it has this day (days since 1970-01-01).
    fn has(&self, day: i64) -> bool {
        let (year, month, of_month) = civil_from_days(day);
        let at_position = || {
            let next_month = if month == 12 { days_from_civil(year + 1, 1, 1) } else { days_from_civil(year, month + 1, 1) };
            let from_end = -((next_month - day - 1) / 7 + 1);
            self.weekdays.contains(&(weekday(day) as i64 + 1)) && self.position.is_some_and(|p| p == (of_month - 1) / 7 + 1 || p == from_end)
        };
        match self.kind.as_str() {
            "DAILY" => true,
            "WEEKLY" => self.has_weekday(weekday(day)),
            "MONTHLY_BY_DAY_OF_MONTH" => self.days.contains(&of_month),
            "YEARLY_BY_DAY_OF_MONTH" => self.days.contains(&of_month) && self.months.contains(&month),
            "MONTHLY_BY_POSITION" => at_position(),
            "YEARLY_BY_POSITION" => self.months.contains(&month) && at_position(),
            _ => false,
        }
    }
}

/// `HH:MM[:SS]` as minutes since midnight.
fn minutes(time: &str) -> Option<i64> {
    let mut parts = time.trim().split(':');
    let hour: i64 = parts.next()?.parse().ok()?;
    let minute: i64 = parts.next().map_or(Some(0), |p| p.get(..2)?.parse().ok())?;
    ((0..24).contains(&hour) && (0..60).contains(&minute) || (hour, minute) == (24, 0)).then_some(hour * 60 + minute)
}
