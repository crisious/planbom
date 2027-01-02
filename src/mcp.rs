//! Embedded MCP (Model Context Protocol) JSON-RPC 2.0 server over stdio.
//! Desktop-only (`#[cfg(not(target_arch = "wasm32"))]`).
//! Allows external AI agents (Claude Code, Codex, Antigravity) to inspect the
//! model, run PlanScript transactions, run engineering checks, inspect BOM,
//! render offscreen 2D/3D PNG snapshots, and load/save projects or export DXF.

use crate::model::*;
use crate::planscript;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::path::Path;

mod protocol;
mod bridge;
pub use bridge::*;
pub(crate) use protocol::{effect,Effect,tool_error};
use protocol::*;
pub const NO_WINDOW: &str = "열린 창 없음, 메모리에만 있음";

#[derive(Clone)]
pub struct McpServer {
    pub dirty: bool,
    pub running: bool,
    pub out: Option<std::path::PathBuf>,
    pub proj: Project,
    pub cur_level: usize,
    pub selected: Vec<u64>,
    undo_stack: Vec<UndoEntry>,
    redo_stack: Vec<UndoEntry>,
    pub sandbox_mode: bool,
    pub sandbox_allow_write: bool,
    /// The last automatic design run kept with the model (item 2).
    pub run: Option<std::sync::Arc<crate::autobim::RunRecord>>,
    /// The project's file, kept in `Whole` undo entries (the App's bridge sets it).
    pub file: Option<std::path::PathBuf>,
    /// The App's view shown (0 when standalone): undo and redo follow it.
    pub cur_view: usize,
    /// Only a live window requires a renderable view on open.
    pub(crate) live_editor: bool,
    /// The storeys the last undo or redo added or took out, for the App's windows.
    pub moved: Option<crate::undo::LevelMap>,
    /// The last tool replaced the whole project (a new model, an IFC, a file, or the
    /// undo or redo of one): the App's bridge swaps it in like a file it opens (2c
    /// records-0).
    pub replaced: bool,
    /// A new step dropped a branch or displaced an older model in the App history.
    pub(crate) dropped_history: bool,
}

impl McpServer {
    pub fn new(mut proj: Project) -> Self {
        // an empty or start-up model is a model of its own (5A-1 review A1)
        proj.ensure_guid();
        Self {
            proj,
            cur_level: 0,
            selected: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            sandbox_mode: false,
            sandbox_allow_write: true,
            run: None,
            file: None,
            cur_view: 0,
            live_editor: false, dirty:false, running:false, out: None,
            moved: None,
            replaced: false,
            dropped_history: false,
        }
    }

    pub fn new_sandbox(proj: Project, allow_write: bool) -> Self {
        Self {
            proj,
            cur_level: 0,
            selected: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            sandbox_mode: true,
            sandbox_allow_write: allow_write,
            run: None,
            file: None,
            cur_view: 0,
            live_editor: false, dirty:false, running:false, out: None,
            moved: None,
            replaced: false,
            dropped_history: false,
        }
    }

    fn snapshot(&mut self) {
        self.push_undo(UndoEntry::Elements(self.proj.elements.clone(), self.proj.next_id));
    }

    /// Undo step with the elements, storeys, views and run record (tools that add
    /// storeys, 2c 3.1).
    fn snapshot_model(&mut self) {
        self.push_undo(UndoEntry::Model(Box::new(crate::model::ModelSnap::of(&self.proj, self.run.clone()))));
    }

    /// Undo step with the whole project, its path and record (a model that replaces
    /// the project: `import_ifc`, a `base=new` run).
    fn snapshot_whole(&mut self) {
        self.push_undo(UndoEntry::Whole(Box::new(self.proj.clone()), self.file.clone(), self.run.clone()));
        self.replaced = true;
    }

    /// The undo and redo lists, taken out (the App's bridge lends its own, 3.3).
    pub fn take_stacks(&mut self) -> (Vec<UndoEntry>, Vec<UndoEntry>) {
        (std::mem::take(&mut self.undo_stack), std::mem::take(&mut self.redo_stack))
    }

    pub fn set_stacks(&mut self, undo: Vec<UndoEntry>, redo: Vec<UndoEntry>) {
        self.undo_stack = undo;
        self.redo_stack = redo;
    }

    fn push_undo(&mut self, e: UndoEntry) {
        self.dropped_history |= e.push_on(&mut self.undo_stack, &mut self.redo_stack);
    }

    /// Put an undo entry back and return the state it replaced.
    fn restore(&mut self, e: UndoEntry) -> Result<UndoEntry, UndoEntry> {
        Ok(match e {
            e @ (UndoEntry::Elements(..) | UndoEntry::Model(..) | UndoEntry::Quantity(..)) => {
                let map = e.map(&self.proj);
                let back = e.try_swap_into(&mut self.proj, crate::model::UndoSide { cur_view: &mut self.cur_view, run: &mut self.run })?;
                self.moved = Some(map);
                self.cur_level = map.get(self.cur_level).unwrap_or(self.cur_level).min(self.proj.levels.len().saturating_sub(1));
                let ids: std::collections::BTreeSet<u64> = self.proj.elements.iter().map(|e| e.id).collect();
                self.selected.retain(|i| ids.contains(i));
                back
            }
            UndoEntry::Whole(p, f, r) => {
                self.replaced = true;
                let cur = std::mem::replace(&mut self.proj, *p);
                let run = std::mem::replace(&mut self.run, r);
                let file = std::mem::replace(&mut self.file, f);
                self.cur_level = self.cur_level.min(self.proj.levels.len().saturating_sub(1));
                self.selected.clear();
                UndoEntry::Whole(Box::new(cur), file, run)
            }
        })
    }

