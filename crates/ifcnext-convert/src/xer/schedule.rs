//! The work schedule of a model: its tasks, their nesting, times and sequences.

use super::datetime::{DateTime, Duration};
use ifcnext::{FxMap, FxSet, Model, Value};

/// Positions of the attributes read here, by entity.
pub(super) mod attribute {
    /// `IfcRoot`: every entity with a GlobalId.
    pub mod root {
        pub const NAME: usize = 2;
    }
    pub mod control {
        pub const IDENTIFICATION: usize = 5;
    }
    /// `IfcWorkCalendar` (IFC4, IFC4X3).
    pub mod work_calendar {
        pub const WORKING_TIMES: usize = 6;
        pub const EXCEPTION_TIMES: usize = 7;
    }
    pub mod work_time {
        pub const RECURRENCE_PATTERN: usize = 3;
        pub const START: usize = 4;
        pub const FINISH: usize = 5;
    }
    pub mod recurrence_pattern {
        pub const TYPE: usize = 0;
        pub const DAYS: usize = 1;
        pub const WEEKDAYS: usize = 2;
        pub const MONTHS: usize = 3;
        pub const POSITION: usize = 4;
        pub const INTERVAL: usize = 5;
        pub const OCCURRENCES: usize = 6;
        pub const TIME_PERIODS: usize = 7;
    }
    pub mod time_period {
        pub const START: usize = 0;
        pub const END: usize = 1;
    }
    pub mod task {
        pub const IDENTIFICATION: usize = 5;
        pub const IS_MILESTONE_IFC2X3: usize = 8;
        pub const IS_MILESTONE: usize = 9;
        pub const TASK_TIME: usize = 11;
    }
    pub mod task_time {
        pub const DURATION_TYPE: usize = 3;
        pub const SCHEDULE_DURATION: usize = 4;
        pub const SCHEDULE_START: usize = 5;
        pub const SCHEDULE_FINISH: usize = 6;
        pub const ACTUAL_START: usize = 16;
        pub const ACTUAL_FINISH: usize = 17;
        pub const COMPLETION: usize = 19;
    }
    /// `IfcScheduleTimeControl` (IFC2X3).
    pub mod time_control {
        pub const ACTUAL_START: usize = 5;
        pub const SCHEDULE_START: usize = 8;
        pub const ACTUAL_FINISH: usize = 9;
        pub const SCHEDULE_FINISH: usize = 12;
        pub const SCHEDULE_DURATION: usize = 13;
        pub const COMPLETION: usize = 22;
    }
    /// `IfcRelAssignsToControl` and its IFC2X3 subtype `IfcRelAssignsTasks`.
    pub mod rel_assigns {
        pub const RELATED_OBJECTS: usize = 4;
        pub const RELATING_CONTROL: usize = 6;
        pub const TIME_FOR_TASK: usize = 7;
    }
    pub mod rel_nests {
        pub const RELATING_OBJECT: usize = 4;
        pub const RELATED_OBJECTS: usize = 5;
    }
    pub mod rel_sequence {
        pub const RELATING_PROCESS: usize = 4;
        pub const RELATED_PROCESS: usize = 5;
        pub const TIME_LAG: usize = 6;
        pub const SEQUENCE_TYPE: usize = 7;
    }
    pub mod lag_time {
        pub const LAG_VALUE: usize = 3;
        pub const DURATION_TYPE: usize = 4;
    }
    pub mod calendar_date {
        pub const DAY: usize = 0;
        pub const MONTH: usize = 1;
        pub const YEAR: usize = 2;
    }
    pub mod date_and_time {
        pub const DATE: usize = 0;
        pub const TIME: usize = 1;
    }
    pub mod local_time {
        pub const HOUR: usize = 0;
        pub const MINUTE: usize = 1;
    }
}
use attribute::*;

/// An activity or WBS node.
#[derive(Clone, Debug, Default)]
pub(super) struct Task {
    /// The IFC entity (0 for activities made from elements).
    pub ifc: u64,
    pub code: String,
    pub name: String,
    pub milestone: bool,
    pub start: Option<DateTime>,
    pub finish: Option<DateTime>,
    /// Planned duration (of work, or on the wall clock when `elapsed`).
    pub duration: Option<Duration>,
    /// The duration is elapsed time (IfcTaskDurationEnum ELAPSEDTIME).
    pub elapsed: bool,
    pub actual_start: Option<DateTime>,
    pub actual_finish: Option<DateTime>,
    /// 0 to 100.
    pub complete: f64,
    pub children: Vec<u64>,
}

