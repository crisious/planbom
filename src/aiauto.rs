//! Multi-AI CLI task automation engine and window ("AI 작업 자동화").
//!
//! Runs up to 3 local CLIs (`claude`, `codex`, `agy`) in parallel with role
//! division (draft/systems, numbers/specs/clash, cross-check/consensus) over a
//! compact engineering snapshot extracted from the current PlanBOM model.

#[cfg(not(target_arch = "wasm32"))]
use crate::aicli;
use crate::aicli::{CliKind, CliReply};
use crate::app::App;
use crate::i18n::t;
use crate::model::*;
use crate::theme;
use eframe::egui::{self, vec2, Color32, RichText};
use std::sync::mpsc::{self, Receiver};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum AutoTask {
    #[default]
    FullReview,
    ClashAction,
    AirflowCheck,
    CrossBom,
}

impl AutoTask {
    pub const ALL: [AutoTask; 4] = [
        AutoTask::FullReview,
        AutoTask::ClashAction,
        AutoTask::AirflowCheck,
        AutoTask::CrossBom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AutoTask::FullReview => t("종합 설계·간섭·풍량·물량 검토", "Full Design / Clash / Airflow / BOM Review"),
            AutoTask::ClashAction => t("간섭 원인 분류 및 우회 설계안", "Clash Root-Cause & Reroute Plan"),
            AutoTask::AirflowCheck => t("덕트 풍량·풍속 과속/규격 검증", "Duct Airflow / Velocity Verification"),
            AutoTask::CrossBom => t("교차 검증 AI BOM 초안 생성", "Cross-Checked AI BOM Draft"),
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            AutoTask::FullReview => t("종합 검토", "Full Review"),
            AutoTask::ClashAction => t("간섭 분석", "Clash Plan"),
            AutoTask::AirflowCheck => t("풍량 검증", "Airflow Check"),
            AutoTask::CrossBom => t("교차 BOM", "Cross BOM"),
        }
    }
}

/// Compact engineering snapshot passed to the 3 CLIs.
#[derive(Clone, Debug, Default)]
pub struct ModelSnapshot {
    pub project_name: String,
    pub level_count: usize,
    pub element_count: usize,
    pub duct_count: usize,
    pub pipe_count: usize,
    pub wall_count: usize,
    pub equip_count: usize,
    pub terminal_count: usize,
    pub clash_count: usize,
    pub clash_summary: String,
    pub airflow_over_speed: usize,
    pub airflow_summary: String,
    pub open_ends: usize,
    pub bom_line_count: usize,
    pub summary_text: String,
}

pub fn build_snapshot(app: &App) -> ModelSnapshot {
    let mut duct_count = 0usize;
    let mut pipe_count = 0usize;
    let mut wall_count = 0usize;
    let mut equip_count = 0usize;
    let mut terminal_count = 0usize;

    for e in &app.proj.elements {
        match &e.kind {
            Kind::Duct { .. } => duct_count += 1,
            Kind::Pipe { .. } => pipe_count += 1,
            Kind::Wall { .. } => wall_count += 1,
            Kind::Equip { .. } => equip_count += 1,
            Kind::Terminal { .. } => terminal_count += 1,
            _ => {}
        }
    }

    let clash_count = app.clash.found.len();
    let clash_summary = if clash_count == 0 {
        t("현재 실행된 간섭 결과 없음 (또는 0건)", "No active clash results (or 0 clashes)").to_string()
    } else {
        format!(
            "{} ({})",
            t("감지된 간섭", "Detected clashes"),
            clash_count
        )
    };

    let (duct_checked, airflow_over_speed) = app
        .air
        .cache
        .as_ref()
        .map(|(_, r)| (r.ducts.len(), r.ducts.iter().filter(|row| row.v > 6.0).count()))
        .unwrap_or((0, 0));
    let airflow_summary = format!(
        "{}: {}, {}: {}",
        t("검사 덕트 구간", "Duct runs checked"),
        duct_checked,
        t("과속/경고", "Over-speed"),
        airflow_over_speed
    );

    let open_ends = app
        .check_list
        .as_ref()
        .map(|(_, _, v)| v.len())
        .unwrap_or(0);

    let bom_line_count = app
        .proj
        .bom_draft
        .as_ref()
        .map(|d| d.lines.len())
        .unwrap_or(0);

    let summary_text = format!(
        "Project: {}\nLevels: {}\nElements: {} (walls={}, ducts={}, pipes={}, terminals={}, equip={})\nOpenEnds(drawcheck): {}\nClashes: {} ({})\nAirflow: {}\nBOM draft lines: {}",
        app.proj.name,
        app.proj.levels.len(),
        app.proj.elements.len(),
        wall_count,
        duct_count,
        pipe_count,
        terminal_count,
        equip_count,
        open_ends,
        clash_count,
        clash_summary,
        airflow_summary,
        bom_line_count,
    );

    ModelSnapshot {
        project_name: app.proj.name.clone(),
        level_count: app.proj.levels.len(),
        element_count: app.proj.elements.len(),
        duct_count,
        pipe_count,
        wall_count,
        equip_count,
        terminal_count,
        clash_count,
        clash_summary,
        airflow_over_speed,
        airflow_summary,
        open_ends,
        bom_line_count,
        summary_text,
    }
}

