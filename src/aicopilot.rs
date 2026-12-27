//! AI CAD / Text-to-MEP Copilot (Phase 2).
//! Turns natural language instructions into PlanScript batches using the
//! configured local CLIs (Claude / Codex / Antigravity) on desktop, or direct
//! editable PlanScript presets offline / in `wasm32`. Changes are always
//! previewed as a non-destructive ghost overlay before being committed in a
//! single Undo transaction.

use crate::aicli::CliKind;
use crate::app::App;
use crate::i18n::t;
use crate::model::*;
use crate::planscript::{self, EchoSource, ScriptPreview};
use eframe::egui::{self, Color32, RichText, Stroke};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::Receiver,
    Arc,
};

/// Before/after quantity and engineering delta for a ScriptPreview.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BeforeAfterDelta {
    pub elements_before: usize,
    pub elements_after: usize,
    pub sheet_area_before_m2: f32,
    pub sheet_area_after_m2: f32,
    pub sheet_weight_before_kg: f32,
    pub sheet_weight_after_kg: f32,
    pub clashes_before: usize,
    pub clashes_after: usize,
    pub open_ends_before: usize,
    pub open_ends_after: usize,
}

impl BeforeAfterDelta {
    pub fn compute(before: &Project, after: &Project) -> Self {
        let sm_b = crate::autoroute::sheet_metal_summary(before);
        let sm_a = crate::autoroute::sheet_metal_summary(after);
        let cl_b = count_clashes(before);
        let cl_a = count_clashes(after);
        let oe_b = count_open_ends(before);
        let oe_a = count_open_ends(after);
        Self {
            elements_before: before.elements.len(),
            elements_after: after.elements.len(),
            sheet_area_before_m2: sm_b.total_area_m2,
            sheet_area_after_m2: sm_a.total_area_m2,
            sheet_weight_before_kg: sm_b.total_weight_kg,
            sheet_weight_after_kg: sm_a.total_weight_kg,
            clashes_before: cl_b,
            clashes_after: cl_a,
            open_ends_before: oe_b,
            open_ends_after: oe_a,
        }
    }

    pub fn summary(&self) -> String {
        let d_el = self.elements_after as isize - self.elements_before as isize;
        let d_area = self.sheet_area_after_m2 - self.sheet_area_before_m2;
        let d_kg = self.sheet_weight_after_kg - self.sheet_weight_before_kg;
        let d_cl = self.clashes_after as isize - self.clashes_before as isize;
        let d_oe = self.open_ends_after as isize - self.open_ends_before as isize;
        format!(
            "El {d_el:+} | Sheet {d_area:+.1}m2 / {d_kg:+.1}kg | Clash {d_cl:+} ({}) | Open {d_oe:+} ({})",
            self.clashes_after, self.open_ends_after
        )
    }
}

/// Deterministic sandbox score used to pick the better candidate during self-healing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SandboxScore {
    pub err_count: usize,
    pub clash_count: usize,
    pub over_velocity_count: usize,
    pub open_ends: usize,
}

impl SandboxScore {
    pub fn has_issues(&self) -> bool {
        self.err_count > 0 || self.clash_count > 0 || self.over_velocity_count > 0 || self.open_ends > 0
    }
}

pub fn score_preview(prev: &ScriptPreview) -> SandboxScore {
    let clash_count = count_clashes(&prev.proj);
    let over_velocity_count = count_over_velocity(&prev.proj);
    let open_ends = count_open_ends(&prev.proj);
    SandboxScore {
        err_count: prev.err_count,
        clash_count,
        over_velocity_count,
        open_ends,
    }
}

/// Returns true if `candidate` is strictly better than `baseline`.
pub fn is_better_candidate(baseline: SandboxScore, candidate: SandboxScore) -> bool {
    candidate < baseline
}

fn count_open_ends(proj: &Project) -> usize {
    let mut ends = Vec::new();
    for e in &proj.elements {
        match &e.kind {
            Kind::Duct { a, b, .. } | Kind::Pipe { a, b, .. } | Kind::Tray { a, b, .. } => {
                ends.push((e.level, *a));
                ends.push((e.level, *b));
            }
            _ => {}
        }
    }
    let mut open = 0usize;
    for (i, (lv, p)) in ends.iter().enumerate() {
        let connected = ends
            .iter()
            .enumerate()
            .any(|(j, (lv2, p2))| i != j && lv == lv2 && p.dist(*p2) < 350.0);
        if !connected {
            open += 1;
        }
    }
    open
}

