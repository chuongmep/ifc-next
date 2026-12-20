//! Primavera P6 XER: the work schedule of a model.
//!
//! An XER file is tab-separated text: an `ERMHDR` line, then tables, each a
//! `%T` line (name), a `%F` line (fields) and `%R` lines (records), and `%E`.
//! This writes `PROJECT`, `CALENDAR` (one 5-day, 8-hour calendar), `PROJWBS`,
//! `TASK` and `TASKPRED`.
//!
//! From the model's tasks ([`Activities::Tasks`]):
//!
//! * the project (`IfcProject`) is the project and the root WBS node;
//! * each work schedule (`IfcWorkSchedule`, `IfcWorkPlan`) with tasks assigned
//!   to it (`IfcRelAssignsToControl`) is a WBS node under the root;
//! * a task with nested tasks (`IfcRelNests`) is a WBS node, a task without is
//!   an activity (`IsMilestone` makes it a milestone);
//! * times come from `IfcTaskTime` (IFC4, IFC4X3) or `IfcScheduleTimeControl`
//!   (IFC2X3, `IfcRelAssignsTasks`): scheduled start, finish, duration, actual
//!   start and finish, completion;
//! * `IfcRelSequence` gives the relationships (FS, SS, FF, SF) and their lags.
//!
//! Durations are work hours on the 8-hour, 5-day calendar: a day is 8 hours, a
//! week 40, a month 172 (P6's defaults); elapsed durations count 24 hours a day.
//! Text is UTF-8.

use crate::output::Output;
use crate::{Activities, Error, Options, Report, Result, TableReport};
use ifcnext::query::{Query, Record};
use ifcnext::{FxMap, Model, Value};
use ifcnext_write::calendar::{civil_from_days, days_from_civil};
use std::io::Write;

const DAY_HOURS: f64 = 8.0;
const WEEK_HOURS: f64 = 40.0;
const MONTH_HOURS: f64 = 172.0;
const YEAR_HOURS: f64 = 2000.0;
const CALENDAR_ID: u64 = 1;
const PROJECT_ID: u64 = 1;
/// The longest duration or lag read, in hours: 1,000 years of work days. Longer
/// values (and ones that are not finite numbers) are treated as missing.
const MAX_HOURS: f64 = 2_000_000.0;
/// The P6 version the header names.
const XER_VERSION: &str = "20.12";