pub fn build_role_prompt(kind: CliKind, task: AutoTask, snap: &ModelSnapshot) -> String {
    let role_instruction = match kind {
        CliKind::Claude => "You are Claude (Design / Quantity Draft & MEP Systems Reviewer). Focus on missing BOM items, system topology, constructability, and practical engineering advice.",
        CliKind::Codex => "You are Codex (Numbers / Specs / Clash Verification Reviewer). Focus on quantitative checks, velocities, pressure loss, clash coordinates/clearances, and concrete numerical fixes.",
        CliKind::Agy => "You are Antigravity (Cross-Check & Consensus Integrator). Cross-check the metrics for conflicts, prioritize risks, and produce a concise actionable checklist.",
    };
    let task_instruction = match task {
        AutoTask::FullReview => "Perform a full MEP review covering design completeness, clashes, duct airflow, and BOM readiness.",
        AutoTask::ClashAction => "Classify likely clash root causes and propose a prioritized rerouting/coordination action plan.",
        AutoTask::AirflowCheck => "Review duct airflow and over-speed risks, then recommend practical duct sizing and balancing actions.",
        AutoTask::CrossBom => "Review BOM completeness and propose missing installation accessories (hangers, insulation, dampers, sleeves, testing).",
    };
    format!(
        "{role_instruction}\n\nTask: {task_instruction}\n\nRespond concisely in Korean with bullet points (max 10 bullets). Do not edit any files.\n\nModel Snapshot:\n{}",
        snap.summary_text
    )
}

#[derive(Clone, Debug, Default)]
pub struct AutoResult {
    pub task: AutoTask,
    pub consensus: String,
    pub replies: Vec<CliReply>,
    pub participants: Vec<CliKind>,
}

pub fn merge_consensus(task: AutoTask, replies: &[CliReply]) -> AutoResult {
    let mut participants = Vec::new();
    let mut sections = Vec::new();

    for r in replies {
        if r.ok {
            participants.push(r.kind);
            sections.push(format!(
                "### {} ({} · {:.1}s)\n{}",
                r.kind.name(),
                r.kind.role_title(),
                r.elapsed_ms as f64 / 1000.0,
                r.text.trim()
            ));
        } else {
            sections.push(format!(
                "### {} ({})\n> {} : {}",
                r.kind.name(),
                t("실패/건너뜀", "Failed/Skipped"),
                t("사유", "Reason"),
                r.error
            ));
        }
    }

    let header = if participants.is_empty() {
        format!(
            "## {} — {}\n{}",
            task.label(),
            t("응답 없음", "No responses"),
            t(
                "활성화된 CLI에서 유효한 응답을 받지 못했습니다. 환경 설정에서 CLI 연결을 확인하세요.",
                "No valid response was returned from active CLIs. Check CLI connections in Options."
            )
        )
    } else {
        let names = participants
            .iter()
            .map(|k| k.name())
            .collect::<Vec<_>>()
            .join(" · ");
        format!(
            "## {} — {}\n**{}:** {} ({}/{} {})\n",
            task.label(),
            t("통합 합의 리포트", "Consensus Report"),
            t("참여 에이전트", "Participants"),
            names,
            participants.len(),
            replies.len(),
            t("성공", "succeeded")
        )
    };

    let consensus = format!("{header}\n{}", sections.join("\n\n"));
    AutoResult {
        task,
        consensus,
        replies: replies.to_vec(),
        participants,
    }
}

