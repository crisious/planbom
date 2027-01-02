//! 2f 1: the run record as a table. One row per storey a run made (its systems, grid,
//! use, floor height, airflow, tie-ins and plan obstacles), the building's conditions
//! once (budgets, target score, supply pressure, reference boxes and ceilings, shapes of
//! the reference file not read), and a log of the runs. Scoring takes each run's live
//! issues and the original extra-storey check from that log.
//!
//! The table is saved with the project (`Project::run_table`); a file written before it
//! had no record (records were kept in memory only), so it reads as an empty table.

use crate::autobim::{BimProgramBrief, ExternalObstacle};
use crate::autoroute::TieInPoint;
use crate::brief::ResolvedBrief;
use crate::model::{Project, Storeys};
use serde::{Deserialize, Serialize};

pub type Box3 = ([f32; 3], [f32; 3]);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RunTable {
    #[serde(default)]
    pub rows: Vec<Row>,
    #[serde(default)]
    pub building: Building,
    #[serde(default)]
    pub log: Vec<LogEntry>,
}

/// One storey a run made.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    #[serde(default)]
    pub engineering: crate::engineering::Inputs,
    #[serde(default)]
    pub level: usize,
    #[serde(default)]
    pub run_no: usize,
    /// The run made the storey (it was not there before a `현재 모델` run, storeys-8).
    #[serde(default)]
    pub made: bool,
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub width_mm: f32,
    #[serde(default)]
    pub depth_mm: f32,
    #[serde(default)]
    pub rooms_x: usize,
    #[serde(default)]
    pub rooms_y: usize,
    #[serde(default)]
    pub corridor_mm: f32,
    #[serde(default)]
    pub terminal_spacing_mm: f32,
    /// The spacing was written in the brief (brief-16).
    #[serde(default)]
    pub spacing_given: bool,
    #[serde(default)]
    pub floor_height_mm: f32,
    #[serde(default)]
    pub cmh_per_terminal: f32,
    #[serde(default)]
    pub room_usage: crate::floorplan::RoomUsage,
    #[serde(default)]
    pub include_duct: bool,
    #[serde(default)]
    pub include_pipe: bool,
    #[serde(default)]
    pub include_tray: bool,
    #[serde(default)]
    pub include_sleeves: bool,
    #[serde(default)]
    pub tie_ins: Vec<TieInPoint>,
    #[serde(default)]
    pub external_obstacles: Vec<ExternalObstacle>,
    /// 2f 2.2: the risers the run made on this storey as it made them.
    #[serde(default)]
    pub risers: Vec<RiserMade>,
    /// 2g 5.1: the diffuser places the run could not fill on this storey (room, kind,
    /// cell, planned count); scoring counts them again on the model.
    #[serde(default)]
    pub empty_cells: Vec<crate::bimcheck::FixtureCell>,
}

/// A riser as a run made it: unchanged while the element with this id has the same
/// storey, kind (position, size, system) and note.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RiserMade {
    #[serde(default)]
    pub id: u64,
    /// The element's kind as JSON (position, size, system).
    #[serde(default)]
    pub kind: serde_json::Value,
    #[serde(default)]
    pub note: String,
}

impl RiserMade {
    pub fn of(e: &crate::model::Element) -> RiserMade {
        RiserMade { id: e.id, kind: serde_json::to_value(&e.kind).unwrap_or_default(), note: e.note.clone() }
    }
    /// The element is still as the run made it.
    pub fn unchanged(&self, e: &crate::model::Element) -> bool {
        fn same(a: &serde_json::Value, b: &serde_json::Value) -> bool {
            match (a, b) {
                (serde_json::Value::Object(a), serde_json::Value::Object(b)) =>
                    a.len() == b.len() && a.iter().all(|(k,v)| b.get(k).is_some_and(|w| same(v,w))),
                (serde_json::Value::Number(x), serde_json::Value::Number(y)) =>
                    x.as_f64().zip(y.as_f64()).is_some_and(|(x,y)| ((x as f32-0.01)..=(x as f32+0.01)).contains(&(y as f32))),
                _ => a == b,
            }
        }
        e.id == self.id && e.note == self.note && serde_json::to_value(&e.kind).is_ok_and(|k| same(&k, &self.kind))
    }
}