fn count_clashes(proj: &Project) -> usize {
    let skip = std::collections::BTreeSet::new();
    let own = crate::clash::own_solids(proj, &skip);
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
    crate::clash::find(&own, &[], &all_groups, &all_groups, 10.0).1
}

fn count_over_velocity(proj: &Project) -> usize {
    let af = crate::airflow::compute(proj, &crate::airflow::Limits::default());
    af.ducts
        .iter()
        .filter(|d| d.state == crate::airflow::State::Fast)
        .count()
}

pub struct AutoDesignOutput {
    pub script: String,
    pub logs: Vec<String>,
}

pub struct AiCopilotUi {
    pub open: bool,
    pub prompt: String,
    pub script_draft: String,
    pub selected_cli: usize,
    pub multi_cli_auto: bool,
    pub include_selection: bool,
    pub busy: bool,
    pub cancel_flag: Option<Arc<AtomicBool>>,
    pub rx: Option<Receiver<Result<AutoDesignOutput, String>>>,
    pub status_msg: String,
    pub preview: Option<ScriptPreview>,
    pub delta_report: Option<BeforeAfterDelta>,
    pub pipeline_logs: Vec<String>,
}

impl Default for AiCopilotUi {
    fn default() -> Self {
        Self {
            open: false,
            prompt: String::new(),
            script_draft: String::new(),
            selected_cli: 0,
            multi_cli_auto: false,
            include_selection: true,
            busy: false,
            cancel_flag: None,
            rx: None,
            status_msg: String::new(),
            preview: None,
            delta_report: None,
            pipeline_logs: Vec::new(),
        }
    }
}

/// Extract the first ```planscript / ```text / ``` fenced code block from an AI reply.
/// If there is no fence, returns the trimmed text so raw scripts still work.
pub fn extract_planscript_block(text: &str) -> String {
    let trimmed = text.trim();
    if let Some(start) = trimmed.find("```") {
        let after = &trimmed[start + 3..];
        let body = if let Some(nl) = after.find('\n') {
            &after[nl + 1..]
        } else {
            after
        };
        if let Some(end) = body.find("```") {
            return body[..end].trim().to_string();
        }
    }
    trimmed.to_string()
}

/// Build a concise context-aware prompt for generating PlanScript commands.
pub fn build_copilot_prompt(proj: &Project, cur_level: usize, user_request: &str) -> String {
    build_copilot_prompt_with_selection(proj, cur_level, &[], user_request)
}

/// Build a context-aware prompt with selected viewport elements prioritized first.
pub fn build_copilot_prompt_with_selection(
    proj: &Project,
    cur_level: usize,
    selected_ids: &[u64],
    user_request: &str,
) -> String {
    let lv_name = proj.levels.get(cur_level).map(|l| l.name.as_str()).unwrap_or("Level 1");
    let mut ctx = String::new();
    ctx.push_str("You are a CAD/MEP drafting copilot for PlanBOM.\n");
    ctx.push_str("Output ONLY a ```planscript ... ``` code block containing valid PlanScript commands (mm units).\n");
    ctx.push_str("Syntax:\n");
    ctx.push_str(planscript::help_text());
    if !selected_ids.is_empty() {
        ctx.push_str(&format!("\n\nSelected viewport elements ({}):\n", selected_ids.len()));
        for id in selected_ids {
            if let Some(e) = proj.elements.iter().find(|el| el.id == *id) {
                ctx.push_str(&format!("  * id={} {:?} mark=\"{}\" {}\n", e.id, e.cat(), e.mark, e.describe()));
            }
        }
    }
    ctx.push_str(&format!("\n\nCurrent Level: {lv_name} (index {cur_level})\nExisting elements (up to 40):\n"));
    for e in proj.elements.iter().filter(|e| e.level == cur_level).take(40) {
        let desc = match &e.kind {
            Kind::Wall { a, b, t, h, .. } => format!("WALL ({:.0},{:.0})->({:.0},{:.0}) t={:.0} h={:.0}", a.x, a.y, b.x, b.y, t, h),
            Kind::Duct { a, b, w, h, z, sys } => format!("DUCT ({:.0},{:.0})->({:.0},{:.0}) {w:.0}x{h:.0} z={z:.0} {sys:?}", a.x, a.y, b.x, b.y),
            Kind::Pipe { a, b, dia, z, sys } => format!("PIPE ({:.0},{:.0})->({:.0},{:.0}) DN{dia:.0} z={z:.0} {sys:?}", a.x, a.y, b.x, b.y),
            Kind::Equip { p, name, .. } => format!("EQUIP {name} ({:.0},{:.0})", p.x, p.y),
            Kind::Terminal { p, flow, z, .. } => format!("TERMINAL ({:.0},{:.0}) z={z:.0} flow={flow:.0}", p.x, p.y),
            _ => format!("{:?}", e.cat()),
        };
        ctx.push_str(&format!("  id={} {desc}\n", e.id));
    }
    ctx.push_str("\nUser Request:\n");
    ctx.push_str(user_request.trim());
    ctx
}

