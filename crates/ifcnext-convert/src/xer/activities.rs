//! The WBS, the activities and their links: from the tasks of a model, or from its elements.

use super::datetime::{DateTime, DAY_HOURS};
use super::schedule::{Schedule, Task};
use super::tables::{format_hours, XerTable};
use super::{CALENDAR_ID, PROJECT_ID};
use crate::unique::UniqueNames;
use ifcnext::{FxMap, Model};

/// The XER tables being built.
pub(super) struct Builder {
    pub(super) wbs: XerTable,
    pub(super) task: XerTable,
    pub(super) pred: XerTable,
    pub(super) next_wbs: u64,
    pub(super) next_task: u64,
    pub(super) seq: u64,
    /// IFC task → XER task id.
    pub(super) ids: FxMap<u64, u64>,
    pub(super) start: Option<DateTime>,
    pub(super) finish: Option<DateTime>,
    pub(super) default_start: DateTime,
    pub(super) codes: u64,
    pub(super) activity_codes: UniqueNames,
    /// Activities whose code was changed to keep it unique.
    pub(super) renamed: usize,
    /// P6 needs the short names of WBS nodes unique, too.
    pub(super) wbs_names: UniqueNames,
    /// XER task → its duration in work hours (for ratio lags).
    pub(super) hours_of: FxMap<u64, f64>,
}

impl Builder {
    pub(super) fn add_wbs_node(&mut self, parent: Option<u64>, code: &str, name: &str, root: bool) -> u64 {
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

    pub(super) fn add_activity(&mut self, wbs: u64, t: &Task) {
        let id = self.next_task;
        self.next_task += 1;
        if t.ifc != 0 {
            self.ids.insert(t.ifc, id);
        }
        self.codes += 10;
        let wanted: String = if t.code.is_empty() { format!("A{}", 1000 + self.codes) } else { t.code.chars().take(40).collect() };
        let base: String = wanted.chars().take(34).collect();
        let code = self.activity_codes.claim(wanted.clone(), &base, |n| format!("{base}-{n}"));
        if code != wanted {
            self.renamed += 1;
        }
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
pub(super) fn add_task_tree(b: &mut Builder, s: &Schedule, id: u64, wbs: u64, depth: usize) {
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

/// For each `(predecessor, successor)` link, whether it closes a loop: a
/// depth-first walk along the links, where a link back to a task still on the
/// path closes one. Every link is followed once (iterative, no recursion).
pub(super) fn links_closing_a_loop(links: &[(u64, u64)]) -> Vec<bool> {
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

/// An activity label for a class: without the `IFC` prefix, capitalised
/// (`IFCWALL` → `Wall`; the file has no word breaks: `IFCCURTAINWALL` → `Curtainwall`).
pub(super) fn pretty_type(upper: &str) -> String {
    let s = upper.strip_prefix("IFC").unwrap_or(upper).to_ascii_lowercase();
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
        None => String::new(),
    }
}

/// The building each object of the spatial tree is in.
pub(super) fn buildings_of_objects(m: &Model) -> FxMap<u64, u64> {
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
pub(super) fn element_types(m: &Model) -> Vec<String> {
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
    fn loops_are_cut_once() {
        // 1 -> 2 -> 3 -> 1 closes a loop, 1 -> 3 and 4 -> 1 do not
        assert_eq!(links_closing_a_loop(&[(1, 2), (2, 3), (3, 1), (1, 3), (4, 1)]), [false, false, true, false, false]);
        // two loops through one task
        assert_eq!(links_closing_a_loop(&[(1, 2), (2, 1), (1, 3), (3, 1)]), [false, true, false, true]);
        assert!(links_closing_a_loop(&[]).is_empty());
    }
}