/// A building value and the storeys it is for: a budget (`None`: not compared), a
/// target score or a supply pressure. `given`: written in a brief (else a preset's).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Share {
    #[serde(default)]
    pub value: Option<f64>,
    #[serde(default)]
    pub levels: Vec<usize>,
    #[serde(default)]
    pub given: bool,
    #[serde(default)]
    pub run_no: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Building {
    #[serde(default)]
    pub budgets: Vec<Share>,
    #[serde(default)]
    pub targets: Vec<Share>,
    #[serde(default)]
    pub pressures: Vec<Share>,
    /// Reference boxes in absolute mm; the last `ref_ifc_boxes` were read from a file.
    #[serde(default)]
    pub ref_boxes: Vec<Box3>,
    #[serde(default)]
    pub ref_ifc_boxes: usize,
    /// fix-5a2 7: the element of each file box (see `ResolvedBrief::ifc_owner`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ref_ifc_owner: Vec<u32>,
    #[serde(default)]
    pub ref_coverings: Vec<Box3>,
    #[serde(default)]
    pub ref_slabs: Vec<Box3>,
    /// The run that gave the boxes.
    #[serde(default)]
    pub ref_run: Option<usize>,
    /// Shapes not read, once per reference file (records-11).
    #[serde(default)]
    pub unread: Vec<(String, usize)>,
}

/// One run, for the reports.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LogEntry {
    #[serde(default)]
    pub run_no: usize,
    /// Seconds since 1970 (UTC), when the clock could be read.
    #[serde(default)]
    pub time: Option<i64>,
    /// The brief as given: the sentence, or the keys written.
    #[serde(default)]
    pub brief: String,
    #[serde(default)]
    pub issues: Vec<crate::bimcheck::PipelineIssue>,
    #[serde(default)]
    pub notes: Vec<String>,
    /// A new-model run: the storeys outside its storeys that had elements when it
    /// finished (`남는 층`, checked once). `None` for a run on the current model.
    #[serde(default)]
    pub extra: Option<Vec<usize>>,
    /// The storeys the run made (moved with the model).
    #[serde(default)]
    pub storeys: Vec<usize>,
    #[serde(default)]
    pub kept_levels: usize,
}

/// The keys a brief wrote, as JSON (the log's `brief`).
fn written_keys(rb: &ResolvedBrief) -> String {
    if let Some(s) = &rb.sentence {
        return s.clone();
    }
    let all = serde_json::to_value(&rb.brief).unwrap_or_default();
    let mut m = serde_json::Map::new();
    if let Some(o) = all.as_object() {
        for k in &rb.explicit {
            if k == "base" {
                m.insert(k.clone(), serde_json::json!(rb.base));
            } else if k == "preset" {
                m.insert(k.clone(), serde_json::json!(rb.preset.map(|p| p.id())));
            } else if let Some(v) = o.get(k) {
                m.insert(k.clone(), v.clone());
            }
        }
    }
    serde_json::Value::Object(m).to_string()
}

/// Put a building value of a run into `list` (2f 1.2): a written value takes the run's
/// storeys out of the others and covers them; an unwritten one leaves each storey on
/// the value that covered it, and only storeys no value covers take the preset's.
fn merge(list: &mut Vec<Share>, storeys: &[usize], written: bool, value: Option<f64>, run_no: usize) {
    if written {
        for s in list.iter_mut() {
            s.levels.retain(|l| !storeys.contains(l));
        }
        list.retain(|s| !s.levels.is_empty());
        list.push(Share { value, levels: storeys.to_vec(), given: true, run_no });
    } else {
        // a preset's value, or none (`None`: not compared), for the storeys no value covers
        let open: Vec<usize> = storeys.iter().copied().filter(|l| !list.iter().any(|s| s.levels.contains(l))).collect();
        if !open.is_empty() {
            list.push(Share { value, levels: open, given: false, run_no });
        }
    }
}