const PRESET_OFFICE_HVAC: &str = r#"# Office HVAC sample (walls + AHU + diffusers + supply duct)
WALL p1=(0,0) p2=(12000,0) h=3600 t=200 wt=ext
WALL p1=(12000,0) p2=(12000,8000) h=3600 t=200 wt=ext
WALL p1=(12000,8000) p2=(0,8000) h=3600 t=200 wt=ext
WALL p1=(0,8000) p2=(0,0) h=3600 t=200 wt=ext
EQUIP type=ahu pos=(1500,4000) tag="AHU-01"
DUCT from=(2000,4000,2950) to=(10000,4000,2950) w=600 h=400 sys=sa
TERMINAL pos=(4000,2000,2700) size=600 flow=500 sys=sa
TERMINAL pos=(8000,2000,2700) size=600 flow=500 sys=sa
TERMINAL pos=(4000,6000,2700) size=600 flow=500 sys=sa
TERMINAL pos=(8000,6000,2700) size=600 flow=500 sys=sa
"#;

const PRESET_MECH_PIPING: &str = r#"# Mechanical room piping loop
EQUIP type=chiller pos=(3000,3000) tag="CH-01"
EQUIP type=pump pos=(6000,2000) tag="P-01"
PIPE from=(3000,3000,2600) to=(9000,3000,2600) dn=80 sys=hws
PIPE from=(3000,3600,2600) to=(9000,3600,2600) dn=80 sys=hwr
PIPE from=(1000,1500,3100) to=(10000,1500,3100) dn=50 sys=fire
"#;

impl App {
    pub fn open_copilot(&mut self) {
        self.copilot.open = true;
    }

    pub fn copilot_poll(&mut self) {
        let done = if let Some(rx) = self.copilot.rx.as_ref() {
            rx.try_recv().ok()
        } else {
            None
        };
        if let Some(res) = done {
            self.copilot.busy = false;
            self.copilot.rx = None;
            self.copilot.cancel_flag = None;
            match res {
                Ok(out) => {
                    let script = extract_planscript_block(&out.script);
                    self.copilot.script_draft = script.clone();
                    let prev = planscript::preview_script(&self.proj, self.level(), &script);
                    let d = BeforeAfterDelta::compute(&self.proj, &prev.proj);
                    self.copilot.status_msg = format!(
                        "{} ({}, {} err)",
                        t("고스트 프리뷰 준비됨", "Ghost preview ready"),
                        prev.delta.summary(),
                        prev.err_count
                    );
                    self.copilot.pipeline_logs = out.logs;
                    self.copilot.delta_report = Some(d);
                    self.copilot.preview = Some(prev);
                }
                Err(e) => {
                    self.copilot.status_msg = format!("Error: {e}");
                }
            }
        }
    }

