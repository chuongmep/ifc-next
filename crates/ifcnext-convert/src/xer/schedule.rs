//! The work schedule of a model: its tasks, their nesting, times and sequences.

use super::datetime::{duration_hours, DateTime, MAX_HOURS, WEEK_HOURS};
use ifcnext::{FxMap, Model, Value};

/// An activity or WBS node.
#[derive(Clone, Debug, Default)]
pub(super) struct Task {
    /// The IFC entity (0 for activities made from elements).
    pub(super) ifc: u64,
    pub(super) code: String,
    pub(super) name: String,
    pub(super) milestone: bool,
    pub(super) start: Option<DateTime>,
    pub(super) finish: Option<DateTime>,
    /// Planned duration, hours (work hours, or wall-clock hours when `elapsed`).
    pub(super) hours: Option<f64>,
    /// The duration is elapsed time (IfcTaskDurationEnum ELAPSEDTIME).
    pub(super) elapsed: bool,
    pub(super) actual_start: Option<DateTime>,
    pub(super) actual_finish: Option<DateTime>,
    /// 0 to 100.
    pub(super) complete: f64,
    pub(super) children: Vec<u64>,
}

/// A relationship between two IFC tasks.
pub(super) struct Sequence {
    pub(super) pred: u64,
    pub(super) succ: u64,
    pub(super) kind: &'static str,
    pub(super) lag: Lag,
}

/// The lag of a relationship.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Lag {
    /// Work hours (negative: a lead).
    Hours(f64),
    /// A share of the predecessor's duration (IfcRatioMeasure: 0.5 = half).
    Ratio(f64),
}

/// The schedule read from the model.
pub(super) struct Schedule {
    pub(super) project: String,
    /// WBS nodes under the root: (name, top-level tasks).
    pub(super) schedules: Vec<(String, Vec<u64>)>,
    pub(super) tasks: FxMap<u64, Task>,
    /// Tasks under no schedule and no other task.
    pub(super) loose: Vec<u64>,
    pub(super) sequences: Vec<Sequence>,
}

pub(super) fn args(m: &Model, id: u64) -> Vec<Value<'_>> {
    m.args(id).unwrap_or_default()
}

pub(super) fn text_at(a: &[Value], i: usize) -> Option<String> {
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

pub(super) fn read_schedule(m: &Model) -> Schedule {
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
