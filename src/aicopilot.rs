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
use crate::aicli::CliCancelHandle;
use crate::platform::Job;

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

fn viable(best:Option<(SandboxScore,usize)>,score:SandboxScore,ok:usize,n:usize)->bool{
    ok>0 && n>0 && best.is_none_or(|(old,count)| n*2>=count && is_better_candidate(old,score))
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

fn checked_commands(v:&serde_json::Value)->Result<String,String>{
    let mut script=vec![];
    for line in v["commands"].as_array().ok_or("commands 누락")?{
        let text=line.as_str().ok_or("문자열 명령이 필요합니다.")?;
        if text.contains(['\n','\r',';']){return Err("한 줄에 한 명령만 주세요.".into());}
        // Invalid syntax is passed only to the local preview for a line-numbered retry.
        let Ok(cmd)=planscript::parse_line(text) else {script.push(text);continue;};
        if matches!(cmd.spec.name,"CLEAR"|"UNDO"|"REDO"|"LEVEL"|"EXPORT"|"PDFPLOT")||cmd.kv.contains_key("note")||cmd.kv.contains_key("mark"){
            return Err("허용하지 않는 명령입니다.".into());
        }
        script.push(text);
    }
    Ok(script.join("\n"))
}
pub struct AiCopilotUi {
    pub open: bool,
    pub prompt: String,
    pub script_draft: String,
    pub selected_cli: usize,
    pub multi_cli_auto: bool,
    pub include_selection: bool,
    pub busy: bool,
    pub cancel_flag: Option<CliCancelHandle>,
    generation: Option<(u64,usize)>,
    pub rx: Option<Job<Result<AutoDesignOutput, String>>>,
    pub status_msg: String,
    pub preview: Option<ScriptPreview>,
    preview_at:Option<(u64,usize,String)>,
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
            generation: None,
            rx: None,
            status_msg: String::new(),
            preview: None,
            preview_at:None,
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
    let mut ctx = String::new();
    ctx.push_str("You are a CAD/MEP drafting copilot for PlanBOM.\n");
    ctx.push_str("Return structured commands in mm. No CLEAR, UNDO, REDO, LEVEL, EXPORT, PDFPLOT, note or mark.\n");
    ctx.push_str("Syntax:\n");
    ctx.push_str(planscript::help_text());
    if !selected_ids.is_empty() {
        ctx.push_str(&format!("\n\nSelected viewport elements ({}):\n", selected_ids.len()));
        for id in selected_ids {
            if let Some(e) = proj.elements.iter().find(|el| el.id == *id) {
                ctx.push_str(&format!("  * id={} {:?}\n",e.id,e.cat()));
            }
        }
    }
    ctx.push_str(&format!("\n\nCurrent level index {cur_level}\nExisting elements (up to 40):\n"));
    for e in proj.elements.iter().filter(|e| e.level == cur_level).take(40) {
        let desc = match &e.kind {
            Kind::Wall { a, b, t, h, .. } => format!("WALL ({:.0},{:.0})->({:.0},{:.0}) t={:.0} h={:.0}", a.x, a.y, b.x, b.y, t, h),
            Kind::Duct { a, b, w, h, z, sys } => format!("DUCT ({:.0},{:.0})->({:.0},{:.0}) {w:.0}x{h:.0} z={z:.0} {sys:?}", a.x, a.y, b.x, b.y),
            Kind::Pipe { a, b, dia, z, sys } => format!("PIPE ({:.0},{:.0})->({:.0},{:.0}) DN{dia:.0} z={z:.0} {sys:?}", a.x, a.y, b.x, b.y),
            Kind::Equip { p, .. } => format!("EQUIP ({:.0},{:.0})", p.x, p.y),
            Kind::Terminal { p, flow, z, .. } => format!("TERMINAL ({:.0},{:.0}) z={z:.0} flow={flow:.0}", p.x, p.y),
            _ => format!("{:?}", e.cat()),
        };
        ctx.push_str(&format!("  id={} {desc}\n", e.id));
    }
    ctx.push_str("\nUser Request:\n");
    ctx.push_str(user_request);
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
        if self.settings.ai_enabled&&self.settings.ai_mode==crate::aicli::AiMode::LocalCli{self.aicli.ensure_detected(&self.settings.cli);}
        self.copilot.open = true;
    }

    pub fn copilot_poll(&mut self) {
        let done=self.copilot.rx.as_mut().and_then(|job|job.poll()).map(|v|v.unwrap_or_else(||Err("작업 종료".into())));
        if let Some(res) = done {
            self.copilot.busy = false;
            self.copilot.rx = None;
            if self.copilot.cancel_flag.take().is_some_and(|c|c.is_cancelled()){
                self.copilot.generation=None;
                self.copilot.status_msg="취소됨".into();
                return;
            }
            if self.copilot.generation.take()!=Some((self.rev,self.level())){self.copilot.status_msg="모델이 변경되어 다시 요청해야 합니다.".into();return;}
            match res {
                Ok(out) => {
                    let script = out.script;
                    self.copilot.script_draft = script.clone();
                    let prev = planscript::preview_editor(self,&script);
                    let d = BeforeAfterDelta::compute(&self.proj, &prev.proj);
                    self.copilot.status_msg = format!(
                        "{} ({}, {} err)",
                        t("고스트 프리뷰 준비됨", "Ghost preview ready"),
                        prev.delta.summary(),
                        prev.err_count
                    );
                    self.copilot.pipeline_logs = out.logs;
                    self.copilot.delta_report = Some(d);
                    self.copilot.preview_at=Some((self.rev,self.level(),self.copilot.script_draft.clone()));
            self.copilot.preview = Some(prev);
                }
                Err(e) => {
                    self.copilot.status_msg = format!("Error: {e}");
                }
            }
        }
    }

    pub fn copilot_generate(&mut self, ctx: &egui::Context) {
        use crate::aicli::*;
        if self.copilot.busy{return;}
        if !self.settings.ai_enabled||self.settings.ai_mode!=AiMode::LocalCli{self.copilot.status_msg="로컬 AI 설정이 꺼져 있습니다.".into();return;}
        if self.settings.ai_enabled&&self.settings.ai_mode==crate::aicli::AiMode::LocalCli{self.aicli.ensure_detected(&self.settings.cli);}
        let Some(cli)=self.aicli.ready(&self.settings.cli).into_iter().find(|c|c.kind.index()==self.copilot.selected_cli&&c.can_edit())
            else{self.copilot.status_msg="선택한 프로그램의 확인과 활성화가 필요합니다.".into();return;};
        let level=self.level();
        let ids=if self.copilot.include_selection{self.sel.iter().copied().collect::<Vec<_>>()}else{vec![]};
        let prompt=build_copilot_prompt_with_selection(&self.proj,level,&ids,&self.copilot.prompt);
        let proj=self.proj.clone();
        let retry=self.copilot.multi_cli_auto;
        let consent=self.aicli.consent(self.file.clone(),ctx);
        let cancel=CliCancelHandle::new();
        self.copilot.generation=Some((self.rev,level));
        self.copilot.cancel_flag=Some(cancel.clone());
        self.copilot.busy=true;
        self.copilot.rx=Some(Job::new(move||{
            let mut logs=vec![format!("{} {} 초안",cli.kind.name(),cli.version)];
            let mut best=None;
            let mut next=prompt.clone();
            for _ in 0..=usize::from(retry){
                let req=CliRequest{cli:cli.clone(),system:"PlanScript only. No tools.".into(),prompt:next,schema:COMMAND_SCHEMA,timeout:CLI_TIMEOUT};
                let reply=consent.send(&req,&cancel);
                let v=match reply.outcome{
                    CliOutcome::Reply(v)=>v,
                    CliOutcome::Cancelled=>return Err("취소됨".into()),
                    CliOutcome::TimedOut=>return Err("시간 초과".into()),
                    CliOutcome::Failed(e)=>return Err(e)
                };
                let script=checked_commands(&v)?;
                let result=planscript::preview_script(&proj,level,&script);
                let score=score_preview(&result);
                let changes=result.delta.added.len()+result.delta.modified.len()+result.delta.deleted.len();
                logs.push(format!("{} {}",cli.kind.name(),result.delta.summary()));
                if viable(best.as_ref().map(|(_,old,n)|(*old,*n)),score,result.ok_count,changes){
                    best=Some((script,score,changes));
                }
                if !score.has_issues(){break;}
                let details=result.outcomes.iter().filter(|o|!o.ok||o.warn).map(|o|format!("{} {} {}",o.line_no,o.raw,o.message)).collect::<Vec<_>>();
                next=format!("{prompt}\nRepair these rejected lines: {}",details.join("\n"));
            }
            let (script,_,_)=best.ok_or("실제 변화가 있는 초안이 없습니다.")?;
            Ok(AutoDesignOutput{script,logs})
        }));
    }

    pub fn copilot_window(&mut self, ctx: &egui::Context) {
        if self.copilot.open{if self.settings.ai_enabled&&self.settings.ai_mode==crate::aicli::AiMode::LocalCli{self.aicli.ensure_detected(&self.settings.cli);}}
        self.copilot_poll();
        if !self.copilot.open {
            return;
        }
        let mut open = self.copilot.open;
        let mut do_gen = false;
        let mut do_preview = false;
        let mut do_apply = false;
        let mut partial=false;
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
                    ui.checkbox(&mut self.copilot.multi_cli_auto, t("같은 프로그램에 수정 요청", "Retry with this program"));
                    if self.copilot.busy && ui.button(t("중단", "Cancel")).clicked() {
                        if let Some(flag) = &self.copilot.cancel_flag {
                            flag.cancel();
                        }
                        self.copilot.status_msg=t("취소하는 중","Cancelling").into();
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
                    let col = if self.copilot.status_msg.contains("결과 문제") { planscript::WARN_COLOR } else { Color32::from_rgb(0x7D, 0xE6, 0xA8) };
                    ui.label(RichText::new(&self.copilot.status_msg).size(11.5).color(col));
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
                    if let Some(v)=&self.copilot.preview{ui.strong(format!("삭제 {} · 변경 {} · 추가 {}",v.delta.deleted.len(),v.delta.modified.len(),v.delta.added.len()));}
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
                    if self.copilot.preview.as_ref().is_some_and(|p|p.err_count>0&&p.ok_count>0)&&ui.button(t("오류 줄 빼고 적용","Apply valid lines only")).clicked(){
                        do_apply=true;partial=true;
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
                    // what the generating commands will make, and why not everything
                    for (text, warn) in planscript::result_lines(&prev.outcomes) {
                        let col = if warn { planscript::WARN_COLOR } else { Color32::from_rgb(0xBB, 0xF7, 0xD0) };
                        ui.label(RichText::new(text).size(11.0).color(col));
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
            let prev = planscript::preview_editor(self,&self.copilot.script_draft);
            let dr = BeforeAfterDelta::compute(&self.proj, &prev.proj);
            self.copilot.status_msg = format!(
                "{} ({}, {} err)",
                t("고스트 프리뷰 활성", "Ghost preview active"),
                prev.delta.summary(),
                prev.err_count
            );
            self.copilot.delta_report = Some(dr);
            self.copilot.preview_at=Some((self.rev,self.level(),self.copilot.script_draft.clone()));
            self.copilot.preview = Some(prev);
        }
        if do_apply {
            let script = self.copilot.script_draft.clone();
            if self.copilot.preview_at!=Some((self.rev,self.level(),script.clone())) {
                self.copilot.status_msg=t("모델이나 초안이 바뀌었습니다. 다시 미리 보세요.","Preview the changed draft or model again.").into();return;
            }
            let Some(prev)=self.copilot.preview.take() else{return};
            if !partial&&prev.err_count!=0{self.copilot.status_msg=format!("오류 {}줄, 적용하지 않음",prev.err_count);self.copilot.preview=Some(prev);return;}
            let res=planscript::apply_preview(self,&script,prev,EchoSource::Ai,"AI Copilot",partial);
            self.copilot.preview = None;
            self.copilot.delta_report = None;
            let results = planscript::result_lines(&res.outcomes);
            let warns = results.iter().filter(|(_, w)| *w).count();
            let mut msg: String = t("단일 Undo 트랜잭션으로 적용되었습니다.", "Applied in a single Undo transaction.").into();
            msg.push_str(&format!(" {} / 오류 {}",res.delta.summary(),res.err_count));
            if res.outcomes.iter().any(|o|o.artifact.is_some()){msg.push_str(" 파일은 명령줄에서 저장하세요.");}
            if warns > 0 {
                msg.push_str(&format!(" (결과 문제 {warns}건: {})", results.iter().filter(|(_, w)| *w).map(|(s, _)| s.as_str()).collect::<Vec<_>>().join("; ")));
            }
            self.copilot.status_msg = msg;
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

    /// 5B V7: the ghost of an element is made of the faces the 3D view would show, cut by the
    /// section box.
    pub(crate) fn ghost_faces(&self, proj: &Project, el: &Element) -> Vec<crate::view3d::Face> {
        let faces = self.preview_faces(proj, el);
        if self.section_box.enabled {
            return crate::view3d::clip_faces(&faces, &self.section_box);
        }
        faces
    }

    /// Draw translucent ghost preview wireframe/markers on the 3D view.
    pub fn paint_copilot_ghost_3d(&self, painter: &egui::Painter, rect: egui::Rect) {
        let Some(prev) = &self.copilot.preview else { return };
        let add_set: std::collections::BTreeSet<u64> = prev.delta.added.iter().copied().collect();
        let mod_set: std::collections::BTreeSet<u64> = prev.delta.modified.iter().copied().collect();
        let del_set: std::collections::BTreeSet<u64> = prev.delta.deleted.iter().copied().collect();
        let cam = self.cam3d;
        let cur_lv = self.level();

        let draw_3d = |proj: &Project, el: &Element, col: Color32| {
            let faces = self.ghost_faces(proj, el);
            let st = Stroke::new(1.6, col);
            for f in &faces {
                let pts: Vec<egui::Pos2> = f.pts.iter().map(|p| cam.project(rect, *p)).collect();
                let n = pts.len();
                for k in 0..n {
                    if k < 16 && f.edges & (1 << k) != 0 {
                        painter.line_segment([pts[k], pts[(k + 1) % n]], st);
                    }
                }
                for l in f.lines.iter().flatten() {
                    painter.line_segment([cam.project(rect, l[0]), cam.project(rect, l[1])], st);
                }
            }
        };

        for e in prev.proj.elements.iter().filter(|e| self.all_levels_3d || e.level == cur_lv) {
            if add_set.contains(&e.id) {
                draw_3d(&prev.proj, e, Color32::from_rgba_unmultiplied(0x10, 0xB9, 0x81, 210));
            } else if mod_set.contains(&e.id) {
                draw_3d(&prev.proj, e, Color32::from_rgba_unmultiplied(0xF5, 0x9E, 0x0B, 210));
            }
        }
        for e in self.proj.elements.iter().filter(|e| (self.all_levels_3d || e.level == cur_lv) && del_set.contains(&e.id)) {
            draw_3d(&self.proj, e, Color32::from_rgba_unmultiplied(0xEF, 0x44, 0x44, 210));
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
        assert!(!viable(Some((bad,3)),better,0,0));
        assert!(!viable(Some((bad,3)),better,1,1));
        assert!(viable(Some((bad,3)),better,2,2));
        assert!(is_better_candidate(bad, better));
        assert!(!is_better_candidate(bad, worse));
    }
}
