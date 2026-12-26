//! 환경 설정 (Options): language, start screen, BOM draft defaults, and the
//! optional AI BOM draft. The AI draft stays off until the person switches it
//! on here and finishes its setup: an Anthropic API key and a model, checked
//! with Anthropic ("설정 완료").

use crate::aibom::{fingerprint, model_name, models};
use crate::app::App;
use crate::i18n::{is_english, t};
use crate::theme;
use eframe::egui::{self, vec2, Color32, RichText};

#[derive(Default)]
pub struct OptionsUi {
    pub open: bool,
    /// opened from the BOM draft window: show the AI part highlighted
    pub focus_ai: bool,
    pub mcp_copied: bool,
}

const OK: Color32 = Color32::from_rgb(0x1E, 0x8E, 0x3E);
const BAD: Color32 = Color32::from_rgb(0xB0, 0x20, 0x20);

fn section(ui: &mut egui::Ui, title: &str, highlight: bool, add: impl FnOnce(&mut egui::Ui)) {
    let stroke = if highlight { egui::Stroke::new(1.5, theme::FILE_TAB) } else { egui::Stroke::new(1.0, Color32::from_rgb(0xD5, 0xDB, 0xE3)) };
    egui::Frame::new().fill(Color32::from_rgb(0xF7, 0xF9, 0xFB)).stroke(stroke).inner_margin(egui::Margin::symmetric(12, 8)).corner_radius(3.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).strong().color(Color32::from_rgb(0x1E, 0x3E, 0x70)));
        ui.add_space(2.0);
        add(ui);
    });
    ui.add_space(6.0);
}

impl App {
    pub fn open_options(&mut self, ai: bool) {
        self.options.open = true;
        self.options.focus_ai = ai;
    }

