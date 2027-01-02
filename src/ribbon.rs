//! Title strip, ribbon tabs and panels, options bar and status bar.

use crate::app::{App, Pane, Tab, Tool};
use crate::i18n::{is_english, t};
use crate::icons::{self, Icon};
use crate::model::*;
use crate::schedule::Sched;
use crate::theme;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Stroke};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd {
    New,
    Open,
    Save,
    SaveAs,
    ExportBom,
    Undo,
    Redo,
    Delete,
    Rotate,
    Mirror,
    Split,
    SelectSame,
    HideSel,
    Unhide,
    ZoomFit,
    Visibility,
    Levels,
    Tile,
    Max3d,
    MaxPlan,
    ToggleProps,
    ToggleBrowser,
    Lang,
    LoadSample,
    Help,
    Check,
    ToggleTags,
    AllLevels3d,
    Schedule(Sched),
    Home3d,
    Style3d,
    Detail,
    Quit,
    LinkCad,
    ManageCad,
    /// walls, ducts, fixtures from the linked drawing
    CadModel,
    /// quantities counted in the linked drawing
    CadCount,
    /// real size of the linked drawing from one known length
    CadScale,
    /// the current plan as a DXF drawing
    ExportDxf,
    /// multi-page vector PDF shop drawings
    ExportPdf,
    /// fabrication spool / seismic brace schedule CSV
    ExportSpoolCsv,
    /// example drawings and projects
    Examples,
    /// examples measured against hand calculations
    Verify,
    /// bring in a Navisworks model
    LinkNwd,
    /// the window about linked Navisworks models, at one of its tabs
    NwdModel(u8),
    PartNew,
    PartEdit,
    PartPlace,
    PartExport(crate::parts::Fmt),
    Export3d,
    ExportStep,
    /// stage 5 O7: the COBie 2.4 ZIP (10 CSV sheets and the JSON)
    ExportCobie,
    PartImport,
    PartSave,
    /// open the start screen
    Start,
    /// open the BOM draft window (a draft from the model at once, no AI)
    BomDraft,
    /// open the multi-CLI AI task automation window
    AiAuto,
    AutoBim,
    /// open the AI CAD / Text-to-MEP copilot window
    AiCopilot,
    /// open the options window
    Options,
    /// interference check between categories and linked models
    Clash,
    /// airflow, velocity and friction of the ducts, with sizes to suggest
    Airflow,
    /// copies of the selection in rows and columns
    Array,
    /// Korean 3-part unit-rate estimate and C3R XML export
    KEstimate,
    /// OpenBIM IFC4 / BCF 2.1 exchange
    OpenBim,
    /// MEP engineering (hydronics, cable tray, auto-crossing, riser, BWO)
    MepEng,
    /// Raster underlay and VE revision diff
    RevDiff,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Tool(Tool),
    DuctSys(DuctSys),
    PipeSys(PipeSys),
    WallType(WallType),
    Equip(EquipType),
    Cmd(Cmd),
}

/// Ribbon buttons the walkthroughs press by name (see `App::marks`).
fn ribbon_mark(a: Action) -> Option<&'static str> {
    match a {
        Action::Cmd(Cmd::Clash) => Some("rb_clash"),
        Action::Cmd(Cmd::Airflow) => Some("rb_airflow"),
        Action::Cmd(Cmd::Array) => Some("rb_array"),
        _ => None,
    }
}

pub struct RBtn {
    pub label: String,
    pub icon: Icon,
    pub action: Action,
    pub active: bool,
    pub enabled: bool,
    pub tip: String,
}

pub enum RItem {
    Big(RBtn),
    Stack(Vec<RBtn>),
}

pub struct RPanel {
    pub title: &'static str,
    pub items: Vec<RItem>,
}

impl App {
    pub fn run(&mut self, a: Action) {
        match a {
            Action::Tool(tool) => {
                self.set_tool(tool);
                if tool != Tool::Select {
                    self.status = format!("{}: {}", tool.name(), tool.hint(0));
                }
            }
            Action::DuctSys(s) => {
                self.defaults.duct_sys = s;
                self.defaults.term_sys = s;
                let ids: Vec<u64> = self.sel.iter().copied().collect();
                let mut any = false;
                for id in &ids {
                    if let Some(e) = self.proj.get(*id) {
                        if matches!(e.kind, Kind::Duct { .. } | Kind::Terminal { .. }) {
                            any = true;
                        }
                    }
                }
                if any {
                    self.snapshot();
                    for id in ids {
                        if let Some(e) = self.proj.get_mut(id) {
                            match &mut e.kind {
                                Kind::Duct { sys, .. } | Kind::Terminal { sys, .. } => *sys = s,
                                _ => {}
                            }
                        }
                    }
                    self.changed();
                } else if !matches!(self.tool, Tool::Duct | Tool::Terminal) {
                    self.set_tool(Tool::Duct);
                }
                self.status = format!("{}: {}", t("덕트 시스템", "Duct system"), s.name());
            }
            Action::PipeSys(s) => {
                self.defaults.pipe_sys = s;
                let ids: Vec<u64> = self.sel.iter().copied().collect();
                let any = ids.iter().any(|i| matches!(self.proj.get(*i).map(|e| &e.kind), Some(Kind::Pipe { .. })));
                if any {
                    self.snapshot();
                    for id in ids {
                        if let Some(Element { kind: Kind::Pipe { sys, .. }, .. }) = self.proj.get_mut(id) {
                            *sys = s;
                        }
                    }
                    self.changed();
                } else if self.tool != Tool::Pipe {
                    self.set_tool(Tool::Pipe);
                }
                self.status = format!("{}: {}", t("배관 시스템", "Piping system"), s.name());
            }
            Action::WallType(w) => {
                self.defaults.wall_type = w;
                let ids: Vec<u64> = self.sel.iter().copied().collect();
                let any = ids.iter().any(|i| matches!(self.proj.get(*i).map(|e| &e.kind), Some(Kind::Wall { .. })));
                if any {
                    self.snapshot();
                    for id in ids {
                        if let Some(Element { kind: Kind::Wall { wt, t: th, .. }, .. }) = self.proj.get_mut(id) {
                            *wt = w;
                            *th = w.thickness();
                        }
                    }
                    self.changed();
                } else if self.tool != Tool::Wall {
                    self.set_tool(Tool::Wall);
                }
            }
            Action::Equip(et) => {
                self.defaults.equip_type = et;
                if self.tool != Tool::Equip {
                    self.set_tool(Tool::Equip);
                }
            }
            Action::Cmd(c) => self.run_cmd(c),
        }
    }

    fn run_cmd(&mut self, c: Cmd) {
        match c {
            Cmd::New => self.new_project(),
            Cmd::Start => self.open_start(),
            Cmd::BomDraft => self.open_bom_draft(),
            Cmd::AiAuto => self.open_aiauto(),
            Cmd::AutoBim => self.autobim.open = !self.autobim.open,
            Cmd::AiCopilot => self.open_copilot(),
            Cmd::Options => self.open_options(false),
            Cmd::Open => self.open_project(),
            Cmd::Save => self.save_project(false),
            Cmd::SaveAs => self.save_project(true),
            Cmd::ExportBom => self.export_csv(Sched::Bom),
            Cmd::LinkCad => self.link_cad(),
            Cmd::ManageCad => self.cad_manage = true,
            Cmd::CadModel => self.open_cad_qty(0),
            Cmd::CadCount => self.open_cad_qty(1),
            Cmd::CadScale => self.open_cad_scale(),
            Cmd::ExportDxf => self.export_dxf(),
            Cmd::ExportPdf => {
                // the same sheets as MCP, PDFPLOT and the delivery package (5B-2 V10)
                let opts = crate::pdfplot::PdfPlotExtOptions { project_name: self.proj.name.clone(), ..Default::default() };
                let out = crate::pdfplot::export_pdf(&self.proj, &opts);
                let pages = out.sheets.len();
                let notes = out.notes_text();
                let bytes = out.bytes;
                let fname = format!("{}_drawings.pdf", self.proj.name.replace(' ', "_"));
                match crate::platform::save(
                    t("PDF 도면 내보내기", "Export PDF Drawings"),
                    &fname,
                    ("PDF", &["pdf"]),
                    None,
                    &bytes,
                ) {
                    Ok(Some(msg)) => {
                        self.status = format!("PDF 도면 저장 ({pages}페이지, {} bytes){notes}: {msg}", bytes.len());
                    }
                    Ok(None) => {}
                    Err(e) => {
                        self.status = format!("PDF 도면 저장 실패: {e}");
                    }
                }
            }
            Cmd::ExportSpoolCsv => {
                let csv = crate::fabspool::export_spool_schedule_csv(&self.proj);
                let fname = format!("{}_spool_seismic.csv", self.proj.name.replace(' ', "_"));
                match crate::platform::save(
                    t("스풀/내진 CSV 내보내기", "Export Spool/Seismic CSV"),
                    &fname,
                    ("CSV", &["csv"]),
                    None,
                    csv.as_bytes(),
                ) {
                    Ok(Some(msg)) => {
                        self.status = format!("스풀/내진 CSV 저장 ({} bytes): {msg}", csv.len());
                    }
                    Ok(None) => {}
                    Err(e) => {
                        self.status = format!("스풀/내진 CSV 저장 실패: {e}");
                    }
                }
            }
            Cmd::Examples => self.open_examples(0),
            Cmd::Verify => self.open_examples(1),
            Cmd::LinkNwd => self.link_nwd(),
            Cmd::NwdModel(tab) => self.open_nwd(tab as usize),
            Cmd::PartNew => self.part_new(),
            Cmd::PartEdit => self.part_edit(),
            Cmd::PartPlace => self.part_place(),
            Cmd::PartExport(f) => self.part_export(f),
            Cmd::Export3d => self.export_building_glb(),
            Cmd::ExportStep => self.export_building_step(),
            Cmd::ExportCobie => self.openbim_action(crate::openbim::OpenBimAction::ExportCobie),
            Cmd::PartImport => self.part_import(),
            Cmd::PartSave => self.part_save(),
            Cmd::Undo => self.undo(),
            Cmd::Redo => self.redo(),
            Cmd::Delete => self.delete_selected(),
            Cmd::Rotate => self.rotate_selected(),
            Cmd::Mirror => self.mirror_selected(),
            Cmd::Split => self.split_selected(),
            Cmd::SelectSame => self.select_same_type(),
            Cmd::HideSel => self.hide_selected(),
            Cmd::Unhide => self.show_all_again(),
            Cmd::ZoomFit => {
                if self.active_pane == Pane::ThreeD {
                    self.cam3d_init = false;
                } else {
                    self.plan_cam_init = false;
                }
            }
            Cmd::Visibility => self.vv_open = true,
            Cmd::Levels => self.levels_open = true,
            Cmd::Tile => self.maximized = None,
            Cmd::Max3d => self.maximized = Some(Pane::ThreeD),
            Cmd::MaxPlan => self.maximized = Some(Pane::Plan),
            Cmd::ToggleProps => self.show_props = !self.show_props,
            Cmd::ToggleBrowser => self.show_browser = !self.show_browser,
            Cmd::Lang => self.toggle_language(),
            Cmd::LoadSample => self.load_sample(),
            Cmd::Help => self.help_open = true,
            Cmd::Check => {
                self.ensure_joins();
                self.check_open = true;
            }
            Cmd::Clash => self.open_clash(),
            Cmd::Airflow => self.open_airflow(),
            Cmd::Array => self.open_array(),
            Cmd::KEstimate => self.kestimate.open = !self.kestimate.open,
            Cmd::OpenBim => self.openbim.open = !self.openbim.open,
            Cmd::MepEng => self.mepeng.open = !self.mepeng.open,
            Cmd::RevDiff => self.revdiff.open = !self.revdiff.open,
            Cmd::ToggleTags => self.tags_on = !self.tags_on,
            Cmd::AllLevels3d => {
                self.all_levels_3d = !self.all_levels_3d;
                self.cam3d_init = false;
            }
            Cmd::Schedule(s) => self.schedule = Some(s),
            Cmd::Home3d => {
                self.set_view_dir(-2.25, 0.62);
                if self.maximized == Some(Pane::Plan) {
                    self.maximized = None;
                }
            }
            Cmd::Style3d => self.style3d = self.style3d.next(),
            Cmd::Detail => {
                let vi = self.cur_view;
                let d = &mut self.proj.views[vi].detail;
                *d = match *d {
                    Detail::Coarse => Detail::Medium,
                    Detail::Medium => Detail::Fine,
                    Detail::Fine => Detail::Coarse,
                };
            }
            Cmd::Quit => {
                // handled by the window close request
            }
        }
    }

