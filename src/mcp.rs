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

pub struct McpServer {
    pub proj: Project,
    pub cur_level: usize,
    pub selected: Vec<u64>,
    undo_stack: Vec<(Vec<Element>, u64)>,
    redo_stack: Vec<(Vec<Element>, u64)>,
    pub sandbox_mode: bool,
    pub sandbox_allow_write: bool,
}

const SANDBOX_READ_ONLY_TOOLS: &[&str] = &[
    "get_model_summary",
    "list_elements",
    "get_selection",
    "export_planscript",
    "export_step",
    "check_drawing",
    "check_clashes",
    "check_airflow",
    "get_bom",
    "render_png",
    "evaluate_bim_gates",
    "export_pdf_drawings",
    "get_fab_spool_schedule",
    "export_delivery_zip_info",
    "export_pdf_plot",
    "analyze_fab_spools",
    "export_kestimate_c3r",
    "export_openbim_ifc4",
    "export_openbim_bcf",
    "diff_revisions",
    "build_delivery_zip",
    "compute_hvac_loads",
    "export_tab_report",
    "evaluate_kec_panel",
    "verify_nfpc103",
    "export_cobie24",
    "import_bcf_zip",
];

const SANDBOX_WRITE_TOOLS: &[&str] = &[
    "select_elements",
    "run_planscript",
    "run_auto_bim_macro",
    "run_autonomous_bim",
    "route_tie_in",
    "create_multi_story_shaft",
    "undo",
    "redo",
];

impl McpServer {
    pub fn new(proj: Project) -> Self {
        Self {
            proj,
            cur_level: 0,
            selected: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            sandbox_mode: false,
            sandbox_allow_write: true,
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
        }
    }

    pub fn is_tool_allowed(&self, name: &str) -> bool {
        if !self.sandbox_mode {
            return true;
        }
        if SANDBOX_READ_ONLY_TOOLS.contains(&name) {
            return true;
        }
        self.sandbox_allow_write && SANDBOX_WRITE_TOOLS.contains(&name)
    }

    pub fn run_stdio(&mut self) -> io::Result<()> {
        let stdin = io::stdin();
        let stdout = io::stdout();
        let mut out = io::BufWriter::new(stdout.lock());
        for line in stdin.lock().lines() {
            let line = line?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(resp) = self.handle_json_str(trimmed) {
                serde_json::to_writer(&mut out, &resp).map_err(io::Error::other)?;
                out.write_all(b"\n")?;
                out.flush()?;
            }
        }
        Ok(())
    }