impl RunTable {
    /// The same rows and building values, whichever runs gave them (a run again with
    /// the same conditions changes nothing, 2d 1.4).
    pub fn same_conds(&self, other: &RunTable) -> bool {
        let rows = |t: &RunTable| t.rows.iter().map(|r| Row { run_no: 0, ..r.clone() }).collect::<Vec<_>>();
        let building = |t: &RunTable| {
            let mut b = t.building.clone();
            b.ref_run = None;
            for list in [&mut b.budgets, &mut b.targets, &mut b.pressures] {
                for s in list.iter_mut() {
                    s.run_no = 0;
                }
            }
            b
        };
        rows(self) == rows(other) && building(self) == building(other)
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.log.is_empty()
    }
    pub fn row(&self, l: usize) -> Option<&Row> {
        self.rows.iter().find(|r| r.level == l)
    }
    pub fn next_run_no(&self) -> usize {
        self.log.iter().map(|e| e.run_no + 1).max().unwrap_or(0)
    }
    /// The last run (the one a report is about).
    pub fn last_run(&self) -> Option<usize> {
        self.rows.iter().map(|e| e.run_no).max()
    }
    /// How the reasons name a run: by the storeys it made (`1층~3층 실행`).
    pub fn run_label(&self, run_no: usize, p: &Project) -> String {
        match self.log.iter().find(|e| e.run_no == run_no) {
            Some(e) if !e.storeys.is_empty() => format!("{} 실행", crate::bimcheck::storeys_label(p, &Storeys(e.storeys.clone()))),
            _ => format!("실행 {}", run_no + 1),
        }
    }
    /// The run still has a storey.
    pub fn alive(&self, run_no: usize) -> bool {
        self.rows.iter().any(|r| r.run_no == run_no)
    }

    /// A table of one run, for scoring a run on its own (the run's own card): its rows
    /// and values, as [`RunTable::with_run`] on an empty table.
    pub fn single(model: &Project, rb: &ResolvedBrief, range: &Storeys, issues: &[crate::bimcheck::PipelineIssue]) -> RunTable {
        let made = crate::bimcheck::made_by(rb, range);
        RunTable::default().with_run(model, rb, range, &made, issues, &[], Vec::new())
    }

    /// The table after a run (2f 1.2): the run's storeys get new rows; the building's
    /// values change only where the brief wrote them; the log gets the run. A run on a
    /// new model starts from an empty table.
    #[allow(clippy::too_many_arguments)]
    pub fn with_run(&self, model: &Project, rb: &ResolvedBrief, range: &Storeys, made: &[usize], issues: &[crate::bimcheck::PipelineIssue], notes: &[String], risers: Vec<RiserMade>) -> RunTable {
        let current = rb.base == Some(crate::brief::BriefBase::Current);
        let mut t = if current { self.clone() } else { RunTable::default() };
        let run_no = t.next_run_no();
        let b = &rb.brief;
        let storeys: Vec<usize> = range.0.clone();
        let low = range.lowest().unwrap_or(0);
        let on = |l: usize, want: usize| want == l || (!range.contains(&want) && l == low);
        t.rows.retain(|r| !range.contains(&r.level));
        for &l in &storeys {
            t.rows.push(Row {
                level: l,
                run_no,
                made: made.contains(&l),
                preset: rb.preset.map(|p| p.id().to_string()),
                width_mm: b.width_mm,
                depth_mm: b.depth_mm,
                rooms_x: b.rooms_x,
                rooms_y: b.rooms_y,
                corridor_mm: b.corridor_mm,
                terminal_spacing_mm: b.terminal_spacing_mm,
                spacing_given: rb.explicit.contains("terminal_spacing_mm"),
                floor_height_mm: b.floor_height_mm,
                cmh_per_terminal: b.cmh_per_terminal,
                room_usage: b.room_usage,
                engineering: b.engineering.clone(),
                include_duct: b.include_duct,
                include_pipe: b.include_pipe,
                include_tray: b.include_tray,
                include_sleeves: b.include_sleeves,
                tie_ins: b.tie_ins.iter().filter(|x| on(l, x.level)).cloned().collect(),
                external_obstacles: b.external_obstacles.iter().filter(|x| on(l, x.level)).copied().collect(),
                risers: risers.iter().filter(|x| model.get(x.id).is_some_and(|e| e.level == l)).cloned().collect(),
                empty_cells: if b.include_duct { issues.iter().filter(|i| i.kind == crate::bimcheck::IssueKind::Fixtures && i.level == Some(l)).filter_map(|i| i.cell.clone()).collect() } else { Vec::new() },
            });
        }
        t.rows.sort_by_key(|r| r.level);
        let w = |k: &str| rb.explicit.contains(k);
        merge(&mut t.building.budgets, &storeys, w("budget_krw"), b.budget_krw, run_no);
        merge(&mut t.building.targets, &storeys, w("target_score"), Some(b.target_score as f64), run_no);
        merge(&mut t.building.pressures, &storeys, w("fire_supply_mpa"), b.fire_supply_mpa.map(|m| m as f64), run_no);
        // reference boxes and ceilings: a list written replaces them all (`[]` removes
        // them); unwritten, those of the earlier runs stay whole
        if w("ref_obstacles") || w("ref_ifc_path") || !current {
            t.building.ref_boxes = b.ref_obstacles.clone();
            t.building.ref_ifc_boxes = rb.ifc_boxes;
            t.building.ref_ifc_owner = rb.ifc_owner.clone();
            t.building.ref_coverings = b.ref_coverings.clone();
            t.building.ref_slabs = b.ref_slabs.clone();
            t.building.ref_run = (!b.ref_obstacles.is_empty() || !b.ref_coverings.is_empty()).then_some(run_no);
            t.building.unread = if rb.ifc_unreadable > 0 { vec![(b.ref_ifc_path.clone().unwrap_or_else(|| "참조 IFC".to_string()), rb.ifc_unreadable)] } else { Vec::new() };
        }
        // 남는 층, once, on the model as the run left it
        let extra = (!current).then(|| (0..model.levels.len()).filter(|l| !range.contains(l) && model.elements.iter().any(|e| e.level == *l)).collect());
        t.log.push(LogEntry {
            run_no,
            time: crate::platform::unix_time_secs(),
            brief: written_keys(rb),
            kept_levels: rb.kept_levels,
            issues: issues.to_vec(),
            notes: notes.to_vec(),
            extra,
            storeys,
        });
        t
    }