    fn btn(&self, label: &str, icon: Icon, action: Action, tip: &str) -> RBtn {
        let active = match action {
            Action::Tool(tl) => self.tool == tl,
            Action::DuctSys(s) => self.defaults.duct_sys == s && matches!(self.tool, Tool::Duct | Tool::Terminal),
            Action::PipeSys(s) => self.defaults.pipe_sys == s && self.tool == Tool::Pipe,
            Action::WallType(w) => self.defaults.wall_type == w && self.tool == Tool::Wall,
            Action::Equip(et) => self.defaults.equip_type == et && self.tool == Tool::Equip,
            Action::Cmd(Cmd::ToggleTags) => self.tags_on,
            Action::Cmd(Cmd::ToggleProps) => self.show_props,
            Action::Cmd(Cmd::ToggleBrowser) => self.show_browser,
            Action::Cmd(Cmd::AllLevels3d) => self.all_levels_3d,
            Action::Cmd(Cmd::Check) => self.check_open,
            Action::Cmd(Cmd::Clash) => self.clash.open,
            Action::Cmd(Cmd::Airflow) => self.air.open,
            Action::Cmd(Cmd::Array) => self.array.open,
            Action::Cmd(Cmd::KEstimate) => self.kestimate.open,
            Action::Cmd(Cmd::OpenBim) => self.openbim.open,
            Action::Cmd(Cmd::MepEng) => self.mepeng.open,
            Action::Cmd(Cmd::AutoBim) => self.autobim.open,
            Action::Cmd(Cmd::RevDiff) => self.revdiff.open,
            Action::Cmd(Cmd::CadModel) => self.cadqty.open && self.cadqty.tab == 0,
            Action::Cmd(Cmd::CadCount) => self.cadqty.open && self.cadqty.tab == 1,
            Action::Cmd(Cmd::CadScale) => self.cad_scale.open,
            Action::Cmd(Cmd::Examples) => self.examples.open && self.examples.tab == 0,
            Action::Cmd(Cmd::Verify) => self.examples.open && self.examples.tab == 1,
            Action::Cmd(Cmd::NwdModel(k)) => self.nwui.open && self.nwui.tab == k as usize,
            Action::Cmd(Cmd::PartEdit) => self.parts_ui.open.is_some(),
            Action::Cmd(Cmd::PartPlace) => self.tool == Tool::Equip && self.defaults.equip_type.is_custom(),
            _ => false,
        };
        let enabled = match action {
            Action::Cmd(Cmd::Undo) => !self.undo_stack.is_empty(),
            Action::Cmd(Cmd::Redo) => !self.redo_stack.is_empty(),
            Action::Cmd(Cmd::PartPlace | Cmd::PartExport(_) | Cmd::PartSave) => !self.proj.parts.is_empty(),
            Action::Cmd(Cmd::SelectSame | Cmd::HideSel) => !self.sel.is_empty() || !self.nwv.sel.is_empty(),
            Action::Cmd(Cmd::Delete | Cmd::Rotate | Cmd::Mirror | Cmd::Split | Cmd::Array) => !self.sel.is_empty(),
            Action::Tool(Tool::Move | Tool::Copy) => !self.sel.is_empty(),
            Action::Cmd(Cmd::Unhide) => !self.temp_hidden.is_empty() || self.nw.hides_for_now(),
            _ => true,
        };
        RBtn { label: label.to_string(), icon, action, active, enabled, tip: tip.to_string() }
    }

    fn sel_cat(&self) -> Option<Cat> {
        let mut cat = None;
        for id in &self.sel {
            let c = self.proj.get(*id)?.cat();
            match cat {
                None => cat = Some(c),
                Some(x) if x != c => return None,
                _ => {}
            }
        }
        cat
    }

