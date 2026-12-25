//! The WBS, the activities and their links: from the tasks of a model, or from its elements.

use super::calendar::Calendar;
use super::datetime::{DateTime, ELAPSED};
use super::schedule::{entity_name, project_name, read_schedule, Lag, Schedule, Sequence, Task};
use super::tables::{format_hours, short_name, XerTable, PRED_FIELDS, TASK_FIELDS, WBS_FIELDS};
use super::{calendar_id, work_calendars, PROJECT_ID};
use crate::unique::UniqueNames;
use crate::{Error, Options, Report, Result};
use ifcnext::query::{Query, Record};
use ifcnext::types::is_physical;
use ifcnext::{FxMap, FxSet, Model};

/// The XER tables being built.
pub(super) struct Builder {
    pub wbs: XerTable,
    pub task: XerTable,
    pub pred: XerTable,
    next_wbs: u64,
    next_task: u64,
    seq: u64,
    /// IFC task → XER task id.
    ids: FxMap<u64, u64>,
    /// The earliest start and the latest finish of the activities.
    pub start: Option<DateTime>,
    pub finish: Option<DateTime>,
    /// Where activities without a start begin.
    pub default_start: DateTime,
    codes: u64,
    activity_codes: UniqueNames,
    /// Activities whose code was changed to keep it unique.
    pub renamed: usize,
    /// P6 needs the short names of WBS nodes unique, too.
    wbs_names: UniqueNames,
    /// XER task → its duration in work hours and its calendar (for lags).
    timing_of: FxMap<u64, (f64, usize)>,
    /// The standard calendar, then those of the model.
    pub calendars: Vec<Calendar>,
    /// IFC object → the place of its calendar in the list.
    calendar_of: FxMap<u64, usize>,
    /// The calendar of the project: that of its first work schedule.
    pub main_calendar: usize,
}

/// When an activity is planned, and its duration in work hours.
struct PlannedTime {
    start: DateTime,
    finish: DateTime,
    hours: f64,
}

/// An activity made from an element, and where it is.
struct ElementActivity {
    building: Option<u64>,
    storey: String,
    task: Task,
}

/// A relationship between two activities.
struct Link<'a> {
    id: usize,
    /// XER tasks.
    predecessor: u64,
    successor: u64,
    sequence: &'a Sequence,
}

impl Builder {
    pub fn new(default_start: DateTime) -> Builder {
        Builder {
            wbs: XerTable::new("PROJWBS", WBS_FIELDS),
            task: XerTable::new("TASK", TASK_FIELDS),
            pred: XerTable::new("TASKPRED", PRED_FIELDS),
            next_wbs: 1,
            next_task: 1,
            seq: 0,
            ids: FxMap::default(),
            start: None,
            finish: None,
            default_start,
            codes: 0,
            activity_codes: UniqueNames::case_sensitive(),
            renamed: 0,
            wbs_names: UniqueNames::ignoring_case(),
            timing_of: FxMap::default(),
            calendars: vec![Calendar::standard()],
            calendar_of: FxMap::default(),
            main_calendar: 0,
        }
    }

    /// The activities of the model's work schedule, and their links.
    pub fn add_schedule(&mut self, m: &Model, report: &mut Report) -> Result<()> {
        let s = read_schedule(m);
        if s.tasks.is_empty() {
            return Err(Error::model("the model has no work schedule (no IfcTask): XER needs activities. Set activities to \"elements\" for one activity per element, grouped by building and storey"));
        }
        // the earliest planned start is where undated activities start
        if let Some(first) = s.tasks.values().filter_map(|t| t.start.or(t.actual_start)).min() {
            self.default_start = first;
        }
        let last = s.tasks.values().filter_map(|t| t.finish.max(t.actual_finish).max(t.start)).max().unwrap_or(self.default_start);
        self.calendar_of = work_calendars::read(m, self.default_start..=last, &mut self.calendars, &mut report.warnings);
        let of_project = m.by_type("IFCPROJECT").next().map_or(0, |p| self.calendar(p.id(), 0));
        self.main_calendar = s.work_schedules.first().map_or(of_project, |w| self.calendar(w.ifc, of_project));
        let root = self.add_named_node(None, &project_name(m));
        for schedule in &s.work_schedules {
            let node = self.add_named_node(Some(root), &schedule.name);
            let calendar = self.calendar(schedule.ifc, of_project);
            for &task in &schedule.tasks {
                self.add_task_tree(&s, task, node, calendar, 0);
            }
        }
        for &task in &s.loose {
            self.add_task_tree(&s, task, root, of_project, 0);
        }
        self.add_links(&s.sequences, report);
        Ok(())
    }