    /// CLEAR leaves the storey itself (including its number and drawings) in
    /// place. Only its run assignments end. References apply to the building
    /// while it still has a brief, and kept_levels counts physical storeys.
    pub fn clear_assignments(&mut self, level: Option<usize>) {
        // Keep the journal (including run numbers) for later runs on this
        // project. A record without storeys cannot supply live issues.
        let keep = |l: usize| level.is_some_and(|gone| l != gone);
        self.rows.retain(|r| keep(r.level));
        if self.rows.is_empty() {
            self.building = Building::default();
        }
        let remove = |v: &mut Vec<usize>| v.retain(|&l| keep(l));
        for list in [&mut self.building.budgets, &mut self.building.targets, &mut self.building.pressures] {
            list.retain_mut(|s| {
                remove(&mut s.levels);
                !s.levels.is_empty()
            });
        }
        for entry in &mut self.log {
            remove(&mut entry.storeys);
            if let Some(extra) = &mut entry.extra {
                remove(extra);
            }
            entry.issues.retain(|issue| issue.level.is_none_or(keep));
        }
    }

    /// Existing table callers remove one storey. The last row may be below the
    /// removed storey, so the storey list must reach at least the deleted index.
    #[cfg(test)]
    pub fn without_level(&mut self, i: usize) {
        self.renumber(&crate::undo::LevelMap::removed(i + 1, i));
    }

    /// Storey numbers moved by storeys added or removed (2f 1.5, 2e 4.1, undo-spec 1.1).
    /// Rows, tie-ins, plan obstacles, the storeys of each building value and the log's
    /// storeys move; a gone storey's row goes with its tie-ins and obstacles.
    pub fn renumber(&mut self, to: &crate::undo::LevelMap) {
        let map = |l: usize| to.get(l);
        self.rows.retain(|r| map(r.level).is_some());
        for r in &mut self.rows {
            r.level = map(r.level).unwrap_or(r.level);
            for x in &mut r.tie_ins {
                if let Some(n) = map(x.level) {
                    x.level = n;
                }
            }
            for x in &mut r.external_obstacles {
                if let Some(n) = map(x.level) {
                    x.level = n;
                }
            }
        }
        self.rows.sort_by_key(|r| r.level);
        let move_list = |v: &mut Vec<usize>| *v = v.iter().filter_map(|&l| map(l)).collect();
        for list in [&mut self.building.budgets, &mut self.building.targets, &mut self.building.pressures] {
            for s in list.iter_mut() {
                move_list(&mut s.levels);
            }
            list.retain(|s| !s.levels.is_empty());
        }
        for e in &mut self.log {
            e.kept_levels = (0..e.kept_levels).filter(|&l| map(l).is_some()).count();
            move_list(&mut e.storeys);
            if let Some(x) = e.extra.as_mut() {
                move_list(x);
            }
            to.move_issues(&mut e.issues);
        }
    }