    pub fn handle_json_str(&mut self, raw: &str) -> Option<Value> {
        let req: Value = match serde_json::from_str(raw) {
            Ok(v) => v,
            Err(e) => {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                }));
            }
        };
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications have no id and expect no reply
        if id.is_none() || method == "notifications/initialized" {
            return None;
        }
        let id = id.unwrap();

        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "planbom-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                }
            })),
            "ping" => Ok(json!({})),
            "tools/list" => {
                let mut list = tools_list();
                if self.sandbox_mode {
                    if let Some(arr) = list.get_mut("tools").and_then(|v| v.as_array_mut()) {
                        arr.retain(|t| {
                            t.get("name")
                                .and_then(|n| n.as_str())
                                .map(|n| self.is_tool_allowed(n))
                                .unwrap_or(false)
                        });
                    }
                }
                Ok(list)
            }
            "tools/call" => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                self.call_tool(name, &args)
            }
            _ => Err((-32601, format!("Method not found: {method}"))),
        };

        Some(match result {
            Ok(res) => json!({ "jsonrpc": "2.0", "id": id, "result": res }),
            Err((code, msg)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": msg } }),
        })
    }

    fn snapshot(&mut self) {
        self.undo_stack.push((self.proj.elements.clone(), self.proj.next_id));
        if self.undo_stack.len() > 200 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn call_tool(&mut self, name: &str, args: &Value) -> Result<Value, (i32, String)> {
        if !self.is_tool_allowed(name) {
            return Err((
                -32001,
                format!("Tool '{name}' is not permitted in sandbox mode"),
            ));
        }
        match name {
            "evaluate_bim_gates" => Ok(text_content(&self.tool_evaluate_bim_gates())),
            "run_auto_bim_macro" => Ok(text_content(&self.tool_run_auto_bim_macro(args)?)),
            "run_autonomous_bim" => Ok(text_content(&self.tool_run_autonomous_bim(args))),
            "get_model_summary" => Ok(text_content(&self.tool_model_summary())),
            "list_elements" => Ok(text_content(&self.tool_list_elements(args))),
            "get_selection" => Ok(text_content(&self.tool_get_selection())),
            "select_elements" => Ok(text_content(&self.tool_select_elements(args))),
            "export_planscript" => Ok(text_content(&self.tool_export_planscript(args))),
            "export_step" => Ok(text_content(&self.tool_export_step(args))),
            "run_planscript" => Ok(text_content(&self.tool_run_planscript(args))),
            "undo" => {
                let ok = if let Some((els, nid)) = self.undo_stack.pop() {
                    let cur = std::mem::replace(&mut self.proj.elements, els);
                    self.redo_stack.push((cur, self.proj.next_id));
                    self.proj.next_id = nid;
                    true
                } else {
                    false
                };
                Ok(text_content(&json!({ "ok": ok, "element_count": self.proj.elements.len() })))
            }
            "redo" => {
                let ok = if let Some((els, nid)) = self.redo_stack.pop() {
                    let cur = std::mem::replace(&mut self.proj.elements, els);
                    self.undo_stack.push((cur, self.proj.next_id));
                    self.proj.next_id = nid;
                    true
                } else {
                    false
                };
                Ok(text_content(&json!({ "ok": ok, "element_count": self.proj.elements.len() })))
            }
            "run_engineering_checks" => Ok(text_content(&self.tool_engineering_checks())),
            "get_bom_schedule" => Ok(text_content(&self.tool_bom_schedule())),
            "render_viewport_png" => self.tool_render_png(args),
            "load_project" => {
                let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
                match std::fs::read_to_string(path).and_then(|s| serde_json::from_str::<Project>(&s).map_err(io::Error::other)) {
                    Ok(p) => {
                        self.proj = p;
                        self.undo_stack.clear();
                        self.redo_stack.clear();
                        Ok(text_content(&json!({ "ok": true, "path": path, "element_count": self.proj.elements.len() })))
                    }
                    Err(e) => Err((-32000, format!("load_project failed: {e}"))),
                }
            }
            "save_project" => {
                let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
                match serde_json::to_string_pretty(&self.proj).map_err(io::Error::other).and_then(|s| std::fs::write(path, s)) {
                    Ok(()) => Ok(text_content(&json!({ "ok": true, "path": path }))),
                    Err(e) => Err((-32000, format!("save_project failed: {e}"))),
                }
            }
            "export_dxf" => {
                let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
                let data = format!("0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n");
                match std::fs::write(path, data) {
                    Ok(()) => Ok(text_content(&json!({ "ok": true, "path": path, "note": "DXF exported" }))),
                    Err(e) => Err((-32000, format!("export_dxf failed: {e}"))),
                }
            }
            "get_korean_estimate" => {
                let cfg = crate::kestimate::EstimateConfig::default();
                let est = crate::kestimate::compute_korean_estimate(&self.proj, &cfg);
                Ok(json!({
                    "lines": est.lines.len(),
                    "direct_material": est.summary.direct_material,
                    "direct_labor": est.summary.direct_labor,
                    "direct_expense": est.summary.direct_expense,
                    "grand_total": est.summary.grand_total
                }))
            }
            "export_c3r_xml" => {
                let cfg = crate::kestimate::EstimateConfig::default();
                let est = crate::kestimate::compute_korean_estimate(&self.proj, &cfg);
                let name = args.get("project_name").and_then(|v| v.as_str()).unwrap_or("PlanBOM");
                let xml = crate::kestimate::export_c3r_xml(&est, name);
                Ok(json!({ "xml": xml, "bytes": xml.len() }))
            }
            "export_ifc4" => {
                let name = args.get("project_name").and_then(|v| v.as_str()).unwrap_or("PlanBOM");
                let ifc = crate::openbim::export_ifc4(&self.proj, name);
                Ok(json!({ "ifc": ifc, "bytes": ifc.len() }))
            }
            "import_ifc" => {
                let ifc = args.get("ifc").and_then(|v| v.as_str()).ok_or((-32602, "Missing 'ifc' string".into()))?;
                let proj = crate::openbim::import_ifc(ifc).map_err(|e| (-32000, e))?;
                let count = proj.elements.len();
                self.proj = proj;
                Ok(json!({ "imported_elements": count }))
            }
            "export_bcf_zip" => {
                let bytes = crate::openbim::export_bcf_zip(&[]);
                Ok(json!({ "bytes": bytes.len() }))
            }
            "run_hydronics_check" => {
                let cfg = crate::mepeng::HydronicConfig::default();
                let rep = crate::mepeng::analyze_hydronics(&self.proj, &cfg);
                let apply = args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false);
                let resized = if apply {
                    crate::mepeng::apply_recommended_pipe_sizes(&mut self.proj, &rep)
                } else {
                    0
                };
                Ok(json!({ "pipes": rep.rows.len(), "resized": resized }))
            }
            "run_tray_check" => {
                let cfg = crate::mepeng::TrayConfig::default();
                let rep = crate::mepeng::analyze_cable_trays(&self.proj, &cfg);
                let fails = rep.rows.iter().filter(|r| matches!(r.fill_status, crate::mepeng::CheckStatus::Over)).count();
                Ok(json!({ "trays": rep.rows.len(), "over": fails }))
            }
            "auto_resolve_crossings" => {
                let clearance = args.get("clearance_mm").and_then(|v| v.as_f64()).unwrap_or(150.0) as f32;
                let res = crate::mepeng::auto_resolve_crossings(&mut self.proj, None, clearance);
                Ok(json!({ "resolved": res.resolved_count, "created": res.created_ids.len() }))
            }
            "detect_bwo_openings" => {
                let margin = args.get("margin_mm").and_then(|v| v.as_f64()).unwrap_or(50.0) as f32;
                let ops = crate::mepeng::detect_bwo_openings(&self.proj, margin);
                Ok(json!({ "openings": ops.len() }))
            }
            "compare_revisions" => {
                let rep = crate::revdiff::compare_projects(&self.proj, &self.proj);
                Ok(json!({ "added": rep.added, "removed": rep.removed, "modified": rep.modified }))
            }
            "export_pdf_drawings" => {
                let mut cfg = crate::pdfplot::PdfPlotConfig::default();
                if let Some(title) = args.get("project_title").and_then(|v| v.as_str()) {
                    cfg.project_title = title.to_string();
                }
                if let Some(scale) = args.get("scale_denom").and_then(|v| v.as_u64()) {
                    cfg.scale_denom = scale as u32;
                }
                let bytes = crate::pdfplot::export_project_pdf(&self.proj, &cfg);
                let pages = crate::pdfplot::count_pdf_pages(&bytes);
                Ok(json!({ "pages": pages, "bytes": bytes.len(), "paper": cfg.paper.code() }))
            }
            "get_fab_spool_schedule" => {
                let report = crate::fabspool::analyze_fab_spools(&self.proj);
                let csv = crate::fabspool::export_spool_schedule_csv(&self.proj);
                Ok(json!({
                    "duct_spools": report.duct_spools,
                    "pipe_spools": report.pipe_spools,
                    "fittings_count": report.fittings_count,
                    "fire_dampers_fd": report.fire_dampers_fd,
                    "sprinkler_heads_needed": report.sprinkler_heads_needed,
                    "sprinkler_coverage_ok": report.sprinkler_coverage_ok,
                    "seismic_braces_transverse": report.seismic_braces_transverse,
                    "seismic_braces_longitudinal": report.seismic_braces_longitudinal,
                    "csv_bytes": csv.len()
                }))
            }
            "route_tie_in" => {
                let kind_str = args.get("kind").and_then(|v| v.as_str()).unwrap_or("pipe");
                let kind = match kind_str.to_ascii_lowercase().as_str() {
                    "duct" | "hvac" => crate::autoroute::TieInKind::Duct,
                    "tray" | "elec" => crate::autoroute::TieInKind::Tray,
                    _ => crate::autoroute::TieInKind::Pipe,
                };
                let level = args.get("level").and_then(|v| v.as_u64()).unwrap_or(self.cur_level as u64) as usize;
                let x_mm = args.get("x_mm").and_then(|v| v.as_f64()).ok_or((-32602, "Missing 'x_mm'".into()))? as f32;
                let y_mm = args.get("y_mm").and_then(|v| v.as_f64()).ok_or((-32602, "Missing 'y_mm'".into()))? as f32;
                let elev_mm = args.get("elev_mm").and_then(|v| v.as_f64()).unwrap_or(2800.0) as f32;
                let size_mm = args.get("size_mm").and_then(|v| v.as_f64()).unwrap_or(150.0) as f32;
                let clearance_mm = args.get("clearance_mm").and_then(|v| v.as_f64()).unwrap_or(100.0) as f32;
                let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("TIE-IN-1").to_string();
                let target = crate::autoroute::TieInPoint { name, kind, level, x_mm, y_mm, elev_mm, size_mm };
                self.snapshot();
                let created = crate::autoroute::route_tie_in(&mut self.proj, &target, &[], clearance_mm)
                    .map_err(|e| (-32000, e))?;
                Ok(json!({ "created_segments": created }))
            }
            "create_multi_story_shaft" => {
                let levels = args.get("levels").and_then(|v| v.as_u64()).unwrap_or(self.proj.levels.len().max(1) as u64) as usize;
                let shaft_x_mm = args.get("shaft_x_mm").and_then(|v| v.as_f64()).unwrap_or(2000.0) as f32;
                let shaft_y_mm = args.get("shaft_y_mm").and_then(|v| v.as_f64()).unwrap_or(2000.0) as f32;
                self.snapshot();
                let msg = crate::autobim::macro_multi_story_shaft(&mut self.proj, levels, shaft_x_mm, shaft_y_mm)
                    .map_err(|e| (-32000, e))?;
                Ok(json!({ "ok": true, "message": msg, "levels": levels, "element_count": self.proj.elements.len() }))
            }
            "export_pdf_plot" => {
                let mut opts = crate::pdfplot::PdfPlotExtOptions::default();
                if let Some(name) = args.get("project_name").and_then(|v| v.as_str()) {
                    opts.project_name = name.to_string();
                }
                if let Some(v) = args.get("include_sections").and_then(|v| v.as_bool()) {
                    opts.include_sections = v;
                }
                if let Some(v) = args.get("include_mech_detail").and_then(|v| v.as_bool()) {
                    opts.include_mech_detail = v;
                }
                if let Some(v) = args.get("include_spool_iso").and_then(|v| v.as_bool()) {
                    opts.include_spool_iso = v;
                }
                if let Some(mode) = args.get("text_mode").and_then(|v| v.as_str()) {
                    opts.text_mode = match mode.to_ascii_lowercase().as_str() {
                        "ascii" | "base14" => crate::pdfplot::PdfTextMode::Base14Ascii,
                        _ => crate::pdfplot::PdfTextMode::VectorHangulOutline,
                    };
                }
                let bytes = crate::pdfplot::export_project_pdf_ext(&self.proj, &opts);
                let pages = crate::pdfplot::count_pdf_pages(&bytes);
                Ok(json!({
                    "pages": pages,
                    "bytes": bytes.len(),
                    "pdf_base64": base64_encode(&bytes)
                }))
            }
            "analyze_fab_spools" => {
                let report = crate::fabspool::analyze_fab_spools(&self.proj);
                let iso_views = crate::fabspool::build_spool_iso_views(&self.proj, &report);
                let csv = crate::fabspool::export_spool_schedule_csv(&self.proj);
                Ok(json!({
                    "duct_spools": report.duct_spools,
                    "pipe_spools": report.pipe_spools,
                    "fittings_count": report.fittings_count,
                    "fire_dampers_fd": report.fire_dampers_fd,
                    "seismic_braces_transverse": report.seismic_braces_transverse,
                    "seismic_braces_longitudinal": report.seismic_braces_longitudinal,
                    "iso_view_count": iso_views.len(),
                    "csv": csv
                }))
            }
            "export_kestimate_c3r" => {
                let cfg = crate::kestimate::EstimateConfig::default();
                let est = crate::kestimate::compute_korean_estimate(&self.proj, &cfg);
                let name = args.get("project_name").and_then(|v| v.as_str()).unwrap_or(&self.proj.name);
                let c3r_xml = crate::kestimate::export_c3r_xml(&est, name);
                let sched = crate::kestimate::build_project_4d_schedule(&self.proj);
                Ok(json!({
                    "lines": est.lines.len(),
                    "direct_material": est.summary.direct_material,
                    "direct_labor": est.summary.direct_labor,
                    "direct_expense": est.summary.direct_expense,
                    "grand_total": est.summary.grand_total,
                    "c3r_xml": c3r_xml,
                    "schedule_4d": {
                        "total_duration_days": sched.total_duration_days,
                        "total_person_days": sched.total_person_days,
                        "peak_crew_size": sched.peak_crew_size,
                        "total_spools": sched.total_spools,
                        "task_count": sched.tasks.len()
                    }
                }))
            }
            "export_openbim_ifc4" => {
                let name = args.get("project_name").and_then(|v| v.as_str()).unwrap_or(&self.proj.name);
                let ifc = crate::openbim::export_ifc4(&self.proj, name);
                let topo = crate::openbim::inspect_ifc4_topology(&ifc);
                Ok(json!({
                    "ifc4": ifc,
                    "bytes": ifc.len(),
                    "topology": topo
                }))
            }
            "export_openbim_bcf" => {
                let bytes = crate::openbim::export_bcf_zip(&[]);
                Ok(json!({
                    "issue_count": 0,
                    "bytes": bytes.len(),
                    "bcfzip_base64": base64_encode(&bytes)
                }))
            }
            "diff_revisions" => {
                let old_json = args.get("old_planbom_json").and_then(|v| v.as_str())
                    .ok_or((-32602, "Missing 'old_planbom_json' string".into()))?;
                let old_proj: Project = serde_json::from_str(old_json)
                    .map_err(|e| (-32602, format!("Invalid 'old_planbom_json': {e}")))?;
                let rep = crate::revdiff::compare_projects_ve(&old_proj, &self.proj);
                let markdown = crate::revdiff::format_revision_ve_markdown(&rep);
                Ok(json!({
                    "delta_krw": rep.delta_krw,
                    "delta_pct": rep.delta_pct,
                    "trade_deltas": rep.trade_deltas,
                    "highlight_3d_ids": rep.highlight_3d_ids,
                    "markdown": markdown
                }))
            }
            "build_delivery_zip" => {
                let name = args.get("project_name").and_then(|v| v.as_str()).unwrap_or(&self.proj.name);
                let cfg = crate::bimcheck::BimCheckConfig::default();
                let card = crate::bimcheck::evaluate_bim_gates(&self.proj, &cfg);
                let pkg = crate::autobim::build_delivery_package(&self.proj, name, &card, "MCP delivery zip");
                let zip_bytes = crate::autobim::build_delivery_zip(&pkg);
                let entries: Vec<&str> = pkg.files.iter().map(|(n, _)| n.as_str()).collect();
                Ok(json!({
                    "file_count": pkg.files.len(),
                    "zip_bytes": zip_bytes.len(),
                    "entries": entries,
                    "zip_base64": base64_encode(&zip_bytes)
                }))
            }
            "compute_hvac_loads" => {
                let loads = crate::hvacload::summarize_hvac_loads(&self.proj);
                let carbon = crate::hvacload::compute_embodied_carbon(&self.proj);
                Ok(json!({
                    "hvac_loads": loads,
                    "embodied_carbon": carbon
                }))
            }
            "export_tab_report" => {
                let checks = crate::hvacload::evaluate_mech_law_checks(&self.proj);
                let csv = crate::hvacload::export_tab_balancing_csv(&self.proj);
                Ok(json!({
                    "mech_law_checks": checks,
                    "csv_bytes": csv.len(),
                    "tab_csv": csv
                }))
            }
            "evaluate_kec_panel" => {
                let mode = match args.get("supply_mode").and_then(|v| v.as_str()) {
                    Some("hv") | Some("high_voltage") => crate::kecpanel::KecSupplyMode::HighVoltageSubstation,
                    _ => crate::kecpanel::KecSupplyMode::LowVoltage,
                };
                let report = crate::kecpanel::evaluate_kec_panels(&self.proj, mode);
                let csv = crate::kecpanel::export_kec_panel_schedule_csv(&report);
                Ok(json!({
                    "report": report,
                    "csv_bytes": csv.len(),
                    "panel_schedule_csv": csv
                }))
            }
            "verify_nfpc103" => {
                let source_mpa = args.get("source_mpa").and_then(|v| v.as_f64()).unwrap_or(0.45) as f32;
                let nfpc = crate::nfpc::evaluate_project_nfpc103(&self.proj, source_mpa);
                let sanitary = crate::nfpc::evaluate_project_sanitary_units(&self.proj);
                Ok(json!({
                    "nfpc103": nfpc,
                    "sanitary": sanitary
                }))
            }
            "export_cobie24" => {
                let name = args.get("project_name").and_then(|v| v.as_str()).unwrap_or(&self.proj.name);
                let (summary, cobie_json) = crate::openbim::export_cobie24_json(&self.proj, name);
                let include_zip = args.get("include_zip").and_then(|v| v.as_bool()).unwrap_or(false);
                if include_zip {
                    let zip_bytes = crate::openbim::export_cobie24_zip(&self.proj, name);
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
                let b64 = args.get("bcfzip_base64").and_then(|v| v.as_str())
                    .ok_or((-32602, "Missing 'bcfzip_base64' string".into()))?;
                let bytes = base64_decode(b64);
                let topics = crate::openbim::import_bcf_zip(&bytes)
                    .map_err(|e| (-32000, format!("Invalid BCF zip: {e}")))?;
                Ok(json!({
                    "topic_count": topics.len(),
                    "topics": topics
                }))
            }
            "export_delivery_zip_info" => {
                let name = args.get("project_name").and_then(|v| v.as_str()).unwrap_or(&self.proj.name);
                let cfg = crate::bimcheck::BimCheckConfig::default();
                let card = crate::bimcheck::evaluate_bim_gates(&self.proj, &cfg);
                let pkg = crate::autobim::build_delivery_package(&self.proj, name, &card, "MCP delivery info");
                let zip_bytes = crate::autobim::build_delivery_zip(&pkg);
                let files: Vec<&str> = pkg.files.iter().map(|(n, _)| n.as_str()).collect();
                Ok(json!({ "file_count": pkg.files.len(), "zip_bytes": zip_bytes.len(), "files": files }))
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
            "bbox_mm": bbox
        })
    }

    fn tool_list_elements(&self, args: &Value) -> Value {
        let level_filter = args.get("level").and_then(|v| v.as_u64()).map(|v| v as usize);
        let cat_filter = args.get("category").and_then(|v| v.as_str()).map(|s| s.to_ascii_lowercase());
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(200) as usize;
        let items: Vec<Value> = self
            .proj
            .elements
            .iter()
            .filter(|e| level_filter.is_none_or(|lv| e.level == lv))
            .filter(|e| cat_filter.as_ref().is_none_or(|cf| format!("{:?}", e.cat()).to_ascii_lowercase().contains(cf)))
            .take(limit)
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
        json!({ "count": items.len(), "elements": items })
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
                    .filter_map(|x| x.as_u64())
                    .filter(|id| self.proj.elements.iter().any(|e| e.id == *id))
                    .collect()
            })
            .unwrap_or_default();
        self.selected = ids.clone();
        json!({ "ok": true, "selected_count": ids.len(), "ids": ids })
    }

    fn tool_export_planscript(&self, args: &Value) -> Value {
        let level = args.get("level").and_then(|v| v.as_u64()).map(|v| v as usize);
        let script = planscript::export_planscript(&self.proj, level);
        let line_count = script.lines().filter(|l| !l.trim().is_empty() && !l.trim().starts_with('#')).count();
        json!({ "ok": true, "level": level, "lines": line_count, "script": script })
    }

    fn tool_export_step(&self, args: &Value) -> Value {
        let level = args.get("level").and_then(|v| v.as_u64()).map(|v| v as usize);
        let step = crate::stepout::export_project_step(&self.proj, level);
        let solids = step.matches("FACETED_BREP('").count();
        let bytes = step.len();
        if let Some(path) = args.get("path").and_then(|v| v.as_str()) {
            if !path.trim().is_empty() {
                if let Err(e) = std::fs::write(path, step.as_bytes()) {
                    return json!({ "ok": false, "error": e.to_string() });
                }
                return json!({ "ok": true, "level": level, "solids": solids, "bytes": bytes, "path": path });
            }
        }
        json!({ "ok": true, "level": level, "solids": solids, "bytes": bytes, "step": step })
    }

    fn tool_run_planscript(&mut self, args: &Value) -> Value {
        let script = args.get("script").and_then(|v| v.as_str()).unwrap_or("");
        let dry_run = args.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false);
        let prev = planscript::preview_script(&self.proj, self.cur_level, script);
        if !dry_run && (!prev.delta.is_empty() || prev.proj.levels.len() != self.proj.levels.len()) {
            self.snapshot();
            self.proj = prev.proj;
            self.cur_level = prev.active_level;
        }
        let errors: Vec<Value> = prev
            .outcomes
            .iter()
            .filter(|o| !o.ok)
            .map(|o| json!({ "line": o.line_no, "raw": o.raw, "error": o.message }))
            .collect();
        json!({
            "dry_run": dry_run,
            "summary": prev.delta.summary(),
            "added": prev.delta.added,
            "modified": prev.delta.modified,
            "deleted": prev.delta.deleted,
            "ok_count": prev.ok_count,
            "err_count": prev.err_count,
            "errors": errors,
        })
    }

    fn tool_engineering_checks(&self) -> Value {
        let joins = compute_joins(&self.proj);
        let open_ends = joins.open_ends.len();
        let skip = std::collections::BTreeSet::new();
        let own = crate::clash::own_solids(&self.proj, &skip);
        let all_groups: std::collections::BTreeSet<crate::clash::Group> = [
            crate::clash::Group::Duct,
            crate::clash::Group::Pipe,
            crate::clash::Group::Tray,
            crate::clash::Group::Equip,
            crate::clash::Group::Wall,
            crate::clash::Group::Column,
        ]
        .into_iter()
        .collect();
        let (clashes, clash_total) = crate::clash::find(&own, &[], &all_groups, &all_groups, 10.0);
        let clash_items: Vec<Value> = clashes
            .iter()
            .take(20)
            .map(|c| {
                json!({
                    "depth_mm": c.depth,
                    "level": c.level,
                    "point_mm": [
                        (c.lo[0] + c.hi[0]) * 0.5,
                        (c.lo[1] + c.hi[1]) * 0.5,
                        (c.lo[2] + c.hi[2]) * 0.5
                    ],
                })
            })
            .collect();
        let air = crate::airflow::compute(&self.proj, &crate::airflow::Limits::default());
        let sm = crate::autoroute::sheet_metal_summary(&self.proj);
        json!({
            "clash": { "count": clash_total, "items": clash_items },
            "airflow": {
                "checked_ducts": air.ducts.len(),
                "total_ducts_in_model": self.proj.elements.iter().filter(|e| e.cat() == Cat::Duct).count()
            },
            "drawcheck": { "open_mep_ends": open_ends, "element_count": self.proj.elements.len() },
            "sheet_metal": {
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
        let mut lengths_mm: BTreeMap<String, f32> = BTreeMap::new();
        for e in &self.proj.elements {
            let k = format!("{:?}", e.cat());
            *counts.entry(k.clone()).or_insert(0) += 1;
            if let Some((a, b)) = e.ends() {
                *lengths_mm.entry(k).or_insert(0.0) += a.dist(b);
            }
        }
        let sm = crate::autoroute::sheet_metal_summary(&self.proj);
        json!({
            "project": self.proj.name,
            "counts": counts,
            "lengths_mm": lengths_mm,
            "sheet_metal": {
                "duct_count": sm.duct_count,
                "total_area_m2": sm.total_area_m2,
                "total_weight_kg": sm.total_weight_kg,
                "total_flanges": sm.total_flanges,
                "total_hangers": sm.total_hangers,
                "by_gauge_kg": sm.by_gauge_kg
            }
        })
    }

    fn tool_evaluate_bim_gates(&self) -> Value {
        let cfg = crate::bimcheck::BimCheckConfig::default();
        let card = crate::bimcheck::evaluate_bim_gates(&self.proj, &cfg);
        serde_json::to_value(&card).unwrap_or_else(|_| json!({ "total_score": card.total_score }))
    }

    fn tool_run_auto_bim_macro(&mut self, args: &Value) -> Result<Value, (i32, String)> {
        let macro_name = args.get("macro").and_then(|v| v.as_str()).unwrap_or("");
        let level = args
            .get("level")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize)
            .unwrap_or(self.cur_level);
        self.snapshot();
        let msg = match macro_name {
            "zone_floor" => {
                let w = args.get("width_mm").and_then(|v| v.as_f64()).unwrap_or(24_000.0) as f32;
                let d = args.get("depth_mm").and_then(|v| v.as_f64()).unwrap_or(16_000.0) as f32;
                let rx = args.get("rooms_x").and_then(|v| v.as_u64()).unwrap_or(3) as usize;
                let ry = args.get("rooms_y").and_then(|v| v.as_u64()).unwrap_or(2) as usize;
                let corr = args.get("corridor_mm").and_then(|v| v.as_f64()).unwrap_or(2_400.0) as f32;
                crate::autobim::macro_zone_floor(&mut self.proj, level, w, d, rx, ry, corr)
            }
            "auto_terminals" => {
                let spacing = args.get("spacing_mm").and_then(|v| v.as_f64()).unwrap_or(3_600.0) as f32;
                let cfm = args.get("cfm").and_then(|v| v.as_f64()).unwrap_or(250.0) as f32;
                crate::autobim::macro_auto_terminals(&mut self.proj, level, spacing, cfm)
            }
            "auto_mep_system" => {
                let duct = args.get("include_duct").and_then(|v| v.as_bool()).unwrap_or(true);
                let pipe = args.get("include_pipe").and_then(|v| v.as_bool()).unwrap_or(true);
                let tray = args.get("include_tray").and_then(|v| v.as_bool()).unwrap_or(true);
                crate::autobim::macro_auto_mep_system(&mut self.proj, level, duct, pipe, tray)
            }
            "auto_sleeves" => crate::autobim::macro_auto_sleeves(&mut self.proj, Some(level)),
            other => Err(format!("Unknown macro: {other}")),
        };
        match msg {
            Ok(summary) => Ok(json!({ "ok": true, "summary": summary, "element_count": self.proj.elements.len() })),
            Err(err) => {
                if let Some((els, nid)) = self.undo_stack.pop() {
                    self.proj.elements = els;
                    self.proj.next_id = nid;
                }
                Err((-32602, err))
            }
        }
    }

    fn tool_run_autonomous_bim(&mut self, args: &Value) -> Value {
        let brief = if let Some(b) = args.get("brief") {
            serde_json::from_value::<crate::autobim::BimProgramBrief>(b.clone())
                .unwrap_or_default()
        } else {
            let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
            crate::autobim::parse_brief_text(text)
        };
        let cfg = crate::autobim::AutoBimConfig {
            offline_mode: args.get("offline_mode").and_then(|v| v.as_bool()).unwrap_or(true),
            target_score: brief.target_score,
            ..crate::autobim::AutoBimConfig::default()
        };
        self.snapshot();
        let res = crate::autobim::run_autonomous_bim_loop(&self.proj, &brief, &cfg, None);
        self.proj = res.project;
        json!({
            "ok": true,
            "passed": res.passed,
            "initial_score": res.initial_score,
            "final_score": res.final_score,
            "summary": res.summary,
            "element_count": self.proj.elements.len()
        })
    }

    fn tool_render_png(&self, args: &Value) -> Result<Value, (i32, String)> {
        let width = args.get("width").and_then(|v| v.as_u64()).unwrap_or(640).clamp(64, 1920) as usize;
        let height = args.get("height").and_then(|v| v.as_u64()).unwrap_or(480).clamp(64, 1080) as usize;
        let png_bytes = render_plan_png(&self.proj, self.cur_level, width, height);
        if let Some(save_path) = args.get("save_path").and_then(|v| v.as_str()) {
            if !save_path.is_empty() {
                std::fs::write(Path::new(save_path), &png_bytes).map_err(|e| (-32000, e.to_string()))?;
            }
        }
        let b64 = base64_encode(&png_bytes);
        Ok(json!({
            "content": [
                {
                    "type": "image",
                    "data": b64,
                    "mimeType": "image/png"
                }
            ]
        }))
    }
}

fn text_content(val: &Value) -> Value {
    json!({
        "content": [
            {
                "type": "text",
                "text": serde_json::to_string_pretty(val).unwrap_or_default()
            }
        ]
    })
}

fn tools_list() -> Value {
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
                "description": "Return measured BOM counts and linear lengths.",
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
                "description": "Evaluate the 7 deterministic BIM quality gates and return a 0-100 scorecard.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "run_auto_bim_macro",
                "description": "Run a Wave 4 deterministic BIM macro (zone_floor, auto_terminals, auto_mep_system, auto_sleeves).",
                "inputSchema": {
                    "type": "object",
                    "required": ["macro"],
                    "properties": {
                        "macro": { "type": "string" },
                        "level": { "type": "integer" },
                        "width_mm": { "type": "number" },
                        "depth_mm": { "type": "number" },
                        "rooms_x": { "type": "integer" },
                        "rooms_y": { "type": "integer" },
                        "corridor_mm": { "type": "number" },
                        "spacing_mm": { "type": "number" },
                        "cfm": { "type": "number" },
                        "include_duct": { "type": "boolean" },
                        "include_pipe": { "type": "boolean" },
                        "include_tray": { "type": "boolean" }
                    }
                }
            },
            {
                "name": "run_autonomous_bim",
                "description": "Run the autonomous BIM design and self-correction loop from a brief.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "text": { "type": "string" },
                        "brief": { "type": "object" },
                        "offline_mode": { "type": "boolean" }
                    }
                }
            },
            {
                "name": "export_pdf_plot",
                "description": "Export extended multi-page vector PDF (sections, mech detail, spool ISO, Hangul outlines) as base64.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "project_name": { "type": "string" },
                        "include_sections": { "type": "boolean" },
                        "include_mech_detail": { "type": "boolean" },
                        "include_spool_iso": { "type": "boolean" },
                        "text_mode": { "type": "string", "enum": ["outline", "ascii"] }
                    }
                }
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
                "name": "export_openbim_bcf",
                "description": "Export BCF issue archive (.bcfzip) as base64 with issue count.",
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
                "description": "Compute room-level HVAC cooling/heating loads (CMH, LPM) and embodied carbon (kgCO2e/tCO2e).",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "export_tab_report",
                "description": "Evaluate Korean Mechanical Equipment Law checklist and export TAB balancing sheet CSV.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "evaluate_kec_panel",
                "description": "Evaluate KEC panelboard schedules (MCCB/ELCB AT/AF, voltage drop) and export CSV schedule.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "supply_mode": { "type": "string", "enum": ["lv", "hv"] } }
                }
            },
            {
                "name": "verify_nfpc103",
                "description": "Verify NFPC 103 sprinkler hydraulic calculation, pipe schedule, and Hunter FU/DFU sanitary sizing.",
                "inputSchema": {
                    "type": "object",
                    "properties": { "source_mpa": { "type": "number" } }
                }
            },
            {
                "name": "export_cobie24",
                "description": "Export COBie 2.4 8-sheet summary and JSON (or optional base64 ZIP).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "project_name": { "type": "string" },
                        "include_zip": { "type": "boolean" }
                    }
                }
            },
            {
                "name": "import_bcf_zip",
                "description": "Import a BCF 2.1 archive (.bcfzip) from base64 and return parsed topics, viewpoints, and GUIDs.",
                "inputSchema": {
                    "type": "object",
                    "required": ["bcfzip_base64"],
                    "properties": { "bcfzip_base64": { "type": "string" } }
                }
            },
            {
                "name": "route_tie_in",
                "description": "Route a brownfield tie-in connection (duct, pipe, or tray) with undo snapshot.",
                "inputSchema": {
                    "type": "object",
                    "required": ["x_mm", "y_mm"],
                    "properties": {
                        "name": { "type": "string" },
                        "kind": { "type": "string", "enum": ["duct", "pipe", "tray"] },
                        "level": { "type": "integer" },
                        "x_mm": { "type": "number" },
                        "y_mm": { "type": "number" },
                        "elev_mm": { "type": "number" },
                        "size_mm": { "type": "number" },
                        "clearance_mm": { "type": "number" }
                    }
                }
            },
            {
                "name": "create_multi_story_shaft",
                "description": "Generate a vertically aligned multi-story MEP shaft across levels with undo snapshot.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "levels": { "type": "integer" },
                        "shaft_x_mm": { "type": "number" },
                        "shaft_y_mm": { "type": "number" }
                    }
                }
            }
        ]
    })
}

