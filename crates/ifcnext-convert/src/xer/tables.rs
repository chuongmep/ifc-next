//! The tables of an XER file and the text in them.

use std::io::Write;

/// XER text: tabs and line breaks become spaces.
fn single_line(s: &str) -> String {
    s.chars().map(|c| if matches!(c, '\t' | '\n' | '\r') { ' ' } else { c }).collect()
}

/// Hours as XER writes them (no trailing `.0`).
pub(super) fn format_hours(h: f64) -> String {
    let r = (h * 1000.0).round() / 1000.0;
    if r.fract() == 0.0 {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

/// An XER table: name, fields, then records added as (field, value) pairs.
pub(super) struct XerTable {
    pub(super) name: &'static str,
    pub(super) fields: Vec<&'static str>,
    pub(super) rows: Vec<Vec<String>>,
}

impl XerTable {
    pub(super) fn new(name: &'static str, fields: &[&'static str]) -> XerTable {
        XerTable { name, fields: fields.to_vec(), rows: Vec::new() }
    }

    /// A record: the named fields set, the others empty.
    pub(super) fn add(&mut self, values: &[(&str, String)]) {
        let mut r = vec![String::new(); self.fields.len()];
        for (k, v) in values {
            let i = self.fields.iter().position(|f| f == k).unwrap_or_else(|| panic!("{} has no field {k}", self.name));
            r[i] = single_line(v);
        }
        self.rows.push(r);
    }

    pub(super) fn write(&self, out: &mut impl Write) -> std::io::Result<()> {
        writeln!(out, "%T\t{}", self.name)?;
        writeln!(out, "%F\t{}", self.fields.join("\t"))?;
        for r in &self.rows {
            writeln!(out, "%R\t{}", r.join("\t"))?;
        }
        Ok(())
    }
}

pub(super) const PROJECT_FIELDS: &[&str] = &[
    "proj_id", "fy_start_month_num", "rsrc_self_add_flag", "allow_complete_flag", "rsrc_multi_assign_flag", "checkout_flag", "project_flag", "step_complete_flag", "cost_qty_recalc_flag", "batch_sum_flag", "name_sep_char",
    "def_complete_pct_type", "proj_short_name", "acct_id", "orig_proj_id", "source_proj_id", "base_type_id", "clndr_id", "sum_base_proj_id", "task_code_base", "task_code_step", "priority_num", "wbs_max_sum_level",
    "strgy_priority_num", "last_checksum", "critical_drtn_hr_cnt", "def_cost_per_qty", "last_recalc_date", "plan_start_date", "plan_end_date", "scd_end_date", "add_date", "last_tasksum_date", "fcst_start_date",
    "def_duration_type", "task_code_prefix", "guid", "def_qty_type", "add_by_name", "web_local_root_path", "proj_url", "def_rate_type", "add_act_remain_flag", "act_this_per_link_flag", "def_task_type",
    "act_pct_link_flag", "critical_path_type", "task_code_prefix_flag", "def_rollup_dates_flag", "use_project_baseline_flag", "rem_target_link_flag", "reset_planned_flag", "allow_neg_act_flag", "sum_assign_level",
    "last_fin_dates_id", "fintmpl_id", "last_baseline_update_date", "cr_external_key", "apply_actuals_date", "location_id", "last_schedule_date", "loaded_scope_level", "export_flag", "new_fin_dates_id",
    "baselines_to_export", "baseline_names_to_export", "next_data_date", "close_period_flag", "sum_refresh_date", "trsrcsum_loaded",
];
pub(super) const CALENDAR_FIELDS: &[&str] = &["clndr_id", "default_flag", "clndr_name", "proj_id", "base_clndr_id", "last_chng_date", "clndr_type", "day_hr_cnt", "week_hr_cnt", "month_hr_cnt", "year_hr_cnt", "rsrc_private", "clndr_data"];
pub(super) const WBS_FIELDS: &[&str] = &[
    "wbs_id", "proj_id", "obs_id", "seq_num", "est_wt", "proj_node_flag", "sum_data_flag", "status_code", "wbs_short_name", "wbs_name", "phase_id", "parent_wbs_id", "ev_user_pct", "ev_etc_user_value", "orig_cost",
    "indep_remain_total_cost", "ann_dscnt_rate_pct", "dscnt_period_type", "indep_remain_work_qty", "anticip_start_date", "anticip_end_date", "ev_compute_type", "ev_etc_compute_type", "guid", "tmpl_guid", "plan_open_state",
];
pub(super) const TASK_FIELDS: &[&str] = &[
    "task_id", "proj_id", "wbs_id", "clndr_id", "phys_complete_pct", "rev_fdbk_flag", "est_wt", "lock_plan_flag", "auto_compute_act_flag", "complete_pct_type", "task_type", "duration_type", "status_code", "task_code",
    "task_name", "rsrc_id", "total_float_hr_cnt", "free_float_hr_cnt", "remain_drtn_hr_cnt", "act_work_qty", "remain_work_qty", "target_work_qty", "target_drtn_hr_cnt", "target_equip_qty", "act_equip_qty",
    "remain_equip_qty", "cstr_date", "act_start_date", "act_end_date", "late_start_date", "late_end_date", "expect_end_date", "early_start_date", "early_end_date", "restart_date", "reend_date", "target_start_date",
    "target_end_date", "rem_late_start_date", "rem_late_end_date", "cstr_type", "priority_type", "suspend_date", "resume_date", "float_path", "float_path_order", "guid", "tmpl_guid", "cstr_date2", "cstr_type2",
    "driving_path_flag", "act_this_per_work_qty", "act_this_per_equip_qty", "external_early_start_date", "external_late_end_date", "create_date", "update_date", "create_user", "update_user", "location_id",
];
pub(super) const PRED_FIELDS: &[&str] = &["task_pred_id", "task_id", "pred_task_id", "proj_id", "pred_proj_id", "pred_type", "lag_hr_cnt", "comments", "float_path", "aref", "arls"];

/// The working week of the calendar: Monday to Friday, 08:00-12:00 and 13:00-17:00.
pub(super) const CALENDAR_DATA: &str = "(0||CalendarData()( (0||DaysOfWeek()( (0||1()()) (0||2()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||3()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||4()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||5()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||6()( (0||0(s|08:00|f|12:00)()) (0||1(s|13:00|f|17:00)()))) (0||7()()))) (0||VIEW(ShowTotal|Y)()) (0||Exceptions()())))";

/// A WBS or project short name: at most 20 characters, no spaces at the ends.
pub(super) fn short_name(s: &str) -> String {
    let t: String = s.trim().chars().take(20).collect();
    if t.is_empty() {
        "WBS".into()
    } else {
        t.trim_end().to_string()
    }
}