    /// One activity per element, grouped by building and storey.
    pub fn add_elements(&mut self, m: &Model, o: &Options) -> Result<()> {
        let elements = read_elements(m, o)?;
        if elements.is_empty() {
            return Err(Error::model("no element matched: XER needs at least one activity"));
        }
        let root = self.add_named_node(None, &project_name(m));
        // a level for the buildings only when the elements are in several
        let buildings: FxSet<u64> = elements.iter().filter_map(|e| e.building).collect();
        let several = buildings.len() > 1;
        let mut building_nodes: FxMap<u64, u64> = FxMap::default();
        // by building node (or the root) and storey name
        let mut storey_nodes: FxMap<(u64, &str), u64> = FxMap::default();
        for e in &elements {
            let parent = match e.building {
                Some(id) if several => *building_nodes.entry(id).or_insert_with(|| {
                    let name = entity_name(m, id).unwrap_or_else(|| format!("Building #{id}"));
                    self.add_named_node(Some(root), &name)
                }),
                _ => root,
            };
            let node = *storey_nodes.entry((parent, e.storey.as_str())).or_insert_with(|| self.add_named_node(Some(parent), &e.storey));
            self.add_activity(node, &e.task, 0);
        }
        Ok(())
    }

    /// The calendar assigned to an IFC object, else the one above it.
    fn calendar(&self, id: u64, above: usize) -> usize {
        self.calendar_of.get(&id).copied().unwrap_or(above)
    }

    /// Add the WBS node of task `id` and everything below it (summary tasks are
    /// WBS nodes, the others activities).
    fn add_task_tree(&mut self, s: &Schedule, id: u64, wbs: u64, calendar: usize, depth: usize) {
        let Some(t) = s.tasks.get(&id) else { return };
        let calendar = self.calendar(id, calendar);
        if t.children.is_empty() || depth > 200 {
            self.add_activity(wbs, t, calendar);
            return;
        }
        let code = if t.code.is_empty() { format!("T{id}") } else { t.code.clone() };
        let node = self.add_wbs_node(Some(wbs), &code, if t.name.is_empty() { &code } else { &t.name });
        for &child in &t.children {
            self.add_task_tree(s, child, node, calendar, depth + 1);
        }
    }

    /// A WBS node whose short name is the start of its name.
    fn add_named_node(&mut self, parent: Option<u64>, name: &str) -> u64 {
        self.add_wbs_node(parent, &short_name(name), name)
    }