    pub fn copilot_generate(&mut self, ctx: &egui::Context) {
        let req = self.copilot.prompt.trim().to_string();
        if req.is_empty() {
            self.copilot.status_msg = t("요청 내용을 입력하세요.", "Enter a drafting request.").into();
            return;
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = ctx;
            self.copilot.status_msg = t(
                "웹판에서는 로컬 CLI 호출이 비활성화되어 있습니다. 아래 예제 또는 직접 스크립트를 편집해 미리보기하세요.",
                "Local CLI calls are disabled on the web. Use the presets or edit PlanScript directly below to preview.",
            )
            .into();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let selected = CliKind::ALL.get(self.copilot.selected_cli).copied().unwrap_or(CliKind::Claude);
            let enabled_clis: Vec<(CliKind, String)> = CliKind::ALL
                .iter()
                .copied()
                .filter(|k| self.settings.cli[k.index()].enabled)
                .map(|k| (k, self.settings.cli[k.index()].path.clone()))
                .collect();
            let cli_plan = if self.copilot.multi_cli_auto && !enabled_clis.is_empty() {
                enabled_clis
            } else {
                vec![(selected, self.settings.cli[selected.index()].path.clone())]
            };
            let multi = self.copilot.multi_cli_auto;
            let base_proj = self.proj.clone();
            let cur_lv = self.level();
            let sel_ids: Vec<u64> = if self.copilot.include_selection {
                self.sel.iter().copied().collect()
            } else {
                Vec::new()
            };
            let prompt = build_copilot_prompt_with_selection(&base_proj, cur_lv, &sel_ids, &req);
            let cancel = Arc::new(AtomicBool::new(false));
            let cancel_t = Arc::clone(&cancel);
            let (tx, rx) = std::sync::mpsc::channel();
            self.copilot.busy = true;
            self.copilot.cancel_flag = Some(cancel);
            self.copilot.rx = Some(rx);
            self.copilot.pipeline_logs.clear();
            self.copilot.status_msg = if multi {
                t("3종 CLI 자율 설계 및 자가 교정 실행 중...", "Running Multi-CLI auto-design & self-healing...").into()
            } else {
                format!("{} {}...", selected.name(), t("호출 중", "generating"))
            };
            let ctx_c = ctx.clone();
            std::thread::spawn(move || {
                let mut logs = Vec::new();
                // Step 1: initial draft generation
                let (first_kind, first_cfg) = cli_plan[0].clone();
                let first_path = match crate::aicli::resolve_cli_path(first_kind, first_cfg.trim()) {
                    Some(p) => p,
                    None => {
                        let _ = tx.send(Err(format!("{} not found", first_kind.name())));
                        ctx_c.request_repaint();
                        return;
                    }
                };
                if cancel_t.load(Ordering::Relaxed) {
                    let _ = tx.send(Err("Cancelled".into()));
                    ctx_c.request_repaint();
                    return;
                }
                let r1 = crate::aicli::run_cli_blocking(first_kind, &first_path, &prompt, std::time::Duration::from_secs(90));
                if !r1.ok {
                    let _ = tx.send(Err(r1.error));
                    ctx_c.request_repaint();
                    return;
                }
                let mut best_script = extract_planscript_block(&r1.text);
                let mut best_prev = planscript::preview_script(&base_proj, cur_lv, &best_script);
                let mut best_score = score_preview(&best_prev);
                logs.push(format!(
                    "[1] {} draft: err={} clash={} vel>8={} open={}",
                    first_kind.name(),
                    best_score.err_count,
                    best_score.clash_count,
                    best_score.over_velocity_count,
                    best_score.open_ends
                ));

                // Step 2 & 3: Self-healing audit/repair if multi-CLI mode is enabled
                if multi && !cancel_t.load(Ordering::Relaxed) && (best_score.has_issues() || cli_plan.len() >= 2) {
                    let (audit_kind, audit_cfg) = if cli_plan.len() >= 2 { cli_plan[1].clone() } else { cli_plan[0].clone() };
                    if let Some(audit_path) = crate::aicli::resolve_cli_path(audit_kind, audit_cfg.trim()) {
                        let repair_prompt = format!(
                            "Audit and fix this PlanScript for PlanBOM. Issues found: err={}, clash={}, over_velocity={}, open_ends={}.\nOutput ONLY a ```planscript ... ``` block.\n\n{}",
                            best_score.err_count,
                            best_score.clash_count,
                            best_score.over_velocity_count,
                            best_score.open_ends,
                            best_script
                        );
                        let r2 = crate::aicli::run_cli_blocking(audit_kind, &audit_path, &repair_prompt, std::time::Duration::from_secs(90));
                        if r2.ok {
                            let cand_script = extract_planscript_block(&r2.text);
                            let cand_prev = planscript::preview_script(&base_proj, cur_lv, &cand_script);
                            let cand_score = score_preview(&cand_prev);
                            if is_better_candidate(best_score, cand_score) {
                                best_script = cand_script;
                                best_prev = cand_prev;
                                best_score = cand_score;
                                logs.push(format!(
                                    "[2] {} repaired (adopted): err={} clash={} vel>8={} open={}",
                                    audit_kind.name(),
                                    best_score.err_count,
                                    best_score.clash_count,
                                    best_score.over_velocity_count,
                                    best_score.open_ends
                                ));
                            } else {
                                logs.push(format!(
                                    "[2] {} audited (kept draft): cand err={} clash={} vel>8={} open={}",
                                    audit_kind.name(),
                                    cand_score.err_count,
                                    cand_score.clash_count,
                                    cand_score.over_velocity_count,
                                    cand_score.open_ends
                                ));
                            }
                        }
                    }
                }

                // Step 4: Constructability summary from last active CLI
                if multi && cli_plan.len() >= 3 && !cancel_t.load(Ordering::Relaxed) {
                    let (rev_kind, rev_cfg) = cli_plan.last().cloned().unwrap();
                    if let Some(rev_path) = crate::aicli::resolve_cli_path(rev_kind, rev_cfg.trim()) {
                        let rev_prompt = format!(
                            "Give a 1-sentence constructability review for this MEP PlanScript ({} elements, {} clashes, {} open ends).",
                            best_prev.proj.elements.len(),
                            best_score.clash_count,
                            best_score.open_ends
                        );
                        let r3 = crate::aicli::run_cli_blocking(rev_kind, &rev_path, &rev_prompt, std::time::Duration::from_secs(45));
                        if r3.ok {
                            let one_line = r3.text.lines().next().unwrap_or("").trim().to_string();
                            if !one_line.is_empty() {
                                logs.push(format!("[3] {}: {one_line}", rev_kind.name()));
                            }
                        }
                    }
                }

                if cancel_t.load(Ordering::Relaxed) {
                    let _ = tx.send(Err("Cancelled".into()));
                } else {
                    let _ = tx.send(Ok(AutoDesignOutput { script: best_script, logs }));
                }
                ctx_c.request_repaint();
            });
        }
    }