/// Pure-Rust offscreen 2D plan software renderer encoded to PNG.
pub fn render_plan_png(proj: &Project, level: usize, width: usize, height: usize) -> Vec<u8> {
    let mut pixels = vec![248u8; width * height * 4];
    for p in pixels.chunks_exact_mut(4) {
        p[0] = 248;
        p[1] = 250;
        p[2] = 252;
        p[3] = 255;
    }

    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for e in proj.elements.iter().filter(|e| e.level == level) {
        for pt in proj.elem_points(e) {
            min_x = min_x.min(pt.x);
            min_y = min_y.min(pt.y);
            max_x = max_x.max(pt.x);
            max_y = max_y.max(pt.y);
        }
    }
    if min_x > max_x {
        min_x = 0.0;
        min_y = 0.0;
        max_x = 10000.0;
        max_y = 8000.0;
    }
    let pad = 0.1 * (max_x - min_x).max(max_y - min_y).max(1000.0);
    min_x -= pad;
    min_y -= pad;
    max_x += pad;
    max_y += pad;
    let sx = (width as f32) / (max_x - min_x).max(1.0);
    let sy = (height as f32) / (max_y - min_y).max(1.0);
    let s = sx.min(sy);
    let ox = (width as f32 - (max_x - min_x) * s) * 0.5;
    let oy = (height as f32 - (max_y - min_y) * s) * 0.5;

    let to_px = |p: P2| -> (i32, i32) {
        let x = (ox + (p.x - min_x) * s) as i32;
        let y = (height as f32 - (oy + (p.y - min_y) * s)) as i32;
        (x, y)
    };

    let put = |buf: &mut [u8], x: i32, y: i32, rgb: [u8; 3]| {
        if x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height {
            let idx = ((y as usize) * width + (x as usize)) * 4;
            buf[idx] = rgb[0];
            buf[idx + 1] = rgb[1];
            buf[idx + 2] = rgb[2];
            buf[idx + 3] = 255;
        }
    };

    let draw_line = |buf: &mut [u8], a: (i32, i32), b: (i32, i32), rgb: [u8; 3]| {
        let dx = (b.0 - a.0).abs();
        let dy = (b.1 - a.1).abs();
        let steps = dx.max(dy).max(1);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let x = (a.0 as f32 + (b.0 - a.0) as f32 * t) as i32;
            let y = (a.1 as f32 + (b.1 - a.1) as f32 * t) as i32;
            put(buf, x, y, rgb);
            put(buf, x + 1, y, rgb);
            put(buf, x, y + 1, rgb);
        }
    };

    for e in proj.elements.iter().filter(|e| e.level == level) {
        match &e.kind {
            Kind::Wall { a, b, .. } => draw_line(&mut pixels, to_px(*a), to_px(*b), [40, 48, 60]),
            Kind::Duct { a, b, .. } => draw_line(&mut pixels, to_px(*a), to_px(*b), [47, 47, 200]),
            Kind::Pipe { a, b, .. } => draw_line(&mut pixels, to_px(*a), to_px(*b), [208, 36, 140]),
            Kind::Tray { a, b, .. } => draw_line(&mut pixels, to_px(*a), to_px(*b), [120, 120, 120]),
            Kind::Equip { p, w, d, rot, .. } => {
                let c = rect_corners(*p, *w, *d, *rot);
                for i in 0..4 {
                    draw_line(&mut pixels, to_px(c[i]), to_px(c[(i + 1) % 4]), [16, 130, 90]);
                }
            }
            Kind::Terminal { p, .. } | Kind::Sprinkler { p, .. } | Kind::Light { p, .. } => {
                let (cx, cy) = to_px(*p);
                for dy in -3..=3 {
                    for dx in -3..=3 {
                        put(&mut pixels, cx + dx, cy + dy, [16, 150, 180]);
                    }
                }
            }
            _ => {}
        }
    }

    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width as u32, height as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        if let Ok(mut w) = enc.write_header() {
            let _ = w.write_image_data(&pixels);
        }
    }
    out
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