    pub(crate) fn call_tool(&mut self, name: &str, args: &Value) -> Result<Value, (i32, String)> {
        self.replaced = false;
        self.dropped_history = false;
        self.moved = None;
        let def = definition(name).ok_or_else(|| (-32602, format!("Unknown tool: {name}")))?;
        self.validate(def, args)?;
        match name {
            "evaluate_bim_gates" => Ok(self.tool_evaluate_bim_gates()),
            "run_auto_bim_macro" => Ok(self.tool_run_auto_bim_macro(args)?),
            "run_autonomous_bim" => Ok(self.tool_run_autonomous_bim(args)?),
            "get_model_summary" => Ok(self.tool_model_summary()),
            "list_elements" => Ok(self.tool_list_elements(args)),
            "get_selection" => Ok(self.tool_get_selection()),
            "select_elements" => Ok(self.tool_select_elements(args)),
            "export_planscript" => Ok(self.tool_export_planscript(args)),
            "export_step" => Ok(self.tool_export_step(args)),
            "run_planscript" => Ok(self.tool_run_planscript(args)),
            "undo" | "redo" => {
                let undo = name == "undo";
                let entry = if undo { self.undo_stack.pop() } else { self.redo_stack.pop() };
                let ok = if let Some(e) = entry {
                    let back = match self.restore(e) {
                        Ok(back) => back,
                        Err(entry) => {
                            if undo { self.undo_stack.push(entry); } else { self.redo_stack.push(entry); }
                            return Err((-32000, "CAD history mismatch. The step and history were kept.".into()));
                        }
                    };
                    if undo { self.redo_stack.push(back); } else { self.undo_stack.push(back); }
                    true
                } else {
                    false
                };
                if !ok {return Ok(json!({"ok":false,"error":format!("{name}: 되돌릴 기록이 없습니다.")}));}
                Ok(json!({ "ok": ok, "element_count": self.proj.elements.len() }))
            }
            "run_engineering_checks" => Ok(self.tool_engineering_checks()),
            "get_bom_schedule" => Ok(self.tool_bom_schedule()),
            "render_viewport_png" => self.tool_render_png(args),
            "load_project" => self.load_file(args),
            "import_ifc" => self.import_ifc_tool(args),
            "save_project" => self.save_file(args),
            "export_dxf" => {
                let level = int_arg(args,"level").map_or(self.cur_level, |x| x as usize);
                let scale = self.proj.views.iter().find(|v| v.level==level).map_or(100.,|v|v.scale as f32);
                let plan = crate::dxfout::plan(&self.proj,&compute_joins(&self.proj),level,&self.proj.name,scale,&|_|true);
                let count:usize = plan.cats.iter().map(|c|c.1).sum();
                if count==0 {return Err((-32602,"그릴 요소가 있는 층을 고르세요.".into()));}
                Ok(json!({"layers":plan.layers,"element_count":count,"level":level,"dxf":plan.text}))
            }
            "route_tie_in" => {
                check_args("route_tie_in", args, TIE_IN_ARGS)?;
                // brief-11: the same words as the brief's tie_ins
                let word = args.get("kind").and_then(|v| v.as_str()).unwrap_or("pipe");
                let kind = crate::autoroute::TieInKind::from_word(word).ok_or_else(|| (-32602, format!("route_tie_in 인수 문제 1건: `kind` \"{word}\": duct, pipe, tray (덕트, 배관, 트레이) 가운데 하나여야 함")))?;
                let level = int_arg(args, "level").unwrap_or(self.cur_level as u64) as usize;
                if level >= self.proj.levels.len() {
                    return Err((-32602, format!("route_tie_in 인수 문제 1건: `level` {level}: 모델의 층은 0~{}", self.proj.levels.len().saturating_sub(1))));
                }
                let x_mm = args.get("x_mm").and_then(|v| v.as_f64()).ok_or((-32602, "Missing 'x_mm'".into()))? as f32;
                let y_mm = args.get("y_mm").and_then(|v| v.as_f64()).ok_or((-32602, "Missing 'y_mm'".into()))? as f32;
                let elev_mm = args.get("elev_mm").and_then(|v| v.as_f64()).unwrap_or(2800.0) as f32;
                let size_mm = args.get("size_mm").and_then(|v| v.as_f64()).unwrap_or(150.0) as f32;
                let clearance_mm = args.get("clearance_mm").and_then(|v| v.as_f64()).unwrap_or(100.0) as f32;
                let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("TIE-IN-1").to_string();
                let target = crate::autoroute::TieInPoint { name, kind, level, x_mm, y_mm, elev_mm, size_mm };
                // on a copy: the model, selection and undo change only when it worked
                let mut p = self.proj.clone();
                let rep = crate::autoroute::route_tie_in(&mut p, &target, &[], clearance_mm).map_err(|e| (-32000, e))?;
                self.commit(p, false);
                Ok(json!({ "created_segments": rep.created, "blocked_segments": rep.blocked }))
            }
            "create_multi_story_shaft" => {
                check_args("create_multi_story_shaft", args, SHAFT_ARGS)?;
                let at = int_arg(args, "level").map(|n| n as usize);
                if at.is_some_and(|l| l >= self.proj.levels.len()) {
                    return Err((-32602, "level에 지정한 층이 없습니다".into()));
                }
                let levels = int_arg(args, "levels").map_or_else(
                    || crate::autobim::shaft_storeys(&self.proj, at).len().clamp(1, 50), |n| n as usize);
                let shaft_x_mm = args.get("shaft_x_mm").and_then(|v| v.as_f64()).unwrap_or(2000.0) as f32;
                let shaft_y_mm = args.get("shaft_y_mm").and_then(|v| v.as_f64()).unwrap_or(2000.0) as f32;
                let mut p = self.proj.clone();
                let mut place = |x| match at {
                    Some(_) => crate::autobim::macro_multi_story_shaft_in(&mut p, at, levels, x, shaft_y_mm),
                    None => crate::autobim::macro_multi_story_shaft(&mut p, levels, x, shaft_y_mm),
                };
                // Only an omitted position is a layout choice. Never move an
                // explicit anchor or bypass a conflicting existing landing.
                let pitch = crate::autobim::SHAFT_DUCT_WIDTH + crate::autobim::SHAFT_CLEARANCE;
                let automatic = args.get("shaft_x_mm").is_none() && args.get("shaft_y_mm").is_none();
                let msg = place(shaft_x_mm).or_else(|first| {
                    if !automatic || self.proj.elements.iter().filter_map(crate::mepnet::run_of).any(|r|
                        r.riser && r.out.is_some_and(|o| (o.x - shaft_x_mm).abs() < pitch * 0.5
                            && (o.y - shaft_y_mm).abs() <= 2. * pitch)) {
                        return Err(first);
                    }
                    for x in [shaft_x_mm + pitch, shaft_x_mm - pitch] {
                        if let Ok(mut msg) = place(x) {
                            msg.text.push_str(&format!(". 기본 위치 대신 옆 자리 사용 ({first})"));
                            return Ok(msg);
                        }
                    }
                    Err(first)
                }).map_err(|e| (-32000, e))?;
                let names = crate::autobim::shaft_level_names(&p, at, levels).map_err(|e| (-32000, e))?;
                self.commit(p, true);
                Ok(json!({ "ok": true, "message": msg.text, "levels": levels, "level_names": names, "element_count": self.proj.elements.len() }))
            }
            "export_pdf_plot" => {
                check_args("export_pdf_plot", args, PDF_ARGS)?;
                let mut opts = crate::pdfplot::PdfPlotExtOptions::default();
                if let Some(name) = args.get("project_name").and_then(|v| v.as_str()) {
                    opts.project_name = name.to_string();
                }
                let flag = |k: &str| args.get(k).and_then(|v| v.as_bool());
                if let Some(v) = flag("include_sections") {
                    opts.include_sections = v;
                }
                if let Some(v) = flag("include_mech_detail") {
                    opts.include_mech_detail = v;
                }
                if let Some(v) = flag("include_spool_iso") {
                    opts.include_spool_iso = v;
                }
                if let Some(v) = flag("include_sld") {
                    opts.include_sld = v;
                }
                if let Some(n) = int_arg(args, "max_spool_sheets") {
                    opts.max_spool_sheets = n as usize;
                }
                if let Some(mode) = args.get("text_mode").and_then(|v| v.as_str()) {
                    opts.text_mode = crate::pdfplot::PdfPlotExtOptions::text_mode_of(mode);
                }
                let out = crate::pdfplot::export_pdf(&self.proj, &opts);
                Ok(json!({
                    "pages": out.sheets.len(),
                    "sheets": out.sheets.iter().map(|s| s.title.clone()).collect::<Vec<_>>(),
                    "notes": out.notes,
                    "bytes": out.bytes.len(),
                    "pdf_base64": base64_encode(&out.bytes)
                }))
            }
            "analyze_fab_spools" => {
                let report = crate::fabspool::analyze_fab_spools(&self.proj);
                let iso_views = crate::fabspool::build_spool_iso_views(&self.proj, &report);
                // 5A-3 (review, later 9): the CSV text of an MCP answer is read by a
                // program, so it has no U+FEFF; a file written from it gets one back
                let csv = crate::fabspool::export_spool_schedule_csv(&self.proj).trim_start_matches('\u{FEFF}').to_string();
                Ok(json!({
                    "duct_spools": report.duct_spools,
                    "pipe_spools": report.pipe_spools,
                    "fittings_count": report.fittings_count,
                    "fire_dampers_fd": report.fire_dampers_fd,
                    "seismic_braces_transverse": report.seismic_braces_transverse,
                    "seismic_braces_longitudinal": report.seismic_braces_longitudinal,
                    "four_way":report.four_way,"brace_runs":report.brace_runs,"nonfire_runs":report.nonfire_runs,
                    "nonfire_transverse":report.nonfire_transverse,"nonfire_longitudinal":report.nonfire_longitudinal,
                    "damper_note":report.damper_note,"fitting_counts":report.fitting_counts,"coverage":report.coverage,
                    "sprinkler_heads_needed": report.sprinkler_heads_needed,
                    "sprinkler_heads_present": report.sprinkler_heads_present,
                    "sprinkler_coverage_status": report.sprinkler_coverage_status.code(),
                    "sprinkler_coverage_label": report.sprinkler_coverage_status.label(),
                    "coverage_zones_checked": report.coverage_zones_checked,
                    "coverage_levels_not_checked": report.coverage_levels_not_checked,
                    "coverage_note": report.coverage_note,
                    "csv_bytes": csv.len(),
                    "iso_view_count": iso_views.len(),
                    "csv": csv
                }))
            }
            "export_kestimate_c3r" => {
                let cfg = crate::kestimate::EstimateConfig::default();
                let est = crate::kestimate::compute_korean_estimate(&self.proj, &cfg);
                let name = &self.out_name(args);
                let c3r_xml = crate::kestimate::export_c3r_xml(&est, name);
                let sched = crate::kestimate::build_project_4d_schedule(&self.proj);
                Ok(json!({
                    "basis":est.basis,
                    "lines": est.lines.len(),
                    "direct_material": est.summary.direct_material,
                    "direct_labor": est.summary.direct_labor,
                    "direct_expense": est.summary.direct_expense,
                    "grand_total": est.summary.grand_total,
                    "c3r_xml": c3r_xml,
                    "schedule_4d": {
                        "basis":sched.basis,
                        "total_duration_days": sched.total_duration_days,
                        "total_person_days": sched.total_person_days,
                        "peak_crew_size": sched.peak_crew_size,
                        "total_spools": sched.total_spools,
                        "task_count": sched.tasks.len()
                    }
                }))
            }
            "export_openbim_ifc4" => {
                // 5A-1 review A1: whatever set the model, no GlobalId is written from an empty GUID
                self.proj.ensure_guid();
                let name = &self.out_name(args);
                let (ifc, no_length) = crate::openbim::export_ifc4_report(&self.proj, name);
                let topo = crate::openbim::inspect_ifc4_topology(&ifc);
                Ok(json!({
                    "ifc4": ifc,
                    "bytes": ifc.len(),
                    // 5A-1 review B5: runs with no length are not written; say which
                    "not_exported": { "count": no_length.len(), "ids": no_length, "why": "평면 길이가 1 mm보다 짧은 벽, 덕트, 배관, 트레이" },
                    "topology": topo
                }))
            }
            "export_openbim_bcf" => {
                self.proj.ensure_guid();
                let card=crate::autobim::score_current(&self.proj,self.run.as_deref());
                let issues=crate::openbim::issues_from_defects(&self.proj,&card.defects,&format!("{}.ifc",self.out_name(args)));
                let bytes = crate::openbim::export_bcf_zip(&issues).map_err(|e| (-32000, format!("BCF ZIP을 만들지 못함: {e}")))?;
                Ok(json!({
                    "issue_count": issues.len(),"note":if issues.is_empty(){"결함 없음"}else{"점수표 결함"},
                    // stage 5 O9: at most 50 issues; how many there were
                    "defect_count": card.defects.len(),"cut":crate::openbim::bcf_cut_note(card.defects.len()),
                    "bytes": bytes.len(),
                    "bcfzip_base64": base64_encode(&bytes)
                }))
            }
            "diff_revisions" => {
                let bytes = input_file(args,"old_path","old_planbom_json",false)?;
                let old_proj=read_project(&bytes).map_err(|e|(-32602,e))?;
                let rep = crate::revdiff::compare_projects_ve(&old_proj, &self.proj);
                let markdown = crate::revdiff::format_revision_ve_markdown(&rep);
                Ok(json!({
                    "basis": rep.basis,
                    "delta_krw": rep.delta_krw,
                    "delta_pct": rep.delta_pct,
                    "trade_deltas": rep.trade_deltas,
                    "highlight_3d_ids": rep.highlight_3d_ids,
                    "markdown": markdown
                }))
            }
            "build_delivery_zip" => {
                // mcp-1: the run record's scorecard and inputs, not a plain rescoring
                let name = args.get("project_name").and_then(|v| v.as_str());
                let pkg = crate::autobim::package_current(&self.proj, name, self.run.as_deref(), "MCP delivery zip");
                let zip_bytes = crate::autobim::build_delivery_zip(&pkg).map_err(|e| (-32000, format!("납품 ZIP을 만들지 못함: {e}")))?;
                let entries: Vec<&str> = pkg.files.iter().map(|(n, _)| n.as_str()).collect();
                let mut out = crate::autobim::card_json(&pkg.scorecard, true);
                out["file_count"] = json!(pkg.files.len());
                out["zip_bytes"] = json!(zip_bytes.len());
                out["entries"] = json!(entries);
                out["zip_base64"] = json!(base64_encode(&zip_bytes));
                Ok(out)
            }
            "compute_hvac_loads" => {
                let loads = crate::hvacload::summarize_hvac_loads(&self.proj);
                let carbon = crate::hvacload::compute_embodied_carbon(&self.proj);
                Ok(json!({
                    "hvac_loads": loads.as_json(),
                    "embodied_carbon": carbon
                }))
            }
            "export_tab_report" => {
                let checks = crate::hvacload::evaluate_mech_law_checks(&self.proj);
                let csv = crate::hvacload::export_tab_balancing_csv(&self.proj).trim_start_matches('\u{FEFF}').to_string();
                Ok(json!({
                    "mech_law_checks": checks,
                    "csv_bytes": csv.len(),
                    "tab_csv": csv
                }))
            }
            "evaluate_kec_panel" => {
                // 4C W4 rule E12: omitted = the run record's supply_mode; lv / hv override it
                let mode = match args.get("supply_mode") {
                    None => None,
                    Some(v) => match v.as_str().map(crate::kecpanel::parse_supply_mode) {
                        Some(Ok(m)) => Some(m),
                        _ => return Err((-32602, format!("supply_mode {v} 확인 필요 (lv 또는 hv)"))),
                    },
                };
                let report = crate::kecpanel::evaluate_kec_project(&self.proj, mode);
                let csv = crate::kecpanel::export_kec_panel_schedule_csv(&report).trim_start_matches('\u{FEFF}').to_string();
                Ok(json!({
                    "report": report,
                    "csv_bytes": csv.len(),
                    "panel_schedule_csv": csv
                }))
            }
            "verify_nfpc103" => {
                // Omitted: default pressure, flagged as assumed. Given: used as is (<= 0 is not evaluable).
                let source_mpa = match args.get("source_mpa") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(v.as_f64().ok_or((-32602, "'source_mpa' must be a number".to_string()))? as f32),
                };
                let nfpc = crate::nfpc::evaluate_project_nfpc103(&self.proj, source_mpa);
                let sanitary = crate::nfpc::evaluate_project_sanitary_units(&self.proj);
                Ok(json!({
                    "nfpc103": nfpc,
                    "sanitary": sanitary
                }))
            }
            "export_cobie24" => {
                let name = &self.out_name(args);
                let created_on = args
                    .get("created_on")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .unwrap_or_else(crate::openbim::cobie_created_on_now);
                self.proj.ensure_guid();
                // stage 5 O8: contact and site for this export only (the model is not changed)
                let mut proj = std::borrow::Cow::Borrowed(&self.proj);
                for key in ["email", "company", "phone", "category", "site_name"] {
                    if let Some(v) = args.get(key).and_then(Value::as_str) {
                        let c = &mut proj.to_mut().cobie;
                        *match key { "email" => &mut c.email, "company" => &mut c.company, "phone" => &mut c.phone, "category" => &mut c.category, _ => &mut c.site_name } = v.to_string();
                    }
                }
                if let Some(v) = args.get("include_segments").and_then(Value::as_bool) {
                    proj.to_mut().cobie.include_segments = v;
                }
                let (summary, cobie_json) = crate::openbim::export_cobie24_json(&proj, name, &created_on);
                let include_zip = args.get("include_zip").and_then(|v| v.as_bool()).unwrap_or(false);
                if include_zip {
                    let zip_bytes = crate::openbim::export_cobie24_zip(&proj, name, &created_on).map_err(|e| (-32000, format!("COBie ZIP을 만들지 못함: {e}")))?;
                    Ok(json!({
                        "summary": summary,
                        "json_bytes": cobie_json.len(),
                        "zip_bytes": zip_bytes.len(),
                        "zip_base64": base64_encode(&zip_bytes)
                    }))
                } else {
                    Ok(json!({
                        "summary": summary,
                        "json_bytes": cobie_json.len(),
                        "cobie_json": cobie_json
                    }))
                }
            }
            "import_bcf_zip" => {
                let bytes=input_file(args,"path","bcfzip_base64",true)?;
                let imp = crate::openbim::import_bcf(&bytes).map_err(|e| (-32000, format!("Invalid BCF zip: {e}")))?;
                // stage 5 O10: which selected elements this model has, by topic
                let topics: Vec<Value> = imp.topics.iter().map(|t| {
                    let mut j = crate::openbim::bcf_topic_json(t);
                    let (found, notes) = crate::openbim::bcf_attach(&self.proj, t, 0);
                    j["found_element_ids"] = json!(found);
                    j["notes"] = json!(notes);
                    j
                }).collect();
                Ok(json!({
                    "version": imp.version,
                    "topic_count": topics.len(),
                    "topics": topics,
                    "warnings": imp.warnings
                }))
            }
            "export_delivery_zip_info" => {
                let name = args.get("project_name").and_then(|v| v.as_str());
                let pkg = crate::autobim::package_current(&self.proj, name, self.run.as_deref(), "MCP delivery info");
                let zip_bytes = crate::autobim::build_delivery_zip(&pkg).map_err(|e| (-32000, format!("납품 ZIP을 만들지 못함: {e}")))?;
                let files: Vec<&str> = pkg.files.iter().map(|(n, _)| n.as_str()).collect();
                let mut out = crate::autobim::card_json(&pkg.scorecard, true);
                out["file_count"] = json!(pkg.files.len());
                out["zip_bytes"] = json!(zip_bytes.len());
                out["files"] = json!(files);
                Ok(out)
            }
            _ => Err((-32602, format!("Unknown tool: {name}"))),
        }
    }

    fn tool_model_summary(&self) -> Value {
        let mut by_cat: BTreeMap<String, usize> = BTreeMap::new();
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for e in &self.proj.elements {
            *by_cat.entry(format!("{:?}", e.cat())).or_insert(0) += 1;
            for p in self.proj.elem_points(e) {
                min_x = min_x.min(p.x);
                min_y = min_y.min(p.y);
                max_x = max_x.max(p.x);
                max_y = max_y.max(p.y);
            }
        }
        let bbox = if min_x <= max_x {
            json!({ "min": [min_x, min_y], "max": [max_x, max_y] })
        } else {
            Value::Null
        };
        json!({
            "project_name": self.proj.name,
            "levels": self.proj.levels.iter().enumerate().map(|(i, l)| json!({
                "index": i, "name": l.name, "elev_mm": l.elev, "height_mm": l.height
            })).collect::<Vec<_>>(),
            "element_count": self.proj.elements.len(),
            "by_category": by_cat,
            "file":self.file,"source":if self.live_editor {"window"}else if self.file.is_some(){"file"}else{"memory"}, "current_level": self.cur_level,
            "bbox_mm": bbox
        })
    }

    fn tool_list_elements(&self, args: &Value) -> Value {
        let level_filter = int_arg(args, "level").map(|v| v as usize);
        let cat_filter = args.get("category").and_then(|v| v.as_str()).map(|s| s.to_ascii_lowercase());
        let limit = int_arg(args, "limit").unwrap_or(200) as usize;
        let offset = int_arg(args,"offset").unwrap_or(0) as usize;
        let matching = self
            .proj
            .elements
            .iter()
            .filter(|e| level_filter.is_none_or(|lv| e.level == lv))
            .filter(|e| cat_filter.as_ref().is_none_or(|cf| format!("{:?}", e.cat()).eq_ignore_ascii_case(cf)));
        let total=matching.clone().count();
        let items:Vec<Value>=matching.skip(offset).take(limit)
            .map(|e| {
                json!({
                    "id": e.id,
                    "level": e.level,
                    "category": format!("{:?}", e.cat()),
                    "mark": e.mark,
                    "describe": e.describe(),
                })
            })
            .collect();
        json!({"offset":offset,"total":total,"next_offset":(offset.saturating_add(items.len()) < total).then(|| offset+items.len()), "count": items.len(), "elements": items })
    }

    fn tool_get_selection(&self) -> Value {
        let items: Vec<Value> = self
            .selected
            .iter()
            .filter_map(|id| self.proj.elements.iter().find(|e| e.id == *id))
            .map(|e| {
                let pts: Vec<[f32; 2]> = self.proj.elem_points(e).into_iter().map(|p| [p.x, p.y]).collect();
                json!({
                    "id": e.id,
                    "level": e.level,
                    "category": format!("{:?}", e.cat()),
                    "mark": e.mark,
                    "describe": e.describe(),
                    "points_mm": pts
                })
            })
            .collect();
        json!({ "count": items.len(), "ids": self.selected, "elements": items })
    }

    fn tool_select_elements(&mut self, args: &Value) -> Value {
        let ids: Vec<u64> = args
            .get("ids")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(int_of)
                    .filter(|id| self.proj.elements.iter().any(|e| e.id == *id))
                    .collect()
            })
            .unwrap_or_default();
        self.selected = ids.clone();
        json!({ "ok": true, "selected_count": ids.len(), "ids": ids })
    }

    fn tool_export_planscript(&self, args: &Value) -> Value {
        let level = int_arg(args, "level").map(|v| v as usize);
        let script = planscript::export_planscript(&self.proj, level);
        let line_count = script.lines().filter(|l| !l.trim().is_empty() && !l.trim().starts_with('#')).count();
        json!({ "ok": true, "level": level, "lines": line_count,"omitted_items":planscript::omissions(&self.proj), "script": script })
    }

    fn tool_export_step(&self, args: &Value) -> Value {
        let level = int_arg(args, "level").map(|v| v as usize);
        let step = crate::stepout::export_project_step(&self.proj, level);
        let solids = step.matches("FACETED_BREP('").count();
        let bytes = step.len();
        json!({ "ok": true, "level": level, "solids": solids, "bytes": bytes, "step": step })
    }

    fn tool_run_planscript(&mut self, args: &Value) -> Value {
        let script = args.get("script").and_then(|v| v.as_str()).unwrap_or("");
        let dry_run = args.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false);
        let partial=args["partial"]==true;
        let mut working;
        let host=if dry_run||!planscript::history(script).is_empty(){working=self.clone();&mut working}else{&mut *self};
        for back in planscript::history(script) {
            match host.call_tool(if back{"undo"}else{"redo"},&json!({})){
                Ok(v) if v["ok"]==false=>return v,Err((_,e))=>return json!({"ok":false,"error":e}),_=>{}
            }
        }
        let prev=planscript::preview_script_with(&host.proj,host.cur_level,script,host.run.as_deref());
        let action=planscript::commit_script(&host.proj,host.cur_view,host.run.clone(),&prev,partial);
        let accepted=action.is_ok();
        let reason=action.as_ref().err().cloned();
        if !dry_run {
            if let Ok(entry)=action{
                if let Some(entry)=entry {
                    host.push_undo(entry);
                    prev.update_record(&host.proj,&mut host.run);
                    host.proj=prev.proj;
                    host.selected.retain(|id|host.proj.get(*id).is_some());
                }
                host.cur_level=prev.active_level;
                if host.proj.views.get(host.cur_view).is_none_or(|v|v.level!=host.cur_level){if let Some(i)=host.proj.views.iter().position(|v|v.level==host.cur_level){host.cur_view=i;}}
                if prev.req_undo+prev.req_redo>0 {let done=host.clone();*self=done;}
            }
        }
        let results=prev.outcomes.iter().map(|o|{
            let command=o.raw.split_whitespace().next().unwrap_or_default().to_uppercase();
            let artifact=o.artifact.as_ref().map(|a|{
                let mut data=json!({"file_name":a.name,"bytes":a.bytes.len(),"mime":a.mime});
                let (key,body)=if a.mime=="application/pdf"{("base64",base64_encode(&a.bytes))}else{("text",String::from_utf8_lossy(&a.bytes).to_string())};
                data[key]=Value::String(body);
                data
            });
            json!({"line":o.line_no,"command":command,"ok":o.ok,"warn":o.warn,"message":o.message,"basis":null,"artifact":artifact})
        }).collect::<Vec<_>>();
        let errors: Vec<Value> = prev
            .outcomes
            .iter()
            .filter(|o| !o.ok)
            .map(|o| json!({ "line": o.line_no, "raw": o.raw, "error": o.message }))
            .collect();
        json!({
            "ok":accepted,"applied":accepted&&!dry_run,"error":reason,"results":results,
            "dry_run": dry_run,
            "summary": prev.delta.summary(),
            "added": prev.delta.added,
            "modified": prev.delta.modified,
            "deleted": prev.delta.deleted,
            "ok_count": prev.ok_count,
            "err_count": prev.err_count,
            "errors": errors,
            // what each line that worked said (BIMCHECK scores with the run record)
            "messages": prev.outcomes.iter().filter(|o| o.ok && !o.message.is_empty()).map(|o| json!({ "line": o.line_no, "message": o.message })).collect::<Vec<_>>(),
        })
    }

    fn tool_engineering_checks(&self) -> Value {
        let network=crate::mepnet::connectivity(&self.proj);
        let open_ends=network.open_ends.len();
        let cfg=self.run.as_ref().map(|r|r.check_cfg.clone()).unwrap_or_default();
        let clashes=crate::bimcheck::engineering_clashes(&self.proj,&cfg);
        let clash_total=clashes.len();
        let clash_items:Vec<_>=clashes.iter().take(200).map(|c|{
            let elems:Vec<_>=[c.a,c.b].into_iter().filter_map(|w|match w{crate::clash::Who::Own(id)=>self.proj.get(id),_=>None}).collect();
            let ids=elems.iter().map(|e|e.id).collect::<Vec<_>>();
            let classes=elems.iter().filter_map(|e|crate::mepnet::run_of(e).map(|r|r.class)).collect::<Vec<_>>();
            json!({"depth_mm":c.depth,"point_mm":c.middle(),"level":c.level,"ids":ids,"element_ids":ids,
            "same_system":classes.len()==2&&classes[0]==classes[1],"elements":elems.iter().map(|e|json!({"id":e.id,"kind":format!("{:?}",e.cat()),"mark":e.mark})).collect::<Vec<_>>()})
        }).collect();
        let penetrations=crate::mepeng::wall_sleeves(&self.proj,50.);
        let covered=penetrations.iter().filter(|g|self.proj.elements.iter().any(|e|e.level==g.op.level&&matches!(e.kind,Kind::Text{p,..} if g.near_marker(p))&&crate::mepeng::bwo_marker_ids(&e.note).is_some_and(|(wall,ids)|wall==g.op.wall_id&&g.services.iter().all(|i|ids.contains(i))))).count();
        let limits=crate::airflow::Limits::default();
        let air=crate::airflow::compute(&self.proj,&limits);
        use crate::airflow::State;
        let checked=air.ducts.iter().filter(|d|d.measured()).count();
        let mut counts=json!({"ok":0,"fast":0,"lossy":0,"slow":0,"noair":0,"undetermined":0,"unfed":0});
        let mut ducts=vec![];let mut problems=vec![];let mut over=0;
        for d in &air.ducts{
            let state=format!("{:?}",d.state).to_ascii_lowercase();
            counts[&state]=json!(counts[&state].as_u64().unwrap_or(0)+1);
            let row=json!({"id":d.id,"level":d.level,"w":d.w,"h":d.h,"flow_cmh":(!d.source.is_empty()).then_some(d.flow),"v_ms":(!d.source.is_empty()).then_some(d.v),"r_pa_m":(!d.source.is_empty()).then_some(d.r),"basis":d.basis(),"trace_state":format!("{:?}",d.trace_state).to_ascii_lowercase(),"state":state,"suggest":d.suggest});
            if ducts.len()<200{ducts.push(row.clone());}
            if matches!(d.state,State::Fast|State::Lossy){over+=1;if problems.len()<200{problems.push(row);}}
        }
        let sm = crate::autoroute::sheet_metal_summary(&self.proj);
        let hydro=crate::mepeng::analyze_hydronics(&self.proj,&Default::default());
        let tc=crate::mepeng::TrayConfig::default();
        let trays=crate::mepeng::analyze_cable_trays(&self.proj,&tc);
        let esp=crate::airflow::esp_for(&self.proj,&air);
        json!({
            "hydronic_basis":crate::mepeng::hydronic_basis(&hydro),"hydronics":hydro,
            "tray_basis":crate::mepeng::tray_basis(&trays,tc.cable_area_mm2),
            "duct_esp":esp,"hydronic_paths":crate::mepeng::analyze_critical_index_runs(&self.proj,&Default::default()),
            "clash": { "count": clash_total, "total":clash_total,"shown":clash_items.len(),"truncated":clash_total>200,"items": clash_items },
            "wall_penetrations":{"total":penetrations.len(),"with_sleeve":covered,"missing":penetrations.len()-covered},
            "airflow": {
                "checked_ducts":checked,"limits":{"v_max":limits.v_max,"v_min":limits.v_min,"r_max":limits.r_max},"counts":counts,
                "status":if checked==0{"not_evaluated"}else{"evaluated"},"over":(checked>0).then_some(over),
                "problems":problems,"ducts":ducts,"total":air.ducts.len(),"shown":ducts.len(),"truncated":air.ducts.len()>200,
                "loose_terminals":air.loose.iter().take(200).collect::<Vec<_>>(),
                "unassessed": air.ducts.iter().filter(|d| !d.measured()).take(200).map(|d| json!({"id": d.id,"reason": d.state.name() })).collect::<Vec<_>>(),
                "supply_bounds": air.bounds.iter().take(200).map(|b| json!({
                    "sources": b.sources, "demand_cmh": b.demand, "max_served_velocity_cmh": b.velocity,
                    "max_served_cmh": b.both, "min_shortfall_cmh": (b.demand - b.both).max(0.0)
                })).collect::<Vec<_>>(),
                "total_ducts_in_model": self.proj.elements.iter().filter(|e| e.cat() == Cat::Duct).count()
            },
            "drawcheck": { "open_mep_ends": open_ends,"total":open_ends,"shown":open_ends.min(200),"truncated":open_ends>200,
                "open_ends":network.open_ends.iter().take(200).map(|(id,level,p)|json!({"id":id,"level":level,"point_mm":[p.x,p.y]})).collect::<Vec<_>>(),
                "unserved":network.unserved.iter().flat_map(|x|&x.3).take(200).collect::<Vec<_>>(), "element_count": self.proj.elements.len() },
            "sheet_metal": {
                "basis":sm.basis,
                "duct_count": sm.duct_count,
                "area_m2": sm.total_area_m2,
                "weight_kg": sm.total_weight_kg,
                "flanges": sm.total_flanges,
                "hangers": sm.total_hangers,
                "by_gauge_kg": sm.by_gauge_kg
            }
        })
    }

    fn tool_bom_schedule(&self) -> Value {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut lengths_mm: BTreeMap<String, f64> = BTreeMap::new();
        for e in &self.proj.elements {
            let k = format!("{:?}", e.cat());
            *counts.entry(k.clone()).or_insert(0) += 1;
            if let Some((a, b)) = e.ends() {
                *lengths_mm.entry(k).or_insert(0.0) += f64::from(a.dist(b));
            }
        }
        let drawn = lengths_mm.clone();
        let mut riser_lengths = BTreeMap::new();
        let mut risers = Vec::new();
        for l in crate::mepnet::riser_links(&self.proj) {
            let key = format!("{:?}", l.class.kind());
            *riser_lengths.entry(key.clone()).or_insert(0.) += f64::from(l.len_mm);
            *lengths_mm.entry(key).or_default() += f64::from(l.len_mm);
            risers.push(json!({"lower": l.lower, "upper": l.upper, "system": l.class.label(),
                "length_mm": l.len_mm, "width_mm": l.w, "height_mm": l.h}));
        }
        let mut drops = BTreeMap::new();
        for l in crate::mepnet::vertical_links(&self.proj) {
            *drops.entry(format!("{:?}", l.class.kind())).or_insert(0.) += f64::from(l.len_mm());
        }
        let sm = crate::autoroute::sheet_metal_summary(&self.proj);
        json!({
            "project": self.proj.name,
            "counts": counts,
            "drawn_lengths_mm": drawn,
            "riser_lengths_mm": riser_lengths,
            "risers": risers,
            "within_storey_links_mm": drops,
            "lengths_mm": lengths_mm,
            "sheet_metal": {
                "basis":sm.basis,
                "duct_count": sm.duct_count,
                "total_area_m2": sm.total_area_m2,
                "total_weight_kg": sm.total_weight_kg,
                "total_flanges": sm.total_flanges,
                "total_hangers": sm.total_hangers,
                "by_gauge_kg": sm.by_gauge_kg
            }
        })
    }

    /// The scorecard with the run record (or none: first reason `브리프 없이 채점함`),
    /// under the names every output uses.
    fn tool_evaluate_bim_gates(&self) -> Value {
        let card = crate::autobim::score_current(&self.proj, self.run.as_deref());
        let mut out = crate::bimcheck::scorecard_value(&card);
        if let (Some(o), Value::Object(names)) = (out.as_object_mut(), crate::autobim::card_json(&card, true)) {
            o.remove("total_score");
            o.remove("grade");
            o.remove("verdict");
            o.extend(names);
        }
        out
    }

    fn tool_run_auto_bim_macro(&mut self, args: &Value) -> Result<Value, (i32, String)> {
        check_args("run_auto_bim_macro", args, MACRO_ARGS)?;
        let macro_name = args.get("macro").and_then(|v| v.as_str()).unwrap_or("");
        // records-7: an argument another macro uses is refused, not dropped
        let uses = |m: &str| MACRO_USES.iter().find(|(n, _)| *n == m).map_or(&[][..], |(_, u)| *u);
        let unused: Vec<String> = args
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.as_str())
            .filter(|k| *k != "macro" && *k != "level" && !uses(macro_name).contains(k))
            .map(|k| {
                let by: Vec<&str> = MACRO_USES.iter().filter(|(_, u)| u.contains(&k)).map(|(n, _)| *n).collect();
                format!("{k}는 {}에서만 씀", by.join(", "))
            })
            .collect();
        if !unused.is_empty() {
            return Err((-32602, format!("run_auto_bim_macro 인수 문제 {}건: {}", unused.len(), unused.join(" / "))));
        }
        let level = int_arg(args, "level")
            .map(|v| v as usize)
            .unwrap_or(self.cur_level);
        // on a copy: the model, selection, undo and redo change only when it worked
        let mut proj = self.proj.clone();
        let msg = match macro_name {
            "zone_floor" => {
                let w = args.get("width_mm").and_then(|v| v.as_f64()).unwrap_or(24_000.0) as f32;
                let d = args.get("depth_mm").and_then(|v| v.as_f64()).unwrap_or(16_000.0) as f32;
                let rx = int_arg(args, "rooms_x").unwrap_or(3) as usize;
                let ry = int_arg(args, "rooms_y").unwrap_or(2) as usize;
                let corr = args.get("corridor_mm").and_then(|v| v.as_f64()).unwrap_or(2_400.0) as f32;
                crate::autobim::macro_zone_floor(&mut proj, level, w, d, rx, ry, corr)
            }
            "auto_terminals" => {
                let spacing = args.get("spacing_mm").and_then(|v| v.as_f64()).unwrap_or(4_000.0) as f32;
                let num = |k: &str| -> Result<Option<f32>, String> {
                    match args.get(k) {
                        None => Ok(None),
                        Some(v) => v.as_f64().map(|x| Some(x as f32)).ok_or_else(|| format!("{k}는 숫자여야 합니다")),
                    }
                };
                match num("cmh").and_then(|cmh| Ok((cmh, num("cfm")?))).and_then(|(cmh, cfm)| crate::autobim::terminal_cmh(cmh, cfm)) {
                    Ok(q) => crate::autobim::macro_auto_terminals(&mut proj, level, spacing, q),
                    Err(e) => Err(e),
                }
            }
            "auto_mep_system" => {
                let duct = args.get("include_duct").and_then(|v| v.as_bool()).unwrap_or(true);
                let pipe = args.get("include_pipe").and_then(|v| v.as_bool()).unwrap_or(true);
                let tray = args.get("include_tray").and_then(|v| v.as_bool()).unwrap_or(true);
                crate::autobim::macro_auto_mep_system(&mut proj, level, duct, pipe, tray)
            }
            "auto_sleeves" => crate::autobim::macro_auto_sleeves(&mut proj, Some(level)),
            other => Err(format!("Unknown macro: {other}")),
        };
        match msg {
            Ok(summary) => {
                let changed = self.commit(proj, true);
                let text = if changed { summary.text } else { format!("{} (바뀐 것 없음)", summary.text) };
                Ok(json!({ "ok": true, "summary": text, "warn": summary.warn, "changed": changed, "element_count": self.proj.elements.len() }))
            }
            Err(err) => Err((-32602, err)),
        }
    }

    /// Take a model made on a copy: one undo step (whole, with levels, or the elements),
    /// then the model; the selection keeps what still exists.
    /// The name exports use (records-3): the tool's `project_name`, then the run
    /// record's order (see [`crate::autobim::package_name`]), then the project's name.
    fn out_name(&self, args: &Value) -> String {
        let arg = args.get("project_name").and_then(|v| v.as_str());
        match self.run.as_deref() {
            Some(r) => crate::autobim::package_name(arg, &self.proj, &r.brief),
            None => arg.filter(|a| !a.trim().is_empty()).unwrap_or(&self.proj.name).to_string(),
        }
    }

    /// Stage 5 decision 8: `import_ifc` again, with what it could not read.
    fn import_ifc_tool(&mut self, args: &Value) -> Result<Value, (i32, String)> {
        let bytes = input_file(args, "path", "ifc", false)?;
        let text = String::from_utf8_lossy(&bytes);
        let (p, report) = crate::openbim::import_ifc_report(&text).map_err(|e| (-32000, format!("IFC를 읽지 못함: {e}")))?;
        if self.live_editor && self.dirty && args["discard_changes"] != true {
            return Err((-32602, "저장하지 않은 변경이 있습니다. 먼저 저장하거나 discard_changes:true를 주세요.".into()));
        }
        let p = crate::app::prepare_editor_project(p).map_err(|e| (-32000, e))?;
        self.snapshot_whole();
        self.proj = p;
        self.run = None;
        self.file = None;
        self.selected.clear();
        self.cur_view = 0;
        self.cur_level = self.proj.views.first().map_or(0, |v| v.level);
        self.dirty = true;
        Ok(json!({ "ok": true, "element_count": self.proj.elements.len(), "report": report, "summary": report.summary() }))
    }

    /// Take a new model; `false` (no undo step, the redo list kept) when it is the same
    /// as the current one (records-6).
    fn commit(&mut self, p: Project, whole: bool) -> bool {
        if crate::app::same_content(&p, &self.proj) {
            return false;
        }
        if whole {
            self.snapshot_model();
        } else {
            self.snapshot();
        }
        self.proj = p;
        let ids: std::collections::BTreeSet<u64> = self.proj.elements.iter().map(|e| e.id).collect();
        self.selected.retain(|i| ids.contains(i));
        self.cur_level = self.cur_level.min(self.proj.levels.len().saturating_sub(1));
        true
    }

    /// Read and check the brief of `run_autonomous_bim` (`brief` object or `text`, and
    /// an optional top-level `base`); every problem comes back as one -32602 message.
    fn autonomous_brief(&self, args: &Value) -> Result<crate::brief::ResolvedBrief, (i32, String)> {
        use crate::brief::BriefBase;
        check_args("run_autonomous_bim", args, AUTONOMOUS_ARGS)?;
        if args["offline_mode"]==false {return Err((-32602,"offline_mode는 true로 두거나 생략하세요. AI는 앱의 스튜디오에서만 켤 수 있습니다.".into()));}
        if self.sandbox_mode && (["underlay_path","raster_png_path","ref_ifc_path"].iter().any(|k|args["brief"].get(*k).is_some()) || args["text"].as_str().is_some_and(|s|s.trim_start().starts_with('{'))){
            return Err((-32602,"샌드박스에서는 참조 파일 없이 brief 객체나 문장을 주세요.".into()));
        }
        let bad = |problems: Vec<String>| (-32602, format!("브리프 문제 {}건: {}", problems.len(), problems.join(" / ")));
        let mut rb = match (args.get("brief"), args.get("text")) {
            (Some(_), Some(_)) => return Err(bad(vec!["brief와 text 중 하나만 주세요".to_string()])),
            (Some(b), None) => crate::brief::brief_from_value(b).map_err(|e| {
                // brief-16: the files it names in the same list, as the CLI does
                let mut p = e.problems;
                if let Some(o) = b.as_object() {
                    p.extend(crate::brief::reference_file_problems_of(o, None));
                }
                bad(p)
            })?,
            (None, Some(Value::String(t))) => crate::brief::parse_brief_text(t).map_err(|e| bad(e.problems))?,
            (None, Some(_)) => return Err(bad(vec!["text는 문자열이어야 합니다".to_string()])),
            (None, None) => return Err(bad(vec!["brief(객체)나 text(문장)가 필요합니다".to_string()])),
        };
        let outer = match args.get("base") {
            None => None,
            Some(Value::String(s)) if s == "new" => Some(BriefBase::New),
            Some(Value::String(s)) if s == "current" => Some(BriefBase::Current),
            Some(v) => return Err(bad(vec![format!("base {v}: \"new\" 또는 \"current\"여야 합니다")])),
        };
        // mcp-21: two different bases are not guessed between
        if let (Some(o), Some(inner)) = (outer, rb.base) {
            if o != inner {
                return Err(bad(vec![format!("brief.base {:?}와 base {:?}가 다름: 하나만 주거나 같게 주세요", inner, o).to_lowercase()]));
            }
        }
        if outer.is_some() {
            rb.base = outer;
            rb.explicit.insert("base".to_string());
        }
        // 2c 2.5: anything a blank project does not have asks for a base
        let lost = self.lost_with_new();
        if rb.base.is_none() && !lost.is_empty() {
            return Err(bad(vec![format!(
                "모델에 빈 프로젝트와 다른 것({})이 있어 base가 필요합니다: \"new\"는 빈 모델에서 새로 만들어 현재 모델 전체를 바꾸고 (undo로 되돌림), \"current\"는 현재 모델 위에 설계를 더합니다",
                lost.join(", ")
            )]));
        }
        crate::brief::finish_references(&mut rb, None, Some(&self.proj)).map_err(|e| bad(e.problems))?;
        Ok(rb)
    }

    /// What the project has that a blank one does not (2c 2.5): what a `base=new` result
    /// leaves out.
    fn lost_with_new(&self) -> Vec<String> {
        let (p, blank) = (&self.proj, Project::blank());
        // a new project made in either language is as untouched as one made in this one
        let untouched = p.levels.len() == blank.levels.len() && p.levels.iter().zip(&blank.levels).zip([["1층", "Level 1"], ["2층", "Level 2"]]).all(|((l, b), names)| names.contains(&l.name.as_str()) && l.elev.to_bits() == b.elev.to_bits() && l.height.to_bits() == b.height.to_bits());
        let mut out = Vec::new();
        if !p.elements.is_empty() {
            out.push(format!("요소 {}개", p.elements.len()));
        }
        if !untouched {
            out.push(format!("층 {}개", p.levels.len()));
        }
        for (n, what) in [(p.prices.len(), "단가"), (p.underlays.len(), "밑그림"), (p.nwlinks.len(), "링크"), (p.parts.len(), "부품"), (p.cad_qty.len(), "CAD 물량")] {
            if n > 0 {
                out.push(format!("{what} {n}개"));
            }
        }
        if p.bom_draft.is_some() {
            out.push("BOM 초안".to_string());
        }
        let views = own_views(p);
        if views > 0 {
            out.push(format!("직접 만든 뷰 {views}개"));
        }
        if !["새 프로젝트", "New Project"].contains(&p.name.as_str()) {
            out.push(format!("프로젝트 이름 `{}`", p.name));
        }
        out
    }

    fn tool_run_autonomous_bim(&mut self, args: &Value) -> Result<Value, (i32, String)> {
        let rb = self.autonomous_brief(args)?;
        // 2c 2.5: what a new model leaves out, said with the result
        let lost = if rb.base == Some(crate::brief::BriefBase::Current) { Vec::new() } else { self.lost_with_new() };
        let offline_mode = match args.get("offline_mode") {
            None => true,
            Some(v) => v.as_bool().ok_or((-32602, "offline_mode는 true/false여야 합니다".to_string()))?,
        };
        let cfg = crate::autobim::AutoBimConfig { offline_mode, ..crate::autobim::AutoBimConfig::default() };
        let base = if rb.base == Some(crate::brief::BriefBase::Current) { self.proj.clone() } else { Project::blank() };
        let res = crate::autobim::run_autonomous_bim_loop(&base, &rb, &cfg, None);
        let raw = args.get("text").and_then(Value::as_str).map(str::to_string).or_else(|| args.get("brief").map(Value::to_string));
        let issues: Vec<String> = res.issues.iter().map(|i| i.line(&res.project)).collect();
        let (built, passed, summary, notes, unparsed) = (res.built, res.passed, res.summary.clone(), res.notes.clone(), res.brief.unparsed.clone());
        let (initial, mut fin) = (res.initial_score, res.final_score);
        let mut passed = passed;
        let mut notes = notes;
        let mut summary = summary;
        let mut card = res.scorecard.clone();
        let mut changed = built;
        if built {
            // the model, its record, the selection and the undo step change together; on
            // the current model the earlier runs stay in the record (1.1)
            let rec = crate::autobim::RunRecord::of(&res, raw, &crate::bimcheck::BimCheckConfig::default()).finish();
            card = rec.scorecard.clone();
            // 2d 1.2: the answer's summary, score and pass follow the bundle's one card
            summary = rec.summary.clone();
            fin = card.total_score;
            passed = card.verdict == crate::bimcheck::Verdict::Pass;
            // 2d 1.4 (records-7): the same model and the same conditions: no step
            // 2f 1: the table's rows and building values are the conditions
            let same_conds = self.run.as_deref().is_some_and(|r| r.brief.brief == rec.brief.brief && r.brief.base == rec.brief.base && r.levels == rec.levels) && self.proj.run_table.same_conds(&res.project.run_table);
            let no_table = |p: &Project| Project { run_table: Default::default(), ..p.clone() };
            if same_conds && crate::app::same_content(&no_table(&res.project), &no_table(&self.proj)) {
                changed = false;
                summary = format!("바뀐 것 없음: {summary}");
            } else if rb.base == Some(crate::brief::BriefBase::Current) {
                // 2c 3.1: on the current model only the model part changes
                let had = self.proj.underlays.len();
                let e = self.proj.take_model(res.project, had, self.run.clone());
                self.push_undo(e);
            } else {
                // 2c records-0: a new model is not the file that was open
                self.snapshot_whole();
                self.proj = res.project;
                self.file = None;
            }
            if changed {
                self.run = Some(std::sync::Arc::new(rec));
            }
            self.cur_level = self.cur_level.min(self.proj.levels.len().saturating_sub(1));
            if changed {
                self.selected.clear();
            }
        }
        if built && !lost.is_empty() {
            let line = format!("{}는 이 결과에 없음. UNDO로 돌아갑니다", lost.join(", "));
            summary = format!("{summary} | {line}");
            notes.insert(0, line);
        }
        let mut out = crate::autobim::card_json(&card, built);
        for (k, v) in [
            ("ok", json!(built)),
            ("built", json!(built)),
            ("changed", json!(changed)),
            ("passed", json!(passed)),
            ("initial_score", if built { json!(initial) } else { Value::Null }),
            ("final_score", if built { json!(fin) } else { Value::Null }),
            ("summary", json!(summary)),
            ("issues", json!(issues)),
            ("notes", json!(notes)),
            ("unparsed", json!(unparsed)),
            ("element_count", json!(self.proj.elements.len())),
        ] {
            out[k] = v;
        }
        Ok(out)
    }

    fn tool_render_png(&self, args: &Value) -> Result<Value, (i32, String)> {
        let width = int_arg(args, "width").unwrap_or(640) as usize;
        let height = int_arg(args, "height").unwrap_or(480) as usize;
        let png_bytes = crate::autobim::render_plan_png(&self.proj, self.cur_level, width, height);
        Ok(json!({"width":width,"height":height,"image":base64_encode(&png_bytes)}))
    }
}