    pub fn copilot_window(&mut self, ctx: &egui::Context) {
        self.copilot_poll();
        if !self.copilot.open {
            return;
        }
        let mut open = self.copilot.open;
        let mut do_gen = false;
        let mut do_preview = false;
        let mut do_apply = false;
        let mut do_discard = false;

        egui::Window::new(t("AI 제도 코파일럿 (Text-to-MEP)", "AI CAD Copilot (Text-to-MEP)"))
            .open(&mut open)
            .default_width(520.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(t("에이전트:", "Agent:"));
                    for (i, k) in CliKind::ALL.iter().enumerate() {
                        ui.selectable_value(&mut self.copilot.selected_cli, i, k.name());
                    }
                });

                if !self.sel.is_empty() {
                    ui.add_space(2.0);
                    ui.horizontal_wrapped(|ui| {
                        let lbl = format!("{} ({})", t("선택 요소 컨텍스트 포함", "Include selection context"), self.sel.len());
                        ui.checkbox(&mut self.copilot.include_selection, lbl);
                        for id in self.sel.iter().take(6) {
                            if let Some(e) = self.proj.elements.iter().find(|el| el.id == *id) {
                                let pill = format!("#{} {:?} {}", e.id, e.cat(), e.mark);
                                let pill = pill.trim().to_string();
                                egui::Frame::new()
                                    .fill(Color32::from_rgb(0x1E, 0x3A, 0x5F))
                                    .corner_radius(8.0)
                                    .inner_margin(egui::Margin::symmetric(6, 2))
                                    .show(ui, |ui| {
                                        ui.label(RichText::new(pill).size(10.5).color(Color32::from_rgb(0x93, 0xC5, 0xFD)));
                                    });
                            }
                        }
                        if self.sel.len() > 6 {
                            ui.label(RichText::new(format!("+{}", self.sel.len() - 6)).size(10.5).color(Color32::from_rgb(0x93, 0xC5, 0xFD)));
                        }
                    });
                }

                ui.add_space(4.0);
                ui.label(t("자연어 작도 요청:", "Natural language request:"));
                ui.add(
                    egui::TextEdit::multiline(&mut self.copilot.prompt)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .hint_text(t(
                            "예: 12x8m 사무실 외벽과 공조기, 급기덕트, 디퓨저 4개를 배치해줘",
                            "e.g. Lay out a 12x8m office with an AHU, supply duct, and 4 diffusers",
                        )),
                );

                ui.horizontal(|ui| {
                    if ui.add_enabled(!self.copilot.busy, egui::Button::new(t("AI로 생성", "Generate"))).clicked() {
                        do_gen = true;
                    }
                    ui.checkbox(&mut self.copilot.multi_cli_auto, t("3종 CLI 자율 설계", "Multi-CLI Auto-Design"));
                    if self.copilot.busy && ui.button(t("중단", "Cancel")).clicked() {
                        if let Some(flag) = &self.copilot.cancel_flag {
                            flag.store(true, Ordering::Relaxed);
                        }
                        self.copilot.busy = false;
                        self.copilot.rx = None;
                        self.copilot.cancel_flag = None;
                        self.copilot.status_msg = t("작업을 취소했습니다.", "Cancelled.").into();
                    }
                    if ui.button(t("예제: 사무실 공조", "Preset: Office HVAC")).clicked() {
                        self.copilot.script_draft = PRESET_OFFICE_HVAC.into();
                        do_preview = true;
                    }
                    if ui.button(t("예제: 기계실 배관", "Preset: Mech Piping")).clicked() {
                        self.copilot.script_draft = PRESET_MECH_PIPING.into();
                        do_preview = true;
                    }
                    if ui.button(t("현재 도면 스크립트 불러오기", "Load Current PlanScript")).clicked() {
                        self.copilot.script_draft = planscript::export_planscript(&self.proj, Some(self.level()));
                        self.copilot.status_msg = t("현재 층을 PlanScript로 내보냈습니다.", "Exported current level to PlanScript.").into();
                        do_preview = true;
                    }
                });

