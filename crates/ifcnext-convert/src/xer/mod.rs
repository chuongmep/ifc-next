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

mod activities;
mod datetime;
mod schedule;
mod tables;

use self::activities::*;
use self::datetime::*;
use self::schedule::*;
use self::tables::*;
use crate::output::Output;
use crate::unique::UniqueNames;
use crate::{Activities, Error, Options, Report, Result, TableReport};
use ifcnext::query::{Query, Record};
use ifcnext::{FxMap, Model};
use ifcnext_write::calendar::civil_from_days;
use std::io::Write;

const CALENDAR_ID: u64 = 1;
const PROJECT_ID: u64 = 1;

/// The P6 version the header names.
const XER_VERSION: &str = "20.12";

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
        activity_codes: UniqueNames::case_sensitive(),
        wbs_names: UniqueNames::ignoring_case(),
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
                filters: o.parsed_filters()?,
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