/// A relationship between two IFC tasks.
pub(super) struct Sequence {
    pub predecessor: u64,
    pub successor: u64,
    /// The relationship type as XER writes it (`PR_FS`, ...).
    pub kind: &'static str,
    pub lag: Lag,
}

/// The lag of a relationship.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Lag {
    /// Work time (negative: a lead).
    Work(Duration),
    /// Time on the wall clock.
    Elapsed(Duration),
    /// A share of the predecessor's duration (IfcRatioMeasure: 0.5 = half).
    Ratio(f64),
}

impl Lag {
    const NONE: Lag = Lag::Ratio(0.0);
}

/// A work schedule or work plan with tasks assigned to it.
pub(super) struct WorkSchedule {
    /// The IFC entity.
    pub ifc: u64,
    pub name: String,
    /// Its top-level tasks.
    pub tasks: Vec<u64>,
}

/// The schedule read from the model.
pub(super) struct Schedule {
    /// WBS nodes under the root.
    pub work_schedules: Vec<WorkSchedule>,
    pub tasks: FxMap<u64, Task>,
    /// Tasks under no schedule and no other task.
    pub loose: Vec<u64>,
    pub sequences: Vec<Sequence>,
}

pub(super) fn read_schedule(m: &Model) -> Schedule {
    let ifc2x3 = m.schema().eq_ignore_ascii_case("IFC2X3");
    let mut tasks = read_tasks(m, ifc2x3);
    if ifc2x3 {
        read_time_controls(m, &mut tasks);
    }
    let parents = read_nesting(m, &mut tasks);
    let is_top_level = |id: &u64| tasks.contains_key(id) && !parents.contains_key(id);
    let work_schedules = read_work_schedules(m, is_top_level);
    let scheduled: FxSet<u64> = work_schedules.iter().flat_map(|s| s.tasks.iter().copied()).collect();
    let loose = m.by_type("IFCTASK").map(|e| e.id()).filter(|id| is_top_level(id) && !scheduled.contains(id)).collect();
    let sequences = read_sequences(m, ifc2x3);
    Schedule { work_schedules, tasks, loose, sequences }
}

/// The name of the model's project.
pub(super) fn project_name(m: &Model) -> String {
    m.by_type("IFCPROJECT").next().and_then(|p| entity_name(m, p.id())).unwrap_or_else(|| "Project".into())
}

/// The name of a rooted entity, unless empty.
pub(super) fn entity_name(m: &Model, id: u64) -> Option<String> {
    text_at(&args(m, id), root::NAME)
}

pub(super) fn args(m: &Model, id: u64) -> Vec<Value<'_>> {
    m.args(id).unwrap_or_default()
}

pub(super) fn text_at(a: &[Value], i: usize) -> Option<String> {
    a.get(i).and_then(|v| v.as_str()).map(|s| s.into_owned()).filter(|s| !s.is_empty())
}

pub(super) fn ref_at(a: &[Value], i: usize) -> Option<u64> {
    a.get(i).and_then(|v| v.as_ref())
}

pub(super) fn refs_at(a: &[Value], i: usize) -> Vec<u64> {
    a.get(i).map(|v| v.as_refs()).unwrap_or_default()
}

pub(super) fn int_at(a: &[Value], i: usize) -> Option<i64> {
    a.get(i).and_then(|v| v.as_int())
}

pub(super) fn number_at(a: &[Value], i: usize) -> Option<f64> {
    a.get(i).and_then(|v| v.as_f64())
}

/// Whether the `IfcTaskDurationEnum` at `i` says elapsed time (24 hours a day).
fn is_elapsed_at(a: &[Value], i: usize) -> bool {
    a.get(i).and_then(|v| v.as_enum()) == Some("ELAPSEDTIME")
}

/// An IFC2X3 date (IfcCalendarDate, IfcDateAndTime) or a date-time string.
pub(super) fn date_at(m: &Model, a: &[Value], i: usize) -> Option<DateTime> {
    let v = a.get(i)?;
    if let Some(s) = v.as_str() {
        return DateTime::parse(&s);
    }
    let id = v.as_ref()?;
    match m.type_of(id)? {
        "IFCCALENDARDATE" => read_calendar_date(m, id),
        "IFCDATEANDTIME" => read_date_and_time(m, id),
        _ => None,
    }
}

fn read_calendar_date(m: &Model, id: u64) -> Option<DateTime> {
    let a = args(m, id);
    DateTime::checked(int_at(&a, calendar_date::YEAR)?, int_at(&a, calendar_date::MONTH)?, int_at(&a, calendar_date::DAY)?, 0, 0)
}