                if !self.copilot.status_msg.is_empty() {
                    ui.label(RichText::new(&self.copilot.status_msg).size(11.5).color(Color32::from_rgb(0x7D, 0xE6, 0xA8)));
                }

                ui.separator();
                ui.label(t("PlanScript 초안 (수정 후 즉시 재프리뷰 가능):", "PlanScript draft (editable before applying):"));
                ui.add(
                    egui::TextEdit::multiline(&mut self.copilot.script_draft)
                        .desired_rows(8)
                        .desired_width(f32::INFINITY)
                        .font(egui::TextStyle::Monospace),
                );

                ui.horizontal(|ui| {
                    if ui.button(t("고스트 프리뷰", "Preview Diff")).clicked() {
                        do_preview = true;
                    }
                    let has_prev = self.copilot.preview.is_some();
                    if ui
                        .add_enabled(
                            has_prev,
                            egui::Button::new(RichText::new(t("적용 (단일 Undo)", "Apply (1 Undo)")).color(Color32::WHITE))
                                .fill(Color32::from_rgb(0x1E, 0x7A, 0x4C))
                                .stroke(Stroke::new(1.0, Color32::from_rgb(0x46, 0xB8, 0x78))),
                        )
                        .clicked()
                    {
                        do_apply = true;
                    }
                    if ui.add_enabled(has_prev, egui::Button::new(t("취소", "Discard"))).clicked() {
                        do_discard = true;
                    }
                });