    /// The boxes scoring and placement look at: the reference boxes, then each row's
    /// plan obstacles from the floor of its storey to the floor of the next.
    pub fn obstacles(&self, p: &Project) -> Vec<Box3> {
        let mut out = self.building.ref_boxes.clone();
        for r in &self.rows {
            for o in &r.external_obstacles {
                let (z0, h) = p.levels.get(o.level).map_or((o.level as f32 * r.floor_height_mm, r.floor_height_mm), |l| (l.elev, l.height));
                let b = ([o.cx - o.hw, o.cy - o.hd, z0], [o.cx + o.hw, o.cy + o.hd, z0 + h]);
                if !out.contains(&b) {
                    out.push(b);
                }
            }
        }
        out
    }

    /// The name of each box of [`RunTable::obstacles`] by where it came from.
    pub fn obstacle_names(&self, n: usize) -> Vec<String> {
        let refs = self.building.ref_boxes.len();
        let direct = refs.saturating_sub(self.building.ref_ifc_boxes);
        (0..n)
            .map(|k| match k {
                k if k < direct => format!("브리프 장애물 {}", k + 1),
                k if k < refs => format!("참조 IFC 장애물 {}", crate::bimcheck::ifc_number(&self.building.ref_ifc_owner, self.building.ref_ifc_boxes, k - direct)),
                k => format!("브리프 평면 장애물 {}", k - refs + 1),
            })
            .collect()
    }

    fn selected(list: &[Share], highest: bool) -> Option<&Share> {
        list.iter().filter(|s| s.value.is_some()).max_by(|a,b| {
            a.given.cmp(&b.given).then_with(|| {
                let ord = a.value.unwrap_or_default().total_cmp(&b.value.unwrap_or_default());
                if highest { ord } else { ord.reverse() }
            })
        })
    }

    pub fn target(&self) -> Option<&Share> {
        Self::selected(&self.building.targets, true)
    }

    pub fn pressure(&self) -> Option<&Share> {
        Self::selected(&self.building.pressures, false)
    }

    /// The last surviving run, reconstructed from its original inputs and the
    /// rows that still belong to it. The building values remain shared.
    pub fn report_brief(&self) -> Option<ResolvedBrief> {
        let run = self.last_run()?;
        let entry = self.log.iter().find(|e| e.run_no == run)?;
        let (mut row, _, _, _) = self.groups().into_iter().find(|g| g.2 == run)?;
        let mut rb = crate::brief::parse_brief_bytes(entry.brief.as_bytes()).unwrap_or_default();
        if !rb.explicit.contains("project_name") {
            if let Some(preset) = row.preset { rb.brief.project_name = BimProgramBrief::from_preset(preset).project_name; }
        }
        let levels = self.rows.iter().filter(|r| r.run_no == run).map(|r| r.level).collect::<Vec<_>>();
        row.brief.level = entry.storeys.iter().copied().find(|l| levels.contains(l)).unwrap_or(levels[0]);
        row.brief.levels = levels.len();
        row.brief.project_name = rb.brief.project_name;
        row.brief.natural_text = rb.brief.natural_text;
        row.brief.underlay_path = rb.brief.underlay_path;
        row.brief.ref_ifc_path = rb.brief.ref_ifc_path;
        row.brief.ref_obstacles = self.building.ref_boxes.clone();
        row.brief.ref_coverings = self.building.ref_coverings.clone();
        row.brief.ref_slabs = self.building.ref_slabs.clone();
        row.brief.target_score = self.target().and_then(|v| v.value).unwrap_or(row.brief.target_score as f64) as f32;
        row.brief.fire_supply_mpa = self.pressure().and_then(|v| v.value).map(|x| x as f32);
        row.brief.budget_krw = self.building.budgets.iter().find(|x| x.levels.contains(&row.brief.level)).and_then(|x| x.value);
        rb.brief = row.brief;
        rb.base = Some(if entry.extra.is_some() { crate::brief::BriefBase::New } else { crate::brief::BriefBase::Current });
        rb.preset = row.preset;
        rb.made_levels = row.made_levels;
        rb.kept_levels = entry.kept_levels;
        rb.ifc_boxes = self.building.ref_ifc_boxes;
        rb.ifc_unreadable = self.unread_total();
        Some(rb)
    }

