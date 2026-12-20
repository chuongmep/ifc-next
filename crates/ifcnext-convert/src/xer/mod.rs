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

use self::activities::Builder;
use self::datetime::{DateTime, DAY_HOURS, MONTH_HOURS, WEEK_HOURS, YEAR_HOURS};
use self::schedule::project_name;
use self::tables::{format_hours, short_name, XerTable, CALENDAR_DATA, CALENDAR_FIELDS, PROJECT_FIELDS};
use crate::output::Output;
use crate::{Activities, Options, Report, Result, TableReport};
use ifcnext::Model;
use std::io::Write;

const CALENDAR_ID: u64 = 1;
const PROJECT_ID: u64 = 1;

/// The P6 version the header names.
const XER_VERSION: &str = "20.12";

pub(crate) fn write(m: &Model, o: &Options, out: &mut Output, report: &mut Report) -> Result<()> {
    let now = DateTime::now();
    let mut b = Builder::new(DateTime { days: now.days, minutes: 8 * 60 });
    match o.activities {
        Activities::Tasks => b.add_schedule(m, report)?,
        Activities::Elements => b.add_elements(m, o)?,
    }
    if b.renamed > 0 {
        report.warnings.push(format!("{} activities had a code already used and were given a suffix (-2, -3, ...): P6 needs unique activity codes", b.renamed));
    }
    let start = b.start.unwrap_or(b.default_start);
    let finish = b.finish.unwrap_or(start);
    let project = project_table(&project_name(m), start, finish, now);
    write_file(now, &[calendar_table(now), project, b.wbs, b.task, b.pred], out, report)
}

fn write_file(now: DateTime, tables: &[XerTable], out: &mut Output, report: &mut Report) -> Result<()> {
    let main = out.main().to_path_buf();
    let mut sink = out.create(&main)?;
    writeln!(sink, "ERMHDR\t{XER_VERSION}\t{}\tProject\tifcnext\tifcnext\tdbxDatabaseNoName\tProject Management\tUSD", now.date())?;
    for t in tables {
        t.write(&mut sink)?;
        report.tables.push(TableReport { name: t.name.to_string(), rows: t.rows.len() as u64, columns: t.fields.len() });
    }
    writeln!(sink, "%E")?;
    out.finish(sink)
}

/// `PROJECT`: one project, from the earliest start to the latest finish.
fn project_table(name: &str, start: DateTime, finish: DateTime, now: DateTime) -> XerTable {
    let mut table = XerTable::new("PROJECT", PROJECT_FIELDS);
    table.add(&[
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
        ("proj_short_name", short_name(name)),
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
    table
}

/// `CALENDAR`: the one calendar, 5 days of 8 hours.
fn calendar_table(now: DateTime) -> XerTable {
    let mut table = XerTable::new("CALENDAR", CALENDAR_FIELDS);
    table.add(&[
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
    table
}