    /// Add a WBS node (without a parent: the root); its id.
    fn add_wbs_node(&mut self, parent: Option<u64>, code: &str, name: &str) -> u64 {
        let id = self.next_wbs;
        self.next_wbs += 1;
        self.seq += 1;
        // at most 20 characters, unique: a repeat becomes `Name-2`, `Name-3`, ...
        let code: String = code.chars().take(20).collect();
        let code = self.wbs_names.claim(code.clone(), &code, |n| {
            let suffix = format!("-{n}");
            let base: String = code.chars().take(20 - suffix.len()).collect();
            format!("{}{suffix}", base.trim_end())
        });
        self.wbs.add(&[
            ("wbs_id", id.to_string()),
            ("proj_id", PROJECT_ID.to_string()),
            ("obs_id", String::new()),
            ("seq_num", self.seq.to_string()),
            ("est_wt", "1".into()),
            ("proj_node_flag", if parent.is_none() { "Y" } else { "N" }.into()),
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

    fn add_activity(&mut self, wbs: u64, t: &Task, calendar: usize) {
        let id = self.next_task;
        self.next_task += 1;
        if t.ifc != 0 {
            self.ids.insert(t.ifc, id);
        }
        let code = self.unique_code(t);
        let PlannedTime { start, finish, hours } = self.planned_time(t, &self.calendars[calendar]);
        self.timing_of.insert(id, (hours, calendar));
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
        let (restart, reend) = if done { (String::new(), String::new()) } else { (start.xer(), finish.xer()) };
        let on_calendar = &self.calendars[calendar];
        let actual_finish = t.actual_finish.map(|f| if t.milestone { f } else { on_calendar.end_of_work_day(f) });
        let date = |d: Option<DateTime>| d.map(DateTime::xer).unwrap_or_default();
        self.task.add(&[
            ("task_id", id.to_string()),
            ("proj_id", PROJECT_ID.to_string()),
            ("wbs_id", wbs.to_string()),
            ("clndr_id", calendar_id(calendar).to_string()),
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
            ("act_start_date", date(t.actual_start.or(done.then_some(start)))),
            ("act_end_date", date(actual_finish.or(done.then_some(finish)))),
            ("late_start_date", start.xer()),
            ("late_end_date", finish.xer()),
            ("early_start_date", start.xer()),
            ("early_end_date", finish.xer()),
            ("restart_date", restart.clone()),
            ("reend_date", reend.clone()),
            ("target_start_date", start.xer()),
            ("target_end_date", finish.xer()),
            ("rem_late_start_date", restart),
            ("rem_late_end_date", reend),
            ("priority_type", "PT_Normal".into()),
            ("driving_path_flag", "N".into()),
            ("act_this_per_work_qty", "0".into()),
            ("act_this_per_equip_qty", "0".into()),
        ]);
    }

    /// The code of the next activity: the task's own, or a new one (P6 needs them unique).
    fn unique_code(&mut self, t: &Task) -> String {
        self.codes += 10;
        let wanted: String = if t.code.is_empty() { format!("A{}", 1000 + self.codes) } else { t.code.chars().take(40).collect() };
        let base: String = wanted.chars().take(34).collect();
        let code = self.activity_codes.claim(wanted.clone(), &base, |n| format!("{base}-{n}"));
        if code != wanted {
            self.renamed += 1;
        }
        code
    }

    /// The planned start, finish and duration of a task, each worked out from the others when missing.
    fn planned_time(&self, t: &Task, calendar: &Calendar) -> PlannedTime {
        let start = calendar.to_work_time(t.start.or(t.actual_start).unwrap_or(self.default_start));
        let per = if t.elapsed { ELAPSED } else { calendar.hours_per() };
        let duration = t.duration.and_then(|d| d.hours(per)).filter(|h| *h >= 0.0);
        // a milestone is a moment: its finish stays as given
        let finish = if t.milestone { t.finish } else { t.finish.map(|f| calendar.end_of_work_day(f)) };
        let planned = finish.filter(|f| *f > start);
        let (hours, finish) = match (duration, planned) {
            (Some(h), _) if t.elapsed => {
                let f = planned.unwrap_or_else(|| start.plus_elapsed_hours(h));
                (calendar.work_hours_between(start, f), f)
            }
            (Some(h), Some(f)) => (h, f),
            (Some(h), None) => (h, calendar.plus_work_hours(start, h)),
            (None, Some(f)) => (calendar.work_hours_between(start, f), f),
            (None, None) => {
                let h = if t.milestone { 0.0 } else { calendar.hours_per().day };
                (h, calendar.plus_work_hours(start, h))
            }
        };
        PlannedTime { start, finish, hours: if t.milestone { 0.0 } else { hours } }
    }

    /// The relationships P6 accepts; the others are left out with a warning.
    fn add_links(&mut self, sequences: &[Sequence], report: &mut Report) {
        let (mut not_activities, mut refused) = (0, 0);
        let mut seen: FxSet<(u64, u64, &str)> = FxSet::default();
        let mut links: Vec<Link> = Vec::new();
        for (i, sequence) in sequences.iter().enumerate() {
            let (Some(&predecessor), Some(&successor)) = (self.ids.get(&sequence.predecessor), self.ids.get(&sequence.successor)) else {
                not_activities += 1;
                continue;
            };
            // P6 rejects self links, repeats and loops; two activities may have
            // one link of each type (SS and FF: work that overlaps)
            if predecessor == successor || !seen.insert((predecessor, successor, sequence.kind)) {
                refused += 1;
                continue;
            }
            links.push(Link { id: i + 1, predecessor, successor, sequence });
        }
        let ends: Vec<(u64, u64)> = links.iter().map(|l| (l.predecessor, l.successor)).collect();
        for (link, closes_a_loop) in links.iter().zip(links_closing_a_loop(&ends)) {
            if closes_a_loop {
                refused += 1;
            } else {
                self.add_link(link);
            }
        }
        if not_activities > 0 {
            report.warnings.push(format!("{not_activities} task relationships were left out: P6 links activities, not WBS nodes (summary tasks), and both tasks must be in the model"));
        }
        if refused > 0 {
            report.warnings.push(format!("{refused} task relationships were left out: a task linked to itself, a second link of the same type between the same two tasks, or a link that closes a loop"));
        }
    }

    fn add_link(&mut self, link: &Link) {
        // P6 counts a lag on the calendar of the predecessor
        let (predecessor_hours, calendar) = self.timing_of.get(&link.predecessor).copied().unwrap_or_default();
        let per = self.calendars[calendar].hours_per();
        let lag = match link.sequence.lag {
            Lag::Work(d) => d.hours(per).unwrap_or(0.0),
            // its share of a week of 168 hours
            Lag::Elapsed(d) => d.hours(ELAPSED).unwrap_or(0.0) * per.week / ELAPSED.week,
            Lag::Ratio(r) => r * predecessor_hours,
        };
        self.pred.add(&[
            ("task_pred_id", link.id.to_string()),
            ("task_id", link.successor.to_string()),
            ("pred_task_id", link.predecessor.to_string()),
            ("proj_id", PROJECT_ID.to_string()),
            ("pred_proj_id", PROJECT_ID.to_string()),
            ("pred_type", link.sequence.kind.into()),
            ("lag_hr_cnt", format_hours(lag)),
        ]);
    }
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

/// The elements the options select: with `types` every object of them, else every physical element.
fn read_elements(m: &Model, o: &Options) -> Result<Vec<ElementActivity>> {
    let q = Query {
        types: o.types.clone(),
        filters: o.parsed_filters()?,
        select: Some(vec!["guid".into(), "type".into(), "name".into(), "storey".into(), "type_name".into()]),
        limit: None,
    };
    let physical = element_types(m);
    let building_of = buildings_of_objects(m);
    let mut elements = Vec::new();
    q.run(m, |r: &Record| {
        let text = |field: &str| r.get(field).map(|v| v.to_text()).unwrap_or_default();
        let ty = text("type");
        if o.types.is_empty() && !physical.contains(&ty) {
            return true;
        }
        let storey = Some(text("storey")).filter(|s| !s.is_empty()).unwrap_or_else(|| "No storey".into());
        let name = Some(text("name")).filter(|s| !s.is_empty()).unwrap_or_else(|| text("type_name"));
        let label = format!("{} {}", pretty_type(&ty), name).trim().to_string();
        elements.push(ElementActivity { building: building_of.get(&r.id).copied(), storey, task: Task { code: text("guid"), name: label, ..Task::default() } });
        true
    })?;
    Ok(elements)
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

/// Types of the physical products of the model that have a shape.
fn element_types(m: &Model) -> Vec<String> {
    let k = ifcnext::geom::Kernel::new(m, ifcnext::geom::Settings::default());
    let mut types: Vec<String> = k.products().into_iter().filter_map(|id| m.type_of(id).map(str::to_string)).filter(|t| is_physical(t)).collect();
    types.sort();
    types.dedup();
    types
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loops_are_cut_once() {
        // 1 -> 2 -> 3 -> 1 closes a loop, 1 -> 3 and 4 -> 1 do not
        assert_eq!(links_closing_a_loop(&[(1, 2), (2, 3), (3, 1), (1, 3), (4, 1)]), [false, false, true, false, false]);
        // two loops through one task
        assert_eq!(links_closing_a_loop(&[(1, 2), (2, 1), (1, 3), (3, 1)]), [false, true, false, true]);
        assert!(links_closing_a_loop(&[]).is_empty());
    }
}