/// A date and time to the minute (no time zone: P6 has none).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct DateTime {
    /// Days since 1970-01-01.
    days: i64,
    /// Minutes since midnight.
    minutes: i64,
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
    fn checked(y: i64, m: i64, d: i64, h: i64, mi: i64) -> Option<DateTime> {
        if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=days_in_month(y, m)).contains(&d) || !(0..=24).contains(&h) || !(0..60).contains(&mi) || (h == 24 && mi > 0) {
            return None;
        }
        let (days, minutes) = (days_from_civil(y, m, d), h * 60 + mi);
        // 24:00 is the next day's 00:00
        Some(if minutes == 1440 { DateTime { days: days + 1, minutes: 0 } } else { DateTime { days, minutes } })
    }

    /// ISO 8601: `YYYY-MM-DD`, optionally `THH[:MM[:SS[.fff]]]` and a zone (ignored).
    pub fn parse(s: &str) -> Option<DateTime> {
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
    fn to_work_time(self) -> DateTime {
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

    /// XER's `YYYY-MM-DD HH:MM`.
    pub fn xer(self) -> String {
        let (y, m, d) = civil_from_days(self.days + self.minutes.div_euclid(1440));
        let mins = self.minutes.rem_euclid(1440);
        format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", mins / 60, mins % 60)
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
    fn plus_work_hours(self, hours: f64) -> DateTime {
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
    fn work_hours_to(self, end: DateTime) -> f64 {
        let end = if end.minutes == 0 { DateTime { days: end.days, minutes: 1440 } } else { end };
        if end <= self {
            return 0.0;
        }
        let at = |d: DateTime| if d.is_work_day() { worked_by(d.minutes) } else { 0.0 };
        work_days_between(self.days, end.days) as f64 * DAY_HOURS - at(self) + at(DateTime { days: end.days, minutes: end.minutes })
    }

    /// This moment plus wall-clock hours (elapsed time).
    fn plus_elapsed_hours(self, hours: f64) -> DateTime {
        let total = self.days * 1440 + self.minutes + (hours.min(MAX_HOURS) * 60.0).round() as i64;
        DateTime { days: total.div_euclid(1440), minutes: total.rem_euclid(1440) }
    }

    /// A finish at 00:00 (a date without a time) as 17:00 of that day, which
    /// [`DateTime::work_hours_to`] counts whole.
    fn end_of_work_day(self) -> DateTime {
        if self.minutes == 0 {
            DateTime { days: self.days, minutes: 1020 }
        } else {
            self
        }
    }

    /// Now (UTC), to the minute.
    fn now() -> DateTime {
        let secs = crate::clock::unix_secs();
        DateTime { days: secs.div_euclid(86_400), minutes: secs.rem_euclid(86_400) / 60 }
    }
}

/// An ISO 8601 duration (`P3D`, `PT4H30M`, `P1W`, `-P1D`) in hours: work time on
/// the 8-hour calendar, or elapsed (24 hours a day) when `elapsed`. Negative
/// with a leading `-`; `None` when malformed, not finite or longer than [`MAX_HOURS`].
pub(crate) fn duration_hours(s: &str, elapsed: bool) -> Option<f64> {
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

/// An activity or WBS node.
#[derive(Clone, Debug, Default)]
struct Task {
    /// The IFC entity (0 for activities made from elements).
    ifc: u64,
    code: String,
    name: String,
    milestone: bool,
    start: Option<DateTime>,
    finish: Option<DateTime>,
    /// Planned duration, hours (work hours, or wall-clock hours when `elapsed`).
    hours: Option<f64>,
    /// The duration is elapsed time (IfcTaskDurationEnum ELAPSEDTIME).
    elapsed: bool,
    actual_start: Option<DateTime>,
    actual_finish: Option<DateTime>,
    /// 0 to 100.
    complete: f64,
    children: Vec<u64>,
}

/// A relationship between two IFC tasks.
struct Sequence {
    pred: u64,
    succ: u64,
    kind: &'static str,
    lag: Lag,
}

/// The lag of a relationship.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Lag {
    /// Work hours (negative: a lead).
    Hours(f64),
    /// A share of the predecessor's duration (IfcRatioMeasure: 0.5 = half).
    Ratio(f64),
}

/// The schedule read from the model.
struct Schedule {
    project: String,
    /// WBS nodes under the root: (name, top-level tasks).
    schedules: Vec<(String, Vec<u64>)>,
    tasks: FxMap<u64, Task>,
    /// Tasks under no schedule and no other task.
    loose: Vec<u64>,
    sequences: Vec<Sequence>,
}

fn args(m: &Model, id: u64) -> Vec<Value<'_>> {
    m.args(id).unwrap_or_default()
}

fn text_at(a: &[Value], i: usize) -> Option<String> {
    a.get(i).and_then(|v| v.as_str()).map(|s| s.into_owned()).filter(|s| !s.is_empty())
}

/// An IFC2X3 date (IfcCalendarDate, IfcDateAndTime) or a date-time string.
fn ifc_date(m: &Model, v: Option<&Value>) -> Option<DateTime> {
    let v = v?;
    if let Some(s) = v.as_str() {
        return DateTime::parse(&s);
    }
    let id = v.as_ref()?;
    let a = args(m, id);
    match m.type_of(id)? {
        "IFCCALENDARDATE" => DateTime::checked(a.get(2)?.as_int()?, a.get(1)?.as_int()?, a.first()?.as_int()?, 0, 0),
        "IFCDATEANDTIME" => {
            // only a calendar date: another IfcDateAndTime here could refer back to this one
            let date = a.first()?;
            if m.type_of(date.as_ref()?)? != "IFCCALENDARDATE" {
                return None;
            }
            let d = ifc_date(m, Some(date))?;
            let t = a.get(1).and_then(|v| v.as_ref()).map(|t| args(m, t)).unwrap_or_default();
            let h = t.first().and_then(|v| v.as_int()).unwrap_or(0);
            let mi = t.get(1).and_then(|v| v.as_int()).unwrap_or(0);
            if !(0..24).contains(&h) || !(0..60).contains(&mi) {
                return None;
            }
            Some(DateTime { days: d.days, minutes: h * 60 + mi })
        }
        _ => None,
    }
}

/// `(child, parent)` pairs of a relationship type: `parent` at `pi`, children at `ci`.
fn related_pairs(m: &Model, ty: &str, pi: usize, ci: usize) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    for e in m.by_type(ty) {
        let a = e.args().unwrap_or_default();
        let Some(p) = a.get(pi).and_then(|v| v.as_ref()) else { continue };
        for c in a.get(ci).map(|v| v.as_refs()).unwrap_or_default() {
            out.push((c, p));
        }
    }
    out
}

fn read_schedule(m: &Model) -> Schedule {
    let ifc2x3 = m.schema().eq_ignore_ascii_case("IFC2X3");
    let project = m.by_type("IFCPROJECT").next().and_then(|p| text_at(&args(m, p.id()), 2)).unwrap_or_else(|| "Project".into());
    let mut tasks: FxMap<u64, Task> = FxMap::default();
    let mut order: Vec<u64> = Vec::new();
    for e in m.by_type("IFCTASK") {
        let a = e.args().unwrap_or_default();
        let (code_at, milestone_at) = if ifc2x3 { (5, 8) } else { (5, 9) };
        let mut t = Task { ifc: e.id(), code: text_at(&a, code_at).unwrap_or_default(), name: text_at(&a, 2).unwrap_or_default(), milestone: a.get(milestone_at).and_then(|v| v.as_bool()).unwrap_or(false), ..Task::default() };
        if !ifc2x3 {
            if let Some(tt) = a.get(11).and_then(|v| v.as_ref()) {
                let ta = args(m, tt);
                let elapsed = ta.get(3).and_then(|v| v.as_enum()) == Some("ELAPSEDTIME");
                t.hours = ta.get(4).and_then(|v| v.as_str()).and_then(|s| duration_hours(&s, elapsed)).filter(|h| *h >= 0.0);
                t.elapsed = elapsed;
                t.start = ifc_date(m, ta.get(5));
                t.finish = ifc_date(m, ta.get(6));
                t.actual_start = ifc_date(m, ta.get(16));
                t.actual_finish = ifc_date(m, ta.get(17));
                t.complete = ta.get(19).and_then(|v| v.as_f64()).map(completion_percent).unwrap_or(0.0);
            }
        }
        order.push(e.id());
        tasks.insert(e.id(), t);
    }
    if ifc2x3 {
        // IfcRelAssignsTasks: RelatedObjects (4), TimeForTask (7) -> IfcScheduleTimeControl
        for e in m.by_type("IFCRELASSIGNSTASKS") {
            let a = e.args().unwrap_or_default();
            let Some(tc) = a.get(7).and_then(|v| v.as_ref()) else { continue };
            let ta = args(m, tc);
            for id in a.get(4).map(|v| v.as_refs()).unwrap_or_default() {
                if let Some(t) = tasks.get_mut(&id) {
                    t.actual_start = ifc_date(m, ta.get(5));
                    t.start = ifc_date(m, ta.get(8));
                    t.actual_finish = ifc_date(m, ta.get(9));
                    t.finish = ifc_date(m, ta.get(12));
                    // ScheduleDuration in seconds, read as work time (IFC2X3 does not say which)
                    t.hours = ta.get(13).and_then(|v| v.as_f64()).map(|s| s / 3600.0).filter(|h| h.is_finite() && (0.0..=MAX_HOURS).contains(h));
                    t.complete = ta.get(22).and_then(|v| v.as_f64()).map(completion_percent).unwrap_or(0.0);
                }
            }
        }
    }
    // nesting: IfcRelNests (RelatingObject 4, RelatedObjects 5), in list order
    let mut parent: FxMap<u64, u64> = FxMap::default();
    for e in m.by_type("IFCRELNESTS") {
        let a = e.args().unwrap_or_default();
        let Some(p) = a.get(4).and_then(|v| v.as_ref()).filter(|p| tasks.contains_key(p)) else { continue };
        for c in a.get(5).map(|v| v.as_refs()).unwrap_or_default() {
            if c != p && tasks.contains_key(&c) && !parent.contains_key(&c) && !is_ancestor(&parent, c, p) {
                parent.insert(c, p);
                tasks.get_mut(&p).expect("checked").children.push(c);
            }
        }
    }
    // schedules: IfcRelAssignsToControl (RelatedObjects 4, RelatingControl 6)
    let mut schedules: Vec<(String, Vec<u64>)> = Vec::new();
    let mut under: FxMap<u64, ()> = FxMap::default();
    let mut by_control: FxMap<u64, usize> = FxMap::default();
    // (IFC2X3 assigns tasks with the subtype IfcRelAssignsTasks, same attributes)
    let mut assigned = related_pairs(m, "IFCRELASSIGNSTOCONTROL", 6, 4);
    assigned.extend(related_pairs(m, "IFCRELASSIGNSTASKS", 6, 4));
    for (child, control) in assigned {
        if !matches!(m.type_of(control), Some("IFCWORKSCHEDULE") | Some("IFCWORKPLAN")) || !tasks.contains_key(&child) || parent.contains_key(&child) || under.contains_key(&child) {
            continue;
        }
        let i = *by_control.entry(control).or_insert_with(|| {
            let a = args(m, control);
            schedules.push((text_at(&a, 2).or_else(|| text_at(&a, 5)).unwrap_or_else(|| format!("Schedule #{control}")), Vec::new()));
            schedules.len() - 1
        });
        schedules[i].1.push(child);
        under.insert(child, ());
    }
    let loose: Vec<u64> = order.iter().copied().filter(|id| !parent.contains_key(id) && !under.contains_key(id)).collect();
    // sequences: IfcRelSequence RelatingProcess (4) -> RelatedProcess (5), TimeLag (6), SequenceType (7)
    let mut sequences = Vec::new();
    for e in m.by_type("IFCRELSEQUENCE") {
        let a = e.args().unwrap_or_default();
        let (Some(pred), Some(succ)) = (a.get(4).and_then(|v| v.as_ref()), a.get(5).and_then(|v| v.as_ref())) else { continue };
        let kind = match a.get(7).and_then(|v| v.as_enum()) {
            Some("START_START") => "PR_SS",
            Some("FINISH_FINISH") => "PR_FF",
            Some("START_FINISH") => "PR_SF",
            _ => "PR_FS",
        };
        let lag = match a.get(6) {
            Some(v) if ifc2x3 => Lag::Hours(v.as_f64().map(|s| s / 3600.0).filter(|h| h.is_finite() && h.abs() <= MAX_HOURS).unwrap_or(0.0)),
            Some(v) => v
                .as_ref()
                .map(|lag| {
                    let la = args(m, lag);
                    let elapsed = la.get(4).and_then(|v| v.as_enum()) == Some("ELAPSEDTIME");
                    let value = la.get(3);
                    // LagValue: IfcDuration (text) or IfcRatioMeasure (a number)
                    if let Some(r) = value.filter(|v| v.as_str().is_none()).and_then(|v| v.as_f64()) {
                        return Lag::Ratio(if r.is_finite() && r.abs() <= 1000.0 { r } else { 0.0 });
                    }
                    // an elapsed lag on the 40-hour week: its share of a 168-hour week
                    Lag::Hours(value.and_then(|v| v.as_str()).and_then(|s| duration_hours(&s, elapsed)).map(|h| if elapsed { h * WEEK_HOURS / 168.0 } else { h }).unwrap_or(0.0))
                })
                .unwrap_or(Lag::Hours(0.0)),
            None => Lag::Hours(0.0),
        };
        sequences.push(Sequence { pred, succ, kind, lag });
    }
    Schedule { project, schedules, tasks, loose, sequences }
}

/// For each `(predecessor, successor)` link, whether it closes a loop: a
/// depth-first walk along the links, where a link back to a task still on the
/// path closes one. Every link is followed once (iterative, no recursion).
fn links_closing_a_loop(links: &[(u64, u64)]) -> Vec<bool> {
    let mut successors: FxMap<u64, Vec<(usize, u64)>> = FxMap::default();
    for (i, &(pred, succ)) in links.iter().enumerate() {
        successors.entry(pred).or_default().push((i, succ));
    }
    let mut closing = vec![false; links.len()];
    // tasks met so far, and whether they are still on the path
    let mut on_path: FxMap<u64, bool> = FxMap::default();
    for &(first, _) in links {
        if on_path.contains_key(&first) {
            continue;
        }
        on_path.insert(first, true);
        // the path: each task, and how many of its links were followed
        let mut path = vec![(first, 0)];
        while let Some((task, followed)) = path.last_mut() {
            let Some(&(i, succ)) = successors.get(task).and_then(|links| links.get(*followed)) else {
                on_path.insert(*task, false);
                path.pop();
                continue;
            };
            *followed += 1;
            match on_path.get(&succ) {
                Some(true) => closing[i] = true,
                Some(false) => {}
                None => {
                    on_path.insert(succ, true);
                    path.push((succ, 0));
                }
            }
        }
    }
    closing
}

/// The first `n` from 2 on for which `name(n)` is not used yet. `last` keeps the
/// `n` given to each repeated `base`, so that many repeats do not start over at 2.
fn free_suffix(used: &FxMap<String, ()>, last: &mut FxMap<String, usize>, base: &str, name: impl Fn(usize) -> String) -> usize {
    let mut n = last.get(base).map_or(2, |n| n + 1);
    while used.contains_key(&name(n)) {
        n += 1;
    }
    last.insert(base.to_string(), n);
    n
}

/// IFC completion (a ratio, 0 to 1) as a percentage; values above 1 are taken as percentages.
fn completion_percent(r: f64) -> f64 {
    if r <= 1.0 {
        (r * 100.0).clamp(0.0, 100.0)
    } else {
        r.min(100.0)
    }
}

fn is_ancestor(parent: &FxMap<u64, u64>, a: u64, mut b: u64) -> bool {
    for _ in 0..10_000 {
        if b == a {
            return true;
        }
        match parent.get(&b) {
            Some(&p) => b = p,
            None => return false,
        }
    }
    true
}

/// XER text: tabs and line breaks become spaces.
fn single_line(s: &str) -> String {
    s.chars().map(|c| if matches!(c, '\t' | '\n' | '\r') { ' ' } else { c }).collect()
}

/// Hours as XER writes them (no trailing `.0`).
fn format_hours(h: f64) -> String {
    let r = (h * 1000.0).round() / 1000.0;
    if r.fract() == 0.0 {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

/// An XER table: name, fields, then records added as (field, value) pairs.
struct XerTable {
    name: &'static str,
    fields: Vec<&'static str>,
    rows: Vec<Vec<String>>,
}

impl XerTable {
    fn new(name: &'static str, fields: &[&'static str]) -> XerTable {
        XerTable { name, fields: fields.to_vec(), rows: Vec::new() }
    }

    /// A record: the named fields set, the others empty.
    fn add(&mut self, values: &[(&str, String)]) {
        let mut r = vec![String::new(); self.fields.len()];
        for (k, v) in values {
            let i = self.fields.iter().position(|f| f == k).unwrap_or_else(|| panic!("{} has no field {k}", self.name));
            r[i] = single_line(v);
        }
        self.rows.push(r);
    }

    fn write(&self, out: &mut impl Write) -> std::io::Result<()> {
        writeln!(out, "%T\t{}", self.name)?;
        writeln!(out, "%F\t{}", self.fields.join("\t"))?;
        for r in &self.rows {
            writeln!(out, "%R\t{}", r.join("\t"))?;
        }
        Ok(())
    }
}

const PROJECT_FIELDS: &[&str] = &[
    "proj_id", "fy_start_month_num", "rsrc_self_add_flag", "allow_complete_flag", "rsrc_multi_assign_flag", "checkout_flag", "project_flag", "step_complete_flag", "cost_qty_recalc_flag", "batch_sum_flag", "name_sep_char",
    "def_complete_pct_type", "proj_short_name", "acct_id", "orig_proj_id", "source_proj_id", "base_type_id", "clndr_id", "sum_base_proj_id", "task_code_base", "task_code_step", "priority_num", "wbs_max_sum_level",
    "strgy_priority_num", "last_checksum", "critical_drtn_hr_cnt", "def_cost_per_qty", "last_recalc_date", "plan_start_date", "plan_end_date", "scd_end_date", "add_date", "last_tasksum_date", "fcst_start_date",
    "def_duration_type", "task_code_prefix", "guid", "def_qty_type", "add_by_name", "web_local_root_path", "proj_url", "def_rate_type", "add_act_remain_flag", "act_this_per_link_flag", "def_task_type",
    "act_pct_link_flag", "critical_path_type", "task_code_prefix_flag", "def_rollup_dates_flag", "use_project_baseline_flag", "rem_target_link_flag", "reset_planned_flag", "allow_neg_act_flag", "sum_assign_level",
    "last_fin_dates_id", "fintmpl_id", "last_baseline_update_date", "cr_external_key", "apply_actuals_date", "location_id", "last_schedule_date", "loaded_scope_level", "export_flag", "new_fin_dates_id",
    "baselines_to_export", "baseline_names_to_export", "next_data_date", "close_period_flag", "sum_refresh_date", "trsrcsum_loaded",
];
const CALENDAR_FIELDS: &[&str] = &["clndr_id", "default_flag", "clndr_name", "proj_id", "base_clndr_id", "last_chng_date", "clndr_type", "day_hr_cnt", "week_hr_cnt", "month_hr_cnt", "year_hr_cnt", "rsrc_private", "clndr_data"];
const WBS_FIELDS: &[&str] = &[
    "wbs_id", "proj_id", "obs_id", "seq_num", "est_wt", "proj_node_flag", "sum_data_flag", "status_code", "wbs_short_name", "wbs_name", "phase_id", "parent_wbs_id", "ev_user_pct", "ev_etc_user_value", "orig_cost",
    "indep_remain_total_cost", "ann_dscnt_rate_pct", "dscnt_period_type", "indep_remain_work_qty", "anticip_start_date", "anticip_end_date", "ev_compute_type", "ev_etc_compute_type", "guid", "tmpl_guid", "plan_open_state",
];
const TASK_FIELDS: &[&str] = &[
    "task_id", "proj_id", "wbs_id", "clndr_id", "phys_complete_pct", "rev_fdbk_flag", "est_wt", "lock_plan_flag", "auto_compute_act_flag", "complete_pct_type", "task_type", "duration_type", "status_code", "task_code",
    "task_name", "rsrc_id", "total_float_hr_cnt", "free_float_hr_cnt", "remain_drtn_hr_cnt", "act_work_qty", "remain_work_qty", "target_work_qty", "target_drtn_hr_cnt", "target_equip_qty", "act_equip_qty",
    "remain_equip_qty", "cstr_date", "act_start_date", "act_end_date", "late_start_date", "late_end_date", "expect_end_date", "early_start_date", "early_end_date", "restart_date", "reend_date", "target_start_date",
    "target_end_date", "rem_late_start_date", "rem_late_end_date", "cstr_type", "priority_type", "suspend_date", "resume_date", "float_path", "float_path_order", "guid", "tmpl_guid", "cstr_date2", "cstr_type2",
    "driving_path_flag", "act_this_per_work_qty", "act_this_per_equip_qty", "external_early_start_date", "external_late_end_date", "create_date", "update_date", "create_user", "update_user", "location_id",
];
const PRED_FIELDS: &[&str] = &["task_pred_id", "task_id", "pred_task_id", "proj_id", "pred_proj_id", "pred_type", "lag_hr_cnt", "comments", "float_path", "aref", "arls"];

/// The working week of the calendar: Monday to Friday, 08:00-12:00 and 13:00-17:00.
const CALENDAR_DATA: &str = "(0||CalendarData()( (0||DaysOfWeek()( (0||1()()) (0||2()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||3()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||4()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||5()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||6()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||7()()))) (0||VIEW(ShowTotal|Y)()) (0||Exceptions()())))";

/// The XER tables being built.
struct Builder {
    wbs: XerTable,
    task: XerTable,
    pred: XerTable,
    next_wbs: u64,
    next_task: u64,
    seq: u64,
    /// IFC task → XER task id.
    ids: FxMap<u64, u64>,
    start: Option<DateTime>,
    finish: Option<DateTime>,
    default_start: DateTime,
    codes: u64,
    /// Activity codes written, and how many were renamed to keep them unique.
    used_codes: FxMap<String, ()>,
    renamed: usize,
    /// WBS short names written (P6 needs them unique), lower case.
    used_wbs: FxMap<String, ()>,
    /// The last suffix given to a repeated activity code and WBS short name.
    last_code_suffix: FxMap<String, usize>,
    last_wbs_suffix: FxMap<String, usize>,
    /// XER task → its duration in work hours (for ratio lags).
    hours_of: FxMap<u64, f64>,
}

impl Builder {
    fn add_wbs_node(&mut self, parent: Option<u64>, code: &str, name: &str, root: bool) -> u64 {
        let id = self.next_wbs;
        self.next_wbs += 1;
        self.seq += 1;
        // at most 20 characters, unique: a repeat becomes `Name-2`, `Name-3`, ...
        let mut code: String = code.chars().take(20).collect();
        if self.used_wbs.contains_key(&code.to_lowercase()) {
            let with = |n: usize| {
                let suffix = format!("-{n}");
                let base: String = code.chars().take(20 - suffix.len()).collect();
                format!("{}{suffix}", base.trim_end())
            };
            let n = free_suffix(&self.used_wbs, &mut self.last_wbs_suffix, &code.to_lowercase(), |n| with(n).to_lowercase());
            code = with(n);
        }
        self.used_wbs.insert(code.to_lowercase(), ());
        self.wbs.add(&[
            ("wbs_id", id.to_string()),
            ("proj_id", PROJECT_ID.to_string()),
            ("obs_id", String::new()),
            ("seq_num", self.seq.to_string()),
            ("est_wt", "1".into()),
            ("proj_node_flag", if root { "Y" } else { "N" }.into()),
            ("sum_data_flag", "Y".into()),
            ("status_code", "WS_Open".into()),
            ("wbs_short_name", code),
            ("wbs_name", name.chars().take(100).collect()),
            ("parent_wbs_id", parent.map(|p| p.to_string()).unwrap_or_default()),
            ("ev_user_pct", "6".into()),
            ("ev_etc_user_value", "0.88".into()),
            ("orig_cost", "0".into()),
            ("indep_remain_total_cost", "0".into()),
            ("indep_remain_work_qty", "0".into()),
            ("ev_compute_type", "EC_Cmp_pct".into()),
            ("ev_etc_compute_type", "EE_Rem_hr".into()),
        ]);
        id
    }

    fn add_activity(&mut self, wbs: u64, t: &Task) {
        let id = self.next_task;
        self.next_task += 1;
        if t.ifc != 0 {
            self.ids.insert(t.ifc, id);
        }
        self.codes += 10;
        let mut code: String = if t.code.is_empty() { format!("A{}", 1000 + self.codes) } else { t.code.chars().take(40).collect() };
        // P6 needs unique activity codes
        if self.used_codes.contains_key(&code) {
            let base: String = code.chars().take(34).collect();
            let n = free_suffix(&self.used_codes, &mut self.last_code_suffix, &base, |n| format!("{base}-{n}"));
            code = format!("{base}-{n}");
            self.renamed += 1;
        }
        self.used_codes.insert(code.clone(), ());
        let start = t.start.or(t.actual_start).unwrap_or(self.default_start).to_work_time();
        // a milestone is a moment: its finish stays as given
        let finish = if t.milestone { t.finish } else { t.finish.map(DateTime::end_of_work_day) };
        let planned = finish.filter(|f| *f > start);
        let (mut hours, finish) = match (t.hours, planned) {
            (Some(h), _) if t.elapsed => {
                let f = planned.unwrap_or_else(|| start.plus_elapsed_hours(h));
                (start.work_hours_to(f), f)
            }
            (Some(h), Some(f)) => (h, f),
            (Some(h), None) => (h, start.plus_work_hours(h)),
            (None, Some(f)) => (start.work_hours_to(f), f),
            (None, None) => {
                let h = if t.milestone { 0.0 } else { DAY_HOURS };
                (h, start.plus_work_hours(h))
            }
        };
        if t.milestone {
            hours = 0.0;
        }
        self.hours_of.insert(id, hours);
        self.start = Some(self.start.map_or(start, |s| s.min(start)));
        self.finish = Some(self.finish.map_or(finish, |f| f.max(finish)));
        let done = t.complete >= 100.0 || t.actual_finish.is_some();
        let status = if done {
            "TK_Complete"
        } else if t.actual_start.is_some() || t.complete > 0.0 {
            "TK_Active"
        } else {
            "TK_NotStart"
        };
        let remain = if done { 0.0 } else { hours * (1.0 - t.complete / 100.0) };
        let d = |x: Option<DateTime>| x.map(|x| x.xer()).unwrap_or_default();
        let (rs, re) = if done { (String::new(), String::new()) } else { (start.xer(), finish.xer()) };
        self.task.add(&[
            ("task_id", id.to_string()),
            ("proj_id", PROJECT_ID.to_string()),
            ("wbs_id", wbs.to_string()),
            ("clndr_id", CALENDAR_ID.to_string()),
            ("phys_complete_pct", format_hours(t.complete)),
            ("rev_fdbk_flag", "N".into()),
            ("est_wt", "1".into()),
            ("lock_plan_flag", "N".into()),
            ("auto_compute_act_flag", "N".into()),
            ("complete_pct_type", "CP_Drtn".into()),
            ("task_type", if t.milestone { "TT_Mile" } else { "TT_Task" }.into()),
            ("duration_type", "DT_FixedDUR2".into()),
            ("status_code", status.into()),
            ("task_code", code),
            ("task_name", t.name.chars().take(120).collect()),
            ("total_float_hr_cnt", "0".into()),
            ("free_float_hr_cnt", "0".into()),
            ("remain_drtn_hr_cnt", format_hours(remain)),
            ("act_work_qty", "0".into()),
            ("remain_work_qty", "0".into()),
            ("target_work_qty", "0".into()),
            ("target_drtn_hr_cnt", format_hours(hours)),
            ("target_equip_qty", "0".into()),
            ("act_equip_qty", "0".into()),
            ("remain_equip_qty", "0".into()),
            ("act_start_date", d(t.actual_start.or(if done { Some(start) } else { None }))),
            ("act_end_date", d(t.actual_finish.map(|f| if t.milestone { f } else { f.end_of_work_day() }).or(if done { Some(finish) } else { None }))),
            ("late_start_date", start.xer()),
            ("late_end_date", finish.xer()),
            ("early_start_date", start.xer()),
            ("early_end_date", finish.xer()),
            ("restart_date", rs.clone()),
            ("reend_date", re.clone()),
            ("target_start_date", start.xer()),
            ("target_end_date", finish.xer()),
            ("rem_late_start_date", rs),
            ("rem_late_end_date", re),
            ("priority_type", "PT_Normal".into()),
            ("driving_path_flag", "N".into()),
            ("act_this_per_work_qty", "0".into()),
            ("act_this_per_equip_qty", "0".into()),
        ]);
    }
}

/// Write the WBS node of task `id` and everything below it (summary tasks are
/// WBS nodes, the others activities).
fn add_task_tree(b: &mut Builder, s: &Schedule, id: u64, wbs: u64, depth: usize) {
    let Some(t) = s.tasks.get(&id) else { return };
    if t.children.is_empty() || depth > 200 {
        b.add_activity(wbs, t);
        return;
    }
    let code = if t.code.is_empty() { format!("T{id}") } else { t.code.clone() };
    let node = b.add_wbs_node(Some(wbs), &code, if t.name.is_empty() { &code } else { &t.name }, false);
    for &c in &t.children {
        add_task_tree(b, s, c, node, depth + 1);
    }
}

pub(crate) fn write(m: &Model, o: &Options, out: &mut Output, report: &mut Report) -> Result<()> {
    let now = DateTime::now();
    let today = DateTime { days: now.days, minutes: 8 * 60 };
    let mut b = Builder {
        wbs: XerTable::new("PROJWBS", WBS_FIELDS),
        task: XerTable::new("TASK", TASK_FIELDS),
        pred: XerTable::new("TASKPRED", PRED_FIELDS),
        next_wbs: 1,
        next_task: 1,
        seq: 0,
        ids: FxMap::default(),
        start: None,
        finish: None,
        default_start: today,
        codes: 0,
        used_codes: FxMap::default(),
        used_wbs: FxMap::default(),
        last_code_suffix: FxMap::default(),
        last_wbs_suffix: FxMap::default(),
        hours_of: FxMap::default(),
        renamed: 0,
    };
    let project;
    match o.activities {
        Activities::Tasks => {
            let s = read_schedule(m);
            if s.tasks.is_empty() {
                return Err(Error::model("the model has no work schedule (no IfcTask): XER needs activities. Set activities to \"elements\" for one activity per element, grouped by building and storey"));
            }
            // the earliest planned start is where undated activities start
            if let Some(first) = s.tasks.values().filter_map(|t| t.start.or(t.actual_start)).min() {
                b.default_start = first;
            }
            project = s.project.clone();
            let root = b.add_wbs_node(None, &short_name(&project), &project, true);
            for (name, tops) in &s.schedules {
                let node = b.add_wbs_node(Some(root), &short_name(name), name, false);
                for &t in tops {
                    add_task_tree(&mut b, &s, t, node, 0);
                }
            }
            for &t in &s.loose {
                add_task_tree(&mut b, &s, t, root, 0);
            }
            let (mut skipped, mut bad) = (0, 0);
            // P6 rejects self links, repeats and loops
            let mut seen: FxMap<(u64, u64), ()> = FxMap::default();
            let mut links: Vec<(usize, &Sequence)> = Vec::new();
            let mut link_tasks: Vec<(u64, u64)> = Vec::new();
            for (k, q) in s.sequences.iter().enumerate() {
                let (Some(&pt), Some(&st)) = (b.ids.get(&q.pred), b.ids.get(&q.succ)) else {
                    skipped += 1;
                    continue;
                };
                if pt == st || seen.insert((pt, st), ()).is_some() {
                    bad += 1;
                    continue;
                }
                links.push((k, q));
                link_tasks.push((pt, st));
            }
            let closing = links_closing_a_loop(&link_tasks);
            for (i, &(k, q)) in links.iter().enumerate() {
                if closing[i] {
                    bad += 1;
                    continue;
                }
                let (pt, st) = link_tasks[i];
                let lag = match q.lag {
                    Lag::Hours(h) => h,
                    Lag::Ratio(r) => r * b.hours_of.get(&pt).copied().unwrap_or(0.0),
                };
                b.pred.add(&[
                    ("task_pred_id", (k + 1).to_string()),
                    ("task_id", st.to_string()),
                    ("pred_task_id", pt.to_string()),
                    ("proj_id", PROJECT_ID.to_string()),
                    ("pred_proj_id", PROJECT_ID.to_string()),
                    ("pred_type", q.kind.into()),
                    ("lag_hr_cnt", format_hours(lag)),
                ]);
            }
            if skipped > 0 {
                report.warnings.push(format!("{skipped} task relationships were left out: P6 links activities, not WBS nodes (summary tasks), and both tasks must be in the model"));
            }
            if bad > 0 {
                report.warnings.push(format!("{bad} task relationships were left out: a task linked to itself, a second link between the same two tasks, or a link that closes a loop"));
            }
        }
        Activities::Elements => {
            project = m.by_type("IFCPROJECT").next().and_then(|p| text_at(&args(m, p.id()), 2)).unwrap_or_else(|| "Project".into());
            let root = b.add_wbs_node(None, &short_name(&project), &project, true);
            let q = Query {
                types: o.types.clone(),
                filters: o.filters.iter().map(|f| ifcnext::query::Filter::parse(f).map_err(|e| Error::option(format!("bad filter {f:?}: {e}")))).collect::<Result<_>>()?,
                select: Some(vec!["guid".into(), "type".into(), "name".into(), "storey".into(), "type_name".into()]),
                limit: None,
            };
            let elements = element_types(m);
            let building_of = buildings_of_objects(m);
            let mut list: Vec<(Option<u64>, String, Task)> = Vec::new();
            q.run(m, |r: &Record| {
                let ty = r.get("type").map(|v| v.to_text()).unwrap_or_default();
                if !o.types.is_empty() || elements.contains(&ty) {
                    let storey = r.get("storey").map(|v| v.to_text()).filter(|s| !s.is_empty()).unwrap_or_else(|| "No storey".into());
                    let name = r.get("name").map(|v| v.to_text()).filter(|s| !s.is_empty()).or_else(|| r.get("type_name").map(|v| v.to_text())).unwrap_or_default();
                    let label = format!("{} {}", pretty_type(&ty), name).trim().to_string();
                    list.push((building_of.get(&r.id).copied(), storey, Task { code: r.get("guid").map(|v| v.to_text()).unwrap_or_default(), name: label, ..Task::default() }));
                }
                true
            })?;
            if list.is_empty() {
                return Err(Error::model("no element matched: XER needs at least one activity"));
            }
            // a level for the buildings only when the elements are in several
            let mut buildings: Vec<u64> = list.iter().filter_map(|x| x.0).collect();
            buildings.sort_unstable();
            buildings.dedup();
            let several = buildings.len() > 1;
            let mut building_nodes: FxMap<u64, u64> = FxMap::default();
            // by building node (or the root) and storey name
            let mut storey_nodes: FxMap<(u64, &str), u64> = FxMap::default();
            for (building, storey, t) in &list {
                let parent = match building {
                    Some(id) if several => *building_nodes.entry(*id).or_insert_with(|| {
                        let name = text_at(&args(m, *id), 2).unwrap_or_else(|| format!("Building #{id}"));
                        b.add_wbs_node(Some(root), &short_name(&name), &name, false)
                    }),
                    _ => root,
                };
                let node = *storey_nodes.entry((parent, storey.as_str())).or_insert_with(|| b.add_wbs_node(Some(parent), &short_name(storey), storey, false));
                b.add_activity(node, t);
            }
        }
    }
    if b.renamed > 0 {
        report.warnings.push(format!("{} activities had a code already used and were given a suffix (-2, -3, ...): P6 needs unique activity codes", b.renamed));
    }

    let start = b.start.unwrap_or(b.default_start);
    let finish = b.finish.unwrap_or(start);
    let mut proj = XerTable::new("PROJECT", PROJECT_FIELDS);
    proj.add(&[
        ("proj_id", PROJECT_ID.to_string()),
        ("fy_start_month_num", "1".into()),
        ("rsrc_self_add_flag", "Y".into()),
        ("allow_complete_flag", "Y".into()),
        ("rsrc_multi_assign_flag", "Y".into()),
        ("checkout_flag", "N".into()),
        ("project_flag", "Y".into()),
        ("step_complete_flag", "N".into()),
        ("cost_qty_recalc_flag", "N".into()),
        ("batch_sum_flag", "Y".into()),
        ("name_sep_char", ".".into()),
        ("def_complete_pct_type", "CP_Drtn".into()),
        ("proj_short_name", short_name(&project)),
        ("clndr_id", CALENDAR_ID.to_string()),
        ("task_code_base", "1000".into()),
        ("task_code_step", "10".into()),
        ("priority_num", "10".into()),
        ("wbs_max_sum_level", "0".into()),
        ("strgy_priority_num", "100".into()),
        ("critical_drtn_hr_cnt", "0".into()),
        ("def_cost_per_qty", "0".into()),
        ("plan_start_date", start.xer()),
        ("plan_end_date", finish.xer()),
        ("scd_end_date", finish.xer()),
        ("add_date", now.xer()),
        ("def_duration_type", "DT_FixedDUR2".into()),
        ("task_code_prefix", "A".into()),
        ("def_qty_type", "QT_Hour".into()),
        ("add_by_name", "ifcnext".into()),
        ("def_rate_type", "COST_PER_QTY".into()),
        ("add_act_remain_flag", "N".into()),
        ("act_this_per_link_flag", "Y".into()),
        ("def_task_type", "TT_Task".into()),
        ("act_pct_link_flag", "N".into()),
        ("critical_path_type", "CT_TotFloat".into()),
        ("task_code_prefix_flag", "Y".into()),
        ("def_rollup_dates_flag", "Y".into()),
        ("use_project_baseline_flag", "Y".into()),
        ("rem_target_link_flag", "Y".into()),
        ("reset_planned_flag", "N".into()),
        ("allow_neg_act_flag", "N".into()),
        ("sum_assign_level", "SL_Taskrsrc".into()),
        ("last_recalc_date", start.xer()),
        ("loaded_scope_level", "7".into()),
        ("export_flag", "Y".into()),
        ("next_data_date", start.xer()),
    ]);
    let mut cal = XerTable::new("CALENDAR", CALENDAR_FIELDS);
    cal.add(&[
        ("clndr_id", CALENDAR_ID.to_string()),
        ("default_flag", "Y".into()),
        ("clndr_name", "Standard 5 Day Workweek".into()),
        ("last_chng_date", now.xer()),
        ("clndr_type", "CA_Base".into()),
        ("day_hr_cnt", format_hours(DAY_HOURS)),
        ("week_hr_cnt", format_hours(WEEK_HOURS)),
        ("month_hr_cnt", format_hours(MONTH_HOURS)),
        ("year_hr_cnt", format_hours(YEAR_HOURS)),
        ("rsrc_private", "N".into()),
        ("clndr_data", CALENDAR_DATA.into()),
    ]);

    let main = out.main().to_path_buf();
    let mut sink = out.create(&main)?;
    let (y, mo, d) = civil_from_days(now.days);
    writeln!(sink, "ERMHDR\t{XER_VERSION}\t{y:04}-{mo:02}-{d:02}\tProject\tifcnext\tifcnext\tdbxDatabaseNoName\tProject Management\tUSD")?;
    for t in [&cal, &proj, &b.wbs, &b.task, &b.pred] {
        t.write(&mut sink)?;
        report.tables.push(TableReport { name: t.name.to_string(), rows: t.rows.len() as u64, columns: t.fields.len() });
    }
    writeln!(sink, "%E")?;
    out.finish(sink)
}

/// A WBS or project short name: at most 20 characters, no spaces at the ends.
fn short_name(s: &str) -> String {
    let t: String = s.trim().chars().take(20).collect();
    if t.is_empty() {
        "WBS".into()
    } else {
        t.trim_end().to_string()
    }
}

/// An activity label for a class: without the `IFC` prefix, capitalised
/// (`IFCWALL` → `Wall`; the file has no word breaks: `IFCCURTAINWALL` → `Curtainwall`).
fn pretty_type(upper: &str) -> String {
    let s = upper.strip_prefix("IFC").unwrap_or(upper).to_ascii_lowercase();
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
        None => String::new(),
    }
}

/// The building each object of the spatial tree is in.
fn buildings_of_objects(m: &Model) -> FxMap<u64, u64> {
    let mut found = FxMap::default();
    let tree = m.tree();
    let mut stack: Vec<(&ifcnext::meta::Node, Option<u64>)> = tree.iter().map(|root| (root, None)).collect();
    while let Some((node, outer)) = stack.pop() {
        let building = if node.ty == "IFCBUILDING" { Some(node.id) } else { outer };
        if let Some(building) = building {
            found.insert(node.id, building);
        }
        stack.extend(node.children.iter().map(|child| (child, building)));
    }
    found
}

/// Entity types that are physical elements: products with a placement that
/// are not spatial structure, openings, annotations, grids or ports.
fn element_types(m: &Model) -> Vec<String> {
    let skip = |t: &str| {
        matches!(
            t,
            "IFCPROJECT" | "IFCSITE" | "IFCBUILDING" | "IFCBUILDINGSTOREY" | "IFCSPACE" | "IFCOPENINGELEMENT" | "IFCOPENINGSTANDARDCASE" | "IFCANNOTATION" | "IFCGRID" | "IFCDISTRIBUTIONPORT" | "IFCVIRTUALELEMENT" | "IFCSPATIALZONE" | "IFCEXTERNALSPATIALELEMENT" | "IFCFACILITY" | "IFCFACILITYPART" | "IFCBRIDGE" | "IFCROAD" | "IFCRAILWAY" | "IFCTUNNEL" | "IFCMARINEFACILITY"
        ) || t.ends_with("PART") && (t.starts_with("IFCBRIDGE") || t.starts_with("IFCROAD") || t.starts_with("IFCRAILWAY") || t.starts_with("IFCTUNNEL") || t.starts_with("IFCMARINE"))
    };
    let k = ifcnext::geom::Kernel::new(m, ifcnext::geom::Settings::default());
    let mut types: Vec<String> = k.products().into_iter().filter_map(|id| m.type_of(id).map(str::to_string)).filter(|t| !skip(t)).collect();
    types.sort();
    types.dedup();
    types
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
    fn loops_are_cut_once() {
        // 1 -> 2 -> 3 -> 1 closes a loop, 1 -> 3 and 4 -> 1 do not
        assert_eq!(links_closing_a_loop(&[(1, 2), (2, 3), (3, 1), (1, 3), (4, 1)]), [false, false, true, false, false]);
        // two loops through one task
        assert_eq!(links_closing_a_loop(&[(1, 2), (2, 1), (1, 3), (3, 1)]), [false, true, false, true]);
        assert!(links_closing_a_loop(&[]).is_empty());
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