    fn panels(&self) -> Vec<RPanel> {
        use Action as A;
        use RItem::{Big, Stack};
        let select = RPanel { title: t("선택", "Select"), items: vec![Big(self.btn(t("수정", "Modify"), Icon::Select, A::Tool(Tool::Select), t("선택 및 수정 (MD)", "Select and modify (MD)")))] };
        let measure = || {
            Stack(vec![
                self.btn(t("측정", "Measure"), Icon::Measure, A::Tool(Tool::Measure), t("두 점 사이 거리 측정", "Measure between two points")),
                self.btn(t("평행 치수", "Aligned"), Icon::Dim, A::Tool(Tool::Dim), t("평행 치수 (DI)", "Aligned dimension (DI)")),
                self.btn(t("텍스트", "Text"), Icon::Text, A::Tool(Tool::Text), t("텍스트 (TX)", "Text (TX)")),
            ])
        };
        let modify_items = || {
            vec![
                Big(self.btn(t("이동", "Move"), Icon::Move, A::Tool(Tool::Move), t("선택 항목 이동 (MV)", "Move selection (MV)"))),
                Big(self.btn(t("복사", "Copy"), Icon::Copy, A::Tool(Tool::Copy), t("선택 항목 복사 (CO)", "Copy selection (CO)"))),
                Big(self.btn(t("배열", "Array"), Icon::Array, A::Cmd(Cmd::Array), t("선택 항목을 가로·세로 간격으로 여러 개 복사 (AR)", "Copy the selection in rows and columns (AR)"))),
                Big(self.btn(t("회전", "Rotate"), Icon::Rotate, A::Cmd(Cmd::Rotate), t("90° 회전 (RO / Space)", "Rotate 90° (RO / Space)"))),
                Big(self.btn(t("대칭", "Mirror"), Icon::Mirror, A::Cmd(Cmd::Mirror), t("세로축 기준 대칭 (MM)", "Mirror about a vertical axis (MM)"))),
                Stack(vec![
                    self.btn(t("분할", "Split"), Icon::Crop, A::Cmd(Cmd::Split), t("중간점에서 분할 (SL)", "Split at midpoint (SL)")),
                    self.btn(t("같은 유형 선택", "Select same type"), Icon::Filter, A::Cmd(Cmd::SelectSame), t("같은 유형 모두 선택 (SA)", "Select all of the same type (SA)")),
                    self.btn(t("삭제", "Delete"), Icon::Delete, A::Cmd(Cmd::Delete), t("삭제 (DE / Delete)", "Delete (DE / Delete)")),
                ]),
            ]
        };
        match self.tab {
            Tab::Systems => vec![
                select,
                RPanel {
                    title: "HVAC",
                    items: vec![
                        Big(self.btn(t("덕트", "Duct"), Icon::Duct, A::Tool(Tool::Duct), t("덕트 그리기 (DT)", "Draw duct (DT)"))),
                        Stack(vec![
                            self.btn(t("공급 공기", "Supply Air"), Icon::DuctSupply, A::DuctSys(DuctSys::Supply), t("공급 공기 시스템", "Supply air system")),
                            self.btn(t("환기 공기", "Return Air"), Icon::DuctReturn, A::DuctSys(DuctSys::Return), t("환기 공기 시스템", "Return air system")),
                            self.btn(t("배기 공기", "Exhaust Air"), Icon::DuctExhaust, A::DuctSys(DuctSys::Exhaust), t("배기 공기 시스템", "Exhaust air system")),
                        ]),
                        Big(self.btn(t("공기\n터미널", "Air\nTerminal"), Icon::Terminal, A::Tool(Tool::Terminal), t("디퓨저/그릴 배치 (AT)", "Place diffuser or grille (AT)"))),
                    ],
                },
                RPanel { title: t("기계", "Mechanical"), items: vec![Big(self.btn(t("기계\n장비", "Mechanical\nEquipment"), Icon::Equip, A::Tool(Tool::Equip), t("공조기, 팬코일, 송풍기... (ME)", "AHU, FCU, fans... (ME)")))] },
                RPanel {
                    title: t("배관", "Plumbing & Piping"),
                    items: vec![
                        Big(self.btn(t("배관", "Pipe"), Icon::Pipe, A::Tool(Tool::Pipe), t("배관 그리기 (PI)", "Draw pipe (PI)"))),
                        Stack(vec![
                            self.btn(PipeSys::HwSupply.name(), Icon::Pipe, A::PipeSys(PipeSys::HwSupply), ""),
                            self.btn(PipeSys::HwReturn.name(), Icon::Pipe, A::PipeSys(PipeSys::HwReturn), ""),
                            self.btn(PipeSys::ColdWater.name(), Icon::Pipe, A::PipeSys(PipeSys::ColdWater), ""),
                        ]),
                        Stack(vec![
                            self.btn(PipeSys::HotWater.name(), Icon::Pipe, A::PipeSys(PipeSys::HotWater), ""),
                            self.btn(PipeSys::Sanitary.name(), Icon::Pipe, A::PipeSys(PipeSys::Sanitary), ""),
                            self.btn(PipeSys::Fire.name(), Icon::Pipe, A::PipeSys(PipeSys::Fire), ""),
                        ]),
                        Big(self.btn(t("스프링클러", "Sprinkler"), Icon::Sprinkler, A::Tool(Tool::Sprinkler), t("스프링클러 헤드 배치 (SK)", "Place sprinkler (SK)"))),
                    ],
                },
                RPanel {
                    title: t("전기", "Electrical"),
                    items: vec![
                        Big(self.btn(t("케이블\n트레이", "Cable\nTray"), Icon::Tray, A::Tool(Tool::Tray), t("케이블 트레이 (CT)", "Cable tray (CT)"))),
                        Big(self.btn(t("조명\n기구", "Lighting\nFixture"), Icon::Light, A::Tool(Tool::Light), t("조명기구 배치 (LF)", "Place light (LF)"))),
                        Big(self.btn(t("전기\n장비", "Electrical\nEquipment"), Icon::Panel, A::Tool(Tool::Panel), t("분전반 배치 (EE)", "Place panelboard (EE)"))),
                    ],
                },
                RPanel { title: t("모델", "Model"), items: vec![Big(self.btn(t("구성요소", "Component"), Icon::Equip, A::Tool(Tool::Equip), t("구성요소 배치", "Place a component")))] },
                RPanel {
                    title: t("작업 기준면", "Work Plane"),
                    items: vec![Big(self.btn(t("그리드", "Grid"), Icon::Grid, A::Tool(Tool::Grid), t("그리드 (GR)", "Grid (GR)"))), measure()],
                },
            ],
            Tab::Arch | Tab::Struct => {
                let mut v = vec![
                    select,
                    RPanel {
                        title: t("빌드", "Build"),
                        items: vec![
                            Big(self.btn(t("벽", "Wall"), Icon::Wall, A::Tool(Tool::Wall), t("벽 그리기 (WA)", "Draw wall (WA)"))),
                            Stack(vec![
                                self.btn(t("외벽 300", "Exterior 300"), Icon::Wall, A::WallType(WallType::Ext300), WallType::Ext300.name()),
                                self.btn(t("내벽 200", "Interior 200"), Icon::Wall, A::WallType(WallType::Int200), WallType::Int200.name()),
                                self.btn(t("칸막이 100", "Partition 100"), Icon::Wall, A::WallType(WallType::Part100), WallType::Part100.name()),
                            ]),
                            Big(self.btn(t("문", "Door"), Icon::Door, A::Tool(Tool::Door), t("문 배치 (DR)", "Place door (DR)"))),
                            Big(self.btn(t("창", "Window"), Icon::Window, A::Tool(Tool::Window), t("창 배치 (WN)", "Place window (WN)"))),
                            Big(self.btn(t("기둥", "Column"), Icon::Column, A::Tool(Tool::Column), t("기둥 배치 (CL)", "Place column (CL)"))),
                        ],
                    },
                    RPanel {
                        title: t("룸 & 면적", "Room & Area"),
                        items: vec![
                            Big(self.btn(t("룸", "Room"), Icon::Room, A::Tool(Tool::Room), t("벽으로 둘러싸인 곳에 룸 배치 (RM)", "Place room inside walls (RM)"))),
                            Big(self.btn(t("룸 집계", "Room\nSchedule"), Icon::Schedule, A::Cmd(Cmd::Schedule(Sched::Rooms)), t("룸 면적 집계표", "Room area schedule"))),
                        ],
                    },
                    RPanel {
                        title: t("기준", "Datum"),
                        items: vec![
                            Big(self.btn(t("그리드", "Grid"), Icon::Grid, A::Tool(Tool::Grid), t("그리드 (GR)", "Grid (GR)"))),
                            Big(self.btn(t("레벨", "Level"), Icon::Level, A::Cmd(Cmd::Levels), t("레벨 관리", "Manage levels"))),
                        ],
                    },
                    RPanel { title: t("작업 기준면", "Work Plane"), items: vec![measure()] },
                ];
                if self.tab == Tab::Struct {
                    v.remove(2);
                }
                v
            }
            Tab::Insert => vec![
                select,
                RPanel {
                    title: t("불러오기", "Load"),
                    items: vec![
                        Big(self.btn(t("열기", "Open"), Icon::Open, A::Cmd(Cmd::Open), t("프로젝트 열기 (Ctrl+O)", "Open project (Ctrl+O)"))),
                        Big(self.btn(t("예제\n프로젝트", "Sample\nProject"), Icon::Sample, A::Cmd(Cmd::LoadSample), t("예제 학교 건물 불러오기", "Load the sample school"))),
                        Big(self.btn(t("예제\n자료실", "Example\nLibrary"), Icon::Examples, A::Cmd(Cmd::Examples), t("실제 도면과 직접 만든 도면으로 기능을 바로 시험해 봅니다", "Try the features on real and made-up drawings"))),
                    ],
                },
                RPanel {
                    title: t("링크", "Link"),
                    items: vec![
                        Big(self.btn(
                            t("CAD\n링크", "Link\nCAD"),
                            Icon::LinkCad,
                            A::Cmd(Cmd::LinkCad),
                            t("DWG/DXF 도면을 평면 아래에 깔고 그 위에 덕트를 그립니다", "Put a DWG/DXF drawing under the plan and draw ducts on it"),
                        )),
                        Big(self.btn(t("링크\n관리", "Manage\nLinks"), Icon::ManageLinks, A::Cmd(Cmd::ManageCad), t("링크된 CAD 도면의 위치·단위·레이어", "Position, units and layers of linked drawings"))),
                        Big(self.btn(t("축척\n맞추기", "Set\nScale"), Icon::CadScale, A::Cmd(Cmd::CadScale), t("도면에서 두 점을 찍고 실제 길이를 입력해 크기를 맞춥니다", "Pick two points in the drawing and type their real distance"))),
                    ],
                },
                RPanel {
                    title: t("도면에서 읽기", "From the Drawing"),
                    items: vec![
                        Big(self.btn(
                            t("모델로\n만들기", "Build\nModel"),
                            Icon::CadModel,
                            A::Cmd(Cmd::CadModel),
                            t("링크한 도면의 벽·문·창·룸·덕트·배관·기구를 찾아 모델로 만듭니다", "Finds walls, doors, windows, rooms, ducts, pipes and fixtures in the linked drawing and builds them"),
                        )),
                        Big(self.btn(
                            t("물량\n세기", "Count\nItems"),
                            Icon::CadCount,
                            A::Cmd(Cmd::CadCount),
                            t("링크한 도면의 심볼 개수, 선 길이, 면적을 세어 물량표에 넣습니다", "Counts symbols, line lengths and areas in the linked drawing for the BOM"),
                        )),
                    ],
                },
                RPanel {
                    title: "Navisworks",
                    items: vec![
                        Big(self.btn(
                            t("NWD\n가져오기", "Import\nNWD"),
                            Icon::LinkNwd,
                            A::Cmd(Cmd::LinkNwd),
                            t("Navisworks 모델(NWD, NWC)을 3D 뷰와 평면에 불러옵니다", "Brings a Navisworks model (NWD, NWC) into the 3D view and the plans"),
                        )),
                        Stack(vec![
                            self.btn(t("모델 트리", "Model tree"), Icon::NwdModel, A::Cmd(Cmd::NwdModel(0)), t("모델의 구성, 부재 찾기, 숨기기", "What is in the model: find, select and hide elements")),
                            self.btn(t("NWD 물량", "Quantities"), Icon::Schedule, A::Cmd(Cmd::NwdModel(1)), t("부재별 개수·길이·면적·체적을 물량표(BOM)에 넣습니다", "Counts, lengths, areas and volumes of its elements for the BOM")),
                            self.btn(t("요소로 만들기", "Build elements"), Icon::CadModel, A::Cmd(Cmd::NwdModel(2)), t("NWD의 덕트·배관·벽 등을 고칠 수 있는 요소로 바꿉니다", "Turns its ducts, pipes, walls... into editable elements")),
                        ]),
                    ],
                },
                RPanel {
                    title: t("내보내기", "Export"),
                    items: vec![
                        Big(self.btn(t("평면\nDXF", "Plan\nDXF"), Icon::ExportDxf, A::Cmd(Cmd::ExportDxf), t("지금 보는 층의 평면을 CAD 도면(DXF)으로 내보내기", "Export the plan of this level as a CAD drawing (DXF)"))),
                        Big(self.btn(t("PDF\n도면", "PDF\nDrawings"), Icon::ExportDxf, A::Cmd(Cmd::ExportPdf), t("다중 페이지 벡터 PDF 실시설계 도면·계통도·일람표 내보내기", "Export multi-page vector PDF shop drawings, riser diagram and schedules"))),
                        Big(self.btn(t("BOM\nCSV", "BOM\nCSV"), Icon::Export, A::Cmd(Cmd::ExportBom), t("물량표를 CSV로 내보내기", "Export the BOM as CSV"))),
                        Big(self.btn(t("스풀/내진\nCSV", "Spool\nCSV"), Icon::Export, A::Cmd(Cmd::ExportSpoolCsv), t("제작 스풀·피팅·소방 FD·내진 버팀대 일람표 CSV 내보내기", "Export fabrication spool, fitting, FD and seismic brace schedule CSV"))),
                    ],
                },
            ],
            Tab::Annotate => vec![
                select,
                RPanel {
                    title: t("치수", "Dimension"),
                    items: vec![
                        Big(self.btn(t("평행", "Aligned"), Icon::Dim, A::Tool(Tool::Dim), t("평행 치수 (DI)", "Aligned dimension (DI)"))),
                        Big(self.btn(t("측정", "Measure"), Icon::Measure, A::Tool(Tool::Measure), t("측정", "Measure"))),
                    ],
                },
                RPanel { title: t("문자", "Text"), items: vec![Big(self.btn(t("텍스트", "Text"), Icon::Text, A::Tool(Tool::Text), t("텍스트 (TX)", "Text (TX)")))] },
                RPanel { title: t("태그", "Tag"), items: vec![Big(self.btn(t("태그\n표시", "Show\nTags"), Icon::TagOn, A::Cmd(Cmd::ToggleTags), t("덕트 크기/풍량 태그 표시", "Show duct size and airflow tags")))] },
            ],
            Tab::Analyze => vec![
                select,
                RPanel {
                    title: t("시스템 검사", "Check Systems"),
                    items: vec![
                        Big(self.btn(t("연결\n검사", "Check\nConnections"), Icon::Check, A::Cmd(Cmd::Check), t("연결되지 않은 덕트/배관 끝 찾기", "Find open duct and pipe ends"))),
                        Big(self.btn(
                            t("풍량·\n풍속", "Duct\nAirflow"),
                            Icon::Airflow,
                            A::Cmd(Cmd::Airflow),
                            t("디퓨저 풍량을 더해 덕트마다 풍량·풍속·마찰 손실을 구하고, 넘치는 곳에 맞는 크기를 추천합니다", "Adds up the diffusers' airflow into each duct, works out velocity and friction, and suggests sizes where they are too high"),
                        )),
                    ],
                },
                RPanel {
                    title: t("조정", "Coordinate"),
                    items: vec![Big(self.btn(
                        t("간섭\n검토", "Interference\nCheck"),
                        Icon::Clash,
                        A::Cmd(Cmd::Clash),
                        t("덕트·배관·트레이가 서로, 또는 기둥·장비·링크 모델과 부딪히는 곳을 찾습니다", "Finds where ducts, pipes and trays run into each other, columns, equipment or a linked model"),
                    ))],
                },
                RPanel {
                    title: t("물량 산출", "Quantities"),
                    items: vec![
                        Big(self.btn(t("물량표\n(BOM)", "Bill of\nMaterials"), Icon::Schedule, A::Cmd(Cmd::Schedule(Sched::Bom)), t("전체 물량표", "Bill of materials"))),
                        Big(self.btn(
                            t("BOM\n초안", "BOM\nDraft"),
                            Icon::BomDraft,
                            A::Cmd(Cmd::BomDraft),
                            t("지금까지 그린 모델로 물량표 초안을 바로 작성 (모델 산출 물량 + 행거·보온·댐퍼·밸브 등, AI 사용 안 함)", "Builds a BOM draft from the model so far (model-derived quantities plus hangers, insulation, dampers, valves...; no AI)"),
                        )),
                        Big(self.btn(t("덕트\n집계", "Duct\nSchedule"), Icon::Schedule, A::Cmd(Cmd::Schedule(Sched::Ducts)), "")),
                        Big(self.btn(t("배관\n집계", "Pipe\nSchedule"), Icon::Schedule, A::Cmd(Cmd::Schedule(Sched::Pipes)), "")),
                        Big(self.btn(t("피팅\n집계", "Fitting\nSchedule"), Icon::Schedule, A::Cmd(Cmd::Schedule(Sched::Fittings)), "")),
                        Big(self.btn(t("도면\n물량", "Drawing\nItems"), Icon::CadCount, A::Cmd(Cmd::CadCount), t("링크한 도면의 심볼 개수, 선 길이, 면적을 세어 물량표에 넣습니다", "Counts symbols, line lengths and areas in the linked drawing for the BOM"))),
                        Big(self.btn(t("NWD\n물량", "NWD\nItems"), Icon::NwdModel, A::Cmd(Cmd::NwdModel(1)), t("가져온 NWD 모델의 부재별 물량을 물량표에 넣습니다", "Lists the elements of the imported NWD model in the BOM"))),
                    ],
                },
                RPanel {
                    title: t("검증", "Verification"),
                    items: vec![Big(self.btn(
                        t("실증\n검증", "Check\nResults"),
                        Icon::Verify,
                        A::Cmd(Cmd::Verify),
                        t("예제 도면을 프로그램이 직접 재어 손계산 값과 비교합니다", "Measures the example drawings and compares them with hand calculations"),
                    ))],
                },
            ],
            Tab::Collab => vec![
                select,
                RPanel {
                    title: t("조정", "Coordinate"),
                    items: vec![
                        Big(self.btn(t("간섭\n검토", "Interference\nCheck"), Icon::Clash, A::Cmd(Cmd::Clash), t("요소끼리, 또는 링크 모델과 부딪히는 곳 찾기", "Find where elements run into each other or into a linked model"))),
                        Big(self.btn(t("NWD\n가져오기", "Import\nNWD"), Icon::LinkNwd, A::Cmd(Cmd::LinkNwd), t("다른 분야의 Navisworks 모델을 링크합니다", "Link a Navisworks model of another discipline"))),
                    ],
                },
            ],
            Tab::Massing => vec![select],
            Tab::View => vec![
                select,
                RPanel {
                    title: t("그래픽", "Graphics"),
                    items: vec![
                        Big(self.btn(t("가시성/\n그래픽", "Visibility/\nGraphics"), Icon::Visibility, A::Cmd(Cmd::Visibility), t("범주별 표시/하프톤 (VV)", "Category visibility and halftone (VV)"))),
                        Big(self.btn(t("비주얼\n스타일", "Visual\nStyle"), Icon::Style, A::Cmd(Cmd::Style3d), t("3D 비주얼 스타일 전환", "Cycle the 3D visual style"))),
                        Big(self.btn(t("상세\n수준", "Detail\nLevel"), Icon::Detail, A::Cmd(Cmd::Detail), t("평면 상세 수준 전환", "Cycle plan detail level"))),
                    ],
                },
                RPanel {
                    title: t("작성", "Create"),
                    items: vec![
                        Big(self.btn(t("3D 뷰", "3D View"), Icon::View3d, A::Cmd(Cmd::Home3d), t("기본 3D 뷰", "Default 3D view"))),
                        Big(self.btn(t("집계표", "Schedules"), Icon::Schedule, A::Cmd(Cmd::Schedule(Sched::Bom)), t("집계표/수량", "Schedules/Quantities"))),
                    ],
                },
                RPanel {
                    title: t("창", "Windows"),
                    items: vec![
                        Big(self.btn(t("창\n정렬", "Tile\nViews"), Icon::Tile, A::Cmd(Cmd::Tile), t("3D와 평면 나란히 보기", "Tile 3D and plan"))),
                        Stack(vec![
                            self.btn(t("3D 최대화", "Maximize 3D"), Icon::View3d, A::Cmd(Cmd::Max3d), ""),
                            self.btn(t("평면 최대화", "Maximize Plan"), Icon::Plan, A::Cmd(Cmd::MaxPlan), ""),
                            self.btn(t("줌 맞춤", "Zoom to Fit"), Icon::ZoomFit, A::Cmd(Cmd::ZoomFit), "ZF"),
                        ]),
                    ],
                },
                RPanel {
                    title: t("사용자 인터페이스", "User Interface"),
                    items: vec![Stack(vec![
                        self.btn(t("속성", "Properties"), Icon::Properties, A::Cmd(Cmd::ToggleProps), ""),
                        self.btn(t("프로젝트 탐색기", "Project Browser"), Icon::Browser, A::Cmd(Cmd::ToggleBrowser), ""),
                        self.btn(t("3D 모든 레벨", "3D All Levels"), Icon::Level, A::Cmd(Cmd::AllLevels3d), ""),
                    ])],
                },
            ],
            Tab::Manage => vec![
                select,
                RPanel {
                    title: t("설정", "Settings"),
                    items: vec![
                        Big(self.btn(
                            t("시작\n화면", "Start\nScreen"),
                            Icon::Home,
                            A::Cmd(Cmd::Start),
                            t("새 프로젝트 설정, 최근 파일, 언어와 화면 배치", "New project settings, recent files, language and layout"),
                        )),
                        Big(self.btn(t("레벨", "Levels"), Icon::Level, A::Cmd(Cmd::Levels), t("레벨 추가/편집", "Add and edit levels"))),
                        Big(self.btn(t("언어\n한/EN", "Language\nKO/EN"), Icon::Lang, A::Cmd(Cmd::Lang), t("한국어/영어 전환", "Switch Korean/English"))),
                        Big(self.btn(t("환경\n설정", "Options"), Icon::Settings, A::Cmd(Cmd::Options), t("언어, 시작 화면, BOM 초안 기본값, AI BOM 초안(선택 사항) 설정", "Language, start screen, BOM draft defaults, optional AI BOM draft"))),
                        Big(self.btn(t("도움말", "Help"), Icon::Help, A::Cmd(Cmd::Help), t("단축키와 사용법 (F1)", "Shortcuts and how-to (F1)"))),
                    ],
                },
            ],
            Tab::Addins => vec![
                select,
                RPanel {
                    title: "BOM",
                    items: vec![
                        Big(self.btn(t("물량표", "BOM"), Icon::Schedule, A::Cmd(Cmd::Schedule(Sched::Bom)), "")),
                        Big(self.btn(t("BOM\n초안", "BOM\nDraft"), Icon::BomDraft, A::Cmd(Cmd::BomDraft), t("지금까지 그린 모델로 물량표 초안 작성 (AI 사용 안 함)", "BOM draft from the model so far (no AI)"))),
                        Big(self.btn(t("AI\n자동화", "AI\nAuto"), Icon::Settings, A::Cmd(Cmd::AiAuto), t("Claude·Codex·Antigravity 멀티 CLI 역할 분담·교차 검증", "Multi-CLI role-based cross-check (Claude, Codex, Antigravity)"))),
                        Big(self.btn(t("BIM\n스튜디오", "BIM\nStudio"), Icon::Settings, A::Cmd(Cmd::AutoBim), t("자동 BIM 설계와 품질 게이트 검증 스튜디오", "Automatic BIM design and quality gate verification studio"))),
                        Big(self.btn(t("AI\n코파일럿", "AI\nCopilot"), Icon::BomDraft, A::Cmd(Cmd::AiCopilot), t("자연어→PlanScript 작도 및 고스트 프리뷰", "Natural language to PlanScript drafting with ghost preview"))),
                        Big(self.btn(t("CSV\n내보내기", "Export\nCSV"), Icon::Export, A::Cmd(Cmd::ExportBom), "")),
                    ],
                },
            ],
            Tab::Parts => {
                use crate::parts::Fmt;
                let mut v = vec![
                    select,
                    RPanel {
                        title: t("부품", "Part"),
                        items: vec![
                            Big(self.btn(t("새\n부품", "New\nPart"), Icon::PartNew, A::Cmd(Cmd::PartNew), t("새 매개변수 부품을 만듭니다", "Create a new parametric part"))),
                            Big(self.btn(t("부품\n편집", "Edit\nPart"), Icon::Part, A::Cmd(Cmd::PartEdit), t("피처 트리와 매개변수로 부품을 편집합니다", "Edit a part with its feature tree and parameters"))),
                            Big(self.btn(
                                t("부품\n배치", "Place\nPart"),
                                Icon::PartPlace,
                                A::Cmd(Cmd::PartPlace),
                                t("부품을 평면에 장비로 배치합니다 (집계표·물량표·금액에 포함)", "Place the part in the plan as equipment (counted in schedules, the BOM and amounts)"),
                            )),
                        ],
                    },
                ];
                let mut items = vec![];
                let mut cur = vec![];
                for (id, n) in crate::parts::library().into_iter().take(6) {
                    cur.push(self.btn(&n, Icon::Part, A::Equip(EquipType::Custom(id)), t("누른 뒤 평면을 클릭해 배치합니다", "Press, then click in the plan to place it")));
                    if cur.len() == 3 {
                        items.push(Stack(std::mem::take(&mut cur)));
                    }
                }
                if !cur.is_empty() {
                    items.push(Stack(cur));
                }
                if !items.is_empty() {
                    v.push(RPanel { title: t("부품 라이브러리", "Part Library"), items });
                }
                v.push(RPanel {
                    title: t("3D 내보내기", "3D Export"),
                    items: vec![
                        Stack(vec![
                            self.btn(t("STL (3D 프린팅)", "STL (3D printing)"), Icon::Export3d, A::Cmd(Cmd::PartExport(Fmt::Stl)), t("부품을 STL로 내보내기", "Export the part as STL")),
                            self.btn("OBJ", Icon::Export3d, A::Cmd(Cmd::PartExport(Fmt::Obj)), t("부품을 OBJ로 내보내기", "Export the part as OBJ")),
                            self.btn("glTF (.glb)", Icon::Export3d, A::Cmd(Cmd::PartExport(Fmt::Glb)), t("부품을 glTF 바이너리로 내보내기", "Export the part as binary glTF")),
                            self.btn("STEP (.step)", Icon::Export3d, A::Cmd(Cmd::PartExport(Fmt::Step)), t("부품을 ISO 10303-21 STEP 3D CAD 파일로 내보내기", "Export the part as ISO 10303-21 STEP 3D CAD")),
                        ]),
                        Big(self.btn(t("건물\n3D glTF", "Building\n3D glTF"), Icon::Export3d, A::Cmd(Cmd::Export3d), t("3D 뷰에 보이는 건물 모델을 glTF(.glb)로 내보내기", "Export the building shown in the 3D view as glTF (.glb)"))),
                        Big(self.btn(t("건물\nSTEP", "Building\nSTEP"), Icon::Export3d, A::Cmd(Cmd::ExportStep), t("프로젝트 3D 건축·설비 모델을 ISO 10303-21 STEP(.step)으로 내보내기", "Export the 3D architectural and MEP model as ISO 10303-21 STEP (.step)"))),
                    ],
                });
                v.push(RPanel {
                    title: t("부품 파일", "Part Files"),
                    items: vec![
                        Big(self.btn(t("불러\n오기", "Load"), Icon::Open, A::Cmd(Cmd::PartImport), t("부품 라이브러리 파일(.json) 불러오기", "Load a part library file (.json)"))),
                        Big(self.btn(t("라이브러리\n저장", "Save\nLibrary"), Icon::Save, A::Cmd(Cmd::PartSave), t("모든 부품을 파일(.json)로 저장", "Save all parts to a file (.json)"))),
                    ],
                });
                v
            }
            Tab::Modify | Tab::Context => {
                let mut v = vec![select, RPanel { title: t("수정", "Modify"), items: modify_items() }];
                if self.tab == Tab::Context {
                    match self.sel_cat() {
                        Some(Cat::Duct) | Some(Cat::Terminal) => v.push(RPanel {
                            title: t("시스템", "System"),
                            items: vec![Stack(vec![
                                self.btn(DuctSys::Supply.name(), Icon::DuctSupply, A::DuctSys(DuctSys::Supply), ""),
                                self.btn(DuctSys::Return.name(), Icon::DuctReturn, A::DuctSys(DuctSys::Return), ""),
                                self.btn(DuctSys::Exhaust.name(), Icon::DuctExhaust, A::DuctSys(DuctSys::Exhaust), ""),
                            ])],
                        }),
                        Some(Cat::Pipe) => v.push(RPanel {
                            title: t("시스템", "System"),
                            items: vec![
                                Stack(PipeSys::ALL[..3].iter().map(|s| self.btn(s.name(), Icon::Pipe, A::PipeSys(*s), "")).collect()),
                                Stack(PipeSys::ALL[3..].iter().map(|s| self.btn(s.name(), Icon::Pipe, A::PipeSys(*s), "")).collect()),
                            ],
                        }),
                        Some(Cat::Wall) => v.push(RPanel {
                            title: t("벽 유형", "Wall Type"),
                            items: vec![Stack(WallType::ALL[..3].iter().map(|w| self.btn(w.name(), Icon::Wall, A::WallType(*w), "")).collect())],
                        }),
                        _ => {}
                    }
                }
                v.push(RPanel {
                    title: t("뷰", "View"),
                    items: vec![Stack(vec![
                        self.btn(t("뷰에서 숨기기", "Hide in View"), Icon::Hide, A::Cmd(Cmd::HideSel), "HH"),
                        self.btn(t("숨긴 요소 표시", "Reveal Hidden"), Icon::Visibility, A::Cmd(Cmd::Unhide), "HR"),
                        self.btn(t("줌 맞춤", "Zoom to Fit"), Icon::ZoomFit, A::Cmd(Cmd::ZoomFit), "ZF"),
                    ])],
                });
                v.push(RPanel { title: t("측정", "Measure"), items: vec![measure()] });
                v.push(RPanel {
                    title: t("클립보드", "Clipboard"),
                    items: vec![
                        Big(self.btn(t("실행\n취소", "Undo"), Icon::Undo, A::Cmd(Cmd::Undo), "Ctrl+Z")),
                        Big(self.btn(t("다시\n실행", "Redo"), Icon::Redo, A::Cmd(Cmd::Redo), "Ctrl+Y")),
                    ],
                });
                v
            }
        }
    }