#[derive(Default)]
pub struct AiAutoUi {
    pub open: bool,
    pub task: AutoTask,
    /// 0 = Consensus, 1 = Claude, 2 = Codex, 3 = Antigravity
    pub tab: usize,
    pub running: bool,
    pub result: Option<AutoResult>,
    pub status: String,
    rx: Option<Receiver<AutoResult>>,
}

impl App {
    pub fn open_aiauto(&mut self) {
        self.aiauto.open = true;
        self.aicli.ensure_detected(&self.settings.cli);
    }

    pub fn start_aiauto(&mut self, ctx: &egui::Context) {
        self.aicli.ensure_detected(&self.settings.cli);
        let active = self.aicli.active_kinds(&self.settings.cli);
        if active.is_empty() {
            self.aiauto.status = t(
                "연결된 CLI가 없습니다. 환경 설정에서 Claude/Codex/Antigravity CLI를 확인하세요.",
                "No active CLI found. Check Claude/Codex/Antigravity CLIs in Options.",
            )
            .to_string();
            return;
        }
        let snap = build_snapshot(self);
        let task = self.aiauto.task;
        let targets: Vec<(CliKind, std::path::PathBuf)> = active
            .into_iter()
            .filter_map(|k| {
                self.aicli.status[k.index()]
                    .detected_path
                    .clone()
                    .map(|p| (k, p))
            })
            .collect();

        let (tx, rx) = mpsc::channel();
        self.aiauto.rx = Some(rx);
        self.aiauto.running = true;
        self.aiauto.status = format!(
            "{} ({})",
            t("병렬 분석 실행 중...", "Running parallel analysis..."),
            targets.iter().map(|(k, _)| k.id()).collect::<Vec<_>>().join(", ")
        );
        let ctx_bg = ctx.clone();

        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            let mut handles = Vec::new();
            for (kind, exe) in targets {
                let prompt = build_role_prompt(kind, task, &snap);
                handles.push(std::thread::spawn(move || {
                    aicli::run_cli_blocking(kind, &exe, &prompt, Duration::from_secs(90))
                }));
            }
            let mut replies = Vec::new();
            for h in handles {
                if let Ok(r) = h.join() {
                    replies.push(r);
                }
            }
            replies.sort_by_key(|r| r.kind.index());
            let merged = merge_consensus(task, &replies);
            let _ = tx.send(merged);
            ctx_bg.request_repaint();
        });

        #[cfg(target_arch = "wasm32")]
        {
            let _ = (targets, task, snap, tx, ctx_bg);
            self.aiauto.running = false;
            self.aiauto.rx = None;
            self.aiauto.status = t(
                "로컬 CLI 자동화는 데스크톱 앱 전용입니다.",
                "Local CLI automation is desktop-only.",
            )
            .to_string();
        }
    }

    pub fn poll_aiauto(&mut self) {
        self.aicli.poll();
        if let Some(rx) = self.aiauto.rx.as_ref() {
            if let Ok(res) = rx.try_recv() {
                self.aiauto.running = false;
                self.aiauto.status = format!(
                    "{} ({}/{} {})",
                    t("완료", "Done"),
                    res.participants.len(),
                    res.replies.len(),
                    t("에이전트 응답", "replied")
                );
                self.aiauto.result = Some(res);
                self.aiauto.rx = None;
                self.aiauto.tab = 0;
            }
        }
    }

    pub fn aiauto_window(&mut self, ctx: &egui::Context) {
        self.poll_aiauto();
        if !self.aiauto.open {
            return;
        }
        self.aicli.ensure_detected(&self.settings.cli);
        let active = self.aicli.active_kinds(&self.settings.cli);
        let mut open = true;
        let mut run_clicked = false;
        let mut open_opts = false;
        let mut open_bom = false;
        let mut open_clash = false;
        let mut open_air = false;
        let mut copy_md = false;
        let mut save_md = false;

        let scr = ctx.screen_rect();
        egui::Window::new(t("AI 작업 자동화 (멀티 CLI)", "AI Task Automation (Multi-CLI)"))
            .id(egui::Id::new("aiauto_win"))
            .open(&mut open)
            .resizable(true)
            .default_width(720.0)
            .default_height(520.0)
            .default_pos([scr.center().x - 360.0, (scr.top() + 80.0).max(scr.top() + 30.0)])
            .show(ctx, |ui| {
                // Header: active CLI chips
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(t("연결된 CLI:", "Active CLIs:")).strong());
                    for k in CliKind::ALL {
                        let i = k.index();
                        let on = self.settings.cli[i].enabled && self.aicli.status[i].detected_path.is_some();
                        let col = if on {
                            Color32::from_rgb(0x1E, 0x8E, 0x3E)
                        } else {
                            theme::TEXT_DIM
                        };
                        let mark = if on { "●" } else { "○" };
                        ui.label(RichText::new(format!("{mark} {}", k.name())).color(col));
                    }
                    if ui.small_button(t("CLI 설정...", "CLI Settings...")).clicked() {
                        open_opts = true;
                    }
                });
                ui.separator();

                // Task selection
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(t("자동화 작업:", "Task:")).strong());
                    for task in AutoTask::ALL {
                        ui.selectable_value(&mut self.aiauto.task, task, task.short());
                    }
                });
                ui.label(RichText::new(self.aiauto.task.label()).color(theme::TEXT_DIM));
                ui.add_space(4.0);

                // Run bar
                ui.horizontal(|ui| {
                    let can_run = !self.aiauto.running && !active.is_empty();
                    let btn = ui.add_enabled(
                        can_run,
                        egui::Button::new(
                            RichText::new(t("3종 CLI 병렬 분석 실행", "Run Multi-CLI Analysis"))
                                .color(Color32::WHITE)
                                .strong(),
                        )
                        .fill(theme::FILE_TAB)
                        .min_size(vec2(190.0, 28.0)),
                    );
                    if btn.clicked() {
                        run_clicked = true;
                    }
                    if self.aiauto.running {
                        ui.add(egui::Spinner::new().size(16.0));
                    }
                    if !self.aiauto.status.is_empty() {
                        ui.label(&self.aiauto.status);
                    }
                });

                #[cfg(target_arch = "wasm32")]
                ui.label(
                    RichText::new(t(
                        "안내: 로컬 CLI 실행은 데스크톱 앱 전용입니다.",
                        "Note: Local CLI execution is desktop-only.",
                    ))
                    .color(Color32::from_rgb(0x8A, 0x4B, 0x00)),
                );

                ui.add_space(6.0);
                ui.separator();

                // Result tabs
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.aiauto.tab, 0, t("통합 합의", "Consensus"));
                    ui.selectable_value(&mut self.aiauto.tab, 1, "Claude");
                    ui.selectable_value(&mut self.aiauto.tab, 2, "Codex");
                    ui.selectable_value(&mut self.aiauto.tab, 3, "Antigravity");
                });

                let body_text = if let Some(res) = &self.aiauto.result {
                    match self.aiauto.tab {
                        0 => res.consensus.clone(),
                        tab => {
                            let target = match tab {
                                1 => CliKind::Claude,
                                2 => CliKind::Codex,
                                _ => CliKind::Agy,
                            };
                            res.replies
                                .iter()
                                .find(|r| r.kind == target)
                                .map(|r| {
                                    if r.ok {
                                        r.text.clone()
                                    } else {
                                        format!("{} {}", t("실패:", "Failed:"), r.error)
                                    }
                                })
                                .unwrap_or_else(|| t("이 에이전트는 실행되지 않았습니다.", "This agent did not run.").to_string())
                        }
                    }
                } else {
                    t(
                        "작업을 선택하고 '3종 CLI 병렬 분석 실행'을 누르면 역할 분담·교차 검증 결과가 여기에 표시됩니다.",
                        "Pick a task and press 'Run Multi-CLI Analysis' to see role-based cross-checked results here.",
                    )
                    .to_string()
                };

                egui::ScrollArea::vertical()
                    .id_salt("aiauto_scroll")
                    .max_height(260.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut body_text.clone())
                                .desired_width(f32::INFINITY)
                                .desired_rows(12)
                                .interactive(false),
                        );
                    });

                ui.add_space(6.0);
                ui.separator();

                // Actionable follow-up buttons
                ui.horizontal_wrapped(|ui| {
                    if ui.button(t("BOM 초안 열기", "Open BOM Draft")).clicked() {
                        open_bom = true;
                    }
                    if ui.button(t("간섭 검토 열기", "Open Clash Check")).clicked() {
                        open_clash = true;
                    }
                    if ui.button(t("풍량 검토 열기", "Open Airflow Check")).clicked() {
                        open_air = true;
                    }
                    if self.aiauto.result.is_some() {
                        if ui.button(t("Markdown 복사", "Copy Markdown")).clicked() {
                            copy_md = true;
                        }
                        if ui.button(t("리포트 저장", "Save Report")).clicked() {
                            save_md = true;
                        }
                    }
                });
            });

        if run_clicked {
            self.start_aiauto(ctx);
        }
        if open_opts {
            self.open_options(true);
        }
        if open_bom {
            self.open_bom_draft();
        }
        if open_clash {
            self.open_clash();
        }
        if open_air {
            self.open_airflow();
        }
        if copy_md {
            if let Some(res) = &self.aiauto.result {
                ctx.copy_text(res.consensus.clone());
                self.status = t("자동화 리포트를 클립보드에 복사했습니다.", "Copied automation report to clipboard.").to_string();
            }
        }
        if save_md {
            if let Some(res) = &self.aiauto.result {
                let _ = crate::platform::save(
                    t("AI 자동화 리포트 저장", "Save AI Automation Report"),
                    "planbom-ai-review.md",
                    ("Markdown", &["md"]),
                    None,
                    res.consensus.as_bytes(),
                );
                self.status = t("자동화 리포트 저장을 요청했습니다.", "Requested saving automation report.").to_string();
            }
        }
        if !open {
            self.aiauto.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_consensus_handles_partial_failure() {
        let replies = vec![
            CliReply {
                kind: CliKind::Claude,
                ok: true,
                text: "- Check duct hangers".into(),
                error: String::new(),
                elapsed_ms: 1200,
            },
            CliReply {
                kind: CliKind::Codex,
                ok: false,
                text: String::new(),
                error: "timeout".into(),
                elapsed_ms: 90000,
            },
        ];
        let merged = merge_consensus(AutoTask::FullReview, &replies);
        assert_eq!(merged.participants, vec![CliKind::Claude]);
        assert!(merged.consensus.contains("Claude CLI"));
        assert!(merged.consensus.contains("timeout"));
    }

    #[test]
    fn role_prompt_contains_snapshot() {
        let snap = ModelSnapshot {
            project_name: "TestProj".into(),
            summary_text: "Project: TestProj\nLevels: 2".into(),
            ..Default::default()
        };
        let p = build_role_prompt(CliKind::Codex, AutoTask::AirflowCheck, &snap);
        assert!(p.contains("TestProj"));
        assert!(p.contains("Codex"));
    }
}