/// Views the user made or named: not one of the kinds every storey gets, a second one of
/// its kind, or without the name the program gives it (in either language, also under a
/// name the storey had before).
fn own_views(p: &Project) -> usize {
    let mut seen = std::collections::BTreeSet::new();
    let usual = |v: &ViewDef| match (v.disc, v.ceiling) {
        (Discipline::Mech, false) => v.name.ends_with(" - HVAC"),
        (Discipline::Mech, true) => v.name.ends_with(" - 천장") || v.name.ends_with(" - Ceiling"),
        (Discipline::Plumb, false) => v.name.ends_with(" - 배관") || v.name.ends_with(" - Plumbing"),
        (Discipline::Elec, false) => v.name.ends_with(" - 전력") || v.name.ends_with(" - Power"),
        (Discipline::Coord, false) => v.name.ends_with(" - 조정") || v.name.ends_with(" - Coordination"),
        (Discipline::Arch, false) => p.levels.get(v.level).is_some_and(|l| l.name == v.name) || p.views.iter().any(|o| o.level == v.level && o.name.starts_with(&format!("{} - ", v.name))),
        _ => false,
    };
    p.views.iter().filter(|v| !seen.insert((v.level, format!("{:?}", v.disc), v.ceiling)) || !usual(v)).count()
}

/// The tool a JSON-RPC request calls (`tools/call`), if any.
pub fn request_tool(raw: &str) -> Option<String> {
    let v: Value = serde_json::from_str(raw).ok()?;
    (v.get("method")?.as_str()? == "tools/call").then(|| v.get("params")?.get("name")?.as_str().map(str::to_string)).flatten()
}

/// Type and range of one tool argument (item 3).
#[derive(Clone, Copy, Debug)]
enum ArgT {
    Int(i64, i64),
    Num(f64, f64),
    /// 0, or a number in the range.
    ZeroOr(f64, f64),
    Bool,
    /// A string; one of these when the list is not empty.
    Str(&'static [&'static str]),
    Obj,
}

/// One row of a tool's argument table: name, type and range, required, description.
#[derive(Clone, Copy, Debug)]
struct ArgSpec {
    name: &'static str,
    t: ArgT,
    required: bool,
    desc: &'static str,
}

const fn arg(name: &'static str, t: ArgT, desc: &'static str) -> ArgSpec {
    ArgSpec { name, t, required: false, desc }
}

const fn req(name: &'static str, t: ArgT, desc: &'static str) -> ArgSpec {
    ArgSpec { name, t, required: true, desc }
}

/// Coordinates in plan (mm).
const XY: ArgT = ArgT::Num(-1e6, 1e6);
/// A level index: the same cap as the brief (`level` 0~49).
const LEVEL: ArgT = ArgT::Int(0, 49);

const AUTONOMOUS_ARGS: &[ArgSpec] = &[
    arg("text", ArgT::Str(&[]), "Sentence or JSON text, e.g. '클린룸 28m x 18m 5x2실 디퓨저 800 CFM'"),
    arg("brief", ArgT::Obj, "The brief: every key is in this schema with its form and range; cmh_per_terminal or cfm_per_terminal (converted to CMH), not both; unknown keys are errors. Give brief or text, not both"),
    arg("base", ArgT::Str(&["new", "current"]), "new: build on a blank model and replace the current one; current: add to the current model. Must match brief.base when both are given"),
    arg("offline_mode", ArgT::Bool, "true (default): the rule pipeline only"),
];

const MACRO_ARGS: &[ArgSpec] = &[
    req("macro", ArgT::Str(&["zone_floor", "auto_terminals", "auto_mep_system", "auto_sleeves"]), "Macro to run"),
    arg("level", LEVEL, "Level index (default: the current level)"),
    arg("width_mm", ArgT::Num(4_000.0, 200_000.0), "zone_floor: width"),
    arg("depth_mm", ArgT::Num(4_000.0, 200_000.0), "zone_floor: depth"),
    arg("rooms_x", ArgT::Int(1, 10), "zone_floor: rooms across"),
    arg("rooms_y", ArgT::Int(1, 8), "zone_floor: rooms deep"),
    arg("corridor_mm", ArgT::ZeroOr(crate::brief::CORRIDOR_RANGE_MM.0 as f64, crate::brief::CORRIDOR_RANGE_MM.1 as f64), "zone_floor: corridor width (0: none)"),
    arg("spacing_mm", ArgT::Num(crate::brief::SPACING_RANGE_MM.0 as f64, crate::brief::SPACING_RANGE_MM.1 as f64), "auto_terminals: diffuser spacing"),
    arg("cmh", ArgT::Num(50.0, 5_000.0), "auto_terminals: airflow per diffuser in CMH (default 250)"),
    arg("cfm", ArgT::Num(29.5, 2_943.0), "auto_terminals: airflow per diffuser in CFM, converted to CMH; do not give with cmh"),
    arg("include_duct", ArgT::Bool, "auto_mep_system"),
    arg("include_pipe", ArgT::Bool, "auto_mep_system"),
    arg("include_tray", ArgT::Bool, "auto_mep_system"),
];

/// The arguments each macro uses besides `macro` and `level` (records-7).
const MACRO_USES: [(&str, &[&str]); 4] = [
    ("zone_floor", &["width_mm", "depth_mm", "rooms_x", "rooms_y", "corridor_mm"]),
    ("auto_terminals", &["spacing_mm", "cmh", "cfm"]),
    ("auto_mep_system", &["include_duct", "include_pipe", "include_tray"]),
    ("auto_sleeves", &[]),
];

const TIE_IN_ARGS: &[ArgSpec] = &[
    arg("name", ArgT::Str(&[]), "Tie-in name (default TIE-IN-1)"),
    arg("kind", ArgT::Str(&[]), "Service: duct, pipe or tray in any case, or 덕트, 배관, 트레이 (default pipe)"),
    arg("level", LEVEL, "Level index (default: the current level); the level must exist"),
    req("x_mm", XY, "Connection point x"),
    req("y_mm", XY, "Connection point y"),
    arg("elev_mm", ArgT::Num(0.0, 12_000.0), "Height above the level floor (default 2800)"),
    arg("size_mm", ArgT::Num(10.0, 3_000.0), "Size (default 150)"),
    arg("clearance_mm", ArgT::Num(0.0, 2_000.0), "Clearance (default 100)"),
];