fn read_date_and_time(m: &Model, id: u64) -> Option<DateTime> {
    let a = args(m, id);
    // only a calendar date: another IfcDateAndTime here could refer back to this one
    let date = ref_at(&a, date_and_time::DATE)?;
    if m.type_of(date)? != "IFCCALENDARDATE" {
        return None;
    }
    let day = read_calendar_date(m, date)?;
    let time = ref_at(&a, date_and_time::TIME).map(|t| args(m, t)).unwrap_or_default();
    let hour = int_at(&time, local_time::HOUR).unwrap_or(0);
    let minute = int_at(&time, local_time::MINUTE).unwrap_or(0);
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) {
        return None;
    }
    Some(DateTime { days: day.days, minutes: hour * 60 + minute })
}

/// Every `IfcTask`, without its children; in IFC2X3 also without its times.
fn read_tasks(m: &Model, ifc2x3: bool) -> FxMap<u64, Task> {
    let milestone_at = if ifc2x3 { task::IS_MILESTONE_IFC2X3 } else { task::IS_MILESTONE };
    let mut tasks = FxMap::default();
    for e in m.by_type("IFCTASK") {
        let a = e.args().unwrap_or_default();
        let mut t = Task {
            ifc: e.id(),
            code: text_at(&a, task::IDENTIFICATION).unwrap_or_default(),
            name: text_at(&a, root::NAME).unwrap_or_default(),
            milestone: a.get(milestone_at).and_then(|v| v.as_bool()).unwrap_or(false),
            ..Task::default()
        };
        if !ifc2x3 {
            if let Some(time) = ref_at(&a, task::TASK_TIME) {
                read_task_time(m, time, &mut t);
            }
        }
        tasks.insert(e.id(), t);
    }
    tasks
}

/// The times of a task from its `IfcTaskTime` (IFC4, IFC4X3).
fn read_task_time(m: &Model, id: u64, t: &mut Task) {
    let a = args(m, id);
    t.elapsed = is_elapsed_at(&a, task_time::DURATION_TYPE);
    t.duration = a.get(task_time::SCHEDULE_DURATION).and_then(|v| v.as_str()).and_then(|s| Duration::parse(&s));
    t.start = date_at(m, &a, task_time::SCHEDULE_START);
    t.finish = date_at(m, &a, task_time::SCHEDULE_FINISH);
    t.actual_start = date_at(m, &a, task_time::ACTUAL_START);
    t.actual_finish = date_at(m, &a, task_time::ACTUAL_FINISH);
    t.complete = number_at(&a, task_time::COMPLETION).map(completion_percent).unwrap_or(0.0);
}

/// The times of the tasks in IFC2X3: `IfcRelAssignsTasks` gives each its `IfcScheduleTimeControl`.
fn read_time_controls(m: &Model, tasks: &mut FxMap<u64, Task>) {
    for e in m.by_type("IFCRELASSIGNSTASKS") {
        let relation = e.args().unwrap_or_default();
        let Some(control) = ref_at(&relation, rel_assigns::TIME_FOR_TASK) else { continue };
        let a = args(m, control);
        for id in refs_at(&relation, rel_assigns::RELATED_OBJECTS) {
            let Some(t) = tasks.get_mut(&id) else { continue };
            t.actual_start = date_at(m, &a, time_control::ACTUAL_START);
            t.start = date_at(m, &a, time_control::SCHEDULE_START);
            t.actual_finish = date_at(m, &a, time_control::ACTUAL_FINISH);
            t.finish = date_at(m, &a, time_control::SCHEDULE_FINISH);
            // in seconds, read as work time (IFC2X3 does not say which)
            t.duration = number_at(&a, time_control::SCHEDULE_DURATION).map(|s| Duration::of_hours(s / 3600.0));
            t.complete = number_at(&a, time_control::COMPLETION).map(completion_percent).unwrap_or(0.0);
        }
    }
}

/// Give each task its children (`IfcRelNests`, in list order); the parent of each child.
/// A task keeps its first parent, and a relation that closes a loop is left out.
fn read_nesting(m: &Model, tasks: &mut FxMap<u64, Task>) -> FxMap<u64, u64> {
    let mut parents: FxMap<u64, u64> = FxMap::default();
    for e in m.by_type("IFCRELNESTS") {
        let a = e.args().unwrap_or_default();
        let Some(parent) = ref_at(&a, rel_nests::RELATING_OBJECT).filter(|p| tasks.contains_key(p)) else { continue };
        for child in refs_at(&a, rel_nests::RELATED_OBJECTS) {
            if child != parent && tasks.contains_key(&child) && !parents.contains_key(&child) && !is_ancestor(&parents, child, parent) {
                parents.insert(child, parent);
                tasks.get_mut(&parent).expect("checked").children.push(child);
            }
        }
    }
    parents
}