    pub fn unread_total(&self) -> usize {
        self.building.unread.iter().map(|x| x.1).sum()
    }

    /// The lines built from the table each time it is scored (2f 1.3): boxes of an
    /// earlier run still used.
    pub fn notes(&self) -> Vec<String> {
        let mut out = Vec::new();
        let (n, c) = (self.building.ref_boxes.len(), self.building.ref_coverings.len());
        if let (Some(r), Some(last)) = (self.building.ref_run, self.last_run()) {
            if r != last && n + c > 0 {
                out.push(if c > 0 { format!("앞 실행의 참조 상자 {n}개와 천장 {c}개를 계속 씀") } else { format!("앞 실행의 참조 상자 {n}개를 계속 씀") });
            }
        }
        out
    }

    /// The issues of the runs while their storeys remain: one on a storey while the row
    /// is still the run's, one with no storey while the run has a row.
    pub fn live_issues(&self) -> Vec<crate::bimcheck::PipelineIssue> {
        let mut out = Vec::new();
        for e in &self.log {
            for i in &e.issues {
                let keep = match i.level {
                    Some(l) => self.row(l).is_some_and(|r| r.run_no == e.run_no),
                    None => self.alive(e.run_no),
                };
                if keep {
                    out.push(i.clone());
                }
            }
        }
        out
    }

    /// The groups scored as one run: rows of the same run with the same values, with
    /// a brief built from them (the building's values set as the table has them).
    pub fn groups(&self) -> Vec<(ResolvedBrief, Storeys, usize, Vec<usize>)> {
        let mut out: Vec<(ResolvedBrief, Storeys, usize, Vec<usize>)> = Vec::new();
        let same = |a: &Row, b: &Row| {
            let strip = |r: &Row| Row { level: 0, made: false, tie_ins: Vec::new(), external_obstacles: Vec::new(), risers: Vec::new(), empty_cells: Vec::new(), ..r.clone() };
            strip(a) == strip(b)
        };
        let mut done: Vec<bool> = vec![false; self.rows.len()];
        for i in 0..self.rows.len() {
            if done[i] {
                continue;
            }
            let first = &self.rows[i];
            let mut members: Vec<&Row> = Vec::new();
            for (j, r) in self.rows.iter().enumerate().skip(i) {
                if !done[j] && same(first, r) {
                    done[j] = true;
                    members.push(r);
                }
            }
            let levels = Storeys(members.iter().map(|r| r.level).collect());
            let made: Vec<usize> = members.iter().filter(|r| r.made).map(|r| r.level).collect();
            let mut b = BimProgramBrief {
                level: levels.lowest().unwrap_or(0),
                levels: levels.len(),
                width_mm: first.width_mm,
                depth_mm: first.depth_mm,
                rooms_x: first.rooms_x,
                rooms_y: first.rooms_y,
                corridor_mm: first.corridor_mm,
                terminal_spacing_mm: first.terminal_spacing_mm,
                floor_height_mm: first.floor_height_mm,
                cmh_per_terminal: first.cmh_per_terminal,
                room_usage: first.room_usage,
                engineering: first.engineering.clone(),
                include_duct: first.include_duct,
                include_pipe: first.include_pipe,
                include_tray: first.include_tray,
                include_sleeves: first.include_sleeves,
                tie_ins: members.iter().flat_map(|r| r.tie_ins.iter().cloned()).collect(),
                external_obstacles: members.iter().flat_map(|r| r.external_obstacles.iter().copied()).collect(),
                ..BimProgramBrief::default()
            };
            b.budget_krw = None;
            b.fire_supply_mpa = None;
            b.ref_obstacles = Vec::new();
            let mut rb = ResolvedBrief { brief: b, base: Some(crate::brief::BriefBase::Current), preset: first.preset.as_deref().and_then(crate::autobim::BriefPreset::from_id), ..ResolvedBrief::default() };
            if first.spacing_given {
                rb.explicit.insert("terminal_spacing_mm".into());
            }
            rb.made_levels = if made.is_empty() { vec![usize::MAX] } else { made.clone() };
            out.push((rb, levels, first.run_no, made));
        }
        out.sort_by_key(|g| g.1.lowest().unwrap_or(0));
        out
    }
}