    pub fn options_window(&mut self, ctx: &egui::Context) {
        if !self.options.open {
            return;
        }
        let mut open = true;
        let mut marks: Vec<(&'static str, egui::Rect)> = vec![];
        let mut english = is_english();
        let mut verify = false;
        let mut close = false;
        let before = (
            self.settings.show_start,
            self.settings.bom_prices,
            self.settings.bom_arch,
            self.settings.ai_enabled,
            self.settings.ai_mode,
            self.settings.cli.clone(),
            self.aibom.remember,
            self.aibom.model.clone(),
        );
        self.aicli.ensure_detected(&self.settings.cli);
        self.aicli.poll();
        let checked = !self.aibom.key.trim().is_empty() && self.settings.ai_verified == fingerprint(&self.aibom.key, &self.aibom.model);
        let verifying = self.aibom.verify.is_some();
        let focus_ai = self.options.focus_ai;
        let mut probe_target: Option<Option<crate::aicli::CliKind>> = None;
        let mut open_aiauto = false;
        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let mut mcp_copied = self.options.mcp_copied;
        let scr = ctx.screen_rect();
        let (settings, ai, aicli) = (&mut self.settings, &mut self.aibom, &mut self.aicli);
        egui::Window::new(t("환경 설정", "Options"))
            .id(egui::Id::new("options_win"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_width(600.0)
            .default_pos([scr.center().x - 300.0, (scr.top() + 120.0).min(scr.bottom() - 640.0).max(scr.top() + 40.0)])
            .show(ctx, |ui| {
                ui.set_width(600.0);
                section(ui, t("일반", "General"), false, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(t("언어", "Language"));
                        let r = ui.radio_value(&mut english, false, "한국어");
                        marks.push(("opt_lang_ko", r.rect));
                        let r = ui.radio_value(&mut english, true, "English");
                        marks.push(("opt_lang_en", r.rect));
                    });
                    let r = ui.checkbox(&mut settings.show_start, t("프로그램을 열 때 시작 화면 보이기", "Show the start screen when the program opens"));
                    marks.push(("opt_show_start", r.rect));
                });
                section(ui, t("BOM 초안 (기본: AI 사용 안 함)", "BOM draft (default: no AI)"), false, |ui| {
                    ui.label(RichText::new(t(
                        "리본의 'BOM 초안'은 지금까지 그린 모델의 물량에 시공 부자재를 규칙으로 더해 바로 초안을 만듭니다. 인터넷과 API 키가 필요 없습니다.",
                        "'BOM Draft' in the ribbon builds a draft at once from what has been modelled so far plus installation items, by rules. No internet or API key needed.",
                    )).color(theme::TEXT_DIM));
                    ui.horizontal(|ui| {
                        let r = ui.checkbox(&mut settings.bom_prices, t("빈 단가는 예시 단가로 채우기", "Fill empty prices with example prices"));
                        marks.push(("opt_bom_prices", r.rect));
                        ui.checkbox(&mut settings.bom_arch, t("건축 품목(벽·문·창·기둥) 포함", "Include architectural items (walls, doors, windows, columns)"));
                    });
                });
                section(ui, t("멀티 AI CLI 연동 (Claude · Codex · Antigravity)", "Multi-AI CLI (Claude · Codex · Antigravity)"), focus_ai, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(t("AI 연결 방식", "AI connection mode"));
                        ui.radio_value(&mut settings.ai_mode, crate::aicli::AiMode::LocalCli, t("로컬 CLI 멀티 에이전트", "Local CLI multi-agent"));
                        ui.radio_value(&mut settings.ai_mode, crate::aicli::AiMode::ApiKey, t("Claude API 키", "Claude API key"));
                    });
                    ui.add_space(2.0);
                    egui::Grid::new("opt_cli_grid").num_columns(4).spacing([8.0, 5.0]).show(ui, |ui| {
                        for kind in crate::aicli::CliKind::ALL {
                            let i = kind.index();
                            let st = &aicli.status[i];
                            ui.checkbox(&mut settings.cli[i].enabled, kind.name());
                            ui.add(egui::TextEdit::singleline(&mut settings.cli[i].path).hint_text(t("자동 탐색", "auto-detect")).desired_width(210.0));
                            let status_txt = if aicli.probing[i] {
                                t("확인 중...", "Checking...").to_string()
                            } else if let Some(true) = st.ok {
                                format!("✔ {}", st.version.as_deref().unwrap_or(t("연결됨", "OK")))
                            } else if st.detected_path.is_some() {
                                t("감지됨", "Found").to_string()
                            } else {
                                t("미감지", "Missing").to_string()
                            };
                            let status_col = match st.ok {
                                Some(true) => OK,
                                Some(false) => BAD,
                                None if st.detected_path.is_some() => theme::TEXT,
                                None => theme::TEXT_DIM,
                            };
                            ui.label(RichText::new(status_txt).color(status_col).small());
                            if ui.add_enabled(!aicli.probing[i], egui::Button::new(t("확인", "Test"))).clicked() {
                                probe_target = Some(Some(kind));
                            }
                            ui.end_row();
                        }
                    });
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!aicli.any_probing(), egui::Button::new(t("3종 일괄 확인", "Test all 3"))).clicked() {
                            probe_target = Some(None);
                        }
                        if ui.button(t("AI 작업 자동화 열기", "Open AI Automation")).clicked() {
                            open_aiauto = true;
                        }
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            if ui.button(t("MCP 설정 JSON 복사", "Copy MCP Config JSON")).clicked() {
                                let exe = std::env::current_exe()
                                    .map(|p| p.to_string_lossy().replace('\\', "\\\\"))
                                    .unwrap_or_else(|_| "planbom".to_string());
                                let json = format!(
                                    "{{\n  \"mcpServers\": {{\n    \"planbom\": {{\n      \"command\": \"{exe}\",\n      \"args\": [\"--mcp\"]\n    }}\n  }}\n}}"
                                );
                                ui.ctx().copy_text(json);
                                mcp_copied = true;
                            }
                            if mcp_copied {
                                ui.label(RichText::new(t("복사됨", "Copied")).color(OK).small());
                            }
                        }
                    });
                });
                section(ui, t("AI BOM 초안 (선택 사항)", "AI BOM draft (optional)"), focus_ai, |ui| {
                    let r = ui.checkbox(&mut settings.ai_enabled, t("AI(Anthropic Claude)로도 BOM 초안 쓰기", "Also write BOM drafts with AI (Anthropic Claude)"));
                    marks.push(("opt_ai_on", r.rect));
                    if !settings.ai_enabled {
                        ui.label(RichText::new(t(
                            "켜면 Claude가 도면 물량을 바탕으로 빠진 부자재와 단가를 더 꼼꼼히 채운 초안을 씁니다. Anthropic API 키가 필요하고, 사용 요금은 그 키의 계정에 청구됩니다.",
                            "When on, Claude writes a more thorough draft of missing items and prices from the drawing's quantities. It needs an Anthropic API key; usage is billed to that key's account.",
                        )).color(theme::TEXT_DIM));
                        return;
                    }
                    ui.add_space(2.0);
                    egui::Grid::new("opt_ai_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.label(t("1. API 키", "1. API key"));
                        ui.horizontal(|ui| {
                            let r = ui.add(egui::TextEdit::singleline(&mut ai.key).password(!ai.show_key).hint_text("sk-ant-...").desired_width(260.0));
                            marks.push(("opt_ai_key", r.rect));
                            if ui.selectable_label(ai.show_key, t("보기", "Show")).clicked() {
                                ai.show_key = !ai.show_key;
                            }
                            ui.hyperlink_to(t("키 만들기 ↗", "Get a key ↗"), "https://console.anthropic.com/settings/keys");
                        });
                        ui.end_row();
                        ui.label(t("2. 모델", "2. Model"));
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt("opt_ai_model").selected_text(model_name(&ai.model)).width(170.0).show_ui(ui, |ui| {
                                for (id, name, note) in models() {
                                    ui.selectable_value(&mut ai.model, id.to_string(), format!("{name} · {note}"));
                                }
                            });
                            let r = ui.checkbox(&mut ai.remember, t("이 컴퓨터에 키 저장", "Keep the key on this computer"));
                            marks.push(("opt_ai_remember", r.rect));
                        });
                        ui.end_row();
                        ui.label(t("3. 설정 완료", "3. Finish"));
                        ui.horizontal(|ui| {
                            let b = ui.add_enabled(!verifying, egui::Button::new(RichText::new(t("설정 완료 (연결 확인)", "Finish setup (check)")).color(Color32::WHITE).strong()).fill(theme::FILE_TAB).min_size(vec2(170.0, 26.0)));
                            marks.push(("opt_ai_verify", b.rect));
                            if b.on_hover_text(t("Anthropic에 키와 모델을 확인합니다. 무료이고 프로젝트 내용은 보내지 않습니다.", "Checks the key and model with Anthropic. Free; nothing from the project is sent.")).clicked() {
                                verify = true;
                            }
                            if verifying {
                                ui.add(egui::Spinner::new().size(16.0));
                                ui.label(t("확인하는 중...", "Checking..."));
                            }
                        });
                        ui.end_row();
                    });
                    ui.add_space(2.0);
                    if checked && !verifying {
                        ui.label(RichText::new(format!("✔ {}", t("설정이 끝났습니다. BOM 초안 창에 'AI로 초안 작성' 버튼이 생깁니다.", "Setup finished. 'Write draft with AI' appears in the BOM draft window."))).color(OK).strong());
                    } else if let Some((false, msg)) = &ai.verify_msg {
                        ui.label(RichText::new(format!("✖ {msg}")).color(BAD));
                    } else if !verifying {
                        ui.label(RichText::new(t("키를 넣고 '설정 완료'를 누르면 AI 초안을 쓸 수 있습니다.", "Enter the key and press 'Finish setup' to use the AI draft.")).color(Color32::from_rgb(0x8A, 0x4B, 0x00)));
                    }
                    ui.label(RichText::new(t(
                        "AI 초안을 쓸 때는 물량 요약(품목·규격·수량·단가·레벨 이름)만 Claude로 보냅니다. 프로젝트 이름, 도면 파일, 좌표는 보내지 않습니다. 키는 '이 컴퓨터에 키 저장'을 켰을 때만 이 컴퓨터의 설정 파일에 남습니다.",
                        "The AI draft sends only a quantity summary (items, sizes, quantities, prices, level names) to Claude; not the project name, drawing files or coordinates. The key stays in this computer's settings file only with 'Keep the key on this computer' on.",
                    )).small().color(theme::TEXT_DIM));
                });
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let b = ui.add(egui::Button::new(t("닫기", "Close")).min_size(vec2(90.0, 26.0)));
                        marks.push(("opt_close", b.rect));
                        if b.clicked() {
                            close = true;
                        }
                        ui.label(RichText::new(t("설정은 바로 적용되고 다음에 열 때도 그대로 쓰입니다.", "Changes apply at once and are kept for next time.")).color(theme::TEXT_DIM));
                    });
                });
            });
        for (k, r) in marks {
            self.marks.insert(k, r);
        }
        if english != is_english() {
            self.toggle_language();
        }
        let after = (
            self.settings.show_start,
            self.settings.bom_prices,
            self.settings.bom_arch,
            self.settings.ai_enabled,
            self.settings.ai_mode,
            self.settings.cli.clone(),
            self.aibom.remember,
            self.aibom.model.clone(),
        );
        if after != before {
            // new defaults for the next BOM draft
            if (after.1, after.2) != (before.1, before.2) {
                self.aibom.prices = self.settings.bom_prices;
                self.aibom.arch = self.settings.bom_arch;
            }
            self.settings.ai_model = self.aibom.model.clone();
            self.settings.ai_remember = self.aibom.remember;
            // unticking "keep the key" forgets a saved key at once
            if !self.aibom.remember {
                self.settings.ai_key.clear();
            } else if checked {
                self.settings.ai_key = self.aibom.key.trim().to_string();
            }
            self.save_settings();
        }
        if let Some(target) = probe_target {
            self.aicli.start_probe(&self.settings.cli, target, ctx);
        }
        if open_aiauto {
            self.open_aiauto();
        }
        self.options.mcp_copied = mcp_copied;
        if verify {
            self.ai_verify();
        }
        if !open || close {
            self.options.open = false;
            self.options.focus_ai = false;
        }
    }
}