/// `export_pdf_plot` (5B-2 V10): the choices of `PdfPlotExtOptions`, the same ones the
/// ribbon, PDFPLOT and the delivery package use.
const PDF_ARGS: &[ArgSpec] = &[
    arg("project_name", ArgT::Str(&[]), "Name in the title block and sheet banners"),
    arg("include_sections", ArgT::Bool, "Section sheets (default true)"),
    arg("include_mech_detail", ArgT::Bool, "Mechanical room detail (default true)"),
    arg("include_spool_iso", ArgT::Bool, "Spool isometric sheets (default true)"),
    arg("include_sld", ArgT::Bool, "Single-line diagram sheets (default true)"),
    arg("max_spool_sheets", ArgT::Int(0, 100), "Spool sheets at most (default 4; the sheet says how many spools of how many)"),
    arg("text_mode", ArgT::Str(&["outline", "ascii"]), "outline: Hangul as glyph outlines (default); ascii: Base-14 text only"),
];

const SHAFT_ARGS: &[ArgSpec] = &[
    arg("level", LEVEL, "Index of a storey in the target building"),
    arg("levels", ArgT::Int(1, 50), "Storeys (default: existing storeys of the building)"),
    arg("shaft_x_mm", XY, "Shaft x (default 2000, adjacent slot if both coordinates omitted and blocked)"),
    arg("shaft_y_mm", XY, "Shaft y (default 2000)"),
];

/// `run_autonomous_bim`'s schema (records-11): the brief's keys, forms and ranges from
/// the brief's own tables, and one of `brief` or `text`.
fn autonomous_schema() -> Value {
    let mut s = schema_of(AUTONOMOUS_ARGS);
    let mut b = crate::brief::brief_schema();
    b["description"] = s["properties"]["brief"]["description"].clone();
    s["properties"]["brief"] = b;
    s["oneOf"] = json!([{ "required": ["brief"] }, { "required": ["text"] }]);
    s
}

/// The JSON schema of an argument table (`additionalProperties: false`).
fn schema_of(spec: &[ArgSpec]) -> Value {
    let mut props = serde_json::Map::new();
    for a in spec {
        let mut p = match a.t {
            ArgT::Int(lo, hi) => json!({ "type": "integer", "minimum": lo, "maximum": hi }),
            ArgT::Num(lo, hi) => json!({ "type": "number", "minimum": lo, "maximum": hi }),
            ArgT::ZeroOr(lo, hi) => json!({ "anyOf": [{ "const": 0 }, { "type": "number", "minimum": lo, "maximum": hi }] }),
            ArgT::Bool => json!({ "type": "boolean" }),
            ArgT::Str(e) if e.is_empty() => json!({ "type": "string" }),
            ArgT::Str(e) => json!({ "type": "string", "enum": e }),
            ArgT::Obj => json!({ "type": "object" }),
        };
        p["description"] = json!(a.desc);
        props.insert(a.name.to_string(), p);
    }
    let required: Vec<&str> = spec.iter().filter(|a| a.required).map(|a| a.name).collect();
    json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false })
}

/// Check `args` against the table: unknown keys (a brief key outside `brief` is told
/// to go in it), wrong types, values out of range and missing ones, all in one -32602.
/// A whole number (`3` and `3.0` alike, records-5); `None` for anything else. Tools read
/// integers only through this (after `check_args` checked the range).
fn int_of(v: &Value) -> Option<u64> {
    let f = v.as_f64()?;
    (f.is_finite() && f.fract() == 0.0 && f >= 0.0 && f <= u64::MAX as f64).then_some(f as u64)
}

fn int_arg(args: &Value, key: &str) -> Option<u64> {
    args.get(key).and_then(int_of)
}

/// The argument table a tool is checked against, for the test that every argument its
/// listed input schema shows is known.
#[cfg(test)]
fn arg_spec(tool: &str) -> Option<&'static [ArgSpec]> {
    Some(match tool {
        "route_tie_in" => TIE_IN_ARGS,
        "create_multi_story_shaft" => SHAFT_ARGS,
        "export_pdf_plot" => PDF_ARGS,
        "run_auto_bim_macro" => MACRO_ARGS,
        "run_autonomous_bim" => AUTONOMOUS_ARGS,
        _ => return None,
    })
}

fn check_args(tool: &str, args: &Value, spec: &[ArgSpec]) -> Result<(), (i32, String)> {
    let mut problems = Vec::new();
    let empty = serde_json::Map::new();
    let obj = match args {
        Value::Object(o) => o,
        Value::Null => &empty,
        _ => return Err((-32602, format!("{tool}: 인수는 객체여야 합니다"))),
    };
    for (k, v) in obj {
        let Some(a) = spec.iter().find(|a| a.name == k) else {
            // a tool that returns a file: the protocol lists and reads path, inline and
            // overwrite itself (5B-2 fix: m14 refused them for export_pdf_plot)
            if protocol::FILE_ARGS.contains(&k.as_str()) && protocol::returns_file(tool) {
                continue;
            }
            if tool == "run_autonomous_bim" && crate::brief::BRIEF_KEYS.contains(&k.as_str()) && k != "base" {
                problems.push(format!("`{k}`은 브리프 키입니다: brief 안에 넣으세요"));
            } else {
                problems.push(format!("모르는 인수 `{k}`: 쓸 수 있는 인수는 {}", spec.iter().map(|a| a.name).collect::<Vec<_>>().join(", ")));
            }
            continue;
        };
        let bad = match (a.t, v) {
            (ArgT::Int(lo, hi), Value::Number(n)) => match n.as_f64() {
                Some(f) if f.fract() == 0.0 && f >= lo as f64 && f <= hi as f64 => None,
                Some(f) if f.fract() == 0.0 => Some(format!("{f}: {lo}~{hi}이어야 함")),
                _ => Some(format!("{n}: 정수여야 함")),
            },
            (ArgT::Num(lo, hi), Value::Number(n)) => match n.as_f64() {
                Some(f) if f.is_finite() && f >= lo && f <= hi => None,
                _ => Some(format!("{n}: {lo}~{hi}이어야 함")),
            },
            (ArgT::ZeroOr(lo, hi), Value::Number(n)) => match n.as_f64() {
                Some(f) if f == 0.0 || (f.is_finite() && f >= lo && f <= hi) => None,
                _ => Some(format!("{n}: 0 또는 {lo}~{hi}이어야 함")),
            },
            (ArgT::Bool, Value::Bool(_)) | (ArgT::Obj, Value::Object(_)) => None,
            (ArgT::Str(e), Value::String(s)) if e.is_empty() || e.contains(&s.as_str()) => None,
            (ArgT::Str(e), Value::String(s)) => Some(format!("\"{s}\": {} 중 하나여야 함", e.join(", "))),
            (t, v) => Some(format!(
                "{v}: {}여야 함",
                match t {
                    ArgT::Int(..) => "정수",
                    ArgT::Num(..) | ArgT::ZeroOr(..) => "숫자",
                    ArgT::Bool => "true 또는 false",
                    ArgT::Str(_) => "문자열",
                    ArgT::Obj => "객체",
                }
            )),
        };
        if let Some(b) = bad {
            problems.push(format!("`{k}` {b}"));
        }
    }
    for a in spec.iter().filter(|a| a.required && !obj.contains_key(a.name)) {
        problems.push(format!("`{}`이 필요함", a.name));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err((-32602, format!("{tool} 인수 문제 {}건: {}", problems.len(), problems.join(" / "))))
    }
}

fn raw_tools() -> Value {
    json!({
        "tools": [
            {
                "name": "get_model_summary",
                "description": "Return levels, category element counts, and bounding box (mm).",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "list_elements",
                "description": "List elements filtered by level/category.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "level": { "type": "integer" },
                        "category": { "type": "string" },
                        "limit": { "type": "integer" }
                    }
                }
            },
            {
                "name": "get_selection",
                "description": "Return currently selected viewport elements (id, category, mark, coordinates).",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "select_elements",
                "description": "Set the viewport selection highlight to the given element IDs.",
                "inputSchema": {
                    "type": "object",
                    "required": ["ids"],
                    "properties": {
                        "ids": { "type": "array", "items": { "type": "integer" } }
                    }
                }
            },
            {
                "name": "export_planscript",
                "description": "Serialize the model (all levels or one level) back to executable PlanScript.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "level": { "type": "integer" }
                    }
                }
            },
            {
                "name": "export_step",
                "description": "Export the 3D architectural and MEP model as an ISO-10303-21 STEP (.step) file.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "level": { "type": "integer" },
                        "path": { "type": "string" }
                    }
                }
            },
            {
                "name": "run_planscript",
                "description": "Execute or dry-run a PlanScript batch in a single Undo transaction.",
                "inputSchema": {
                    "type": "object",
                    "required": ["script"],
                    "properties": {
                        "script": { "type": "string" },
                        "dry_run": { "type": "boolean" }
                    }
                }
            },
            {
                "name": "undo",
                "description": "Undo the last PlanScript transaction.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "redo",
                "description": "Redo the last undone PlanScript transaction.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "run_engineering_checks",
                "description": "Run clash, airflow, and drawing connection checks.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "get_bom_schedule",
                "description": "Return model counts and BOM lengths_mm (drawn_lengths_mm plus riser_lengths_mm, before loss). Within-storey links are separate. Sheet metal statistics cover drawn elements.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "render_viewport_png",
                "description": "Render an offscreen 2D plan viewport PNG and return it as a base64 image block.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "width": { "type": "integer" },
                        "height": { "type": "integer" },
                        "save_path": { "type": "string" }
                    }
                }
            },
            {
                "name": "load_project",
                "description": "Load a PlanBOM JSON project file.",
                "inputSchema": {
                    "type": "object",
                    "required": ["path"],
                    "properties": { "path": { "type": "string" } }
                }
            },
            {
                "name": "save_project",
                "description": "Save the current PlanBOM project to JSON.",
                "inputSchema": {
                    "type": "object",
                    "required": ["path"],
                    "properties": { "path": { "type": "string" } }
                }
            },
            {
                "name": "export_dxf",
                "description": "Export the current plan to a DXF file.",
                "inputSchema": {
                    "type": "object",
                    "required": ["path"],
                    "properties": { "path": { "type": "string" } }
                }
            },
            {
                "name": "evaluate_bim_gates",
                "description": "Evaluate the 8 BIM quality gates (14 scored items). Returns the quality score (0-100), model_basis_pct (share of the weight checked from model values; the rest uses assumed values), the verdict (합격/조건부/미완/평가 안 됨/미달), per-item checks and defects.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "run_auto_bim_macro",
                "description": "Run a Wave 4 deterministic BIM macro (zone_floor, auto_terminals, auto_mep_system, auto_sleeves).",
                "inputSchema": schema_of(MACRO_ARGS)
            },
            {
                "name": "run_autonomous_bim",
                "description": "Run the automatic BIM design and repair loop from a brief (give brief or text, not both). Any problem in the brief is a tool error listing every problem, and the model is left unchanged. On a model with elements, base is required. Returns verdict, quality_score, model_basis_pct, issues and notes; one undo restores the previous model with its levels.",
                "inputSchema": autonomous_schema()
            },
            {
                "name": "export_pdf_plot",
                "description": "Export the drawing set (the sheets of one sheet list: plans, risers, quantity table, sections, mech detail, spool ISO, SLD) as base64, with the sheet titles and notes.",
                "inputSchema": schema_of(PDF_ARGS)
            },
            {
                "name": "analyze_fab_spools",
                "description": "Analyze fabrication spools, fittings, fire dampers, seismic braces, ISO views, and CSV schedule.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "export_kestimate_c3r",
                "description": "Export Korean 3-part cost estimate summary, PPS C3R XML, and 4D construction schedule summary.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "project_name": { "type": "string" } }
                }
            },
            {
                "name": "export_openbim_ifc4",
                "description": "Export IFC4 STEP string and topology statistics (ports, connections, property sets).",
                "inputSchema": {
                    "type": "object",
                    "properties": { "project_name": { "type": "string" } }
                }
            },
            {
                "name": "import_ifc",
                "description": "Open an IFC2x3 or IFC4 file as the project (replaces it; undo brings the old one back). Returns what could not be read: unknown systems, doors and windows without a wall, product kinds not read.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string" },
                        "ifc": { "type": "string" },
                        "discard_changes": { "type": "boolean" }
                    }
                }
            },
            {
                "name": "export_openbim_bcf",
                "description": "Export the score card defects as a BCF 2.1 issue archive (.bcfzip, base64): at most 50 issues, each with a viewpoint on its elements when they have a place. Returns issue_count, defect_count and cut.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "diff_revisions",
                "description": "Compare an older PlanBOM JSON against the current project and return VE cost deltas and markdown.",
                "inputSchema": {
                    "type": "object",
                    "required": ["old_planbom_json"],
                    "properties": { "old_planbom_json": { "type": "string" } }
                }
            },
            {
                "name": "build_delivery_zip",
                "description": "Build the standard PlanBOM delivery-package.zip and return base64 bytes and entry list.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "project_name": { "type": "string" } }
                }
            },
            {
                "name": "compute_hvac_loads",
                "description": "Estimate real rooms only (kW, CMH, LPM). USE overrides a recognized name. Unknown rooms use office assumptions. Levels without rooms are listed. Empty load totals are null. Carbon is preliminary, MEP only, factors unverified.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "export_tab_report",
                "description": "Evaluate the Korean Mechanical Equipment Law checklist (each item: missing, needs_review, form_only or not_applicable; nothing is judged met or failed from the drawing) and export the TAB balancing record as a blank form for site measurements.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "evaluate_kec_panel",
                "description": "Evaluate KEC panelboard schedules (MCCB/ELCB AT/AF, voltage drop) and export CSV schedule. Loads, circuit lengths, kA, power factors, demand factors, voltage and phase are assumed defaults, every model panel gets its own schedule with one assumed outlet circuit, loads go to the panel they reach along the power trays (else a same-floor panel with the same ZONE=, else the nearest by |dx|+|dy|), and levels with loads but no Panel get a virtual one (panel_id null). Circuits are split and phased, and cables chosen with Kt/Kg (ambient 40 C assumed); report.notices lists placement reviews (not violations). See the *Source CSV columns. report.kec_status is not_applicable (nothing electrical in the model), ok_on_assumed_values or ng_on_assumed_values; no result holds for the real installation.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "supply_mode": { "type": "string", "enum": ["lv", "hv"] } }
                }
            },
            {
                "name": "verify_nfpc103",
                "description": "NFPC 103: network checks and conditional pressure estimates. design_heads / design_heads_basis use occupancy, height, storeys and installed heads. See checks, schedule_over_table, critical_check and status_reason. No fabricated pressure. Sanitary fixture counts from entered room tags or labelled estimates. Missing flow or size is null.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "source_mpa": { "type": "number", "description": "Pressure MPa at source flowing design_heads x 80 L/min. Omit to use recorded pressure if present; 0 or less is not evaluable." } }
                }
            },
            {
                "name": "export_cobie24",
                "description": "Export COBie 2.4: 10 sheets (Contact, Facility, Floor, Space, Zone, Type, Component, System, Connection, Attribute) as JSON, or a base64 ZIP with 10 CSV files and the JSON. summary.problems counts faults of the export; summary.incomplete lists what only a person can give (contact email, company, phone, category, site_name); nothing is made up. Components are managed assets; include_segments adds duct, pipe and tray pieces and their connections. The model's contact is used unless given here (for this export only).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "project_name": { "type": "string" },
                        "include_zip": { "type": "boolean" },
                        "email": { "type": "string", "description": "Contact email (name@host.domain); written to Contact and every CreatedBy only" },
                        "company": { "type": "string" },
                        "phone": { "type": "string" },
                        "category": { "type": "string", "description": "Contact category, e.g. Designer" },
                        "site_name": { "type": "string" },
                        "include_segments": { "type": "boolean" },
                        "created_on": { "type": "string", "description": "COBie CreatedOn (ISO 8601). Default: the current UTC time, written as YYYY-MM-DDTHH:MM:SSZ. Unknown asset data (manufacturer, serial number, installation date, barcode, usable height, net area) is written as n/a." }
                    }
                }
            },
            {
                "name": "import_bcf_zip",
                "description": "Read a BCF 2.1 archive (.bcfzip, base64 or path): topics with their viewpoints (camera in mm, selected GUIDs), comments, the elements of this model each first viewpoint selects, and warnings. The file text is only returned, never run.",
                "inputSchema": {
                    "type": "object",
                    "required": ["bcfzip_base64"],
                    "properties": { "bcfzip_base64": { "type": "string" } }
                }
            },
            {
                "name": "route_tie_in",
                "description": "Route a brownfield tie-in connection (duct, pipe, or tray) with undo snapshot.",
                "inputSchema": schema_of(TIE_IN_ARGS)
            },
            {
                "name": "create_multi_story_shaft",
                "description": "Generate a vertically aligned multi-story MEP shaft across levels with undo snapshot.",
                "inputSchema": schema_of(SHAFT_ARGS)
            }
        ]
    })
}

pub fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn base64_decode(s: &str) -> Result<Vec<u8>,(i32,String)> {
    let val = |b: u8| -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::new();
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let bad = || (-32602, "base64 형식과 끝 채움 문자를 확인하세요.".to_string());
    if bytes.is_empty() || bytes.len()%4!=0 {return Err(bad());}
    for chunk in bytes.chunks_exact(4) {
        let v0=val(chunk[0]).ok_or_else(bad)?;
        let v1=val(chunk[1]).ok_or_else(bad)?;
        let v2=val(chunk[2]).unwrap_or(0);
        let v3=val(chunk[3]).unwrap_or(0);
        let n = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        out.push(((n >> 16) & 255) as u8);
        if chunk[2] != b'=' {
            out.push(((n >> 8) & 255) as u8);
        }
        if chunk[3] != b'=' {
            out.push((n & 255) as u8);
        }
    }
    if base64_encode(&out).as_bytes()!=bytes {return Err(bad());}
    Ok(out)
}

// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// 2c 2.5 (current-7): a project with storeys, prices, an underlay and a link but no
    /// element asks for a base; with base=new the result says what it leaves out.
    /// 2d 1.2 (records-1, tests-4, records-11): a run on the current model after an
    /// earlier one: the answer, the report head, the Run Summary and the trace's last line
    /// give one verdict and score; this run's own is marked.
    #[test]
    fn one_verdict_for_a_bundle_of_runs() {
        let mut srv = McpServer::new(Project::blank());
        auto_bim(&mut srv, json!({ "brief": { "preset": "office", "levels": 2, "budget_krw": 1e8 }, "base": "new" })).expect("run");
        srv.proj.elements.retain(|e| e.level != 1);
        let r = auto_bim(&mut srv, json!({ "brief": { "preset": "office", "level": 1 }, "base": "current" })).expect("run");
        let q = r["quality_score"].as_f64().unwrap();
        assert_eq!(r["verdict"], "미달", "{r}");
        assert!((r["final_score"].as_f64().unwrap() - q).abs() < 1e-3, "{r}");
        assert_eq!(r["passed"], false);
        let s = r["summary"].as_str().unwrap();
        assert!(s.contains("앞 실행과 합친 결과 판정 미달") && s.contains("이번 실행만 보면: "), "{s}");
        let rec = srv.run.clone().unwrap();
        let pkg = crate::autobim::package_current(&srv.proj, None, Some(&rec), "t");
        let file = |n: &str| pkg.files.iter().find(|f| f.0 == n).map(|f| String::from_utf8_lossy(&f.1).to_string()).unwrap();
        let rep = file("bim-verification-report.md");
        assert!(rep.contains("- **판정**: 미달"), "{rep}");
        let run_summary = rep.split("## Run Summary").nth(1).unwrap_or_default();
        assert!(run_summary.contains("앞 실행과 합친 결과 판정 미달"), "{run_summary}");
        let trace = file("agent-trace.jsonl");
        let last: Value = serde_json::from_str(trace.lines().last().unwrap()).unwrap();
        assert!((last["quality_score"].as_f64().unwrap() - q).abs() < 1e-3, "{last}");
        assert!(last["summary"].as_str().unwrap().starts_with("판정 미달"), "{last}");
    }

    /// 2d 1.3 (verdict-9): a storey the user fills after a new-model run is told, not a
    /// fault; 1.4 (records-7): the same run again on the same model adds no undo step.
    #[test]
    fn later_storeys_and_runs_that_change_nothing() {
        let mut srv = McpServer::new(Project::blank());
        auto_bim(&mut srv, json!({ "brief": {} })).expect("run");
        tool(&mut srv, "run_planscript", json!({ "script": "LEVEL \"2F\" elev=4000 h=4000" }));
        let l2 = srv.proj.levels.len() - 1;
        srv.cur_level = l2;
        tool(&mut srv, "run_planscript", json!({ "script": "WALL p1=(0,0) p2=(5000,0)\nWALL p1=(5000,0) p2=(5000,5000)" }));
        let g = tool(&mut srv, "evaluate_bim_gates", json!({}));
        let rec = srv.run.clone().unwrap();
        let card = rec.card_for(&srv.proj);
        assert!(!card.defects.iter().any(|d| d.severity == crate::bimcheck::DefectSeverity::Critical && d.message.contains("남는 층")), "{g}");
        assert!(card.verdict_reasons.iter().any(|r| r.starts_with("실행 뒤 더한 층 2F (정보")), "{:?}", card.verdict_reasons);
        // the same run twice: the second changes nothing and keeps the redo list
        let mut srv = McpServer::new(Project::blank());
        auto_bim(&mut srv, json!({ "brief": { "preset": "office" }, "base": "new" })).expect("run");
        tool(&mut srv, "run_planscript", json!({ "script": "WALL p1=(0,0) p2=(5000,0)" }));
        tool(&mut srv, "undo", json!({}));
        let r = auto_bim(&mut srv, json!({ "brief": { "preset": "office" }, "base": "new" })).expect("run");
        assert_eq!(r["changed"], false, "{r}");
        assert!(r["summary"].as_str().unwrap().starts_with("바뀐 것 없음: "));
        let redo = tool(&mut srv, "redo", json!({}));
        assert_eq!(redo["ok"], true, "{redo}");
    }

    /// cli-8: the corridor width is 0 or within its range, and the schema says so.
    #[test]
    fn corridor_width_is_zero_or_in_range() {
        let mut srv = McpServer::new(Project::blank());
        let e = srv.call_tool("run_auto_bim_macro", &json!({ "macro": "zone_floor", "corridor_mm": 6001 })).unwrap_err();
        assert!(e.1.contains("0 또는 1200~6000"), "{}", e.1);
        let tools = tools_list();
        let zf = tools["tools"].as_array().unwrap().iter().find(|t| t["name"] == "run_auto_bim_macro").unwrap();
        assert_eq!(zf["inputSchema"]["properties"]["corridor_mm"]["anyOf"][1]["minimum"], json!(1200.0));
    }

    #[test]
    fn a_project_in_use_needs_a_base() {
        let mut p = Project::blank();
        p.name = "성수 현장".into();
        p.levels = (0..4).map(|i| crate::model::Level { name: format!("현장 {}층", i + 1), elev: i as f32 * 4000.0, height: 4000.0 }).collect();
        p.make_default_views();
        p.prices.insert("WALL".into(), 1.0);
        p.prices.insert("DUCT".into(), 2.0);
        p.underlays.push(crate::underlay::Underlay { path: "a.dxf".into(), name: "a".into(), level: 0, unit_mm: 1.0, offset: [0.0, 0.0], rot_deg: 0.0, visible: true, halftone: true, snap: true, hidden_layers: vec![] });
        p.nwlinks.push(serde_json::from_value(json!({ "path": "x.nwd", "name": "x", "unit_mm": 1.0, "offset": [0.0, 0.0, 0.0] })).unwrap());
        // (5A-1 review A1: a server holds a project with a GUID; it is given here so the
        // model compared is the one the server holds)
        p.ensure_guid();
        let mut srv = McpServer::new(p.clone());
        let e = srv.call_tool("run_autonomous_bim", &json!({ "brief": { "preset": "office" } })).expect_err("needs a base");
        assert!(e.1.contains("층 4개, 단가 2개, 밑그림 1개, 링크 1개, 프로젝트 이름 `성수 현장`") && e.1.contains("base가 필요합니다"), "{}", e.1);
        assert_eq!(serde_json::to_string(&srv.proj).unwrap(), serde_json::to_string(&p).unwrap(), "nothing changed");
        let r = srv.call_tool("run_autonomous_bim", &json!({ "brief": { "preset": "office" }, "base": "new" })).unwrap();
        let v=r;
        assert_eq!(v["notes"][0], "층 4개, 단가 2개, 밑그림 1개, 링크 1개, 프로젝트 이름 `성수 현장`는 이 결과에 없음. UNDO로 돌아갑니다", "{v}");
        assert!(v["summary"].as_str().unwrap().contains(v["notes"][0].as_str().unwrap()));
        srv.call_tool("undo", &json!({})).unwrap();
        assert_eq!(serde_json::to_string(&srv.proj).unwrap(), serde_json::to_string(&p).unwrap(), "undo brings it all back");
        // a blank project needs none
        let mut blank = McpServer::new(Project::blank());
        assert!(blank.call_tool("run_autonomous_bim", &json!({ "brief": { "preset": "office" } })).is_ok());
    }

    /// `run_autonomous_bim` through `call_tool`: the JSON answer, or the error.
    fn auto_bim(srv: &mut McpServer, args: Value) -> Result<Value, (i32, String)> {
        let v = srv.call_tool("run_autonomous_bim", &args)?;
        Ok(v)
    }

    /// brief3 v8: a phrase the sentence reader does not read stops the run on the three
    /// paths with the same problems: the CLI ends with 1 and makes no output folder, MCP
    /// answers -32602 and keeps the model, the studio lists them; written as told, the
    /// sentence runs.
    #[test]
    fn unread_phrases_stop_all_three_paths_alike() {
        let dir = std::env::temp_dir().join(format!("planbom-brief3v8-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cases = [
            "사무실 28m x 18m 3개층",
            "사무실 28m x 18m 덕트 제외 안 함",
            "사무실 28m x 18m. 트레이는 필요 없습니다.",
            "병동 40m x 16m 덕트 불필요, 배관 빼지 마세요, 지상 3개층, 층고 30m",
            "오피스 24m x 16m 이름 덕트 불필요 센터",
        ];
        for (i, text) in cases.iter().enumerate() {
            let want = crate::brief::parse_brief_text(text).expect_err(text).problems;
            assert!(want[0].contains("읽지 않습니다."), "{text}: {want:?}");
            let bf = dir.join(format!("s{i}.txt"));
            std::fs::write(&bf, text).unwrap();
            let out = dir.join(format!("o{i}"));
            let code = crate::autobim::run_headless_auto_bim_cli_opts(&bf.to_string_lossy(), &out.to_string_lossy(), false).expect("cli");
            assert_eq!(code, 1, "{text}");
            assert!(!out.exists(), "{text}");
            let mut srv = McpServer::new(Project::blank());
            let before = serde_json::to_string(&srv.proj).unwrap();
            let e = auto_bim(&mut srv, json!({ "text": text, "base": "new" })).expect_err(text);
            assert_eq!(e, (-32602, format!("브리프 문제 {}건: {}", want.len(), want.join(" / "))), "{text}");
            assert_eq!(serde_json::to_string(&srv.proj).unwrap(), before, "{text}");
            let mut ui = crate::autobim::AutoBimUi::default();
            ui.brief_text = text.to_string();
            ui.parse_sentence();
            assert_eq!(ui.parse_problems, want, "{text}");
        }
        let mut srv = McpServer::new(Project::blank());
        auto_bim(&mut srv, json!({ "text": "사무실 28m x 18m 지상 3층, 트레이 제외", "base": "new" })).expect("written as told");
        let storeys: std::collections::BTreeSet<usize> = srv.proj.elements.iter().map(|e| e.level).collect();
        assert_eq!(storeys.len(), 3);
        assert!(!srv.proj.elements.iter().any(|e| matches!(e.kind, crate::model::Kind::Tray { .. })));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Any tool's answer as JSON (wrapped in `content` or not).
    fn tool(srv: &mut McpServer, name: &str, args: Value) -> Value {
        let v = srv.call_tool(name, &args).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        match v["content"][0]["text"].as_str() {
            Some(t) => serde_json::from_str(t).unwrap_or(Value::String(t.to_string())),
            None => v,
        }
    }

    /// 1.1 (records-0, tests-0): with a run record the whole building is scored; only the
    /// brief conditions and the budget are compared on the run's storeys. (가) a run on
    /// 1F, then macros on 2F and a pipe crossing a duct there; (나) a second run on 2F keeps
    /// the first run (its boxes, budget and storey height still count).
    #[test]
    fn records_score_the_whole_building_and_keep_earlier_runs() {
        let crit = |v: &Value| v["defects"].as_array().map_or(0, |d| d.iter().filter(|d| d["severity"] == "Critical").count());
        // (가)
        let mut s = McpServer::new(Project::blank());
        let r0 = auto_bim(&mut s, json!({ "brief": { "floor_height_mm": 4000 }, "base": "current" })).expect("1F");
        assert!(r0["built"] == true && s.run.is_some(), "{r0}");
        tool(&mut s, "run_auto_bim_macro", json!({ "macro": "zone_floor", "level": 1 }));
        tool(&mut s, "run_auto_bim_macro", json!({ "macro": "auto_terminals", "level": 1 }));
        s.proj.add(1, Kind::Duct { a: crate::model::p2(1000.0, 5000.0), b: crate::model::p2(9000.0, 5000.0), w: 600.0, h: 400.0, z: 3300.0, sys: crate::model::DuctSys::Supply });
        s.proj.add(1, Kind::Pipe { a: crate::model::p2(5000.0, 1000.0), b: crate::model::p2(5000.0, 9000.0), dia: 150.0, z: 3300.0, sys: crate::model::PipeSys::Fire });
        let g = tool(&mut s, "evaluate_bim_gates", json!({}));
        assert_eq!(g["verdict"], "미달", "{}", g["verdict_reasons"]);
        assert!(crit(&g) >= 1 && g["verdict_reasons"][0].as_str().unwrap_or("").starts_with("대상 밖 2층: 심각 "), "{}", g["verdict_reasons"]);
        let z = tool(&mut s, "build_delivery_zip", json!({}));
        assert_eq!(z["verdict"], "미달");
        // without the record the same model is also 미달 with the same critical faults
        let plain = crate::autobim::score_current(&s.proj, None);
        assert_eq!(plain.verdict, crate::bimcheck::Verdict::Fail);
        // (나) boxes, then 2F on the current model: the first run still counts
        for (first, cause) in [
            (json!({ "ref_obstacles": [[[0, 0, 2500], [24000, 16000, 3900]]] }), "REF_CLASH"),
            (json!({ "floor_height_mm": 3000 }), "CEILING_LOW"),
            (json!({ "budget_krw": 100_000_000 }), "BUDGET_EXCEEDED"),
        ] {
            let mut s = McpServer::new(Project::blank());
            let r1 = auto_bim(&mut s, json!({ "brief": first, "base": "new" })).expect("first");
            assert_eq!(r1["verdict"], "미달", "{first}");
            let fh = if cause == "CEILING_LOW" { 3000 } else { 3900 };
            let r2 = auto_bim(&mut s, json!({ "brief": { "level": 1, "project_name": "2층", "floor_height_mm": fh }, "base": "current" })).expect("second");
            assert_eq!(r2["verdict"], "미달", "{first}: {}", r2["verdict_reasons"]);
            assert!(r2["verdict_reasons"].to_string().contains(cause), "{first}: {}", r2["verdict_reasons"]);
            let rec = s.run.as_deref().expect("record");
            assert_eq!((rec.levels.clone(), s.proj.run_table.rows.iter().map(|r| (r.level, r.run_no)).collect::<Vec<_>>()), (crate::model::Storeys::from(1..2), vec![(0, 0), (1, 1)]), "{first}");
            for name in ["evaluate_bim_gates", "build_delivery_zip"] {
                let v = tool(&mut s, name, json!({}));
                assert!(v["verdict"] == "미달" && v["quality_score"].as_f64().map(|q| q as f32) == r2["quality_score"].as_f64().map(|q| q as f32), "{first} {name}: {v} / {}", r2["quality_score"]);
            }
        }
    }

    /// 1.2 (records-1, tests-1): what a run met is found again in the current model. Fixed
    /// by hand, a blocked route is no fault any more and no run line is counted.
    #[test]
    fn run_problems_are_found_again_in_the_model() {
        // records-1: an obstacle in the fire route; its head and pipes deleted
        let mut s = McpServer::new(Project::blank());
        let r = auto_bim(&mut s, json!({ "brief": { "external_obstacles": [{ "level": 0, "cx": 5000, "cy": 3500, "hw": 200, "hd": 200 }] } })).expect("run");
        assert_eq!(r["verdict"], "미달");
        let card = crate::autobim::score_current(&s.proj, s.run.as_deref());
        let mut gone: std::collections::BTreeSet<u64> = card.defects.iter().filter(|d| d.severity == crate::bimcheck::DefectSeverity::Critical).flat_map(|d| d.element_ids.iter().copied()).collect();
        gone.extend(s.run.as_deref().unwrap().issues.iter().flat_map(|i| i.ids.iter().copied()));
        s.proj.remove(&gone);
        // heads left without a pipe go too (the user deleted those)
        let left = crate::autobim::score_current(&s.proj, s.run.as_deref());
        let unserved: std::collections::BTreeSet<u64> = left.defects.iter().filter(|d| d.code == "MEP_UNSERVED").flat_map(|d| d.element_ids.iter().copied()).filter(|id| matches!(s.proj.get(*id).map(|e| &e.kind), Some(Kind::Sprinkler { .. }))).collect();
        s.proj.remove(&unserved);
        let g = tool(&mut s, "evaluate_bim_gates", json!({}));
        assert_eq!(crit(&g), 0, "{}", g["verdict_reasons"]);
        assert_eq!(g["verdict"], "조건부", "{}", g["verdict_reasons"]);
        assert!(!g.to_string().contains("PIPELINE_STEP_FAILED") && !g["verdict_reasons"].to_string().contains("막힘"), "{}", g["verdict_reasons"]);
        let pkg = crate::autobim::package_current(&s.proj, None, s.run.as_deref(), "t");
        let md = pkg.files.iter().find(|f| f.0 == "bim-verification-report.md").map(|f| String::from_utf8_lossy(&f.1).to_string()).unwrap();
        assert!(md.contains("조건부"), "report");
        // tests-1: the user's fix of a blocked duct, in that order
        let mut s = McpServer::new(Project::blank());
        let r = auto_bim(&mut s, json!({ "brief": { "preset": "office", "external_obstacles": [{ "level": 0, "cx": 22000, "cy": 1700, "hw": 100, "hd": 100 }] } })).expect("run");
        assert_eq!(r["verdict"], "미달");
        let fix = "DEL id=193\nDEL id=259\nTERMINAL pos=(21700,1200,2800) size=600 flow=550 sys=sa\nDUCT from=(21700,2200,3300) to=(21700,1200,3300) w=200 h=200 sys=sa";
        let p = crate::planscript::preview_script(&s.proj, 0, fix);
        assert!(p.outcomes.iter().all(|o| o.ok), "{:?}", p.outcomes.iter().map(|o| &o.message).collect::<Vec<_>>());
        s.proj = p.proj;
        let g = tool(&mut s, "evaluate_bim_gates", json!({}));
        assert_eq!((crit(&g), g["verdict"].as_str()), (0, Some("조건부")), "{}", g["verdict_reasons"]);
        assert!(!g.to_string().contains("PIPELINE_STEP_FAILED"));
    }

    fn crit(v: &Value) -> usize {
        v["defects"].as_array().map_or(0, |d| d.iter().filter(|d| d["severity"] == "Critical").count())
    }

    /// records-2, tests-2, records-3: a package of a model changed after the run has one
    /// verdict (report, Run Summary, last trace line), model notes counted again, and
    /// the name in the order argument, brief, open project (base=current), preset.
    #[test]
    fn packages_have_one_verdict_and_the_right_name() {
        let file = |pkg: &crate::autobim::DeliveryPackage, n: &str| pkg.files.iter().find(|f| f.0 == n).map(|f| String::from_utf8_lossy(&f.1).to_string()).unwrap();
        let mut s = McpServer::new(Project::blank());
        auto_bim(&mut s, json!({ "brief": { "preset": "office" } })).expect("run");
        s.proj.elements.retain(|e| !matches!(e.kind, Kind::Duct { .. }));
        let g = tool(&mut s, "evaluate_bim_gates", json!({}));
        let pkg = crate::autobim::package_current(&s.proj, None, s.run.as_deref(), "t");
        let md = file(&pkg, "bim-verification-report.md");
        let verdict = g["verdict"].as_str().unwrap().to_string();
        assert_eq!(verdict, "미달", "{}", g["verdict_reasons"]);
        assert!(md.contains(&format!("- **판정**: {verdict}")), "report");
        let run_summary = md.split("## Run Summary").nth(1).unwrap();
        assert!(run_summary.contains("실행 직후 결과: ") && run_summary.contains(&format!("지금 모델 (실행 뒤 바뀜, 다시 채점): {}", pkg.scorecard.headline())), "{run_summary}");
        let trace = file(&pkg, "agent-trace.jsonl");
        let last: Value = serde_json::from_str(trace.lines().last().unwrap()).unwrap();
        assert_eq!(last["verdict"], verdict.as_str());
        assert_eq!(last["quality_score"].as_f64().unwrap() as f32, pkg.scorecard.total_score);
        assert!(last["summary"].as_str().unwrap().starts_with("실행 뒤 모델이 바뀜, 다시 채점"));
        let before: Value = serde_json::from_str(trace.lines().rev().nth(1).unwrap()).unwrap();
        assert!(before["summary"].as_str().unwrap().starts_with("실행 직후 결과: "), "{before}");
        let links = crate::mepnet::links_summary(&crate::mepnet::vertical_links(&s.proj));
        assert!(md.contains(&format!("- {links}")), "{links}");
        // the name: argument, then the preset's
        let title = |pkg: &crate::autobim::DeliveryPackage| file(pkg, "bim-verification-report.md").lines().next().unwrap().to_string();
        let pkg = crate::autobim::package_current(&s.proj, Some("강남 A동"), s.run.as_deref(), "t");
        assert_eq!(title(&pkg), "# BIM 품질 검증 리포트: 강남 A동");
        // Written in STEP text (stage 5 O2) and read back as the same name.
        assert!(file(&pkg, "model.ifc").contains(&crate::p21::encode("강남 A동")));
        assert_eq!(crate::openbim::import_ifc(&file(&pkg, "model.ifc")).unwrap().name, "강남 A동");
        let pkg = crate::autobim::package_current(&s.proj, None, s.run.as_deref(), "t");
        assert_eq!(title(&pkg), format!("# BIM 품질 검증 리포트: {}", s.run.as_ref().unwrap().brief.brief.project_name));
        // a name in the brief
        let mut s = McpServer::new(Project::blank());
        auto_bim(&mut s, json!({ "brief": { "preset": "office", "project_name": "본관 신축" } })).expect("run");
        assert_eq!(title(&crate::autobim::package_current(&s.proj, None, s.run.as_deref(), "t")), "# BIM 품질 검증 리포트: 본관 신축");
        // base=current: the open project's name, unless an argument is given
        let mut p = Project::blank();
        p.name = "강남병원 본관".into();
        let mut s = McpServer::new(p);
        auto_bim(&mut s, json!({ "brief": { "level": 1, "floor_height_mm": 4000 }, "base": "current" })).expect("run");
        assert_eq!(title(&crate::autobim::package_current(&s.proj, None, s.run.as_deref(), "t")), "# BIM 품질 검증 리포트: 강남병원 본관");
        let z = tool(&mut s, "export_kestimate_c3r", json!({}));
        assert!(z.to_string().contains("강남병원 본관"));
        assert_eq!(title(&crate::autobim::package_current(&s.proj, Some("별관"), s.run.as_deref(), "t")), "# BIM 품질 검증 리포트: 별관");
    }

    /// records-6: a macro that changes nothing adds no undo step and keeps the redo list.
    #[test]
    fn a_macro_that_changes_nothing_keeps_redo() {
        let mut s = McpServer::new(Project::blank());
        tool(&mut s, "run_auto_bim_macro", json!({ "macro": "zone_floor", "level": 0 }));
        tool(&mut s, "run_planscript", json!({ "script": "WALL from=(0,0) to=(3000,0)" }));
        let n = s.proj.elements.len();
        assert_eq!(tool(&mut s, "undo", json!({}))["ok"], true);
        let r = tool(&mut s, "run_auto_bim_macro", json!({ "macro": "auto_sleeves", "level": 0 }));
        assert_eq!(r["changed"], false, "{r}");
        assert_eq!(tool(&mut s, "redo", json!({}))["ok"], true);
        assert_eq!(s.proj.elements.len(), n);
    }

    /// records-5: every integer argument gives the same result as `n` and as `n.0`;
    /// records-7: an argument of another macro is refused.
    #[test]
    fn integer_arguments_read_alike_and_macros_refuse_other_arguments() {
        // (5A-1 review A1: a new server gives a project its own GUID; both runs start
        // from the same one so that only the argument differs)
        let mut start = Project::blank();
        start.ensure_guid();
        let two = || {
            let mut s = McpServer::new(start.clone());
            tool(&mut s, "run_auto_bim_macro", json!({ "macro": "zone_floor", "level": 0 }));
            s
        };
        // (tool, integer argument, its value, other arguments)
        let cases: [(&str, &str, u64, Value); 12] = [
            ("create_multi_story_shaft", "levels", 3, json!({})),
            ("run_auto_bim_macro", "rooms_x", 5, json!({ "macro": "zone_floor", "rooms_y": 1, "level": 1 })),
            ("run_auto_bim_macro", "rooms_y", 1, json!({ "macro": "zone_floor", "rooms_x": 5, "level": 1 })),
            ("run_auto_bim_macro", "level", 1, json!({ "macro": "zone_floor" })),
            ("route_tie_in", "level", 1, json!({ "kind": "duct", "x_mm": 3000, "y_mm": 3000 })),
            ("list_elements", "level", 0, json!({})),
            ("list_elements", "limit", 3, json!({})),
            ("export_planscript", "level", 0, json!({})),
            ("export_step", "level", 0, json!({})),
            ("render_viewport_png", "width", 100, json!({ "height": 80 })),
            ("render_viewport_png", "height", 80, json!({ "width": 100 })),
            ("list_elements", "offset", 50, json!({})),
        ];
        for (name, key, n, rest) in cases {
            let run = |v: Value| {
                let mut s = two();
                let mut a = rest.clone();
                a[key] = v;
                let r = s.call_tool(name, &a).map(|r| r.to_string()).unwrap_or_else(|e| format!("{e:?}"));
                (r, serde_json::to_string(&s.proj).unwrap())
            };
            let (a, pa) = run(json!(n));
            let (b, pb) = run(json!(n as f64));
            assert!(!a.contains("-32602"), "{name} {key}: {a}");
            assert_eq!(a, b, "{name} {key}: {n} vs {n}.0");
            assert_eq!(pa, pb, "{name} {key}: the model");
        }
        // the shaft really has 3 storeys with 3.0
        let mut s = two();
        tool(&mut s, "create_multi_story_shaft", json!({ "levels": 3.0 }));
        assert_eq!(s.proj.levels.len(), 3);
        // records-7
        let mut s = two();
        for (args, want) in [
            (json!({ "macro": "zone_floor", "spacing_mm": 2000, "include_duct": false, "cmh": 900 }), vec!["spacing_mm는 auto_terminals에서만 씀", "include_duct는 auto_mep_system에서만 씀", "cmh는 auto_terminals에서만 씀"]),
            (json!({ "macro": "auto_mep_system", "cmh": 900, "width_mm": 30000 }), vec!["cmh는 auto_terminals에서만 씀", "width_mm는 zone_floor에서만 씀"]),
            (json!({ "macro": "auto_sleeves", "rooms_x": 2 }), vec!["rooms_x는 zone_floor에서만 씀"]),
        ] {
            let e = s.call_tool("run_auto_bim_macro", &args).unwrap_err();
            assert_eq!(e.0, -32602);
            for w in want {
                assert!(e.1.contains(w), "{} / {w}", e.1);
            }
        }
    }

    /// records-8, brief-16, brief-11: MCP refuses keys given twice anywhere in the
    /// arguments and lists missing reference files like the CLI; route_tie_in takes
    /// the brief's kind words.
    #[test]
    fn mcp_checks_the_raw_request_like_the_cli() {
        let raw = |args: &str| format!(r#"{{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{{"name":"{}","arguments":{args}}}}}"#, if args.contains("brief") { "run_autonomous_bim" } else { "create_multi_story_shaft" });
        let mut s = McpServer::new(Project::blank());
        for (args, want) in [
            (r#"{"brief":{"levels":2,"levels":3}}"#, "`brief.levels`이 두 번 나옴"),
            (r#"{"brief":{"external_obstacles":[{"level":0,"cx":3000,"cx":12000,"cy":4000,"hw":500,"hd":500}]}}"#, "`brief.external_obstacles[0].cx`이 두 번 나옴"),
            (r#"{"levels":3,"levels":5}"#, "`levels`이 두 번 나옴"),
        ] {
            let v = s.handle_json_str(&raw(args)).unwrap();
            assert_eq!(v["result"]["isError"],true,"{v}");
            assert!(v["result"]["content"][0]["text"].as_str().unwrap().contains(want), "{v}");
        }
        assert!(s.proj.elements.is_empty() && s.proj.levels.len() == 2, "nothing was made");
        // the same brief through the CLI's check and through MCP: three problems
        let brief = r#"{"width_mm":1,"foo":2,"ref_ifc_path":"nope-planbom-test.ifc"}"#;
        let mut cli = crate::brief::parse_brief_bytes(brief.as_bytes()).unwrap_err().problems;
        cli.extend(crate::brief::reference_file_problems(brief.as_bytes(), None));
        let e = auto_bim(&mut s, serde_json::from_str(&format!(r#"{{"brief":{brief}}}"#)).unwrap()).unwrap_err();
        assert_eq!(cli.len(), 3, "{cli:?}");
        assert!(e.1.starts_with("브리프 문제 3건"), "{}", e.1);
        for p in &cli {
            assert!(e.1.contains(p.as_str()), "{} / {p}", e.1);
        }
        // route_tie_in: any case and the Korean words
        let mut s = McpServer::new(Project::blank());
        tool(&mut s, "run_auto_bim_macro", json!({ "macro": "zone_floor", "level": 0 }));
        for k in ["Duct", "덕트", "PIPE"] {
            let r = s.call_tool("route_tie_in", &json!({ "kind": k, "level": 0, "x_mm": 3000, "y_mm": 3000 }));
            assert!(r.as_ref().map_or_else(|e| e.0 != -32602, |_| true), "{k}: {r:?}");
        }
        let e = s.call_tool("route_tie_in", &json!({ "kind": "ductwork", "x_mm": 3000, "y_mm": 3000 })).unwrap_err();
        assert!(e.1.contains("`kind` \"ductwork\""), "{}", e.1);
    }

    /// tests-3: with base=current the box range is the open model's target storey
    /// (1F 6000 high): z 8000~8500 on 2F is used, z 4000~4500 (1F only) is refused.
    #[test]
    fn current_model_boxes_use_its_storey_heights() {
        let mut p = Project::blank();
        p.levels[0].height = 6000.0;
        p.levels[1] = crate::model::Level { name: "2F".into(), elev: 6000.0, height: 3900.0 };
        let run = |z: [f64; 2]| {
            let mut s = McpServer::new(p.clone());
            auto_bim(&mut s, json!({ "base": "current", "brief": { "preset": "office", "level": 1, "ref_obstacles": [[[9000, 3000, z[0]], [10000, 3600, z[1]]]] } }))
        };
        let r = run([8000.0, 8500.0]).expect("the box on 2F is used");
        assert!(r["notes"].to_string().contains("장애물 상자 1개 중 건물 안 1개"), "{}", r["notes"]);
        let e = run([4000.0, 4500.0]).unwrap_err();
        assert!(e.1.contains("건물 안 0개") && e.1.contains("z 6000~9900"), "{}", e.1);
    }

    /// records-11: the schema has every brief key with its range from the brief's table
    /// (the check refuses just outside it and takes the ends), and one of brief or text.
    #[test]
    fn the_autonomous_schema_is_the_brief_check() {
        let list = tools_list();
        let t = list["tools"].as_array().unwrap().iter().find(|t| t["name"] == "run_autonomous_bim").unwrap();
        let s = &t["inputSchema"];
        assert_eq!(s["oneOf"], json!([{ "required": ["brief"] }, { "required": ["text"] }]));
        let b = &s["properties"]["brief"];
        assert_eq!(b["additionalProperties"], false);
        let props = b["properties"].as_object().unwrap();
        assert_eq!(props.len(), crate::brief::BRIEF_KEYS.len());
        for k in crate::brief::BRIEF_KEYS {
            assert!(props.contains_key(k), "{k}");
        }
        for (k, lo, hi, int) in crate::brief::BRIEF_RANGES {
            assert_eq!((props[k]["minimum"].as_f64(), props[k]["maximum"].as_f64()), (Some(lo), Some(hi)), "{k}");
            let step = if int { 1.0 } else { 0.001 };
            // the ends pass (with what the other keys need), just outside is refused
            let with = |v: f64| {
                let mut o = json!({ k: v });
                if k == "level" {
                    o["levels"] = json!(1);
                }
                if (k == "width_mm" || k == "depth_mm") && v < 10_000.0 {
                    o["rooms_x"] = json!(1);
                    o["rooms_y"] = json!(1);
                } else if k == "width_mm" || k == "depth_mm" {
                    o["terminal_spacing_mm"] = json!(10_000);
                }
                o
            };
            // (the range check takes the ends; a 4000 mm side is refused by the layout,
            // whose plant room takes the only bay, and 200 m by the zone limits, not by the range)
            for v in [lo, hi] {
                let r = crate::brief::brief_from_value(&with(v));
                let p = r.err().map(|e| e.problems).unwrap_or_default();
                assert!(!p.iter().any(|p| p.starts_with(&format!("{k} ")) || p.contains(&format!("`{k}`"))), "{k} {v}: {p:?}");
            }
            for v in [lo - step, hi + step] {
                assert!(crate::brief::brief_from_value(&with(v)).is_err(), "{k} {v} should be refused");
            }
        }
        for k in ["external_obstacles", "tie_ins"] {
            assert_eq!(props[k]["items"]["additionalProperties"], false, "{k}");
        }
        // a call the schema allows is taken; brief and text together or neither are refused
        let mut srv = McpServer::new(Project::blank());
        assert!(auto_bim(&mut srv, json!({})).is_err());
        assert!(auto_bim(&mut srv, json!({ "brief": {}, "text": "오피스" })).is_err());
    }

    /// 6.2 (tests-8): a model changed after a run is scored again, with the run's brief
    /// and reference boxes; the package carries the notes, the problems and the trace.
    #[test]
    fn different_conditions_are_a_change() {
        for (key,value) in [("budget_krw",50_000_000.0),("target_score",99.5)] {
            let mut srv=McpServer::new(Project::blank());
            let mut brief=json!({"preset":"office"});
            auto_bim(&mut srv,json!({"brief":brief,"base":"new"})).unwrap();
            brief[key]=json!(value);
            let r=auto_bim(&mut srv,json!({"brief":brief,"base":"new"})).unwrap();
            assert_eq!(r["changed"], true);
            if key=="budget_krw" {
                assert_eq!(r["verdict"], "미달");
                assert_eq!(srv.run.unwrap().scorecard.critical_defects(),1);
            } else {
                assert_eq!(srv.proj.run_table.target().unwrap().value,Some(99.5));
                assert_eq!(r["quality_score"],100.);
                assert_eq!(r["verdict"],"조건부");
                let r=auto_bim(&mut srv,json!({"brief":{"preset":"office","target_score":99.5,"fire_supply_mpa":0.1},"base":"new"})).unwrap();
                assert!(r["changed"]==true && r["verdict"]=="미달" && r["verdict_reasons"].to_string().contains("목표 99.5"));
            }
        }
    }

    #[test]
    fn a_changed_model_is_scored_again() {
        let codes = |g: &Value| -> Vec<String> { g["defects"].as_array().unwrap().iter().map(|d| d["code"].as_str().unwrap().to_string()).collect() };
        let ratio = |g: &Value, code: &str| g["checks"].as_array().unwrap().iter().find(|c| c["code"] == code).and_then(|c| c["ratio"].as_f64()).unwrap();
        // every duct deleted: more than 5 points lower and 미달
        let mut srv = McpServer::new(Project::blank());
        let r = auto_bim(&mut srv, json!({ "brief": { "preset": "office" }, "base": "new" })).expect("run");
        let q0 = r["quality_score"].as_f64().unwrap();
        let script = srv.proj.elements.iter().filter(|e| matches!(e.kind, Kind::Duct { .. })).map(|e| format!("DELETE id={}", e.id)).collect::<Vec<_>>().join("\n");
        tool(&mut srv, "run_planscript", json!({ "script": script }));
        let g = tool(&mut srv, "evaluate_bim_gates", json!({}));
        let q1 = g["quality_score"].as_f64().unwrap();
        assert!(q0 - q1 > 5.0 && g["verdict"] == "미달", "{q0} -> {q1} {}", g["verdict"]);
        let z = tool(&mut srv, "build_delivery_zip", json!({}));
        assert!(z["verdict"] == "미달" && z["quality_score"] == g["quality_score"], "{z}");
        // the run's reference boxes still count after one text is added
        let mut srv = McpServer::new(Project::blank());
        auto_bim(&mut srv, json!({ "brief": { "preset": "office", "ref_obstacles": [[[0, 0, 2500], [24000, 16000, 3900]]] }, "base": "new" })).expect("run");
        let before = tool(&mut srv, "evaluate_bim_gates", json!({}));
        tool(&mut srv, "run_planscript", json!({ "script": "TEXT p=(100,100) s=메모" }));
        let g = tool(&mut srv, "evaluate_bim_gates", json!({}));
        assert!(codes(&g).iter().any(|c| c == "REF_CLASH") && g["verdict"] == "미달", "{:?}", codes(&g));
        assert!(before["critical_defects"].as_u64().unwrap() > 0, "{before}");
        assert_eq!(g["critical_defects"], before["critical_defects"]);
        let rec = srv.run.clone().unwrap();
        let pkg = crate::autobim::package_current(&srv.proj, None, Some(&rec), "t");
        let rep = pkg.files.iter().find(|f| f.0 == "bim-verification-report.md").map(|f| String::from_utf8_lossy(&f.1).to_string()).unwrap();
        // 2d 1.2 (records-4): the model changed, so what it shows is counted again by
        // the gates; only what it cannot show is listed, under its own heading
        assert!(!rec.issues.is_empty(), "the run's problems");
        assert!(!rep.contains("## 문제 목록"), "{rep}");
        for i in &rec.issues {
            let listed = rep.contains(&format!("- {}", crate::brief::md_cell(&i.line(&srv.proj))));
            assert_eq!(listed, i.kind == crate::bimcheck::IssueKind::Run, "{}", i.line(&srv.proj));
        }
        if rec.issues.iter().any(|i| i.kind == crate::bimcheck::IssueKind::Run) {
            assert!(rep.contains("## 실행 때의 문제 (지금 모델에서는 확인 안 함)"));
        }
        // a fire supply of 0.1 MPa: NFPC 0
        let mut srv = McpServer::new(Project::blank());
        auto_bim(&mut srv, json!({ "brief": { "preset": "office", "fire_supply_mpa": 0.1 }, "base": "new" })).expect("run");
        let g = tool(&mut srv, "evaluate_bim_gates", json!({}));
        assert_eq!(ratio(&g, "NFPC"), 0.0, "{}", g["checks"]);
        // the package: notes, problems and trace lines
        let pkg = crate::autobim::package_current(&srv.proj, None, srv.run.as_deref(), "t");
        let file = |n: &str| pkg.files.iter().find(|f| f.0 == n).map(|f| String::from_utf8_lossy(&f.1).to_string()).unwrap_or_else(|| panic!("{n}"));
        let report = file("bim-verification-report.md");
        let notes = &report[report.find("## 가정과 제외").expect("notes")..];
        assert!(notes.lines().filter(|l| l.starts_with("- ")).count() >= 3, "{notes}");
        // The pressure falls short even with OD and zero local losses.
        assert_eq!(g["verdict"], "미달");
        assert!(report.contains("NFPC -6.00점 (0.00)") && report.contains("NFPC_PRESSURE_LOW"), "{report}");
        let trace = file("agent-trace.jsonl");
        let lines: Vec<Value> = trace.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert!(lines.len() >= 2 && lines[0]["stage"] == "RuleDraft" && lines[0]["summary"].as_str().is_some_and(|s| s.contains("auto_sleeves")), "{trace}");
        assert_eq!(lines.last().unwrap()["stage"], "Summary");
        let last = lines.last().unwrap();
        assert_eq!((last["verdict"].as_str(), last["critical_defects"].as_u64()), (g["verdict"].as_str(), g["critical_defects"].as_u64()), "{last}");
    }

    /// 6.5 (tests-10): undo of a tie-in, the record after a shaft, the selection after a
    /// run, the upper limit of a number, the CLI exit codes and the record after opening
    /// another file.
    #[test]
    fn tool_state_exit_codes_and_the_record() {
        let mut srv = McpServer::new(Project::blank());
        let r = auto_bim(&mut srv, json!({ "brief": { "preset": "office" }, "base": "new" })).expect("run");
        assert!(r.get("total_score").is_none() && tool(&mut srv, "evaluate_bim_gates", json!({})).get("total_score").is_none(), "{r}");
        let n = srv.proj.elements.len();
        let r = tool(&mut srv, "route_tie_in", json!({ "kind": "pipe", "size_mm": 100, "x_mm": -2000, "y_mm": 8000 }));
        assert!(r["created_segments"].as_u64().unwrap() > 0 && srv.proj.elements.len() > n, "{r}");
        tool(&mut srv, "undo", json!({}));
        assert_eq!(srv.proj.elements.len(), n);
        assert!(srv.run.is_some());
        tool(&mut srv, "create_multi_story_shaft", json!({ "levels": 1 }));
        assert!(srv.run.is_some(), "the record is kept after a shaft");
        // an element selected, then another preset: nothing selected
        srv.selected = vec![srv.proj.elements[0].id];
        auto_bim(&mut srv, json!({ "brief": { "preset": "ward" }, "base": "new" })).expect("ward");
        assert!(srv.selected.is_empty(), "{:?}", srv.selected);
        // a number above its limit
        let before = serde_json::to_string(&srv.proj).unwrap();
        let e = srv.call_tool("route_tie_in", &json!({ "x_mm": 0, "y_mm": 0, "clearance_mm": 99999 })).unwrap_err();
        assert!(e.0 == -32602 && e.1.contains("clearance_mm"), "{e:?}");
        assert_eq!(serde_json::to_string(&srv.proj).unwrap(), before);
        // the CLI: exit codes, and no folder for an input error
        let dir = std::env::temp_dir().join(format!("planbom-65-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (i, (brief, want, folder)) in [
            (json!({ "preset": "office", "base": "current" }), 1, false),
            (json!({ "preset": "office", "widht_mm": 1 }), 1, false),
            (json!({ "preset": "office", "floor_height_mm": 3000 }), 2, true),
            (json!({ "preset": "office" }), 3, true),
        ]
        .into_iter()
        .enumerate()
        {
            let bf = dir.join(format!("b{i}.json"));
            std::fs::write(&bf, brief.to_string()).unwrap();
            let out = dir.join(format!("out{i}"));
            let code = crate::autobim::run_headless_auto_bim_cli_opts(&bf.to_string_lossy(), &out.to_string_lossy(), false).expect("cli");
            assert_eq!((code, out.join("bim-verification-report.md").exists()), (want, folder), "{brief}");
        }
        // Stage 5 decision 8: import_ifc is a tool again. A file it cannot read
        // is an error that keeps the record; one it reads replaces the model,
        // says what it left out, and undo brings the run back.
        let mut imp = McpServer::new(Project::blank());
        auto_bim(&mut imp, json!({ "brief": { "preset": "office" }, "base": "new" })).expect("run");
        let ifc = crate::openbim::export_ifc4(&imp.proj, "x");
        let before = imp.proj.elements.len();
        assert!(imp.call_tool("import_ifc", &json!({ "ifc": &ifc[..ifc.len() / 2] })).is_err());
        assert!(imp.run.is_some());
        let r = imp.call_tool("import_ifc", &json!({ "ifc": ifc })).expect("import");
        assert_eq!(r["report"]["unknown_systems"], 0, "{r}");
        assert!(r["report"]["unread"].as_object().is_some_and(|m| m.is_empty()), "{r}");
        assert!(imp.run.is_none() && imp.replaced);
        assert!(imp.proj.elements.len() > 0);
        imp.call_tool("undo", &json!({})).expect("undo");
        assert!(imp.run.is_some() && imp.proj.elements.len() == before);
        // another file opened: the record is gone and the first reason says so
        let file = dir.join("other.json");
        std::fs::write(&file, serde_json::to_string(&crate::sample::sample_project()).unwrap()).unwrap();
        tool(&mut srv, "load_project", json!({ "path": file.to_string_lossy() }));
        assert!(srv.run.is_none());
        let g = tool(&mut srv, "evaluate_bim_gates", json!({}));
        assert_eq!(g["verdict_reasons"][0], crate::autobim::NO_BRIEF_LINE);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 7.3: the same input through the CLI and through MCP gives the same brief, score
    /// and verdict, and the report in the ZIP says the same verdict.
    #[test]
    fn cli_and_mcp_give_the_same_brief_score_and_verdict() {
        let dir = std::env::temp_dir().join(format!("planbom-73-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = McpServer::new(Project::blank());
        auto_bim(&mut s, json!({ "brief": { "preset": "office" }, "base": "new" })).expect("office");
        let ifc = dir.join("ref.ifc");
        std::fs::write(&ifc, crate::openbim::export_ifc4(&s.proj, "ref")).unwrap();
        let ifc_s = ifc.to_string_lossy().replace('\\', "/");
        let cases: Vec<(&str, Value)> = vec![
            ("문장", Value::String("지상 3층 사무실, 층고 4000 mm".into())),
            ("문장 2", Value::String("병동, 목표 점수 99".into())),
            ("JSON", json!({ "preset": "office" })),
            ("plant", json!({ "preset": "cleanroom", "project_name": "P" })),
            ("예산 초과", json!({ "preset": "office", "budget_krw": 100_000_000 })),
            ("목표 점수", json!({ "preset": "office", "target_score": 100 })),
            ("목표 미달", json!({ "preset": "office", "target_score": 100, "fire_supply_mpa": 0.1 })),
            ("참조 상자", json!({ "preset": "office", "ref_obstacles": [[[0, 0, 2500], [24000, 16000, 3900]]] })),
            ("참조 IFC", json!({ "preset": "office", "ref_ifc_path": ifc_s })),
            ("장애물", json!({ "preset": "office", "external_obstacles": [{ "level": 0, "cx": 6000, "cy": 4000, "hw": 600, "hd": 600 }] })),
            ("층 바꿈", json!({ "levels": 3, "floor_height_mm": 3300 })),
        ];
        // tests-8: each case's verdict and score as numbers (2b values; round 1's
        // review saw 참조 IFC 76.4 and 장애물 98.5 before the cut lists were counted)
        // 2g 3.2: 참조 상자 81.52 -> 81.48 (the fire riser fed from below passes the box from
        // the floor up), 참조 IFC 81.52 -> 81.39 (the copies of the 4 risers in the reference
        // IFC are in the way of each from the floor up). 2h counts blocked unsized
        // connections as broken too (81.34). 2i counts all three intakes in the box (81.39).
        // Restoring the rooms and pipe systems recovers only the IFC deduction.
        // A perfect score with assumptions remains conditional, even at target 100.
        let want: [(&str, &str, f64); 11] = [
            ("문장", "조건부", 100.),
            ("문장 2", "조건부", 100.),
            ("JSON", "조건부", 100.),
            ("plant", "미완", 94.),
            ("예산 초과", "미달", 95.),
            ("목표 점수", "조건부", 100.),
            ("목표 미달", "미달", 94.),
            ("참조 상자", "미달", 83.03605),
            ("참조 IFC", "미달", 82.99595),
            ("장애물", "조건부", 100.0),
            ("층 바꿈", "조건부", 100.),
        ];
        let mut built_and_scored = 0;
        for (i, (name, input)) in cases.iter().enumerate() {
            let (file_text, mcp_args) = match input {
                Value::String(t) => (t.clone(), json!({ "text": t, "base": "new" })),
                v => (v.to_string(), json!({ "brief": v, "base": "new" })),
            };
            let bf = dir.join(format!("b{i}.txt"));
            std::fs::write(&bf, &file_text).unwrap();
            let out = dir.join(format!("out{i}"));
            let code = crate::autobim::run_headless_auto_bim_cli_opts(&bf.to_string_lossy(), &out.to_string_lossy(), false).expect("cli");
            let mut srv = McpServer::new(Project::blank());
            let r = auto_bim(&mut srv, mcp_args);
            let r = match (code, r) {
                (1, Err(_)) => continue, // refused by both (input error)
                (c, Ok(r)) if c != 1 => r,
                (c, r) => panic!("{name}: cli {c}, mcp {r:?}"),
            };
            // the CLI's last trace line carries the names MCP answers with
            let trace = std::fs::read_to_string(out.join("agent-trace.jsonl")).expect("trace");
            let last: Value = serde_json::from_str(trace.lines().last().unwrap()).unwrap();
            let same = |a: &Value, b: &Value| match (a.as_f64(), b.as_f64()) {
                (Some(x), Some(y)) => x as f32 == y as f32, // the trace keeps f32
                _ => a == b,
            };
            for k in ["verdict", "quality_score", "model_basis_pct", "grade"] {
                assert!(same(&last[k], &r[k]), "{name} {k}: cli {last} / mcp {r}");
            }
            // the studio: the sentence through its 문장 해석, a JSON brief as its values
            let mut ui = crate::autobim::AutoBimUi::default();
            ui.offline_mode = true;
            match input {
                Value::String(t) => {
                    ui.brief_text = t.clone();
                    ui.parse_sentence();
                    assert!(ui.parse_problems.is_empty(), "{name}: {:?}", ui.parse_problems);
                }
                v => {
                    let mut rb = crate::brief::parse_brief_bytes(v.to_string().as_bytes()).expect("brief");
                    rb.base.get_or_insert(crate::brief::BriefBase::New);
                    ui.rb = rb;
                }
            }
            assert!(ui.problems().is_empty(), "{name}: studio problems");
            ui.start_run(&eframe::egui::Context::default(), &Project::blank(), None);
            assert!(ui.ref_problems.is_empty() && ui.running, "{name}: studio did not run: {:?}", ui.ref_problems);
            let t0 = std::time::Instant::now();
            while ui.running {
                ui.poll();
                std::thread::sleep(std::time::Duration::from_millis(5));
                assert!(t0.elapsed().as_secs() < 300, "{name}: studio run hangs");
            }
            let sr = ui.result.as_ref().expect("studio result");
            let names = crate::autobim::card_json(&sr.scorecard, sr.built);
            for k in ["verdict", "quality_score", "model_basis_pct", "grade"] {
                assert!(same(&names[k], &r[k]), "{name} {k}: studio {names} / mcp {r}");
            }
            assert_eq!(sr.built, r["built"].as_bool().unwrap_or(false), "{name}: built");
            assert_eq!(ui.extras.is_some(), sr.built, "{name}: extras with a built result");
            eprintln!("7.3 | {name} | {} | {} | {} | {} | exit {code}", r["verdict"], r["quality_score"], r["model_basis_pct"], r["grade"]);
            let w = want.iter().find(|w| w.0 == *name).unwrap();
            assert!(r["verdict"] == w.1 && (r["quality_score"].as_f64().unwrap() - w.2).abs() < 0.01, "{name}: {} {} 기대 {} {}", r["verdict"], r["quality_score"], w.1, w.2);
            assert_eq!(code, if r["verdict"] == "합격" { 0 } else if r["verdict"] == "미달" { 2 } else { 3 }, "{name}: exit {code} for {}", r["verdict"]);
            if !r["built"].as_bool().unwrap_or(false) {
                continue;
            }
            built_and_scored += 1;
            // the same brief: the input table of both reports
            let cli_md = std::fs::read_to_string(out.join("bim-verification-report.md")).expect("report");
            let pkg = crate::autobim::package_current(&srv.proj, None, srv.run.as_deref(), "t");
            let mcp_md = pkg.files.iter().find(|f| f.0 == "bim-verification-report.md").map(|f| String::from_utf8_lossy(&f.1).to_string()).unwrap();
            if *name=="plant" {assert!(cli_md.contains("격자형/루프 배관은 계산하지 않음"));}
            let table = |md: &str| md.lines().skip_while(|l| !l.contains("사용한 입력")).take_while(|l| !l.starts_with("## ") || l.contains("사용한 입력")).filter(|l| !l.contains(&*dir.to_string_lossy()) && !l.starts_with("| base |")).map(str::to_string).collect::<Vec<_>>();
            assert!(!table(&cli_md).is_empty(), "{name}: no input table");
            assert_eq!(table(&cli_md), table(&mcp_md), "{name}: input tables differ");
            // the ZIP's report says the verdict the run said
            let z = tool(&mut srv, "build_delivery_zip", json!({}));
            assert!(z["verdict"] == r["verdict"] && same(&z["quality_score"], &r["quality_score"]), "{name}: zip {z}");
            let v = r["verdict"].as_str().unwrap();
            assert!(cli_md.contains(v) && mcp_md.contains(v), "{name}: report without {v}");
        }
        assert_eq!(built_and_scored, 11, "inputs built through both");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Item 2 (mcp-1, scoring-0, mcp-6, mcp-16, scoring-16): after a run, the gates, the
    /// ZIP and its report say what the run said, under the same names; a changed model
    /// is scored with the same brief; no record says so first; undo brings the record
    /// back; a run that built nothing has no score anywhere.
    #[test]
    fn mcp_outputs_use_the_run_record() {
        for (brief, cause) in [
            (json!({ "preset": "office", "budget_krw": 100_000_000 }), "BUDGET_EXCEEDED"),
            (json!({ "preset": "office", "target_score": 100 }), "가정값"),
            (json!({ "preset": "office", "target_score": 100, "fire_supply_mpa": 0.1 }), "목표 100"),
            (json!({ "preset": "office", "ref_obstacles": [[[0, 0, 2500], [24000, 16000, 3900]]] }), "심각"),
        ] {
            let mut srv = McpServer::new(Project::blank());
            let r = auto_bim(&mut srv, json!({ "brief": brief, "base": "new" })).expect("run");
            let verdict = if cause == "가정값" { "조건부" } else { "미달" };
            assert_eq!((r["built"].as_bool(), r["verdict"].as_str()), (Some(true), Some(verdict)), "{brief}: {r}");
            let g = tool(&mut srv, "evaluate_bim_gates", json!({}));
            let z = tool(&mut srv, "export_delivery_zip_info", json!({}));
            let b = tool(&mut srv, "build_delivery_zip", json!({}));
            for (what, v) in [("gates", &g), ("zip info", &z), ("zip", &b)] {
                for k in ["verdict", "quality_score", "model_basis_pct", "grade"] {
                    assert_eq!(v[k], r[k], "{brief} {what} {k}");
                }
                assert!(v["verdict_reasons"].to_string().contains(cause), "{brief} {what}: {}", v["verdict_reasons"]);
            }
            assert!(r["grade"].as_str().unwrap().ends_with(&format!("({verdict})")));
            let pkg = crate::autobim::package_current(&srv.proj, None, srv.run.as_deref(), "t");
            let report = pkg.files.iter().find(|f| f.0 == "bim-verification-report.md").map(|f| String::from_utf8_lossy(&f.1).to_string()).unwrap();
            assert!(report.contains("사용한 입력") && report.contains(verdict), "{brief}");
            let trace = pkg.files.iter().find(|f| f.0 == "agent-trace.jsonl").map(|f| String::from_utf8_lossy(&f.1).to_string()).unwrap();
            let last: Value = serde_json::from_str(trace.lines().last().unwrap()).unwrap();
            assert_eq!((last["verdict"].as_str(), last["quality_score"].as_f64().map(|q| q as f32)), (Some(verdict), r["quality_score"].as_f64().map(|q| q as f32)), "{last}");
            assert_eq!(last["grade"], r["grade"]);
        }
        // a changed model is scored again with the same brief: the budget still counts
        let mut srv = McpServer::new(Project::blank());
        auto_bim(&mut srv, json!({ "brief": { "preset": "office", "budget_krw": 100_000_000 }, "base": "new" })).expect("run");
        let ids: Vec<u64> = srv.proj.elements.iter().filter(|e| matches!(e.kind, Kind::Light { .. })).map(|e| e.id).take(3).collect();
        let script = ids.iter().map(|i| format!("DELETE id={i}")).collect::<Vec<_>>().join("\n");
        tool(&mut srv, "run_planscript", json!({ "script": script }));
        let g = tool(&mut srv, "evaluate_bim_gates", json!({}));
        assert!(g["verdict_reasons"].to_string().contains("BUDGET_EXCEEDED") && g["verdict"] == "미달", "{}", g["verdict_reasons"]);
        // undo to before the run: no record, and the first reason says so
        tool(&mut srv, "undo", json!({}));
        tool(&mut srv, "undo", json!({}));
        assert!(srv.run.is_none() && srv.proj.elements.is_empty());
        let g = tool(&mut srv, "evaluate_bim_gates", json!({}));
        assert_eq!(g["verdict_reasons"][0], crate::autobim::NO_BRIEF_LINE);
        tool(&mut srv, "redo", json!({}));
        assert!(srv.run.is_some());
        // nothing built: every score and the grade null, the first reason `생성 실패`
        let mut srv = McpServer::new(crate::sample::sample_project());
        let before = serde_json::to_string(&srv.proj).unwrap();
        let r = auto_bim(&mut srv, json!({ "brief": {}, "base": "current" })).expect("answer");
        assert_eq!(r["built"], false, "{r}");
        for k in ["quality_score", "model_basis_pct", "grade", "initial_score", "final_score"] {
            assert!(r[k].is_null(), "{k}: {r}");
        }
        assert!(r["headline"].as_str().unwrap().starts_with("생성 실패: ") && r["verdict_reasons"][0] == r["headline"], "{r}");
        assert!(srv.run.is_none() && serde_json::to_string(&srv.proj).unwrap() == before);
    }

    /// Item 3 and tests-13 (402): one argument table per tool; unknown keys, wrong types,
    /// values out of range and brief keys outside `brief` are -32602 and change nothing
    /// (model, selection, undo, redo); `base: current` keeps the user's model; undo of a
    /// shaft or macro brings the levels back.
    #[test]
    fn mcp_tools_check_arguments_and_change_nothing_on_failure() {
        use crate::model::p2;
        // 402: a wall at x=-9000 stays when the design is added with base "current"
        let mut p = Project::blank();
        let wall = p.add(0, Kind::Wall { a: p2(-9000.0, 0.0), b: p2(-9000.0, 6000.0), t: 200.0, h: 3900.0, wt: crate::model::WallType::Ext300 });
        let mut srv = McpServer::new(p);
        let r = auto_bim(&mut srv, json!({ "brief": { "preset": "office", "level": 1, "floor_height_mm": 4000 }, "base": "current" })).expect("current");
        assert_eq!(r["built"], true, "{r}");
        let w = srv.proj.elements.iter().find(|e| e.id == wall).expect("the user's wall is gone");
        assert!(matches!(w.kind, Kind::Wall { a, .. } if a.x == -9000.0) && w.level == 0);
        assert!(srv.proj.elements.iter().any(|e| e.level == 1 && matches!(e.kind, Kind::Duct { .. })));
        // every refusal: -32602, nothing changed
        let mut srv = McpServer::new(crate::sample::sample_project());
        tool(&mut srv, "run_planscript", json!({ "script": "WALL (0,0) (1000,0)" }));
        tool(&mut srv, "undo", json!({}));
        srv.selected = vec![srv.proj.elements[0].id];
        let state = |s: &McpServer| (serde_json::to_string(&s.proj).unwrap(), s.selected.clone(), s.undo_stack.len(), s.redo_stack.len());
        let before = state(&srv);
        for (name, args, want) in [
            ("run_autonomous_bim", json!({ "brief": { "preset": "office" }, "base": "now" }), "new, current"),
            ("run_autonomous_bim", json!({ "brief": { "preset": "office" }, "text": "오피스", "base": "new" }), "하나만"),
            // 7.2: the corridor range is the brief's
            ("run_auto_bim_macro", json!({ "macro": "zone_floor", "corridor_mm": 500 }), "0 또는 1200~6000"),
            ("run_auto_bim_macro", json!({ "macro": "auto_terminals", "spacing_mm": 1000 }), "1200~10000"),
            ("run_autonomous_bim", json!({ "brief": { "preset": "office" }, "base": "new", "offline_mode": "no" }), "true 또는 false"),
            ("run_autonomous_bim", json!({ "brief": { "preset": "office", "underlay_path": "no-such.dxf" }, "base": "new" }), "no-such.dxf"),
            ("run_autonomous_bim", json!({ "brief": { "preset": "office" }, "base": "new", "width_mm": 30000 }), "brief 안에 넣으세요"),
            ("run_autonomous_bim", json!({ "brief": { "preset": "office", "base": "new" }, "base": "current" }), "다름"),
            ("run_autonomous_bim", json!({ "brief": { "preset": "office", "levels": 51 }, "base": "new" }), "levels 51"),
            ("run_autonomous_bim", json!({ "brief": { "preset": "office" }, "base": "new", "speed": 2 }), "모르는 인수 `speed`"),
            ("run_auto_bim_macro", json!({ "macro": "zone_floor", "rooms_x": 2.5 }), "정수"),
            ("run_auto_bim_macro", json!({ "macro": "zone_floor", "width_mm": 1000 }), "4000~200000"),
            ("run_auto_bim_macro", json!({ "macro": "zone_floor", "level": 50 }), "0~49"),
            ("run_auto_bim_macro", json!({ "macro": "dance" }), "zone_floor"),
            ("run_auto_bim_macro", json!({ "level": 0 }), "`macro`이 필요함"),
            ("run_auto_bim_macro", json!({ "macro": "auto_terminals", "cmh": 300, "cfm": 200 }), "cfm"),
            ("create_multi_story_shaft", json!({ "levels": 51 }), "1~50"),
            ("create_multi_story_shaft", json!({ "levels": "3" }), "정수"),
            ("create_multi_story_shaft", json!({ "depth": 3 }), "모르는 인수"),
            ("route_tie_in", json!({ "x_mm": 0 }), "`y_mm`이 필요함"),
            ("route_tie_in", json!({ "x_mm": 0, "y_mm": 0, "kind": "hvac" }), "duct, pipe, tray"),
            ("route_tie_in", json!({ "x_mm": 0, "y_mm": 0, "level": 40 }), "모델의 층"),
            ("route_tie_in", json!({ "x_mm": 0, "y_mm": 0, "size_mm": -5 }), "10~3000"),
        ] {
            let e = srv.call_tool(name, &args).expect_err(&format!("{name} {args} refused"));
            assert_eq!(e.0, -32602, "{name} {args}: {e:?}");
            assert!(e.1.contains(want), "{name} {args}: {}", e.1);
            assert!(state(&srv) == before, "{name} {args} changed the state");
        }
        // the schemas come from the same tables
        let list = tools_list();
        for name in ["run_autonomous_bim", "run_auto_bim_macro", "create_multi_story_shaft", "route_tie_in"] {
            let t = list["tools"].as_array().unwrap().iter().find(|t| t["name"] == name).unwrap();
            assert_eq!(t["inputSchema"]["additionalProperties"], false, "{name}");
        }
        // undo of a shaft and a macro: the JSON with the levels as before
        for (name, args) in [("create_multi_story_shaft", json!({ "levels": 4 })), ("run_auto_bim_macro", json!({ "macro": "zone_floor", "level": 1 }))] {
            let mut srv = McpServer::new(Project::blank());
            let json0 = serde_json::to_string(&srv.proj).unwrap();
            tool(&mut srv, name, args);
            assert_ne!(serde_json::to_string(&srv.proj).unwrap(), json0, "{name}");
            tool(&mut srv, "undo", json!({}));
            assert_eq!(serde_json::to_string(&srv.proj).unwrap(), json0, "{name}");
        }
    }

    #[test]
    fn shaft_only_relocates_an_unanchored_mcp_request() {
        let mut srv = McpServer::new_sandbox(crate::sample::sample_project(), true);
        let before = serde_json::to_vec(&srv.proj).unwrap();
        let cmd = "create_multi_story_shaft";
        for args in [json!({"levels":2,"shaft_x_mm":2000}), json!({"levels":2,"shaft_y_mm":2000})] {
            let err = srv.call_tool(cmd, &args).unwrap_err();
            assert!(err.1.contains("간섭"), "{err:?}");
            assert_eq!(before,serde_json::to_vec(&srv.proj).unwrap());
        }
        let answer = srv.call_tool(cmd, &json!({"levels":2})).unwrap();
        assert!(answer["message"].as_str().unwrap().contains("옆 자리"));
        assert_eq!(crate::mepnet::riser_links(&srv.proj).len(),6);
        assert!(crate::mepnet::runs_through_risers(&srv.proj, 5.).is_empty());
        let after = serde_json::to_vec(&srv.proj).unwrap();
        srv.call_tool(cmd, &json!({"levels":2})).unwrap();
        assert_eq!(after,serde_json::to_vec(&srv.proj).unwrap());
    }

    #[test]
    fn shaft_boundary_reports_the_selected_storey_and_preserves_undo() {
        for rev in [false, true] {
            let mut project = Project::blank();
            project.levels = [("1F",0.), ("2F",3900.), ("2F-b",3900.5), ("3F",7800.)]
                .into_iter().map(|(name,elev)| crate::model::Level { name:name.into(), elev, height:3900. }).collect();
            if rev { project.levels.reverse(); }
            project.make_default_views();
            let mut srv = McpServer::new(project);
            let before = serde_json::to_vec(&srv.proj).unwrap();
            let selected = if rev { 1 } else { 2 };
            let tool = "create_multi_story_shaft";
            let reply = srv.call_tool(tool, &json!({"levels":2, "level":selected})).unwrap();
            assert_eq!(reply["level_names"], json!(["1F","2F-b"]));
            let built = serde_json::to_vec(&srv.proj).unwrap();
            srv.call_tool("undo", &json!({})).unwrap();
            let stacks = (srv.undo_stack.len(),srv.redo_stack.len());
            let error = srv.call_tool(tool, &json!({"levels":2,"level":if rev {3} else {0}})).unwrap_err();
            assert!(error.1.contains("같은 높이"));
            assert_eq!(before, serde_json::to_vec(&srv.proj).unwrap());
            assert_eq!(stacks,(srv.undo_stack.len(),srv.redo_stack.len()));
            srv.call_tool("redo", &json!({})).unwrap();
            assert_eq!(built,serde_json::to_vec(&srv.proj).unwrap());
        }
    }

    #[test]
    fn shaft_horizontal_conflict_preserves_the_model_and_history() {
        let mut project = Project::blank();
        project.levels = [("1F", 0.), ("2F", 3900.), ("3F", 7800.)]
            .into_iter().map(|(name, elev)| crate::model::Level { name: name.into(), elev, height: 3900. }).collect();
        project.make_default_views();
        let mut srv = McpServer::new(project);
        for x in [2900, 8000] {
            srv.call_tool("run_planscript", &json!({"script":format!("LEVEL \"2F\"\nCOLUMN p=({x},1800) w=200 d=200 h=3900")})).unwrap();
        }
        let both = serde_json::to_vec(&srv.proj).unwrap();
        srv.call_tool("undo", &json!({})).unwrap();
        let before = serde_json::to_vec(&srv.proj).unwrap();
        let stacks = (srv.undo_stack.len(), srv.redo_stack.len());
        assert_eq!(stacks, (1, 1));
        let err = srv.call_tool("create_multi_story_shaft", &json!({"levels":3,"shaft_x_mm":3000,"shaft_y_mm":1000})).unwrap_err();
        for word in ["2F", "#15", "#1 ", "100.0", "간섭"] { assert!(err.1.contains(word), "{err:?}"); }
        assert_eq!(before, serde_json::to_vec(&srv.proj).unwrap());
        assert_eq!(stacks, (srv.undo_stack.len(), srv.redo_stack.len()));
        srv.call_tool("redo", &json!({})).unwrap();
        assert_eq!(both, serde_json::to_vec(&srv.proj).unwrap());
    }

    #[test]
    fn shaft_conflict_preserves_the_redo_branch() {
        let mut srv = McpServer::new(Project::blank());
        for x in [400, 4000] {
            srv.call_tool("run_planscript", &json!({"script":format!("RISER at=({x},200) kind=DUCT to=0")})).unwrap();
        }
        let both = serde_json::to_vec(&srv.proj).unwrap();
        srv.call_tool("undo", &json!({})).unwrap();
        let before = serde_json::to_vec(&srv.proj).unwrap();
        let stacks = (srv.undo_stack.len(),srv.redo_stack.len());
        let err = srv.call_tool("create_multi_story_shaft",&json!({"levels":3,"shaft_x_mm":500,"shaft_y_mm":500})).unwrap_err();
        assert!(err.1.contains("SHAFT") && err.1.contains("SA"));
        assert_eq!(before,serde_json::to_vec(&srv.proj).unwrap());
        assert_eq!(stacks,(srv.undo_stack.len(),srv.redo_stack.len()));
        srv.call_tool("redo",&json!({})).unwrap();
        assert_eq!(both,serde_json::to_vec(&srv.proj).unwrap());
    }

    /// 3 (commands-15, 17): a script that only changes a storey height is applied, and
    /// undo puts the height back; undoing a SHAFT that added levels removes them too.
    #[test]
    fn level_changes_are_applied_and_undone() {
        let mut srv = McpServer::new(Project::blank());
        let name = srv.proj.levels[0].name.clone();
        let h0 = srv.proj.levels[0].height;
        let n0 = srv.proj.levels.len();
        srv.call_tool("run_planscript", &json!({ "script": format!("LEVEL \"{name}\" h=3000") })).expect("level");
        assert_eq!(srv.proj.levels[0].height, 3000.0);
        srv.call_tool("undo", &json!({})).expect("undo");
        assert_eq!(srv.proj.levels[0].height, h0);
        srv.call_tool("run_planscript", &json!({ "script": format!("SHAFT pos=(1000,1000) levels={}", n0 + 2) })).expect("shaft");
        assert_eq!(srv.proj.levels.len(), n0 + 2);
        srv.call_tool("undo", &json!({})).expect("undo");
        assert_eq!((srv.proj.levels.len(), srv.proj.elements.len()), (n0, 0));
    }

    /// Stage 2 B7: cfm is converted (800 CFM = 1359.2 CMH); both airflow keys, a bad
    /// value, or no base on a model with elements are -32602 and leave the model as it
    /// was; `new` then undo brings back the elements and the levels.
    #[test]
    fn autonomous_bim_reads_the_brief_strictly_and_undoes_whole() {
        let mut srv = McpServer::new(Project::blank());
        let r = auto_bim(&mut srv, json!({ "brief": { "preset": "office", "cfm_per_terminal": 800 } })).expect("cfm brief");
        assert_eq!(r["built"], true, "{r}");
        let flows: Vec<f32> = srv.proj.elements.iter().filter_map(|e| match e.kind { Kind::Terminal { flow, sys: DuctSys::Supply, .. } => Some(flow), _ => None }).collect();
        assert!(!flows.is_empty() && flows.iter().all(|q| (q - 1_359.2).abs() < 0.05), "{flows:?}");
        for key in ["verdict", "quality_score", "model_basis_pct", "issues", "notes"] {
            assert!(r.get(key).is_some(), "{key}: {r}");
        }
        assert_eq!(r["verdict"], "조건부", "{r}");

        // the sandbox with writing allowed, as the CLI repair loop uses it
        let mut srv = McpServer::new_sandbox(crate::sample::sample_project(), true);
        let (els, lv) = (srv.proj.elements.len(), srv.proj.levels.len());
        let snapshot = serde_json::to_string(&srv.proj).unwrap();
        for (args, want) in [
            (json!({ "brief": { "cfm_per_terminal": 800, "cmh_per_terminal": 900 } }), "cfm_per_terminal"),
            (json!({ "brief": { "cmh_per_terminal": "abc" } }), "cmh_per_terminal"),
            (json!({ "text": 12 }), "text"),
            (json!({ "brief": { "preset": "office" } }), "base"),
            (json!({}), "brief"),
        ] {
            let e = auto_bim(&mut srv, args.clone()).expect_err("refused");
            assert_eq!(e.0, -32602, "{args}: {e:?}");
            assert!(e.1.contains(want), "{args}: {}", e.1);
            assert_eq!(serde_json::to_string(&srv.proj).unwrap(), snapshot, "{args} changed the model");
        }
        let r = auto_bim(&mut srv, json!({ "brief": { "preset": "office", "levels": 3, "floor_height_mm": 3300 }, "base": "new" })).expect("new");
        assert_eq!(r["built"], true, "{r}");
        assert_eq!(srv.proj.levels.len(), 3);
        assert!(srv.call_tool("undo", &json!({})).is_ok());
        assert_eq!((srv.proj.elements.len(), srv.proj.levels.len()), (els, lv));
        assert_eq!(serde_json::to_string(&srv.proj).unwrap(), snapshot);
        assert!(srv.call_tool("redo", &json!({})).is_ok());
        assert_eq!(srv.proj.levels.len(), 3);
    }

    #[test]
    fn mcp_selection_and_export_tools_work() {
        let mut srv = McpServer::new(Project::blank());
        let _ = srv.handle_json_str(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"run_planscript","arguments":{"script":"WALL p1=(0,0) p2=(6000,0)\nDUCT from=(0,1000,2800) to=(4000,1000,2800) w=500 h=300"}}}"#);

        let sel = srv
            .handle_json_str(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"select_elements","arguments":{"ids":[2]}}}"#)
            .unwrap();
        assert!(sel["result"]["content"][0]["text"].as_str().unwrap().contains("\"selected_count\": 1"));

        let got = srv
            .handle_json_str(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_selection","arguments":{}}}"#)
            .unwrap();
        let got_txt = got["result"]["content"][0]["text"].as_str().unwrap();
        assert!(got_txt.contains("Duct"), "expected Duct in selection: {got_txt}");

        let exp = srv
            .handle_json_str(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"export_planscript","arguments":{}}}"#)
            .unwrap();
        let exp_txt = exp["result"]["content"][0]["text"].as_str().unwrap();
        assert!(exp_txt.contains("WALL") && exp_txt.contains("DUCT"), "expected exported PlanScript: {exp_txt}");
    }

    #[test]
    fn mcp_jsonrpc_roundtrip_end_to_end() {
        let mut srv = McpServer::new(Project::blank());

        let init = srv
            .handle_json_str(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
            .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "planbom-mcp");

        let list = srv
            .handle_json_str(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#)
            .unwrap();
        assert!(list["result"]["tools"].as_array().unwrap().len() >= 10);

        let run = srv
            .handle_json_str(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"run_planscript","arguments":{"script":"WALL p1=(0,0) p2=(8000,0)\nDUCT from=(0,1000,2800) to=(6000,1000,2800) w=500 h=300"}}}"#)
            .unwrap();
        let text = run["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("+2 / ~0 / -0"), "unexpected: {text}");
        assert_eq!(srv.proj.elements.len(), 2);

        let checks = srv
            .handle_json_str(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"run_engineering_checks","arguments":{}}}"#)
            .unwrap();
        assert!(checks["result"]["content"][0]["text"].as_str().unwrap().contains("open_mep_ends"));

        let bom = srv
            .handle_json_str(r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"get_bom_schedule","arguments":{}}}"#)
            .unwrap();
        assert!(bom["result"]["content"][0]["text"].as_str().unwrap().contains("Duct"));

        let png_resp = srv
            .handle_json_str(r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"render_viewport_png","arguments":{"width":160,"height":120}}}"#)
            .unwrap();
        let b64 = png_resp["result"]["content"][1]["data"].as_str().unwrap();
        let bytes = base64_decode(b64).unwrap();
        assert!(bytes.starts_with(b"\x89PNG"), "expected PNG signature");

        let undo = srv
            .handle_json_str(r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"undo","arguments":{}}}"#)
            .unwrap();
        assert!(undo["result"]["content"][0]["text"].as_str().unwrap().contains("true"));
        assert_eq!(srv.proj.elements.len(), 0);
    }

    #[test]
    fn wave5_mcp_tools_and_sandbox_isolation() {
        let mut srv = McpServer::new_sandbox(crate::sample::sample_project(), false);
        assert!(srv.is_tool_allowed("export_pdf_plot"));
        assert!(srv.is_tool_allowed("analyze_fab_spools"));
        assert!(srv.is_tool_allowed("export_delivery_zip_info"));
        assert!(!srv.is_tool_allowed("route_tie_in"));

        let pdf = srv.call_tool("export_pdf_plot", &json!({})).unwrap();
        assert!(pdf["pages"].as_u64().unwrap() >= 1);
        let spool = srv.call_tool("analyze_fab_spools", &json!({})).unwrap();
        assert!(spool["csv_bytes"].as_u64().unwrap() > 0);
        assert!(spool.get("sprinkler_coverage_ok").is_none(), "{spool}");
        let mut blank = McpServer::new_sandbox(Project::blank(), false);
        let b = blank.call_tool("analyze_fab_spools", &json!({})).unwrap();
        assert_eq!(b["sprinkler_coverage_status"], "not_applicable", "{b}");
        assert_eq!(b["sprinkler_coverage_label"], "해당 없음", "{b}");
        let note = b["coverage_note"].as_str().unwrap();
        assert!(note.starts_with("해당 없음: ") && note.contains("NFPC 103 살수 계산 아님"), "{note}");
        let zip_info = srv.call_tool("export_delivery_zip_info", &json!({})).unwrap();
        assert!(zip_info["zip_bytes"].as_u64().unwrap() > 0);
    }

    #[test]
    fn wave6_mcp_27_tools_and_sandbox() {
        let list = tools_list();
        assert_eq!(list["tools"].as_array().unwrap().len(), 35);

        let mut ro = McpServer::new_sandbox(crate::sample::sample_project(), false);
        assert!(ro.is_tool_allowed("export_pdf_plot"));
        assert!(ro.is_tool_allowed("analyze_fab_spools"));
        assert!(ro.is_tool_allowed("export_kestimate_c3r"));
        assert!(ro.is_tool_allowed("export_openbim_ifc4"));
        assert!(ro.is_tool_allowed("export_openbim_bcf"));
        assert!(ro.is_tool_allowed("diff_revisions"));
        assert!(ro.is_tool_allowed("build_delivery_zip"));
        assert!(!ro.is_tool_allowed("route_tie_in"));
        assert!(!ro.is_tool_allowed("create_multi_story_shaft"));
        assert!(ro.call_tool("create_multi_story_shaft", &json!({})).is_err());

        let pdf = ro.call_tool("export_pdf_plot", &json!({ "text_mode": "ascii" })).unwrap();
        assert!(pdf["pages"].as_u64().unwrap() >= 1);
        assert!(!pdf["pdf_base64"].as_str().unwrap().is_empty());

        let spools = ro.call_tool("analyze_fab_spools", &json!({})).unwrap();
        assert!(spools.get("iso_view_count").is_some());

        let c3r = ro.call_tool("export_kestimate_c3r", &json!({})).unwrap();
        assert!(c3r["c3r_xml"].as_str().unwrap().contains("<"));
        assert!(c3r.get("schedule_4d").is_some());

        let ifc = ro.call_tool("export_openbim_ifc4", &json!({})).unwrap();
        assert!(ifc["bytes"].as_u64().unwrap() > 0);

        let bcf = ro.call_tool("export_openbim_bcf", &json!({})).unwrap();
        assert!(bcf["bytes"].as_u64().unwrap() > 0);

        let old_json = serde_json::to_string(&ro.proj).unwrap();
        let diff = ro.call_tool("diff_revisions", &json!({ "old_planbom_json": old_json })).unwrap();
        assert_eq!(diff["delta_krw"].as_i64().unwrap(), 0);

        let zip = ro.call_tool("build_delivery_zip", &json!({})).unwrap();
        assert!(zip["file_count"].as_u64().unwrap() >= 12);

        let mut rw = McpServer::new_sandbox(crate::sample::sample_project(), true);
        let shaft = rw.call_tool("create_multi_story_shaft", &json!({ "levels": 2 })).unwrap();
        assert_eq!(shaft["ok"].as_bool(), Some(true));
    }

    #[test]
    fn wave7_mcp_33_tools_and_calls() {
        let list = tools_list();
        assert_eq!(list["tools"].as_array().unwrap().len(), 35);
        let mut ro = McpServer::new_sandbox(crate::sample::sample_project(), false);
        assert!(ro.is_tool_allowed("compute_hvac_loads"));
        assert!(ro.is_tool_allowed("export_tab_report"));
        assert!(ro.is_tool_allowed("evaluate_kec_panel"));
        assert!(ro.is_tool_allowed("verify_nfpc103"));
        assert!(ro.is_tool_allowed("export_cobie24"));
        assert!(ro.is_tool_allowed("import_bcf_zip"));

        let hvac = ro.call_tool("compute_hvac_loads", &json!({})).unwrap();
        assert!(hvac.get("hvac_loads").is_some());
        assert!(hvac.get("embodied_carbon").is_some());

        let tab = ro.call_tool("export_tab_report", &json!({})).unwrap();
        assert!(tab["csv_bytes"].as_u64().unwrap() > 0);

        let kec = ro.call_tool("evaluate_kec_panel", &json!({})).unwrap();
        assert!(kec["csv_bytes"].as_u64().unwrap() > 0);

        let nfpc = ro.call_tool("verify_nfpc103", &json!({ "source_mpa": 0.45 })).unwrap();
        assert!(nfpc.get("nfpc103").is_some());
        assert!(nfpc.get("sanitary").is_some());
        assert!(nfpc["nfpc103"].get("all_pass").is_none());
        assert_ne!(nfpc["nfpc103"]["status"], "pass");
        assert_eq!(nfpc["nfpc103"]["source_supply_assumed"], false);
        assert!(nfpc["nfpc103"].get("schedule_violations").is_none() && nfpc["nfpc103"].get("schedule_over_table").is_some(), "{nfpc}");
        assert!(nfpc["nfpc103"].get("design_simultaneous_heads").is_none() && nfpc["nfpc103"].get("design_heads").is_some() && nfpc["nfpc103"].get("assumed_simultaneous_heads").is_none(), "{nfpc}");
        let zero = ro.call_tool("verify_nfpc103", &json!({ "source_mpa": 0.0 })).unwrap();
        assert_eq!(zero["nfpc103"]["source_supply_mpa"].as_f64(), Some(0.0), "0 must not become 0.45");
        assert_ne!(zero["nfpc103"]["status"], "preliminary");
        let dflt = ro.call_tool("verify_nfpc103", &json!({})).unwrap();
        assert_eq!(dflt["nfpc103"]["source_supply_assumed"], false); assert!(dflt["nfpc103"]["source_supply_mpa"].is_null());
        assert!(ro.call_tool("verify_nfpc103", &json!({ "source_mpa": "high" })).is_err());

        let tab_csv = tab["tab_csv"].as_str().unwrap();
        assert!(!tab_csv.contains("합격"));
        assert!(tab["mech_law_checks"].to_string().find("passed").is_none());

        let kec_csv = kec["panel_schedule_csv"].as_str().unwrap();
        assert!(kec_csv.lines().next().unwrap().ends_with("PanelSource,LoadSource,LengthSource,SC_Source,PF_DF_V_Source"));
        assert!(!kec["report"]["assumptions"].as_array().unwrap().is_empty());

        let before = crate::openbim::iso8601_utc_from_unix(crate::platform::unix_time_secs().unwrap());
        let cobie = ro.call_tool("export_cobie24", &json!({})).unwrap();
        let after = crate::openbim::iso8601_utc_from_unix(crate::platform::unix_time_secs().unwrap());
        assert!(cobie["json_bytes"].as_u64().unwrap() > 0);
        let dv: Value = serde_json::from_str(cobie["cobie_json"].as_str().unwrap()).unwrap();
        let created = dv["sheets"]["Facility"][0]["CreatedOn"].as_str().unwrap().to_string();
        assert!(created >= before && created <= after && created.ends_with('Z'), "{created}");
        // Preliminary only: never pass or fail, no per-run flag at project level.
        let nf = nfpc["nfpc103"].to_string();
        assert!(!nf.contains("meets_head_minimum") && !nf.contains("\"fail\""), "{nf}");
        assert!(nfpc["sanitary"]["basis"].is_string());
        assert!(nfpc["sanitary"]["basis_note"].is_string());
        let fixed = ro.call_tool("export_cobie24", &json!({ "created_on": "2027-01-05T09:30:00" })).unwrap();
        let cj = fixed["cobie_json"].as_str().unwrap();
        assert!(cj.contains("2027-01-05T09:30:00") && !cj.contains("SN-"));

        let bcf_out = ro.call_tool("export_openbim_bcf", &json!({})).unwrap();
        let bcf_b64 = bcf_out["bcfzip_base64"].as_str().unwrap();
        let bcf_in = ro.call_tool("import_bcf_zip", &json!({ "bcfzip_base64": bcf_b64 })).unwrap();
        assert!(bcf_in.get("topic_count").is_some());
    }

    /// GlobalIds of an IFC text: the first argument of each entity when it is one.
    fn a1_gids(ifc: &str) -> std::collections::BTreeSet<String> {
        ifc.lines()
            .filter_map(|l| l.split_once("('").map(|(_, r)| r))
            .filter_map(|r| r.split_once('\'').map(|(g, _)| g.to_string()))
            .filter(|g| crate::openbim::valid_ifc_guid(g))
            .collect()
    }

    /// 5A-1 review A1, reproduction 1: two fresh sessions drawing different walls write
    /// files with no GlobalId in common, and the saved model carries its own GUID. A
    /// model whose GUID went missing gets one before anything is written.
    #[test]
    fn a1_fresh_sessions_share_no_global_ids() {
        let dir = std::env::temp_dir().join(format!("a1-mcp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let session = |k: &str, walls: &str| {
            let mut s = McpServer::new(Project::blank());
            // a new server holds a project with its own GUID from the start
            assert!(crate::openbim::valid_ifc_guid(&s.proj.guid), "{}", s.proj.guid);
            s.call_tool("run_planscript", &json!({ "script": walls })).unwrap();
            let ifc = s.call_tool("export_openbim_ifc4", &json!({})).unwrap()["ifc4"].as_str().unwrap().to_string();
            let path = dir.join(format!("{k}.planbom"));
            s.call_tool("save_project", &json!({ "path": path.to_string_lossy() })).unwrap();
            let saved = crate::model::read_project(&std::fs::read(&path).unwrap()).unwrap();
            assert!(crate::openbim::valid_ifc_guid(&saved.guid), "{k}: {:?}", saved.guid);
            (a1_gids(&ifc), saved.guid)
        };
        let (a, ga) = session("a", "WALL p1=(0,0) p2=(5000,0)\nWALL p1=(5000,0) p2=(5000,5000)");
        let (b, gb) = session("b", "WALL p1=(0,0) p2=(0,9000)\nWALL p1=(0,9000) p2=(7000,9000)");
        assert_ne!(ga, gb);
        assert!(a.len() > 10 && b.len() > 10);
        assert_eq!(a.intersection(&b).count(), 0, "{:?}", a.intersection(&b).collect::<Vec<_>>());
        let mut s = McpServer::new(Project::blank());
        s.proj.guid.clear();
        s.call_tool("export_openbim_ifc4", &json!({})).unwrap();
        assert!(crate::openbim::valid_ifc_guid(&s.proj.guid));
        std::fs::remove_dir_all(&dir).ok();
    }
}