    // ------------------------------------------------------------------
    // title strip
    // ------------------------------------------------------------------

    pub fn title_bar(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(rect.left_top(), theme::TITLE_BG2);
        mesh.colored_vertex(rect.right_top(), theme::TITLE_BG2);
        mesh.colored_vertex(rect.right_bottom(), theme::TITLE_BG);
        mesh.colored_vertex(rect.left_bottom(), theme::TITLE_BG);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(egui::Shape::mesh(mesh));
        // logo
        let lr = Rect::from_min_size(pos2(rect.left() + 6.0, rect.top() + 4.0), vec2(22.0, 22.0));
        painter.rect_filled(lr, 3.0, Color32::from_rgb(0x1E, 0x6E, 0xD0));
        painter.rect_stroke(lr.shrink(4.0), 0.0, Stroke::new(1.4, Color32::WHITE), egui::StrokeKind::Middle);
        painter.line_segment([pos2(lr.center().x, lr.top() + 4.0), pos2(lr.center().x, lr.bottom() - 4.0)], Stroke::new(1.2, Color32::WHITE));
        painter.line_segment([pos2(lr.left() + 4.0, lr.center().y), pos2(lr.center().x, lr.center().y)], Stroke::new(1.2, Color32::WHITE));
        // quick access
        let qa: [(Icon, Action, &str); 9] = [
            (Icon::Open, Action::Cmd(Cmd::Open), t("열기 (Ctrl+O)", "Open (Ctrl+O)")),
            (Icon::Save, Action::Cmd(Cmd::Save), t("저장 (Ctrl+S)", "Save (Ctrl+S)")),
            (Icon::Undo, Action::Cmd(Cmd::Undo), t("실행 취소 (Ctrl+Z)", "Undo (Ctrl+Z)")),
            (Icon::Redo, Action::Cmd(Cmd::Redo), t("다시 실행 (Ctrl+Y)", "Redo (Ctrl+Y)")),
            (Icon::Measure, Action::Tool(Tool::Measure), t("측정", "Measure")),
            (Icon::Dim, Action::Tool(Tool::Dim), t("평행 치수", "Aligned dimension")),
            (Icon::Text, Action::Tool(Tool::Text), t("텍스트", "Text")),
            (Icon::View3d, Action::Cmd(Cmd::Home3d), t("기본 3D 뷰", "Default 3D view")),
            (Icon::Tile, Action::Cmd(Cmd::Tile), t("창 정렬", "Tile windows")),
        ];
        let mut x = lr.right() + 10.0;
        for (i, (icon, action, tip)) in qa.iter().enumerate() {
            let r = Rect::from_min_size(pos2(x, rect.top() + 5.0), vec2(20.0, 20.0));
            x += if i == 1 || i == 3 || i == 6 { 30.0 } else { 23.0 };
            let resp = ui.interact(r, egui::Id::new(("qa", i)), Sense::click());
            if resp.hovered() {
                painter.rect_filled(r, 2.0, Color32::from_rgb(0x55, 0x58, 0x5E));
            }
            let enabled = match action {
                Action::Cmd(Cmd::Undo) => !self.undo_stack.is_empty(),
                Action::Cmd(Cmd::Redo) => !self.redo_stack.is_empty(),
                _ => true,
            };
            icons::draw(&painter, r.shrink(2.0), *icon, enabled);
            if resp.on_hover_text(*tip).clicked() && enabled {
                self.pending.push(*action);
            }
            if i == 1 || i == 3 || i == 6 {
                painter.line_segment([pos2(x - 5.0, rect.top() + 7.0), pos2(x - 5.0, rect.bottom() - 7.0)], Stroke::new(1.0, Color32::from_rgb(0x5A, 0x5A, 0x5A)));
            }
        }
        // title
        let file = self.file.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| format!("{}.pbom", self.proj.name));
        let title = format!("PlanBOM 2026 -  {}{} - [{}: {}]", file, if self.dirty { " *" } else { "" }, t("평면", "Floor Plan"), self.view().name);
        painter.text(pos2(rect.center().x - 40.0, rect.center().y), Align2::CENTER_CENTER, title, theme::font(12.5), theme::TITLE_TEXT);
        // search box
        let sw = 230.0;
        let sr = Rect::from_min_size(pos2(rect.right() - sw - 92.0, rect.top() + 5.0), vec2(sw, 20.0));
        painter.rect_filled(sr, 2.0, Color32::from_rgb(0xF8, 0xF8, 0xF8));
        let resp = ui.put(
            sr.shrink2(vec2(4.0, 1.0)),
            egui::TextEdit::singleline(&mut self.search)
                .hint_text(t("키워드 또는 명령 입력", "Type a keyword or command"))
                .frame(false)
                .text_color(Color32::from_rgb(0x20, 0x20, 0x20)),
        );
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let q = std::mem::take(&mut self.search);
            self.search_command(&q);
        }
        // help + language
        let hr = Rect::from_min_size(pos2(sr.right() + 8.0, rect.top() + 5.0), vec2(20.0, 20.0));
        let hresp = ui.interact(hr, egui::Id::new("help_btn"), Sense::click());
        icons::draw(&painter, hr.shrink(1.0), Icon::Help, true);
        if hresp.on_hover_text(t("도움말 (F1)", "Help (F1)")).clicked() {
            self.help_open = true;
        }
        let lr2 = Rect::from_min_size(pos2(hr.right() + 8.0, rect.top() + 5.0), vec2(48.0, 20.0));
        let lresp = ui.interact(lr2, egui::Id::new("lang_btn"), Sense::click());
        painter.rect(lr2, 3.0, if lresp.hovered() { Color32::from_rgb(0x55, 0x58, 0x5E) } else { Color32::from_rgb(0x3C, 0x3F, 0x44) }, Stroke::new(1.0, Color32::from_rgb(0x66, 0x6A, 0x70)), egui::StrokeKind::Inside);
        painter.text(lr2.center(), Align2::CENTER_CENTER, if is_english() { "EN" } else { "한/EN" }, theme::font(11.5), Color32::WHITE);
        if lresp.on_hover_text(t("언어 전환 (한국어/English)", "Switch language (Korean/English)")).clicked() {
            self.toggle_language();
        }
    }

    fn search_command(&mut self, q: &str) {
        let q = q.trim().to_lowercase();
        if q.is_empty() {
            return;
        }
        let tools = [
            Tool::Wall,
            Tool::Door,
            Tool::Window,
            Tool::Column,
            Tool::Room,
            Tool::Grid,
            Tool::Duct,
            Tool::Pipe,
            Tool::Tray,
            Tool::Terminal,
            Tool::Equip,
            Tool::Sprinkler,
            Tool::Light,
            Tool::Panel,
            Tool::Dim,
            Tool::Text,
            Tool::Measure,
        ];
        for tl in tools {
            if tl.name().to_lowercase().contains(&q) {
                self.run(Action::Tool(tl));
                return;
            }
        }
        for s in Sched::ALL {
            if s.title().to_lowercase().contains(&q) {
                self.schedule = Some(s);
                return;
            }
        }
        // search element marks / names
        let ids: Vec<u64> = self
            .proj
            .elements
            .iter()
            .filter(|e| {
                let name = match &e.kind {
                    Kind::Equip { name, .. } | Kind::Panel { name, .. } | Kind::Room { name, .. } => name.to_lowercase(),
                    Kind::Grid { label, .. } => label.to_lowercase(),
                    _ => String::new(),
                };
                (!name.is_empty() && name.contains(&q)) || (!e.mark.is_empty() && e.mark.to_lowercase().contains(&q))
            })
            .map(|e| e.id)
            .collect();
        if ids.is_empty() {
            self.status = format!("'{}' {}", q, t("에 해당하는 명령이나 요소가 없습니다.", "matches no command or element."));
        } else {
            self.sel = ids.into_iter().collect();
            self.status = format!("{} {}", self.sel.len(), t("개 요소를 찾아 선택했습니다.", "elements found and selected."));
        }
    }

    // ------------------------------------------------------------------
    // tabs
    // ------------------------------------------------------------------

    pub fn tab_row(&mut self, ui: &mut egui::Ui) {
        // contextual tab follows the selection
        if !self.sel.is_empty() && self.tool == Tool::Select {
            if self.tab != Tab::Context {
                self.tab_before_ctx = self.tab;
                self.tab = Tab::Context;
            }
        } else if self.tab == Tab::Context {
            self.tab = self.tab_before_ctx;
        }
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        let mut x = rect.left() + 4.0;
        // file button
        let fr = Rect::from_min_size(pos2(x, rect.top() + 2.0), vec2(58.0, rect.height() - 2.0));
        let fresp = ui.interact(fr, egui::Id::new("file_tab"), Sense::click());
        painter.rect_filled(fr, egui::CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, if fresp.hovered() { Color32::from_rgb(0x2A, 0x72, 0xCC) } else { theme::FILE_TAB });
        painter.text(fr.center(), Align2::CENTER_CENTER, t("파일", "File"), theme::bold_font(12.5), Color32::WHITE);
        let popup_id = egui::Id::new("file_menu");
        if fresp.clicked() {
            ui.memory_mut(|m| m.toggle_popup(popup_id));
        }
        egui::popup_below_widget(ui, popup_id, &fresp, egui::PopupCloseBehavior::CloseOnClick, |ui| {
            ui.set_min_width(220.0);
            let items: [(Icon, &str, Cmd); 23] = [
                (Icon::Home, t("시작 화면...", "Start Screen..."), Cmd::Start),
                (Icon::New, t("새로 만들기   Ctrl+N", "New   Ctrl+N"), Cmd::New),
                (Icon::Open, t("열기...   Ctrl+O", "Open...   Ctrl+O"), Cmd::Open),
                (Icon::Save, t("저장   Ctrl+S", "Save   Ctrl+S"), Cmd::Save),
                (Icon::Save, t("다른 이름으로 저장...", "Save As..."), Cmd::SaveAs),
                (Icon::LinkCad, t("CAD 도면 링크 (DWG/DXF)...", "Link CAD drawing (DWG/DXF)..."), Cmd::LinkCad),
                (Icon::CadModel, t("도면에서 모델 만들기...", "Build model from drawing..."), Cmd::CadModel),
                (Icon::LinkNwd, t("NWD 모델 가져오기...", "Import NWD model..."), Cmd::LinkNwd),
                (Icon::Part, t("부품 모델링...", "Part Modeling..."), Cmd::PartEdit),
                (Icon::Sample, t("예제 프로젝트 열기", "Open Sample Project"), Cmd::LoadSample),
                (Icon::Examples, t("예제 자료실...", "Example Library..."), Cmd::Examples),
                (Icon::Export, t("물량표(BOM) CSV 내보내기...", "Export BOM to CSV..."), Cmd::ExportBom),
                (Icon::ExportDxf, t("평면 DXF 내보내기...", "Export plan (DXF)..."), Cmd::ExportDxf),
                (Icon::BomDraft, t("BOM 초안 작성...", "BOM Draft..."), Cmd::BomDraft),
                (Icon::Export3d, t("3D 모델 내보내기 (glTF)...", "Export 3D model (glTF)..."), Cmd::Export3d),
                (Icon::Export3d, t("3D 모델 내보내기 (STEP)...", "Export 3D model (STEP)..."), Cmd::ExportStep),
                (Icon::BomDraft, t("한국형 일위대가/C3R...", "Korean Estimate/C3R..."), Cmd::KEstimate),
                (Icon::Export3d, t("OpenBIM (IFC4/BCF/COBie)...", "OpenBIM (IFC4/BCF/COBie)..."), Cmd::OpenBim),
                (Icon::Export, t("COBie 2.4 내보내기 (ZIP)...", "Export COBie 2.4 (ZIP)..."), Cmd::ExportCobie),
                (Icon::Clash, t("배관/전장/자동우회...", "Hydronics/Tray/Crossing..."), Cmd::MepEng),
                (Icon::Examples, t("도면인식/리비전 비교...", "Raster/Revision Diff..."), Cmd::RevDiff),
                (Icon::Settings, t("환경 설정...", "Options..."), Cmd::Options),
                (Icon::Help, t("도움말   F1", "Help   F1"), Cmd::Help),
            ];
            for (icon, label, cmd) in items {
                let (r, resp) = ui.allocate_exact_size(vec2(220.0, 26.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r, 2.0, theme::BTN_HOVER);
                }
                icons::draw(ui.painter(), Rect::from_min_size(r.min + vec2(4.0, 4.0), vec2(18.0, 18.0)), icon, true);
                ui.painter().text(r.min + vec2(30.0, 13.0), Align2::LEFT_CENTER, label, theme::font(12.5), theme::TEXT);
                if resp.clicked() {
                    self.pending.push(Action::Cmd(cmd));
                }
            }
        });
        x = fr.right() + 6.0;
        let tabs: [(Tab, &str); 13] = [
            (Tab::Arch, t("건축", "Architecture")),
            (Tab::Struct, t("구조", "Structure")),
            (Tab::Systems, t("시스템", "Systems")),
            (Tab::Insert, t("삽입", "Insert")),
            (Tab::Annotate, t("주석", "Annotate")),
            (Tab::Analyze, t("해석", "Analyze")),
            (Tab::Massing, t("매스 & 대지", "Massing & Site")),
            (Tab::Collab, t("공동 작업", "Collaborate")),
            (Tab::View, t("뷰", "View")),
            (Tab::Manage, t("관리", "Manage")),
            (Tab::Addins, t("애드인", "Add-Ins")),
            (Tab::Parts, t("부품 모델링", "Part Modeling")),
            (Tab::Modify, t("수정", "Modify")),
        ];
        let font = theme::font(12.5);
        let mut list: Vec<(Tab, String)> = tabs.iter().map(|(a, b)| (*a, b.to_string())).collect();
        if self.tab == Tab::Context || (!self.sel.is_empty() && self.tool == Tool::Select) {
            let name = match self.sel_cat() {
                Some(c) => c.name().to_string(),
                None => t("다중 선택", "Multi-Select").to_string(),
            };
            list.push((Tab::Context, format!("{} | {}", t("수정", "Modify"), name)));
        } else if self.tool != Tool::Select {
            list.push((Tab::Context, format!("{} | {} {}", t("수정", "Modify"), self.tool.name(), t("배치", "Place"))));
        }
        for (tab, label) in list {
            let gal = painter.layout_no_wrap(label.clone(), font.clone(), Color32::WHITE);
            let w = gal.size().x + 18.0;
            let r = Rect::from_min_size(pos2(x, rect.top() + 3.0), vec2(w, rect.height() - 3.0));
            x += w + 2.0;
            let resp = ui.interact(r, egui::Id::new(("tab", label.clone())), Sense::click());
            let is_ctx = tab == Tab::Context;
            let active = self.tab == tab || (is_ctx && self.tool != Tool::Select && self.tab == Tab::Context);
            if active {
                painter.rect_filled(r, egui::CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, theme::RIBBON_BG);
                if is_ctx {
                    painter.rect_filled(Rect::from_min_size(r.min, vec2(r.width(), 3.0)), 0.0, theme::CONTEXT_TAB);
                }
                painter.text(r.center() + vec2(0.0, 1.0), Align2::CENTER_CENTER, &label, font.clone(), if is_ctx { Color32::from_rgb(0x1E, 0x6E, 0x2A) } else { theme::TEXT });
            } else {
                if is_ctx {
                    painter.rect_filled(r, egui::CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, Color32::from_rgb(0x3E, 0x6E, 0x44));
                } else if resp.hovered() {
                    painter.rect_filled(r, egui::CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, Color32::from_rgb(0x55, 0x57, 0x5C));
                }
                painter.text(r.center() + vec2(0.0, 1.0), Align2::CENTER_CENTER, &label, font.clone(), theme::TAB_TEXT);
            }
            if resp.clicked() {
                if is_ctx && self.sel.is_empty() && self.tool == Tool::Select {
                    // nothing
                } else {
                    self.tab = tab;
                    if !is_ctx {
                        self.tab_before_ctx = tab;
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // ribbon
    // ------------------------------------------------------------------

    pub fn ribbon(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, theme::RIBBON_BG);
        let label_h = 17.0;
        let body = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y - label_h));
        painter.rect_filled(Rect::from_min_max(pos2(rect.min.x, body.max.y), rect.max), 0.0, theme::RIBBON_LABEL_BG);
        painter.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, theme::RIBBON_SEP));
        let panels = self.panels();
        let mut x = rect.left() + 4.0;
        let mut clicked: Option<Action> = None;
        let font = theme::font(12.0);
        let small = theme::font(12.0);
        let mut idn = 0;
        for p in &panels {
            let x0 = x;
            for it in &p.items {
                match it {
                    RItem::Big(b) => {
                        let lines: Vec<&str> = b.label.split('\n').collect();
                        let tw = lines.iter().map(|l| painter.layout_no_wrap(l.to_string(), font.clone(), theme::TEXT).size().x).fold(0.0, f32::max);
                        let w = (tw + 12.0).max(48.0);
                        let r = Rect::from_min_size(pos2(x, body.top() + 3.0), vec2(w, body.height() - 6.0));
                        idn += 1;
                        let resp = ui.interact(r, egui::Id::new(("rb", idn, b.label.clone())), Sense::click());
                        if let Some(m) = ribbon_mark(b.action) {
                            self.marks.insert(m, r);
                        }
                        self.paint_btn_bg(&painter, r, &resp, b);
                        icons::draw(&painter, Rect::from_center_size(pos2(r.center().x, r.top() + 20.0), vec2(32.0, 32.0)), b.icon, b.enabled);
                        for (li, l) in lines.iter().enumerate() {
                            painter.text(pos2(r.center().x, r.top() + 44.0 + li as f32 * 14.0), Align2::CENTER_CENTER, *l, font.clone(), if b.enabled { theme::TEXT } else { theme::TEXT_DIM });
                        }
                        let tip = if b.tip.is_empty() { b.label.replace('\n', " ") } else { b.tip.clone() };
                        if resp.on_hover_text(tip).clicked() && b.enabled {
                            clicked = Some(b.action);
                        }
                        x += w + 2.0;
                    }
                    RItem::Stack(list) => {
                        let tw = list.iter().map(|b| painter.layout_no_wrap(b.label.clone(), small.clone(), theme::TEXT).size().x).fold(0.0, f32::max);
                        let w = tw + 30.0;
                        for (k, b) in list.iter().enumerate() {
                            let r = Rect::from_min_size(pos2(x, body.top() + 4.0 + k as f32 * 24.5), vec2(w, 23.0));
                            idn += 1;
                            let resp = ui.interact(r, egui::Id::new(("rs", idn, b.label.clone())), Sense::click());
                            if let Some(m) = ribbon_mark(b.action) {
                                self.marks.insert(m, r);
                            }
                            self.paint_btn_bg(&painter, r, &resp, b);
                            icons::draw(&painter, Rect::from_min_size(pos2(r.left() + 3.0, r.top() + 3.5), vec2(16.0, 16.0)), b.icon, b.enabled);
                            if let Action::PipeSys(s) = b.action {
                                painter.line_segment([pos2(r.left() + 3.0, r.bottom() - 3.0), pos2(r.left() + 19.0, r.bottom() - 3.0)], Stroke::new(2.0, s.color()));
                            }
                            painter.text(pos2(r.left() + 24.0, r.center().y), Align2::LEFT_CENTER, &b.label, small.clone(), if b.enabled { theme::TEXT } else { theme::TEXT_DIM });
                            let tip = if b.tip.is_empty() { b.label.clone() } else { b.tip.clone() };
                            if resp.on_hover_text(tip).clicked() && b.enabled {
                                clicked = Some(b.action);
                            }
                        }
                        x += w + 3.0;
                    }
                }
            }
            let x1 = x.max(x0 + 40.0);
            let lr = Rect::from_min_max(pos2(x0 - 2.0, body.bottom()), pos2(x1, rect.bottom()));
            let tr = painter.text(lr.center(), Align2::CENTER_CENTER, p.title, theme::font(11.5), theme::RIBBON_LABEL_TEXT);
            if p.title == t("선택", "Select") {
                theme::down_mark(&painter, pos2(tr.right() + 7.0, tr.center().y + 0.5), 3.2, theme::RIBBON_LABEL_TEXT);
            } else if p.title == t("기계", "Mechanical") {
                theme::corner_mark(&painter, pos2(tr.right() + 9.0, tr.center().y), 3.5, theme::RIBBON_LABEL_TEXT);
            }
            painter.line_segment([pos2(x1 + 1.0, rect.top() + 4.0), pos2(x1 + 1.0, rect.bottom() - 2.0)], Stroke::new(1.0, theme::RIBBON_SEP));
            x = x1 + 6.0;
        }
        if self.tab == Tab::Massing {
            painter.text(
                pos2(x + 20.0, body.center().y),
                Align2::LEFT_CENTER,
                t("이 탭의 도구(매스/대지)는 이번 버전에 포함되지 않았습니다.", "This tab's tools (massing/site) are not part of this version."),
                theme::font(12.5),
                theme::TEXT_DIM,
            );
        }
        if let Some(a) = clicked {
            self.run(a);
        }
    }

    fn paint_btn_bg(&self, painter: &egui::Painter, r: Rect, resp: &egui::Response, b: &RBtn) {
        if b.active {
            painter.rect(r, 2.0, theme::BTN_ACTIVE, Stroke::new(1.0, theme::BTN_ACTIVE_STROKE), egui::StrokeKind::Inside);
        } else if resp.hovered() && b.enabled {
            painter.rect(r, 2.0, theme::BTN_HOVER, Stroke::new(1.0, theme::BTN_HOVER_STROKE), egui::StrokeKind::Inside);
        }
    }

    // ------------------------------------------------------------------
    // options bar
    // ------------------------------------------------------------------

    pub fn options_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            let head = if self.tool == Tool::Select {
                if self.sel.is_empty() {
                    t("수정", "Modify").to_string()
                } else {
                    format!("{} | {} ({})", t("수정", "Modify"), self.sel_cat().map(|c| c.name()).unwrap_or(t("다중 선택", "Multi-Select")), self.sel.len())
                }
            } else {
                format!("{} | {} {}", t("수정", "Modify"), self.tool.name(), t("배치", "Place"))
            };
            ui.label(egui::RichText::new(head).strong());
            ui.separator();
            let dv = |ui: &mut egui::Ui, label: &str, v: &mut f32, lo: f32, hi: f32| {
                ui.label(label);
                ui.add(egui::DragValue::new(v).speed(5.0).range(lo..=hi).max_decimals(0));
            };
            let d = &mut self.defaults;
            match self.tool {
                Tool::Wall => {
                    egui::ComboBox::from_id_salt("opt_wt").selected_text(d.wall_type.name()).width(190.0).show_ui(ui, |ui| {
                        for w in WallType::ALL {
                            ui.selectable_value(&mut d.wall_type, w, w.name());
                        }
                    });
                    dv(ui, t("높이:", "Height:"), &mut d.wall_h, 300.0, 20000.0);
                    ui.label(egui::RichText::new(t("☑ 체인", "☑ Chain")).color(theme::TEXT_DIM));
                }
                Tool::Duct => {
                    egui::ComboBox::from_id_salt("opt_ds").selected_text(d.duct_sys.name()).width(110.0).show_ui(ui, |ui| {
                        for s in DuctSys::ALL {
                            ui.selectable_value(&mut d.duct_sys, s, s.name());
                        }
                    });
                    dv(ui, t("폭:", "Width:"), &mut d.duct_w, 50.0, 3000.0);
                    dv(ui, t("높이:", "Height:"), &mut d.duct_h, 50.0, 2000.0);
                    dv(ui, t("간격띄우기:", "Offset:"), &mut d.duct_z, 0.0, 10000.0);
                }
                Tool::Pipe => {
                    egui::ComboBox::from_id_salt("opt_ps").selected_text(d.pipe_sys.name()).width(120.0).show_ui(ui, |ui| {
                        for s in PipeSys::ALL {
                            ui.selectable_value(&mut d.pipe_sys, s, s.name());
                        }
                    });
                    ui.label(t("지름:", "Diameter:"));
                    egui::ComboBox::from_id_salt("opt_pd").selected_text(format!("{:.0} mm", d.pipe_dia)).width(80.0).show_ui(ui, |ui| {
                        for v in [15.0, 20.0, 25.0, 32.0, 40.0, 50.0, 65.0, 80.0, 100.0, 125.0, 150.0, 200.0] {
                            ui.selectable_value(&mut d.pipe_dia, v, format!("{:.0} mm", v));
                        }
                    });
                    dv(ui, t("간격띄우기:", "Offset:"), &mut d.pipe_z, 0.0, 10000.0);
                }
                Tool::Tray => {
                    egui::ComboBox::from_id_salt("opt_tsys").selected_text(d.tray_sys.name()).width(80.0).show_ui(ui, |ui| {
                        for s in crate::model::TraySys::ALL {
                            ui.selectable_value(&mut d.tray_sys, s, s.name());
                        }
                    });
                    dv(ui, t("폭:", "Width:"), &mut d.tray_w, 50.0, 1500.0);
                    dv(ui, t("높이:", "Height:"), &mut d.tray_h, 25.0, 300.0);
                    dv(ui, t("간격띄우기:", "Offset:"), &mut d.tray_z, 0.0, 10000.0);
                }
                Tool::Terminal => {
                    egui::ComboBox::from_id_salt("opt_ts").selected_text(d.term_sys.name()).width(110.0).show_ui(ui, |ui| {
                        for s in DuctSys::ALL {
                            ui.selectable_value(&mut d.term_sys, s, s.name());
                        }
                    });
                    dv(ui, t("크기:", "Size:"), &mut d.term_size, 150.0, 1200.0);
                    dv(ui, t("풍량 (m³/h):", "Airflow (m³/h):"), &mut d.term_flow, 0.0, 10000.0);
                }
                Tool::Equip => {
                    egui::ComboBox::from_id_salt("opt_et").selected_text(d.equip_type.label()).width(180.0).show_ui(ui, |ui| {
                        for e in EquipType::ALL {
                            ui.selectable_value(&mut d.equip_type, e, e.name());
                        }
                        for (id, n) in crate::parts::library() {
                            ui.selectable_value(&mut d.equip_type, EquipType::Custom(id), n);
                        }
                    });
                    ui.label(format!("{} {:.0}°  (Space)", t("회전:", "Rotation:"), d.rot.to_degrees().rem_euclid(360.0)));
                }
                Tool::Door => {
                    dv(ui, t("폭:", "Width:"), &mut d.door_w, 500.0, 3000.0);
                    dv(ui, t("높이:", "Height:"), &mut d.door_h, 1500.0, 4000.0);
                }
                Tool::Window => {
                    dv(ui, t("폭:", "Width:"), &mut d.win_w, 300.0, 6000.0);
                    dv(ui, t("높이:", "Height:"), &mut d.win_h, 300.0, 4000.0);
                    dv(ui, t("창대 높이:", "Sill:"), &mut d.win_sill, 0.0, 3000.0);
                }
                Tool::Column => {
                    dv(ui, t("폭:", "Width:"), &mut d.col_w, 100.0, 3000.0);
                    dv(ui, t("깊이:", "Depth:"), &mut d.col_d, 100.0, 3000.0);
                }
                Tool::Light => {
                    dv(ui, t("폭:", "Width:"), &mut d.light_w, 100.0, 3000.0);
                    dv(ui, t("깊이:", "Depth:"), &mut d.light_d, 100.0, 3000.0);
                }
                Tool::Text => {
                    ui.label(t("문자 크기 (mm):", "Text size (mm):"));
                    ui.add(egui::DragValue::new(&mut d.text_size).speed(0.1).range(1.0..=20.0).max_decimals(1));
                }
                Tool::Select => {
                    if self.sel.is_empty() {
                        ui.label(egui::RichText::new(t("요소를 클릭하거나 끌어서 선택하십시오.  단축키: WA 벽, DT 덕트, PI 배관, AT 터미널, ME 장비, DI 치수", "Click or drag to select.  Shortcuts: WA wall, DT duct, PI pipe, AT terminal, ME equipment, DI dimension")).color(theme::TEXT_DIM));
                    } else {
                        let total: f32 = self.proj.elements.iter().filter(|e| self.sel.contains(&e.id)).map(|e| e.length()).sum();
                        if total > 0.0 {
                            ui.label(format!("{} {} mm", t("선택 길이 합계:", "Total selected length:"), fmt_len(total)));
                        }
                    }
                }
                _ => {
                    ui.label(egui::RichText::new(self.tool.hint(self.pts.len())).color(theme::TEXT_DIM));
                }
            }
        });
    }

    // ------------------------------------------------------------------
    // status bar
    // ------------------------------------------------------------------

    pub fn status_bar(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        painter.line_segment([rect.left_top() - vec2(6.0, 2.0), rect.right_top() + vec2(6.0, -2.0)], Stroke::new(1.0, Color32::from_rgb(0xC4, 0xCA, 0xD2)));
        // right side: coordinates, workset, selection count
        let mut x = rect.right();
        let cnt = format!(": {}", self.sel.len() + self.nwv.sel.len());
        let cr = Rect::from_min_size(pos2(x - 44.0, rect.top() + 1.0), vec2(44.0, rect.height() - 2.0));
        icons::draw(&painter, Rect::from_min_size(pos2(cr.left(), cr.top() + 2.0), vec2(16.0, 16.0)), Icon::Filter, true);
        painter.text(pos2(cr.left() + 18.0, rect.center().y), Align2::LEFT_CENTER, cnt, theme::font(12.0), theme::TEXT);
        x -= 54.0;
        let wr = Rect::from_min_size(pos2(x - 130.0, rect.top() + 2.0), vec2(126.0, rect.height() - 4.0));
        painter.rect(wr, 1.0, Color32::from_rgb(0xF6, 0xF7, 0xF9), Stroke::new(1.0, Color32::from_rgb(0xC4, 0xCA, 0xD2)), egui::StrokeKind::Inside);
        painter.text(pos2(wr.left() + 6.0, wr.center().y), Align2::LEFT_CENTER, t("주 모델", "Main Model"), theme::font(11.5), theme::TEXT_DIM);
        theme::down_mark(&painter, pos2(wr.right() - 9.0, wr.center().y), 3.2, theme::TEXT_DIM);
        x = wr.left() - 10.0;
        let coord = match self.cursor_world {
            Some(w) if self.active_pane == Pane::Plan => format!("X {}   Y {}", fmt_len(w.x), fmt_len(w.y)),
            _ => String::new(),
        };
        painter.text(pos2(x, rect.center().y), Align2::RIGHT_CENTER, coord, theme::font(11.5), theme::TEXT_DIM);
        let lvl = format!("{}: {}", t("레벨", "Level"), self.proj.level_name(self.level()));
        let lr = painter.text(pos2(x - 170.0, rect.center().y), Align2::RIGHT_CENTER, lvl, theme::font(11.5), theme::TEXT_DIM);

        // left: what the tool does, then what just happened; the news comes first when it is tight
        let hint = painter.layout_no_wrap(self.tool.hint(self.pts.len()).to_string(), theme::font(12.0), theme::TEXT);
        let room = lr.left() - 14.0 - rect.left();
        let mut left_w = (hint.size().x + 18.0).min((rect.width() * 0.46).max(300.0));
        if !self.status.is_empty() {
            let blue = Color32::from_rgb(0x1A, 0x5A, 0xB0);
            let need = painter.layout_no_wrap(self.status.clone(), theme::font(12.0), blue).size().x;
            left_w = left_w.min((room - need.min(440.0)).max(rect.width() * 0.2));
            let sr = Rect::from_min_max(pos2(rect.left() + left_w, rect.top()), pos2(rect.left() + room, rect.bottom()));
            if sr.width() > 40.0 {
                let mut job = egui::text::LayoutJob::simple_singleline(self.status.clone(), theme::font(12.0), blue);
                job.wrap = egui::text::TextWrapping::truncate_at_width(sr.width());
                let g = painter.layout_job(job);
                let cut = need > sr.width();
                painter.galley(pos2(sr.left(), rect.center().y - g.size().y * 0.5), g, blue);
                if cut {
                    ui.interact(sr, egui::Id::new("status_text"), Sense::hover()).on_hover_text(&self.status);
                }
            }
        }
        let hr = Rect::from_min_size(rect.min, vec2(left_w - 8.0, rect.height()));
        painter.with_clip_rect(hr).galley(pos2(rect.left(), rect.center().y - hint.size().y * 0.5), hint, theme::TEXT);
    }
}