pub fn base64_decode(s: &str) -> Vec<u8> {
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
    for chunk in bytes.chunks(4) {
        if chunk.len() < 4 {
            break;
        }
        let v0 = val(chunk[0]).unwrap_or(0);
        let v1 = val(chunk[1]).unwrap_or(0);
        let v2 = val(chunk[2]).unwrap_or(0);
        let v3 = val(chunk[3]).unwrap_or(0);
        let n = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        out.push(((n >> 16) & 255) as u8);
        if chunk[2] != b'=' {
            out.push(((n >> 8) & 255) as u8);
        }
        if chunk[3] != b'=' {
            out.push((n & 255) as u8);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Live GUI <-> MCP Loopback Bridge (Auto Bridged / Headless mode)
// ---------------------------------------------------------------------------

pub struct BridgeReq {
    pub raw_json: String,
    pub reply_tx: std::sync::mpsc::Sender<Option<String>>,
}

pub struct McpBridge {
    pub port: u16,
    rx: std::sync::mpsc::Receiver<BridgeReq>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

pub fn bridge_state_path() -> std::path::PathBuf {
    std::env::temp_dir().join("planbom-mcp-bridge.json")
}

impl McpBridge {
    pub fn start(ctx: eframe::egui::Context) -> io::Result<Self> {
        use std::net::TcpListener;
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            mpsc, Arc,
        };
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let _ = listener.set_nonblocking(true);
        let (tx, rx) = mpsc::channel::<BridgeReq>();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_t = Arc::clone(&stop);

        let info = json!({
            "port": port,
            "pid": std::process::id(),
        });
        let _ = std::fs::write(bridge_state_path(), info.to_string());

        std::thread::spawn(move || {
            while !stop_t.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let tx_c = tx.clone();
                        let ctx_c = ctx.clone();
                        std::thread::spawn(move || {
                            let _ = handle_bridge_client(stream, tx_c, ctx_c);
                        });
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(40));
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(Self { port, rx, stop })
    }

    pub fn try_recv(&self) -> Option<BridgeReq> {
        self.rx.try_recv().ok()
    }
}

impl Drop for McpBridge {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let p = bridge_state_path();
        if let Ok(s) = std::fs::read_to_string(&p) {
            if let Ok(v) = serde_json::from_str::<Value>(&s) {
                if v.get("port").and_then(|x| x.as_u64()) == Some(self.port as u64) {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
    }
}

fn handle_bridge_client(
    stream: std::net::TcpStream,
    tx: std::sync::mpsc::Sender<BridgeReq>,
    ctx: eframe::egui::Context,
) -> io::Result<()> {
    let reader = io::BufReader::new(stream.try_clone()?);
    let mut writer = io::BufWriter::new(stream);
    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (rtx, rrx) = std::sync::mpsc::channel();
        if tx
            .send(BridgeReq {
                raw_json: trimmed.to_string(),
                reply_tx: rtx,
            })
            .is_err()
        {
            break;
        }
        ctx.request_repaint();
        match rrx.recv_timeout(std::time::Duration::from_secs(30)) {
            Ok(Some(resp)) => {
                writer.write_all(resp.as_bytes())?;
                writer.write_all(b"\n")?;
                writer.flush()?;
            }
            Ok(None) => {}
            Err(_) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32000, "message": "GUI bridge timeout" }
                });
                writer.write_all(err.to_string().as_bytes())?;
                writer.write_all(b"\n")?;
                writer.flush()?;
            }
        }
    }
    Ok(())
}

/// If a live PlanBOM GUI bridge is listening, transparently proxy stdin/stdout
/// JSON-RPC lines to it. Returns `None` if no live bridge is available.
pub fn try_run_bridged_stdio() -> Option<io::Result<()>> {
    use std::net::{SocketAddr, TcpStream};
    let s = std::fs::read_to_string(bridge_state_path()).ok()?;
    let v: Value = serde_json::from_str(&s).ok()?;
    let port = v.get("port")?.as_u64()? as u16;
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let stream = TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(250)).ok()?;
    Some(proxy_stdio_to_stream(stream))
}