fn is_ancestor(parents: &FxMap<u64, u64>, a: u64, mut b: u64) -> bool {
    for _ in 0..10_000 {
        if b == a {
            return true;
        }
        match parents.get(&b) {
            Some(&p) => b = p,
            None => return false,
        }
    }
    true
}

/// The work schedules and plans with tasks (`IfcRelAssignsToControl`). Only top-level
/// tasks count, each in the first schedule that names it.
fn read_work_schedules(m: &Model, is_top_level: impl Fn(&u64) -> bool) -> Vec<WorkSchedule> {
    let mut schedules: Vec<WorkSchedule> = Vec::new();
    let mut index_of: FxMap<u64, usize> = FxMap::default();
    let mut assigned: FxSet<u64> = FxSet::default();
    // IFC2X3 assigns tasks with the subtype IfcRelAssignsTasks, same attributes
    for relation in m.by_type("IFCRELASSIGNSTOCONTROL").chain(m.by_type("IFCRELASSIGNSTASKS")) {
        let a = relation.args().unwrap_or_default();
        let Some(control) = ref_at(&a, rel_assigns::RELATING_CONTROL) else { continue };
        if !matches!(m.type_of(control), Some("IFCWORKSCHEDULE") | Some("IFCWORKPLAN")) {
            continue;
        }
        for id in refs_at(&a, rel_assigns::RELATED_OBJECTS) {
            if !is_top_level(&id) || !assigned.insert(id) {
                continue;
            }
            let i = *index_of.entry(control).or_insert_with(|| {
                schedules.push(WorkSchedule { ifc: control, name: control_name(m, control), tasks: Vec::new() });
                schedules.len() - 1
            });
            schedules[i].tasks.push(id);
        }
    }
    schedules
}

pub(super) fn control_name(m: &Model, id: u64) -> String {
    let a = args(m, id);
    text_at(&a, root::NAME).or_else(|| text_at(&a, control::IDENTIFICATION)).unwrap_or_else(|| format!("Schedule #{id}"))
}

/// The relationships between tasks (`IfcRelSequence`).
fn read_sequences(m: &Model, ifc2x3: bool) -> Vec<Sequence> {
    let mut sequences = Vec::new();
    for e in m.by_type("IFCRELSEQUENCE") {
        let a = e.args().unwrap_or_default();
        let (Some(predecessor), Some(successor)) = (ref_at(&a, rel_sequence::RELATING_PROCESS), ref_at(&a, rel_sequence::RELATED_PROCESS)) else { continue };
        let kind = match a.get(rel_sequence::SEQUENCE_TYPE).and_then(|v| v.as_enum()) {
            Some("START_START") => "PR_SS",
            Some("FINISH_FINISH") => "PR_FF",
            Some("START_FINISH") => "PR_SF",
            _ => "PR_FS",
        };
        let lag = if ifc2x3 {
            // in seconds
            number_at(&a, rel_sequence::TIME_LAG).map(|s| Lag::Work(Duration::of_hours(s / 3600.0)))
        } else {
            ref_at(&a, rel_sequence::TIME_LAG).map(|id| read_lag_time(m, id))
        };
        sequences.push(Sequence { predecessor, successor, kind, lag: lag.unwrap_or(Lag::NONE) });
    }
    sequences
}

/// The lag of an `IfcLagTime`: its value is an IfcDuration (text) or an IfcRatioMeasure (a number).
fn read_lag_time(m: &Model, id: u64) -> Lag {
    let a = args(m, id);
    let Some(value) = a.get(lag_time::LAG_VALUE) else { return Lag::NONE };
    let Some(duration) = value.as_str() else {
        let ratio = value.as_f64().filter(|r| r.is_finite() && r.abs() <= 1000.0);
        return ratio.map_or(Lag::NONE, Lag::Ratio);
    };
    let duration = Duration::parse(&duration).unwrap_or_default();
    if is_elapsed_at(&a, lag_time::DURATION_TYPE) {
        Lag::Elapsed(duration)
    } else {
        Lag::Work(duration)
    }
}

/// IFC completion (a ratio, 0 to 1) as a percentage; values above 1 are taken as percentages.
fn completion_percent(r: f64) -> f64 {
    if r <= 1.0 {
        (r * 100.0).clamp(0.0, 100.0)
    } else {
        r.min(100.0)
    }
}