                if let Some(prev) = &self.copilot.preview {
                    ui.separator();
                    ui.label(
                        RichText::new(format!(
                            "{}: {}  |  OK: {}  ERR: {}",
                            t("변경 예정", "Pending diff"),
                            prev.delta.summary(),
                            prev.ok_count,
                            prev.err_count
                        ))
                        .size(11.5),
                    );
                    if let Some(dr) = &self.copilot.delta_report {
                        ui.label(
                            RichText::new(format!("{}: {}", t("전/후 물량 Delta", "Before/After Delta"), dr.summary()))
                                .size(11.0)
                                .color(Color32::from_rgb(0x93, 0xC5, 0xFD)),
                        );
                    }
                    for line in &self.copilot.pipeline_logs {
                        ui.label(RichText::new(line).size(10.5).color(Color32::from_rgb(0xC4, 0xB5, 0xFD)));
                    }
                    if prev.err_count > 0 {
                        for o in prev.outcomes.iter().filter(|o| !o.ok).take(5) {
                            ui.label(
                                RichText::new(format!("L{}: {}", o.line_no, o.message))
                                    .size(11.0)
                                    .color(Color32::from_rgb(0xFF, 0x80, 0x80)),
                            );
                        }
                    }
                }
            });

        self.copilot.open = open;

        if do_gen {
            self.copilot_generate(ctx);
        }
        if do_preview {
            let prev = planscript::preview_script(&self.proj, self.level(), &self.copilot.script_draft);
            let dr = BeforeAfterDelta::compute(&self.proj, &prev.proj);
            self.copilot.status_msg = format!(
                "{} ({}, {} err)",
                t("고스트 프리뷰 활성", "Ghost preview active"),
                prev.delta.summary(),
                prev.err_count
            );
            self.copilot.delta_report = Some(dr);
            self.copilot.preview = Some(prev);
        }
        if do_apply {
            let script = self.copilot.script_draft.clone();
            planscript::apply_script(self, &script, EchoSource::Ai, "AI Copilot");
            self.copilot.preview = None;
            self.copilot.delta_report = None;
            self.copilot.status_msg = t("단일 Undo 트랜잭션으로 적용되었습니다.", "Applied in a single Undo transaction.").into();
        }
        if do_discard {
            self.copilot.preview = None;
            self.copilot.delta_report = None;
            self.copilot.status_msg = t("프리뷰를 취소했습니다.", "Preview discarded.").into();
        }
    }

    /// Draw translucent ghost preview overlay on the 2D plan view:
    /// added = green/cyan, modified = orange, deleted = red.
    pub fn paint_copilot_ghost_plan(&self, painter: &egui::Painter, rect: egui::Rect) {
        let Some(prev) = &self.copilot.preview else { return };
        let add_set: std::collections::BTreeSet<u64> = prev.delta.added.iter().copied().collect();
        let mod_set: std::collections::BTreeSet<u64> = prev.delta.modified.iter().copied().collect();
        let del_set: std::collections::BTreeSet<u64> = prev.delta.deleted.iter().copied().collect();
        let cur_lv = self.level();

        let to_s = |p: P2| self.plan_cam.w2s(rect, p);
        let draw_el = |el: &Element, col: Color32, fill: Color32| {
            let stroke = Stroke::new(2.2, col);
            match &el.kind {
                Kind::Wall { a, b, t, .. } => {
                    let pts: Vec<_> = band(*a, *b, *t, 0.0, 0.0).into_iter().map(to_s).collect();
                    painter.add(egui::Shape::convex_polygon(pts, fill, stroke));
                }
                Kind::Duct { a, b, w, .. } | Kind::Tray { a, b, w, .. } => {
                    let pts: Vec<_> = band(*a, *b, *w, 0.0, 0.0).into_iter().map(to_s).collect();
                    painter.add(egui::Shape::convex_polygon(pts, fill, stroke));
                }
                Kind::Pipe { a, b, .. } => {
                    painter.line_segment([to_s(*a), to_s(*b)], Stroke::new(3.0, col));
                }
                Kind::Equip { p, w, d, rot, .. } | Kind::Light { p, w, d, rot, .. } | Kind::Panel { p, w, d, rot, .. } => {
                    let pts: Vec<_> = rect_corners(*p, *w, *d, *rot).into_iter().map(to_s).collect();
                    painter.add(egui::Shape::convex_polygon(pts, fill, stroke));
                }
                Kind::Terminal { p, size, .. } => {
                    let pts: Vec<_> = rect_corners(*p, *size, *size, 0.0).into_iter().map(to_s).collect();
                    painter.add(egui::Shape::convex_polygon(pts, fill, stroke));
                }
                Kind::Column { p, w, d, .. } => {
                    let pts: Vec<_> = rect_corners(*p, *w, *d, 0.0).into_iter().map(to_s).collect();
                    painter.add(egui::Shape::convex_polygon(pts, fill, stroke));
                }
                Kind::Sprinkler { p, .. } => {
                    painter.circle(to_s(*p), 6.0, fill, stroke);
                }
                _ => {}
            }
        };

        for e in prev.proj.elements.iter().filter(|e| e.level == cur_lv) {
            if add_set.contains(&e.id) {
                draw_el(e, Color32::from_rgb(0x10, 0xB9, 0x81), Color32::from_rgba_unmultiplied(0x10, 0xB9, 0x81, 70));
            } else if mod_set.contains(&e.id) {
                draw_el(e, Color32::from_rgb(0xF5, 0x9E, 0x0B), Color32::from_rgba_unmultiplied(0xF5, 0x9E, 0x0B, 70));
            }
        }
        for e in self.proj.elements.iter().filter(|e| e.level == cur_lv && del_set.contains(&e.id)) {
            draw_el(e, Color32::from_rgb(0xEF, 0x44, 0x44), Color32::from_rgba_unmultiplied(0xEF, 0x44, 0x44, 55));
        }
    }

    /// Draw translucent ghost preview wireframe/markers on the 3D view.
    pub fn paint_copilot_ghost_3d(&self, painter: &egui::Painter, rect: egui::Rect) {
        let Some(prev) = &self.copilot.preview else { return };
        let add_set: std::collections::BTreeSet<u64> = prev.delta.added.iter().copied().collect();
        let mod_set: std::collections::BTreeSet<u64> = prev.delta.modified.iter().copied().collect();
        let del_set: std::collections::BTreeSet<u64> = prev.delta.deleted.iter().copied().collect();
        let cam = self.cam3d;
        let cur_lv = self.level();
        let elev = |lv: usize| self.proj.levels.get(lv).map(|l| l.elev).unwrap_or(0.0);
        let proj_pt = |p: P2, z: f32| cam.project(rect, crate::view3d::V3 { x: p.x, y: p.y, z });

        let draw_3d = |el: &Element, col: Color32| {
            let base = elev(el.level);
            let st = Stroke::new(2.0, col);
            match &el.kind {
                Kind::Wall { a, b, h, .. } => {
                    let (a0, b0) = (proj_pt(*a, base), proj_pt(*b, base));
                    let (a1, b1) = (proj_pt(*a, base + *h), proj_pt(*b, base + *h));
                    painter.line_segment([a0, b0], st);
                    painter.line_segment([a1, b1], st);
                    painter.line_segment([a0, a1], st);
                    painter.line_segment([b0, b1], st);
                }
                Kind::Duct { a, b, z, .. } | Kind::Tray { a, b, z, .. } | Kind::Pipe { a, b, z, .. } => {
                    painter.line_segment([proj_pt(*a, base + *z), proj_pt(*b, base + *z)], Stroke::new(3.0, col));
                }
                Kind::Equip { p, w, d, h, rot, .. } => {
                    let c = rect_corners(*p, *w, *d, *rot);
                    for i in 0..4 {
                        let (p0, p1) = (c[i], c[(i + 1) % 4]);
                        painter.line_segment([proj_pt(p0, base), proj_pt(p1, base)], st);
                        painter.line_segment([proj_pt(p0, base + *h), proj_pt(p1, base + *h)], st);
                        painter.line_segment([proj_pt(p0, base), proj_pt(p0, base + *h)], st);
                    }
                }
                Kind::Terminal { p, z, .. } | Kind::Sprinkler { p, z } | Kind::Light { p, z, .. } => {
                    painter.circle_filled(proj_pt(*p, base + *z), 5.0, col);
                }
                _ => {}
            }
        };

        for e in prev.proj.elements.iter().filter(|e| self.all_levels_3d || e.level == cur_lv) {
            if add_set.contains(&e.id) {
                draw_3d(e, Color32::from_rgba_unmultiplied(0x10, 0xB9, 0x81, 210));
            } else if mod_set.contains(&e.id) {
                draw_3d(e, Color32::from_rgba_unmultiplied(0xF5, 0x9E, 0x0B, 210));
            }
        }
        for e in self.proj.elements.iter().filter(|e| (self.all_levels_3d || e.level == cur_lv) && del_set.contains(&e.id)) {
            draw_3d(e, Color32::from_rgba_unmultiplied(0xEF, 0x44, 0x44, 210));
        }
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_planscript_from_markdown_fence() {
        let reply = "Here is the layout:\n```planscript\nWALL p1=(0,0) p2=(5000,0)\nDUCT from=(0,0,2800) to=(4000,0,2800)\n```\nDone.";
        let extracted = extract_planscript_block(reply);
        assert_eq!(
            extracted,
            "WALL p1=(0,0) p2=(5000,0)\nDUCT from=(0,0,2800) to=(4000,0,2800)"
        );
    }

    #[test]
    fn preset_scripts_parse_cleanly() {
        let proj = Project::blank();
        let p1 = planscript::preview_script(&proj, 0, PRESET_OFFICE_HVAC);
        assert_eq!(p1.err_count, 0, "{:?}", p1.outcomes);
        assert_eq!(p1.delta.added.len(), 10);

        let p2 = planscript::preview_script(&proj, 0, PRESET_MECH_PIPING);
        assert_eq!(p2.err_count, 0, "{:?}", p2.outcomes);
        assert_eq!(p2.delta.added.len(), 5);
    }

    #[test]
    fn computes_before_after_delta_with_sheet_metal() {
        let proj = Project::blank();
        let prev = planscript::preview_script(&proj, 0, PRESET_OFFICE_HVAC);
        let d = BeforeAfterDelta::compute(&proj, &prev.proj);
        assert_eq!(d.elements_before, 0);
        assert_eq!(d.elements_after, 10);
        assert!(d.sheet_area_after_m2 > 0.0);
        assert!(d.sheet_weight_after_kg > 0.0);
        assert!(d.summary().contains("Sheet +"));
    }

    #[test]
    fn self_healing_picks_lower_score_candidate() {
        let bad = SandboxScore { err_count: 1, clash_count: 2, over_velocity_count: 0, open_ends: 4 };
        let better = SandboxScore { err_count: 0, clash_count: 2, over_velocity_count: 0, open_ends: 4 };
        let worse = SandboxScore { err_count: 1, clash_count: 3, over_velocity_count: 0, open_ends: 4 };
        assert!(bad.has_issues());
        assert!(is_better_candidate(bad, better));
        assert!(!is_better_candidate(bad, worse));
    }
}