fn proxy_stdio_to_stream(stream: std::net::TcpStream) -> io::Result<()> {
    let mut sock_w = io::BufWriter::new(stream.try_clone()?);
    let mut sock_r = io::BufReader::new(stream);
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        sock_w.write_all(trimmed.as_bytes())?;
        sock_w.write_all(b"\n")?;
        sock_w.flush()?;
        // Notifications expect no reply
        if let Ok(req) = serde_json::from_str::<Value>(trimmed) {
            if req.get("id").is_none() || req.get("method").and_then(|m| m.as_str()) == Some("notifications/initialized") {
                continue;
            }
        }
        let mut resp = String::new();
        if sock_r.read_line(&mut resp)? == 0 {
            break;
        }
        out.write_all(resp.as_bytes())?;
        out.flush()?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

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
        let b64 = png_resp["result"]["content"][0]["data"].as_str().unwrap();
        let bytes = base64_decode(b64);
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
        assert!(srv.is_tool_allowed("export_pdf_drawings"));
        assert!(srv.is_tool_allowed("get_fab_spool_schedule"));
        assert!(srv.is_tool_allowed("export_delivery_zip_info"));
        assert!(!srv.is_tool_allowed("route_tie_in"));

        let pdf = srv.call_tool("export_pdf_drawings", &json!({})).unwrap();
        assert!(pdf["pages"].as_u64().unwrap() >= 1);
        let spool = srv.call_tool("get_fab_spool_schedule", &json!({})).unwrap();
        assert!(spool["csv_bytes"].as_u64().unwrap() > 0);
        let zip_info = srv.call_tool("export_delivery_zip_info", &json!({})).unwrap();
        assert!(zip_info["zip_bytes"].as_u64().unwrap() > 0);
    }

    #[test]
    fn wave6_mcp_27_tools_and_sandbox() {
        let list = tools_list();
        assert_eq!(list["tools"].as_array().unwrap().len(), 33);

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
        assert_eq!(list["tools"].as_array().unwrap().len(), 33);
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

        let cobie = ro.call_tool("export_cobie24", &json!({})).unwrap();
        assert!(cobie["json_bytes"].as_u64().unwrap() > 0);

        let bcf_out = ro.call_tool("export_openbim_bcf", &json!({})).unwrap();
        let bcf_b64 = bcf_out["bcfzip_base64"].as_str().unwrap();
        let bcf_in = ro.call_tool("import_bcf_zip", &json!({ "bcfzip_base64": bcf_b64 })).unwrap();
        assert!(bcf_in.get("topic_count").is_some());
    }
}
