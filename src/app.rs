//! Application state, commands, file handling and the main layout.

use crate::i18n::{is_english, set_english, t};
use crate::icons::Icon;
use crate::model::*;
use crate::plan::{DragOp, PlanCam, SnapHit};
use crate::platform::{Picked, Purpose};
use crate::schedule::Sched;
use crate::theme;
use crate::view3d::{Cam3d, HeatmapMode, SectionBox, VisualStyle};
use eframe::egui::{self, Color32, Frame, Margin};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Wall,
    Door,
    Window,
    Column,
    Room,
    Grid,
    Duct,
    Pipe,
    Tray,
    Terminal,
    Equip,
    Sprinkler,
    Light,
    Panel,
    Dim,
    Text,
    Measure,
    Move,
    Copy,
}

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Tool::Select => t("수정", "Modify"),
            Tool::Wall => t("벽", "Wall"),
            Tool::Door => t("문", "Door"),
            Tool::Window => t("창", "Window"),
            Tool::Column => t("기둥", "Column"),
            Tool::Room => t("룸", "Room"),
            Tool::Grid => t("그리드", "Grid"),
            Tool::Duct => t("덕트", "Duct"),
            Tool::Pipe => t("배관", "Pipe"),
            Tool::Tray => t("케이블 트레이", "Cable Tray"),
            Tool::Terminal => t("공기 터미널", "Air Terminal"),
            Tool::Equip => t("기계 장비", "Mechanical Equipment"),
            Tool::Sprinkler => t("스프링클러", "Sprinkler"),
            Tool::Light => t("조명기구", "Lighting Fixture"),
            Tool::Panel => t("전기 장비", "Electrical Equipment"),
            Tool::Dim => t("평행 치수", "Aligned Dimension"),
            Tool::Text => t("텍스트", "Text"),
            Tool::Measure => t("측정", "Measure"),
            Tool::Move => t("이동", "Move"),
            Tool::Copy => t("복사", "Copy"),
        }
    }
    pub fn icon(self) -> Icon {
        match self {
            Tool::Select => Icon::Select,
            Tool::Wall => Icon::Wall,
            Tool::Door => Icon::Door,
            Tool::Window => Icon::Window,
            Tool::Column => Icon::Column,
            Tool::Room => Icon::Room,
            Tool::Grid => Icon::Grid,
            Tool::Duct => Icon::Duct,
            Tool::Pipe => Icon::Pipe,
            Tool::Tray => Icon::Tray,
            Tool::Terminal => Icon::Terminal,
            Tool::Equip => Icon::Equip,
            Tool::Sprinkler => Icon::Sprinkler,
            Tool::Light => Icon::Light,
            Tool::Panel => Icon::Panel,
            Tool::Dim => Icon::Dim,
            Tool::Text => Icon::Text,
            Tool::Measure => Icon::Measure,
            Tool::Move => Icon::Move,
            Tool::Copy => Icon::Copy,
        }
    }
    pub fn is_chain(self) -> bool {
        matches!(self, Tool::Wall | Tool::Duct | Tool::Pipe | Tool::Tray)
    }
    pub fn cat(self) -> Option<Cat> {
        Some(match self {
            Tool::Wall => Cat::Wall,
            Tool::Door => Cat::Door,
            Tool::Window => Cat::Window,
            Tool::Column => Cat::Column,
            Tool::Room => Cat::Room,
            Tool::Grid => Cat::Grid,
            Tool::Duct => Cat::Duct,
            Tool::Pipe => Cat::Pipe,
            Tool::Tray => Cat::Tray,
            Tool::Terminal => Cat::Terminal,
            Tool::Equip => Cat::Equip,
            Tool::Sprinkler => Cat::Sprinkler,
            Tool::Light => Cat::Light,
            Tool::Panel => Cat::Panel,
            Tool::Dim => Cat::Dim,
            Tool::Text => Cat::Text,
            _ => return None,
        })
    }
    /// Status-bar hint for the current step.
    pub fn hint(self, step: usize) -> &'static str {
        match self {
            Tool::Select => t(
                "클릭하여 선택, CTRL로 추가, SHIFT로 선택 해제, 끌어서 이동. 휠: 확대/축소, 가운데/오른쪽 버튼 끌기: 이동.",
                "Click to select, CTRL adds, SHIFT removes, drag to move. Wheel zooms, middle/right drag pans.",
            ),
            Tool::Wall | Tool::Duct | Tool::Pipe | Tool::Tray => {
                if step == 0 {
                    t("시작점을 클릭하십시오.", "Click to enter the start point.")
                } else {
                    t(
                        "끝점을 클릭하거나 길이를 입력 후 Enter. ESC 또는 오른쪽 클릭으로 체인을 끝냅니다.",
                        "Click the end point or type a length and press Enter. ESC or right-click ends the chain.",
                    )
                }
            }
            Tool::Door | Tool::Window => t("벽 위를 클릭하여 배치합니다. 커서 쪽으로 열립니다.", "Click on a wall to place. Opens toward the cursor."),
            Tool::Room => t("벽으로 둘러싸인 영역 안을 클릭하여 룸을 배치합니다.", "Click inside an area enclosed by walls to place a room."),
            Tool::Grid => {
                if step == 0 {
                    t("그리드 시작점을 클릭하십시오.", "Click the grid start point.")
                } else {
                    t("그리드 끝점을 클릭하십시오.", "Click the grid end point.")
                }
            }
            Tool::Dim => match step {
                0 => t("첫 번째 점을 클릭하십시오.", "Pick the first point."),
                1 => t("두 번째 점을 클릭하십시오.", "Pick the second point."),
                _ => t("치수선 위치를 클릭하십시오.", "Click to place the dimension line."),
            },
            Tool::Measure => t("측정할 두 점을 클릭하십시오.", "Click two points to measure."),
            Tool::Move | Tool::Copy => {
                if step == 0 {
                    t("기준점을 클릭하십시오.", "Click the base point.")
                } else {
                    t("이동할 위치를 클릭하십시오.", "Click the destination.")
                }
            }
            Tool::Equip | Tool::Light | Tool::Panel => t("클릭하여 배치합니다. SPACE로 90° 회전.", "Click to place. SPACE rotates 90°."),
            Tool::Text => t("텍스트를 놓을 위치를 클릭하십시오.", "Click where the text goes."),
            _ => t("클릭하여 배치합니다.", "Click to place."),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Arch,
    Struct,
    Systems,
    Insert,
    Annotate,
    Analyze,
    Massing,
    Collab,
    View,
    Manage,
    Addins,
    Parts,
    Modify,
    Context,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pane {
    ThreeD,
    Plan,
}

#[derive(Clone, Debug)]
pub struct Defaults {
    pub wall_type: WallType,
    pub wall_h: f32,
    pub door_w: f32,
    pub door_h: f32,
    pub win_w: f32,
    pub win_h: f32,
    pub win_sill: f32,
    pub col_w: f32,
    pub col_d: f32,
    pub duct_w: f32,
    pub duct_h: f32,
    pub duct_z: f32,
    pub duct_sys: DuctSys,
    pub pipe_dia: f32,
    pub pipe_z: f32,
    pub pipe_sys: PipeSys,
    pub tray_w: f32,
    pub tray_h: f32,
    pub tray_z: f32,
    pub term_size: f32,
    pub term_flow: f32,
    pub term_sys: DuctSys,
    pub equip_type: EquipType,
    pub light_w: f32,
    pub light_d: f32,
    pub text_size: f32,
    pub rot: f32,
}

impl Default for Defaults {
    fn default() -> Self {
        Defaults {
            wall_type: WallType::Int200,
            wall_h: 4000.0,
            door_w: 900.0,
            door_h: 2100.0,
            win_w: 1800.0,
            win_h: 1500.0,
            win_sill: 900.0,
            col_w: 500.0,
            col_d: 500.0,
            duct_w: 400.0,
            duct_h: 300.0,
            duct_z: 2950.0,
            duct_sys: DuctSys::Supply,
            pipe_dia: 50.0,
            pipe_z: 3200.0,
            pipe_sys: PipeSys::HwSupply,
            tray_w: 300.0,
            tray_h: 100.0,
            tray_z: 3600.0,
            term_size: 600.0,
            term_flow: 450.0,
            term_sys: DuctSys::Supply,
            equip_type: EquipType::Fcu,
            light_w: 1200.0,
            light_d: 300.0,
            text_size: 3.0,
            rot: 0.0,
        }
    }
}

pub struct ShotState {
    pub path: PathBuf,
    pub frame: u32,
    pub requested_at: Option<u32>,
}

pub struct App {
    pub proj: Project,
    pub rev: u64,
    pub joins: Joins,
    joins_rev: u64,
    pub undo_stack: Vec<(Vec<Element>, u64)>,
    pub redo_stack: Vec<(Vec<Element>, u64)>,
    pub sel: BTreeSet<u64>,
    pub hover: Option<u64>,
    pub tool: Tool,
    pub pts: Vec<P2>,
    pub typed: String,
    pub tab: Tab,
    pub tab_before_ctx: Tab,
    pub cur_view: usize,
    pub plan_cam: PlanCam,
    pub plan_cam_init: bool,
    pub cam3d: Cam3d,
    pub cam3d_init: bool,
    pub style3d: VisualStyle,
    pub all_levels_3d: bool,
    pub section_box: SectionBox,
    pub heatmap_mode: HeatmapMode,
    pub view3d_name: String,
    pub active_pane: Pane,
    pub maximized: Option<Pane>,
    pub split: f32,
    pub show_props: bool,
    pub show_browser: bool,
    pub schedule: Option<Sched>,
    pub sched_level: Option<usize>,
    pub vv_open: bool,
    pub levels_open: bool,
    pub help_open: bool,
    pub check_open: bool,
    /// The open ends the connection check lists: (model revision, level, (id, place, name))
    pub check_list: Option<(u64, usize, Vec<(u64, P2, String)>)>,
    /// Interference check (window and its results)
    pub clash: crate::clash::ClashUi,
    /// Duct airflow and velocity check
    pub air: crate::airflow::AirUi,
    /// Array copy of the selection
    pub array: crate::array::ArrayUi,
    /// Korean 3-part unit-rate estimate and C3R XML export
    pub kestimate: crate::kestimate::KEstimateUi,
    /// OpenBIM IFC4 / BCF 2.1 state
    pub openbim: crate::openbim::OpenBimUi,
    /// MEP engineering (hydronics, cable tray, auto-crossing, riser, BWO)
    pub mepeng: crate::mepeng::MepEngUi,
    /// Autonomous multi-CLI BIM design studio
    pub autobim: crate::autobim::AutoBimUi,
    /// Raster underlay and VE revision diff
    pub revdiff: crate::revdiff::RevDiffUi,
    pub defaults: Defaults,
    pub status: String,
    pub measure: Option<(P2, P2)>,
    pub key_buf: String,
    pub file: Option<PathBuf>,
    pub dirty: bool,
    pub shot: Option<ShotState>,
    pub korean_font: bool,
    pub text_input: Option<(P2, String, bool)>,
    pub search: String,
    pub drag: Option<DragOp>,
    pub last_edit: Option<(String, f64)>,
    pub cursor_world: Option<P2>,
    pub snap_info: Option<SnapHit>,
    pub tags_on: bool,
    pub temp_hidden: BTreeSet<u64>,
    pub frame_no: u64,
    /// The last frame had more to draw than fits (see `drawcheck`): some of it was left out
    pub drew_less: bool,
    /// The points the last frame had to draw, before any were left out
    pub drew_points: usize,
    /// Where the elements lie in the plan (large projects)
    pub plan_index: crate::plan::PlanIndex,
    /// The faces of the 3D view and what they were made from (see `faces_3d`)
    pub faces3d: Option<(u64, std::sync::Arc<Vec<crate::view3d::Face>>)>,
    pub title_sent: String,
    pub hover3d: Option<u64>,
    pub browser_open: std::collections::HashMap<String, bool>,
    pub pending: Vec<crate::ribbon::Action>,
    /// Start-up framing: both views open zoomed in on the building like a working session.
    pub first_fit: [bool; 2],
    /// Screen rectangle of the plan view in the last frame.
    pub plan_rect: egui::Rect,
    /// Scripted walkthrough (only with --screenshot --demo).
    pub demo: Option<crate::demo::Demo>,
    /// Loaded CAD drawings (DWG/DXF) shown under plan views.
    pub cad: crate::underlay::CadCache,
    /// Open "link CAD" dialog.
    pub cad_import: Option<crate::underlay::ImportDlg>,
    /// "Manage links" window open.
    pub cad_manage: bool,
    /// Part modelling editor state.
    pub parts_ui: crate::parts::PartsUi,
    /// Start screen shown when the program opens.
    pub start: crate::start::StartUi,
    /// Choices kept between runs (language, layout, new project values, recent files).
    pub settings: crate::start::Settings,
    /// Read and write the settings (off for screenshots and walkthroughs).
    pub persist: bool,
    /// Named screen rectangles of custom-drawn buttons (used by walkthroughs).
    pub marks: std::collections::HashMap<&'static str, egui::Rect>,
    /// BOM draft window (rules by default, Claude when set up).
    pub aibom: crate::aibom::AiBomUi,
    /// Quantities from a linked drawing, and building the model from it.
    pub cadqty: crate::cadqty::CadQtyUi,
    /// "Set scale" window for a linked drawing.
    pub cad_scale: crate::underlay::CadScaleUi,
    /// Example library and the check of measured against known quantities.
    pub examples: crate::examples::ExamplesUi,
    /// "Export plan (DXF)" window.
    pub dxf: crate::dxfout::DxfUi,
    /// Where the room tags of the current view are.
    pub room_tags: crate::tags::RoomTags,
    /// Options window.
    pub options: crate::options::OptionsUi,
    /// Multi-AI CLI state (Claude, Codex, Antigravity).
    pub aicli: crate::aicli::CliState,
    /// Multi-AI CLI task automation window.
    pub aiauto: crate::aiauto::AiAutoUi,
    /// PlanScript bottom command-line console state.
    pub cmdbar: crate::planscript::CmdBarUi,
    /// AI CAD / Text-to-MEP Copilot and ghost preview state.
    pub copilot: crate::aicopilot::AiCopilotUi,
    /// Live GUI <-> MCP loopback bridge (desktop only).
    #[cfg(not(target_arch = "wasm32"))]
    pub mcp_bridge: Option<crate::mcp::McpBridge>,
    /// Linked Navisworks models: the files as they were read, and what is shown of them
    pub nw: crate::nwlink::NwCache,
    pub nwv: crate::nwview::NwView,
    pub nwui: crate::nwui::NwUi,
    pub nwin: crate::nwimport::NwIn,
}

impl App {
    #[cfg(not(target_arch = "wasm32"))]
    fn poll_mcp_bridge(&mut self) {
        let mut reqs = Vec::new();
        if let Some(br) = &self.mcp_bridge {
            while let Some(r) = br.try_recv() {
                reqs.push(r);
            }
        }
        for req in reqs {
            let mut srv = crate::mcp::McpServer::new(self.proj.clone());
            srv.cur_level = self.level();
            srv.selected = self.sel.iter().copied().collect();
            let before_els = self.proj.elements.len();
            let resp = srv.handle_json_str(&req.raw_json).map(|v| v.to_string());
            // Apply model mutations or selection changes back to the live GUI
            if req.raw_json.contains("run_planscript")
                || req.raw_json.contains("load_project")
                || req.raw_json.contains("undo")
                || req.raw_json.contains("redo")
            {
                if srv.proj.elements.len() != before_els
                    || srv.proj.next_id != self.proj.next_id
                    || srv.proj.levels.len() != self.proj.levels.len()
                {
                    self.snapshot();
                    self.proj = srv.proj;
                    self.changed();
                    self.cmdbar.push_echo(crate::planscript::EchoSource::Ai, "MCP live update", false);
                }
            }
            if req.raw_json.contains("select_elements") {
                self.sel = srv.selected.into_iter().collect();
            }
            let _ = req.reply_tx.send(resp);
        }
    }

    pub fn new(cc: &eframe::CreationContext<'_>, shot: Option<PathBuf>, open: Option<PathBuf>, demo: Option<String>) -> Self {
        crate::platform::set_ctx(&cc.egui_ctx);
        let korean_font = theme::setup_fonts(&cc.egui_ctx);
        // screenshots and walkthroughs always start the same way: no saved settings
        let persist = shot.is_none();
        let settings = if persist { crate::platform::load_settings().map(|s| crate::start::parse_settings(&s)).unwrap_or_default() } else { Default::default() };
        if !korean_font || settings.english {
            set_english(true);
        }
        theme::apply_style(&cc.egui_ctx);
        let proj = crate::sample::sample_project();
        let mut app = App {
            proj,
            rev: 1,
            joins: Joins::default(),
            joins_rev: 0,
            undo_stack: vec![],
            redo_stack: vec![],
            sel: BTreeSet::new(),
            hover: None,
            tool: Tool::Select,
            pts: vec![],
            typed: String::new(),
            tab: Tab::Systems,
            tab_before_ctx: Tab::Systems,
            cur_view: 0,
            plan_cam: PlanCam::default(),
            plan_cam_init: false,
            cam3d: Cam3d::home(),
            cam3d_init: false,
            style3d: VisualStyle::Shaded,
            all_levels_3d: false,
            section_box: SectionBox::default(),
            heatmap_mode: HeatmapMode::None,
            view3d_name: "{3D}".into(),
            active_pane: Pane::Plan,
            maximized: None,
            split: 0.5,
            show_props: true,
            show_browser: true,
            schedule: None,
            sched_level: None,
            vv_open: false,
            levels_open: false,
            help_open: false,
            check_open: false,
            check_list: None,
            clash: Default::default(),
            air: Default::default(),
            array: Default::default(),
            kestimate: Default::default(),
            openbim: Default::default(),
            mepeng: Default::default(),
            autobim: Default::default(),
            revdiff: Default::default(),
            defaults: Defaults::default(),
            status: String::new(),
            measure: None,
            key_buf: String::new(),
            file: None,
            dirty: false,
            shot: shot.map(|path| ShotState { path, frame: 0, requested_at: None }),
            korean_font,
            text_input: None,
            search: String::new(),
            drag: None,
            last_edit: None,
            cursor_world: None,
            snap_info: None,
            tags_on: true,
            temp_hidden: BTreeSet::new(),
            frame_no: 0,
            drew_less: false,
            drew_points: 0,
            plan_index: Default::default(),
            faces3d: None,
            title_sent: String::new(),
            hover3d: None,
            browser_open: Default::default(),
            pending: vec![],
            first_fit: [true, true],
            plan_rect: egui::Rect::NOTHING,
            demo: demo.map(|d| crate::demo::Demo::new(&d)),
            cad: Default::default(),
            cad_import: None,
            cad_manage: false,
            parts_ui: Default::default(),
            start: Default::default(),
            settings,
            persist,
            marks: Default::default(),
            aibom: Default::default(),
            cadqty: Default::default(),
            cad_scale: Default::default(),
            examples: Default::default(),
            dxf: Default::default(),
            room_tags: Default::default(),
            options: Default::default(),
            aicli: Default::default(),
            aiauto: Default::default(),
            cmdbar: Default::default(),
            copilot: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            mcp_bridge: None,
            nw: Default::default(),
            nwv: Default::default(),
            nwui: Default::default(),
            nwin: Default::default(),
        };
        app.aibom_init();
        crate::parts::sync(&app.proj.parts);
        if persist {
            app.apply_layout();
            #[cfg(not(target_arch = "wasm32"))]
            {
                app.mcp_bridge = crate::mcp::McpBridge::start(cc.egui_ctx.clone()).ok();
            }
        }
        let opened_file = open.is_some();
        if let Some(path) = open {
            app.load_from(&path);
            app.first_fit = [false, false];
        }
        if persist && app.settings.show_start && !opened_file {
            app.open_start();
        }
        app
    }

    // ------------------------------------------------------------------
    // model changes and undo
    // ------------------------------------------------------------------

    /// Save the current state for undo. Call before changing elements.
    pub fn snapshot(&mut self) {
        self.undo_stack.push((self.proj.elements.clone(), self.proj.next_id));
        if self.undo_stack.len() > 200 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.dirty = true;
    }

    /// Mark the model as changed (redraw derived data).
    pub fn changed(&mut self) {
        self.rev += 1;
    }

    pub fn undo(&mut self) {
        if let Some((els, nid)) = self.undo_stack.pop() {
            let cur = std::mem::replace(&mut self.proj.elements, els);
            self.redo_stack.push((cur, self.proj.next_id));
            self.proj.next_id = nid;
            self.after_restore();
            self.cadqty.built = false;
            self.status = t("실행 취소했습니다.", "Undone.").into();
        }
    }

    pub fn redo(&mut self) {
        if let Some((els, nid)) = self.redo_stack.pop() {
            let cur = std::mem::replace(&mut self.proj.elements, els);
            self.undo_stack.push((cur, self.proj.next_id));
            self.proj.next_id = nid;
            self.after_restore();
            self.status = t("다시 실행했습니다.", "Redone.").into();
        }
    }

    fn after_restore(&mut self) {
        let ids: BTreeSet<u64> = self.proj.elements.iter().map(|e| e.id).collect();
        self.sel.retain(|i| ids.contains(i));
        self.drag = None;
        self.pts.clear();
        self.dirty = true;
        self.changed();
    }

    pub fn ensure_joins(&mut self) {
        if self.joins_rev != self.rev {
            self.joins = compute_joins(&self.proj);
            self.joins_rev = self.rev;
        }
    }

    pub fn view(&self) -> &ViewDef {
        &self.proj.views[self.cur_view.min(self.proj.views.len() - 1)]
    }

    pub fn level(&self) -> usize {
        self.view().level
    }

    /// Is an element drawn in the current plan view?
    pub fn visible_in_plan(&self, e: &Element) -> bool {
        let v = self.view();
        let c = e.cat();
        if !v.shows(c) || self.temp_hidden.contains(&e.id) {
            return false;
        }
        if c == Cat::Grid {
            return true;
        }
        e.level == v.level
    }

    pub fn set_tool(&mut self, tool: Tool) {
        if tool != self.tool {
            // the previous tool's hint no longer applies
            self.status.clear();
        }
        self.tool = tool;
        self.pts.clear();
        self.typed.clear();
        self.measure = None;
        self.drag = None;
        if !matches!(tool, Tool::Select | Tool::Move | Tool::Copy) {
            self.sel.clear();
        }
        if matches!(tool, Tool::Move | Tool::Copy) && self.sel.is_empty() {
            self.status = t("먼저 요소를 선택하십시오.", "Select elements first.").into();
            self.tool = Tool::Select;
        }
        if let Some(c) = tool.cat() {
            // make sure the category is visible in the current view
            let vi = self.cur_view;
            if self.proj.views[vi].hidden.contains(&c) {
                self.proj.views[vi].hidden.retain(|x| *x != c);
                self.status = format!("{} {}", c.name(), t("범주를 현재 뷰에 표시했습니다.", "category is now visible in this view."));
            }
        }
        self.active_pane = Pane::Plan;
    }

    pub fn delete_selected(&mut self) {
        if self.sel.is_empty() {
            return;
        }
        self.snapshot();
        let n = self.sel.len();
        let sel = std::mem::take(&mut self.sel);
        for id in &sel {
            self.echo(crate::planscript::EchoSource::Gui, format!("DELETE id={id}"));
        }
        self.proj.remove(&sel);
        self.changed();
        self.status = format!("{} {}", n, t("개 요소를 삭제했습니다.", "elements deleted."));
    }

    fn selection_center(&self) -> Option<P2> {
        let mut lo = p2(f32::MAX, f32::MAX);
        let mut hi = p2(f32::MIN, f32::MIN);
        let mut any = false;
        for e in self.proj.elements.iter().filter(|e| self.sel.contains(&e.id)) {
            for p in self.proj.elem_points(e) {
                lo = p2(lo.x.min(p.x), lo.y.min(p.y));
                hi = p2(hi.x.max(p.x), hi.y.max(p.y));
                any = true;
            }
        }
        if any {
            Some(p2(snap_to((lo.x + hi.x) * 0.5, 50.0), snap_to((lo.y + hi.y) * 0.5, 50.0)))
        } else {
            None
        }
    }

    pub fn rotate_selected(&mut self) {
        let Some(c) = self.selection_center() else { return };
        self.snapshot();
        let sel = self.sel.clone();
        for e in self.proj.elements.iter_mut().filter(|e| sel.contains(&e.id)) {
            e.rotate(c, std::f32::consts::FRAC_PI_2);
        }
        self.changed();
        self.status = t("선택 항목을 90° 회전했습니다.", "Rotated the selection by 90°.").into();
    }

    pub fn mirror_selected(&mut self) {
        let Some(c) = self.selection_center() else { return };
        self.snapshot();
        let sel = self.sel.clone();
        for e in self.proj.elements.iter_mut().filter(|e| sel.contains(&e.id)) {
            e.mirror(c.x);
        }
        self.changed();
        self.status = t("선택 항목을 대칭 복사 없이 반전했습니다.", "Mirrored the selection.").into();
    }

    /// Select every element of the same category and type as the selection.
    pub fn select_same_type(&mut self) {
        if !self.nwv.sel.is_empty() {
            self.nwd_select_same();
            if self.sel.is_empty() {
                return;
            }
        }
        let keys: BTreeSet<(Cat, String)> = self
            .proj
            .elements
            .iter()
            .filter(|e| self.sel.contains(&e.id))
            .map(|e| (e.cat(), e.type_name()))
            .collect();
        let lvl = self.level();
        let ids: Vec<u64> = self
            .proj
            .elements
            .iter()
            .filter(|e| e.level == lvl && keys.contains(&(e.cat(), e.type_name())))
            .map(|e| e.id)
            .collect();
        self.sel.extend(ids);
        self.status = format!("{} {}", self.sel.len(), t("개 요소가 선택되었습니다.", "elements selected."));
    }

    pub fn hide_selected(&mut self) {
        let s = std::mem::take(&mut self.sel);
        self.temp_hidden.extend(s);
        self.nw_hide_sel(false);
        self.status = t("선택 항목을 임시로 숨겼습니다. 상태 막대의 전구로 다시 표시합니다.", "Temporarily hidden. Use the light bulb to show again.").into();
    }

    /// Everything that was hidden for a while shows again.
    pub fn show_all_again(&mut self) {
        self.temp_hidden.clear();
        self.nw.show_again();
    }

    /// Split the selected duct/pipe/tray/wall at its midpoint.
    pub fn split_selected(&mut self) {
        let ids: Vec<u64> = self.sel.iter().copied().collect();
        let mut did = false;
        for id in ids {
            let Some(e) = self.proj.get(id).cloned() else { continue };
            if !matches!(e.cat(), Cat::Wall | Cat::Duct | Cat::Pipe | Cat::Tray) {
                continue;
            }
            if !did {
                self.snapshot();
                did = true;
            }
            let (a, b) = e.ends().unwrap();
            let m = a.lerp(b, 0.5);
            let m = p2(snap_to(m.x, 10.0), snap_to(m.y, 10.0));
            if let Some(el) = self.proj.get_mut(id) {
                el.set_ends(a, m);
            }
            let mut ne = e.clone();
            ne.id = self.proj.new_id();
            ne.set_ends(m, b);
            self.proj.elements.push(ne);
        }
        if did {
            self.changed();
            self.status = t("선택한 요소를 중간에서 분할했습니다.", "Split the selection at the midpoint.").into();
        }
    }

    // ------------------------------------------------------------------
    // files
    // ------------------------------------------------------------------

    /// Yes/No question; always "yes" in screenshot/demo runs.
    pub fn confirm(&self, msg: &str) -> bool {
        if self.shot.is_some() {
            return true;
        }
        crate::platform::confirm(msg)
    }

    pub(crate) fn confirm_discard(&self) -> bool {
        if !self.dirty || self.shot.is_some() {
            return true;
        }
        crate::platform::confirm(t("저장하지 않은 변경 내용이 있습니다. 계속하면 변경 내용이 사라집니다. 계속할까요?", "There are unsaved changes. Continue and discard them?"))
    }

    /// A file the person picked arrived (at once on the desktop, a frame later in a browser).
    pub fn file_opened(&mut self, r: Result<Picked, String>) {
        let p = match r {
            Ok(p) => p,
            Err(e) => {
                self.status = format!("{} {}", t("파일을 열 수 없습니다:", "Could not open the file:"), e);
                return;
            }
        };
        match p.purpose {
            Purpose::Project => self.load_bytes(&p.name, p.path.clone(), &p.bytes),
            Purpose::Cad => self.import_cad_bytes(&p.name, p.path.as_deref(), &p.bytes),
            Purpose::CadRelink(i) => self.relink_cad(i, &p.name, p.path.as_deref(), &p.bytes),
            Purpose::Parts => self.import_parts(&p.name, &p.bytes),
            Purpose::Nwd => self.import_nwd_bytes(&p.name, p.path.as_deref(), p.bytes),
            Purpose::NwdRelink(i) => self.relink_nwd(i, &p.name, p.path.as_deref(), p.bytes),
        }
    }

    /// Save bytes (desktop: save dialog; browser: download). Returns where it went.
    pub fn save_file(&mut self, title: &str, default_name: &str, filter: crate::platform::Filter, bytes: &[u8]) -> Option<String> {
        match crate::platform::save(title, default_name, filter, None, bytes) {
            Ok(Some(w)) => {
                self.status = format!("{} {}", if crate::platform::WEB { t("내려받았습니다:", "Downloaded:") } else { t("저장했습니다:", "Saved:") }, w);
                Some(w)
            }
            Ok(None) => None,
            Err(e) => {
                self.status = format!("{} {}", t("저장할 수 없습니다:", "Could not save:"), e);
                None
            }
        }
    }

    pub fn new_project(&mut self) {
        if !self.confirm_discard() {
            return;
        }
        self.replace_project(Project::blank(), None);
        self.status = t("새 프로젝트를 만들었습니다. 벽 도구(WA)로 시작해 보세요.", "New project. Start with the Wall tool (WA).").into();
    }

    pub fn load_sample(&mut self) {
        if !self.confirm_discard() {
            return;
        }
        self.replace_project(crate::sample::sample_project(), None);
        self.status = t("예제 프로젝트를 불러왔습니다.", "Sample project loaded.").into();
    }

    pub(crate) fn replace_project(&mut self, p: Project, file: Option<PathBuf>) {
        self.proj = p;
        self.file = file;
        self.dirty = false;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.sel.clear();
        self.temp_hidden.clear();
        self.cur_view = 0;
        self.plan_cam_init = false;
        self.cam3d_init = false;
        self.tool = Tool::Select;
        self.pts.clear();
        self.drag = None;
        self.cad_import = None;
        self.cad.placed.clear();
        self.cadqty = Default::default();
        self.cad_scale = Default::default();
        self.dxf = Default::default();
        self.parts_ui = Default::default();
        self.nw.clear();
        self.nwv = Default::default();
        self.nwui = Default::default();
        self.nwin = Default::default();
        // what the checks found was of the other project; their settings stay
        self.clash.found.clear();
        self.clash.total = 0;
        self.clash.stamp = None;
        self.clash.picked = None;
        self.clash.at.clear();
        self.air.cache = None;
        self.air.picked = None;
        self.array.open = false;
        crate::parts::sync(&self.proj.parts);
        self.changed();
    }

    pub fn open_project(&mut self) {
        if !self.confirm_discard() {
            return;
        }
        // a Navisworks model can be opened too: it asks what to do with it
        let filter: crate::platform::Filter = (t("PlanBOM 프로젝트 또는 NWD 모델", "PlanBOM project or NWD model"), &["pbom", "json", "nwd", "nwc"]);
        if let Some(r) = crate::platform::pick(Purpose::Project, t("프로젝트 열기", "Open project"), filter) {
            self.file_opened(r);
        }
    }

    pub fn load_from(&mut self, path: &Path) {
        match std::fs::read(path) {
            Ok(b) => self.load_bytes(&path.display().to_string(), Some(path.to_path_buf()), &b),
            Err(e) => self.status = format!("{} {}", t("파일을 열 수 없습니다:", "Could not open the file:"), e),
        }
    }

    fn load_bytes(&mut self, name: &str, path: Option<PathBuf>, bytes: &[u8]) {
        if crate::nwd::is_navisworks(bytes) {
            self.import_nwd_bytes(name, path.as_deref(), bytes.to_vec());
            // whoever opens a model as a project agreed to close this one already
            self.nwin.agreed = true;
            return;
        }
        match std::str::from_utf8(bytes).map_err(|e| e.to_string()).and_then(|s| serde_json::from_str::<Project>(s).map_err(|e| e.to_string())) {
            Ok(mut p) => {
                if p.views.is_empty() {
                    p.make_default_views();
                }
                if p.levels.is_empty() {
                    p.levels.push(Level { name: t("1층", "Level 1").into(), elev: 0.0, height: 4000.0 });
                }
                if let Some(path) = &path {
                    self.note_recent(path);
                }
                self.replace_project(p, path);
                self.status = format!("{} {}", t("열었습니다:", "Opened:"), name);
            }
            Err(e) => {
                self.status = format!("{} {}", t("파일을 열 수 없습니다:", "Could not open the file:"), e);
            }
        }
    }

    pub fn save_project(&mut self, save_as: bool) {
        let text = match serde_json::to_string_pretty(&self.proj) {
            Ok(s) => s,
            Err(e) => {
                self.status = format!("{} {}", t("저장할 수 없습니다:", "Could not save:"), e);
                return;
            }
        };
        let known = if save_as { None } else { self.file.clone() };
        let filter: crate::platform::Filter = (t("PlanBOM 프로젝트", "PlanBOM project"), &["pbom"]);
        match crate::platform::save(t("다른 이름으로 저장", "Save as"), &format!("{}.pbom", self.proj.name), filter, known.as_deref(), text.as_bytes()) {
            Ok(Some(w)) => {
                self.status = format!("{} {}", if crate::platform::WEB { t("내려받았습니다:", "Downloaded:") } else { t("저장했습니다:", "Saved:") }, w);
                self.file = crate::platform::saved_path(&w);
                self.dirty = false;
                if let Some(f) = self.file.clone() {
                    self.note_recent(&f);
                }
            }
            Ok(None) => {}
            Err(e) => self.status = format!("{} {}", t("저장할 수 없습니다:", "Could not save:"), e),
        }
    }

    pub fn export_csv(&mut self, which: Sched) {
        self.ensure_joins();
        let table = crate::schedule::build(which, &self.proj, &self.joins, self.sched_level);
        let csv = table.to_csv();
        self.save_file(t("CSV로 내보내기", "Export CSV"), &format!("{}.csv", which.title()), ("CSV", &["csv"]), csv.as_bytes());
    }

    pub fn toggle_language(&mut self) {
        if !self.korean_font && !is_english() {
            set_english(true);
        } else if !self.korean_font {
            self.status = "Korean font not found on this computer.".into();
            return;
        } else {
            set_english(!is_english());
        }
        self.settings.english = is_english();
        self.save_settings();
        self.changed();
    }

    // ------------------------------------------------------------------
    // keyboard
    // ------------------------------------------------------------------

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() || self.text_input.is_some() {
            return;
        }
        // the start screen covers everything (it closes itself on ESC)
        if self.start.open {
            return;
        }
        // the part editor takes the keys while it is open
        if self.part_keys(ctx) {
            return;
        }
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            match ev {
                egui::Event::Key { key, pressed: true, modifiers, .. } => {
                    use egui::Key;
                    if modifiers.command {
                        match key {
                            Key::Z if modifiers.shift => self.redo(),
                            Key::Z => self.undo(),
                            Key::Y => self.redo(),
                            Key::S => self.save_project(modifiers.shift),
                            Key::O => self.open_project(),
                            Key::N => self.new_project(),
                            Key::A => {
                                let lvl = self.level();
                                let ids: Vec<u64> = self.proj.elements.iter().filter(|e| e.level == lvl && self.visible_in_plan(e)).map(|e| e.id).collect();
                                self.sel = ids.into_iter().collect();
                            }
                            _ => {}
                        }
                        continue;
                    }
                    match key {
                        Key::Escape => self.escape(),
                        Key::Delete | Key::Backspace if self.typed.is_empty() => self.delete_selected(),
                        Key::Backspace => {
                            self.typed.pop();
                        }
                        Key::Enter => {
                            if !self.typed.is_empty() {
                                self.commit_typed_length();
                            }
                        }
                        Key::Space => {
                            if matches!(self.tool, Tool::Equip | Tool::Light | Tool::Panel | Tool::Column) {
                                self.defaults.rot += std::f32::consts::FRAC_PI_2;
                            } else if self.tool == Tool::Select && !self.sel.is_empty() {
                                self.rotate_selected();
                            }
                        }
                        Key::F1 => self.help_open = true,
                        _ => {}
                    }
                }
                egui::Event::Text(txt) => {
                    for ch in txt.chars() {
                        if (ch.is_ascii_digit() || ch == '.') && !self.pts.is_empty() {
                            self.typed.push(ch);
                            continue;
                        }
                        if ch.is_ascii_alphabetic() {
                            self.key_buf.push(ch.to_ascii_uppercase());
                            if self.key_buf.len() > 2 {
                                let last = self.key_buf.chars().last().unwrap();
                                self.key_buf = last.to_string();
                            }
                            if self.key_buf.len() == 2 {
                                let code = self.key_buf.clone();
                                if self.shortcut(&code) {
                                    self.key_buf.clear();
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn shortcut(&mut self, code: &str) -> bool {
        use crate::ribbon::{Action, Cmd};
        let a = match code {
            "WA" => Action::Tool(Tool::Wall),
            "DR" => Action::Tool(Tool::Door),
            "WN" => Action::Tool(Tool::Window),
            "CL" => Action::Tool(Tool::Column),
            "RM" => Action::Tool(Tool::Room),
            "GR" => Action::Tool(Tool::Grid),
            "DT" => Action::Tool(Tool::Duct),
            "PI" => Action::Tool(Tool::Pipe),
            "CT" => Action::Tool(Tool::Tray),
            "AT" => Action::Tool(Tool::Terminal),
            "ME" => Action::Tool(Tool::Equip),
            "SK" => Action::Tool(Tool::Sprinkler),
            "LF" => Action::Tool(Tool::Light),
            "EE" => Action::Tool(Tool::Panel),
            "DI" => Action::Tool(Tool::Dim),
            "TX" => Action::Tool(Tool::Text),
            "MV" => Action::Tool(Tool::Move),
            "CO" | "CC" => Action::Tool(Tool::Copy),
            "RO" => Action::Cmd(Cmd::Rotate),
            "MM" => Action::Cmd(Cmd::Mirror),
            "DE" => Action::Cmd(Cmd::Delete),
            "MD" => Action::Tool(Tool::Select),
            "ZF" | "ZE" | "ZA" => Action::Cmd(Cmd::ZoomFit),
            "VV" | "VG" => Action::Cmd(Cmd::Visibility),
            "HH" => Action::Cmd(Cmd::HideSel),
            "HR" => Action::Cmd(Cmd::Unhide),
            "SA" => Action::Cmd(Cmd::SelectSame),
            "SL" => Action::Cmd(Cmd::Split),
            "AR" => Action::Cmd(Cmd::Array),
            _ => return false,
        };
        self.run(a);
        true
    }

    pub fn escape(&mut self) {
        if self.drag.is_some() {
            if let Some(DragOp::Move { orig, .. } | DragOp::Grip { orig, .. }) = self.drag.take() {
                self.proj.elements = orig;
                self.changed();
            }
            return;
        }
        if !self.typed.is_empty() {
            self.typed.clear();
        } else if !self.pts.is_empty() {
            self.pts.clear();
        } else if self.tool != Tool::Select {
            self.set_tool(Tool::Select);
        } else {
            self.sel.clear();
            self.nwv.sel.clear();
        }
        self.measure = None;
    }

    // ------------------------------------------------------------------
    // frame
    // ------------------------------------------------------------------

    fn update_title(&mut self, ctx: &egui::Context) {
        let file = self.file.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| format!("{}.pbom", self.proj.name));
        let title = format!("PlanBOM 2026 - {}{} - [{}: {}]", file, if self.dirty { " *" } else { "" }, t("평면", "Floor Plan"), self.view().name);
        if title != self.title_sent {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title_sent = title;
        }
    }

    fn handle_close(&mut self, ctx: &egui::Context) {
        if self.shot.is_some() || !self.dirty {
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            match crate::platform::ask_yes_no_cancel(t("변경 내용을 저장할까요?", "Save changes before closing?")) {
                Some(true) => {
                    self.save_project(false);
                    if self.dirty {
                        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    }
                }
                Some(false) => {}
                None => ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose),
            }
        }
    }

    fn screenshot_step(&mut self, ctx: &egui::Context) {
        let Some(shot) = &mut self.shot else { return };
        ctx.request_repaint();
        shot.frame += 1;
        let mut image = None;
        ctx.input(|i| {
            for e in i.raw.events.iter().chain(i.events.iter()) {
                if let egui::Event::Screenshot { image: img, .. } = e {
                    image = Some(img.clone());
                }
            }
        });
        if let Some(img) = image {
            let path = shot.path.clone();
            if let Err(e) = save_png(&path, &img) {
                eprintln!("screenshot failed: {e}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        // With a scripted walkthrough, wait until it has finished and save its report.
        let demo_running = self.demo.as_ref().map(|d| !d.finished).unwrap_or(false);
        if let Some(d) = &self.demo {
            if d.finished && shot.requested_at.is_none() {
                let _ = std::fs::write(shot.path.with_extension("txt"), d.report());
            }
        }
        let need = match shot.requested_at {
            None => shot.frame >= 120 && !demo_running,
            Some(at) => shot.frame > at + 90,
        };
        if need {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            shot.requested_at = Some(shot.frame);
        }
        if shot.frame > 4000 {
            eprintln!("screenshot timed out");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn central(&mut self, ui: &mut egui::Ui) {
        let full = ui.available_rect_before_wrap();
        let gap = 5.0;
        let (r3, rp) = match self.maximized {
            Some(Pane::ThreeD) => (Some(full), None),
            Some(Pane::Plan) => (None, Some(full)),
            None => {
                let x = full.left() + (full.width() * self.split).round();
                let r3 = egui::Rect::from_min_max(full.min, egui::pos2(x - gap * 0.5, full.max.y));
                let rp = egui::Rect::from_min_max(egui::pos2(x + gap * 0.5, full.min.y), full.max);
                // splitter
                let sr = egui::Rect::from_min_max(egui::pos2(x - gap * 0.5, full.min.y), egui::pos2(x + gap * 0.5, full.max.y));
                let resp = ui.interact(sr, egui::Id::new("split"), egui::Sense::drag());
                if resp.hovered() || resp.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                if resp.dragged() {
                    self.split = ((x + resp.drag_delta().x - full.left()) / full.width()).clamp(0.2, 0.8);
                }
                (Some(r3), Some(rp))
            }
        };
        if let Some(r) = r3 {
            self.pane(ui, r, Pane::ThreeD);
        }
        if let Some(r) = rp {
            self.pane(ui, r, Pane::Plan);
        }
    }

    /// One view window with title bar and view control bar.
    fn pane(&mut self, ui: &mut egui::Ui, rect: egui::Rect, pane: Pane) {
        let painter = ui.painter().clone();
        let active = self.active_pane == pane;
        painter.rect_filled(rect, 2.0, Color32::WHITE);
        painter.rect_stroke(rect, 2.0, egui::Stroke::new(1.0, theme::VIEW_BORDER), egui::StrokeKind::Inside);
        let title_h = 22.0;
        let bar_h = 22.0;
        let tr = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), title_h));
        // gradient title
        let (c1, c2) = if active { (theme::VIEW_TITLE_ACTIVE2, theme::VIEW_TITLE_ACTIVE) } else { (theme::VIEW_TITLE_INACTIVE, theme::VIEW_TITLE_INACTIVE) };
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(tr.left_top(), c1);
        mesh.colored_vertex(tr.right_top(), c1);
        mesh.colored_vertex(tr.right_bottom(), c2);
        mesh.colored_vertex(tr.left_bottom(), c2);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(egui::Shape::mesh(mesh));
        painter.line_segment([tr.left_bottom(), tr.right_bottom()], egui::Stroke::new(1.0, theme::VIEW_BORDER));
        let icon = if pane == Pane::ThreeD { Icon::View3d } else { Icon::Plan };
        crate::icons::draw(&painter, egui::Rect::from_center_size(egui::pos2(tr.left() + 13.0, tr.center().y), egui::vec2(15.0, 15.0)), icon, true);
        let title = match pane {
            Pane::ThreeD => format!("{}: {} - {}", t("3D 뷰", "3D View"), self.view3d_name, self.proj.name),
            Pane::Plan => format!("{}: {} - {}", if self.view().ceiling { t("천장 평면", "Ceiling Plan") } else { t("평면", "Floor Plan") }, self.view().name, self.proj.name),
        };
        painter.text(egui::pos2(tr.left() + 25.0, tr.center().y), egui::Align2::LEFT_CENTER, title, theme::font(12.0), theme::TEXT);
        // window buttons
        let mut bx = tr.right() - 4.0;
        for (k, label) in ["close", "max", "min"].iter().enumerate() {
            let br = egui::Rect::from_min_max(egui::pos2(bx - 22.0, tr.top() + 3.0), egui::pos2(bx, tr.bottom() - 3.0));
            bx -= 24.0;
            let resp = ui.interact(br, egui::Id::new(("winbtn", pane == Pane::Plan, k)), egui::Sense::click());
            let hov = resp.hovered();
            let fill = if hov && k == 0 { Color32::from_rgb(0xE8, 0x48, 0x3C) } else if hov { theme::BTN_HOVER } else { Color32::from_rgb(0xEE, 0xF2, 0xF7) };
            painter.rect(br, 2.0, fill, egui::Stroke::new(1.0, Color32::from_rgb(0x9C, 0xAC, 0xC2)), egui::StrokeKind::Inside);
            let c = br.center();
            let ink = if hov && k == 0 { Color32::WHITE } else { Color32::from_rgb(0x40, 0x48, 0x58) };
            match *label {
                "close" => {
                    painter.line_segment([c + egui::vec2(-3.5, -3.5), c + egui::vec2(3.5, 3.5)], egui::Stroke::new(1.4, ink));
                    painter.line_segment([c + egui::vec2(3.5, -3.5), c + egui::vec2(-3.5, 3.5)], egui::Stroke::new(1.4, ink));
                }
                "max" => {
                    painter.rect_stroke(egui::Rect::from_center_size(c, egui::vec2(9.0, 7.0)), 0.0, egui::Stroke::new(1.2, ink), egui::StrokeKind::Middle);
                }
                _ => {
                    painter.line_segment([c + egui::vec2(-4.0, 3.0), c + egui::vec2(4.0, 3.0)], egui::Stroke::new(1.6, ink));
                }
            }
            let tip = match *label {
                "close" => t("이 창 닫기 (뷰 탭에서 다시 열기)", "Close this view (reopen from the View tab)"),
                "max" => t("최대화 / 나란히 보기", "Maximize / tile"),
                _ => t("최소화", "Minimize"),
            };
            let clicked = resp.on_hover_text(tip).clicked();
            if clicked {
                match *label {
                    "max" => self.maximized = if self.maximized == Some(pane) { None } else { Some(pane) },
                    _ => {
                        self.maximized = Some(if pane == Pane::Plan { Pane::ThreeD } else { Pane::Plan });
                    }
                }
            }
        }
        let title_resp = ui.interact(egui::Rect::from_min_max(tr.min, egui::pos2(bx, tr.max.y)), egui::Id::new(("title", pane == Pane::Plan)), egui::Sense::click());
        if title_resp.double_clicked() {
            self.maximized = if self.maximized == Some(pane) { None } else { Some(pane) };
        } else if title_resp.clicked() {
            self.active_pane = pane;
        }

        let content = egui::Rect::from_min_max(egui::pos2(rect.left() + 1.0, tr.bottom()), egui::pos2(rect.right() - 1.0, rect.bottom() - bar_h));
        let bar = egui::Rect::from_min_max(egui::pos2(rect.left() + 1.0, content.bottom()), egui::pos2(rect.right() - 1.0, rect.bottom() - 1.0));
        match pane {
            Pane::ThreeD => self.view3d(ui, content),
            Pane::Plan => self.plan_view(ui, content),
        }
        self.view_bar(ui, bar, pane);
    }

    /// The small bar under each view: scale, detail level, visual style...
    fn view_bar(&mut self, ui: &mut egui::Ui, bar: egui::Rect, pane: Pane) {
        let painter = ui.painter().clone();
        painter.rect_filled(bar, 0.0, Color32::from_rgb(0xF2, 0xF4, 0xF7));
        painter.line_segment([bar.left_top(), bar.right_top()], egui::Stroke::new(1.0, Color32::from_rgb(0xC4, 0xCC, 0xD8)));
        let vi = self.cur_view;
        let scale = self.proj.views[vi].scale;
        let mut x = bar.left() + 6.0;
        // scale
        let sr = egui::Rect::from_min_size(egui::pos2(x, bar.top() + 2.0), egui::vec2(52.0, bar.height() - 4.0));
        let id = egui::Id::new(("scale_popup", pane == Pane::Plan));
        let resp = ui.interact(sr, id.with("btn"), egui::Sense::click());
        if resp.hovered() {
            painter.rect(sr, 2.0, theme::BTN_HOVER, egui::Stroke::new(1.0, theme::BTN_HOVER_STROKE), egui::StrokeKind::Inside);
        }
        painter.text(sr.center(), egui::Align2::CENTER_CENTER, format!("1 : {}", scale), theme::font(11.5), theme::TEXT);
        if resp.clicked() {
            ui.memory_mut(|m| m.toggle_popup(id));
        }
        egui::popup_above_or_below_widget(ui, id, &resp, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClick, |ui| {
            ui.set_min_width(90.0);
            for s in [20u32, 50, 100, 200, 500] {
                if ui.selectable_label(scale == s, format!("1 : {}", s)).clicked() {
                    self.proj.views[vi].scale = s;
                }
            }
        });
        x += 58.0;
        let detail = self.proj.views[vi].detail;
        let items: Vec<(Icon, String, u8)> = vec![
            (Icon::Detail, format!("{}: {}", t("상세 수준", "Detail level"), detail.name()), 1),
            (Icon::Style, format!("{}: {}", t("비주얼 스타일", "Visual style"), self.style3d.name()), 2),
            (Icon::Crop, t("자르기 영역 표시", "Show crop region").to_string(), 3),
            (Icon::Hide, t("임시 숨기기/분리 (선택 항목 숨기기)", "Temporary hide/isolate (hide selection)").to_string(), 4),
            (Icon::Visibility, t("숨긴 요소 다시 표시", "Reveal hidden elements").to_string(), 5),
            (Icon::Level, t("3D: 모든 레벨 표시", "3D: show all levels").to_string(), 6),
        ];
        for (icon, tip, code) in items {
            if pane == Pane::Plan && code == 6 {
                continue;
            }
            let r = egui::Rect::from_min_size(egui::pos2(x, bar.top() + 2.0), egui::vec2(bar.height() - 4.0, bar.height() - 4.0));
            x += bar.height() - 1.0;
            let resp = ui.interact(r, egui::Id::new(("vbar", pane == Pane::Plan, code)), egui::Sense::click());
            let on = match code {
                3 => self.proj.views[vi].crop_visible,
                5 => !self.temp_hidden.is_empty() || self.nw.hides_for_now(),
                6 => self.all_levels_3d,
                _ => false,
            };
            if resp.hovered() || on {
                painter.rect(r, 2.0, if on { theme::BTN_ACTIVE } else { theme::BTN_HOVER }, egui::Stroke::new(1.0, theme::BTN_HOVER_STROKE), egui::StrokeKind::Inside);
            }
            crate::icons::draw(&painter, r.shrink(2.0), icon, true);
            if resp.on_hover_text(tip).clicked() {
                match code {
                    1 => {
                        let n = match detail {
                            Detail::Coarse => Detail::Medium,
                            Detail::Medium => Detail::Fine,
                            Detail::Fine => Detail::Coarse,
                        };
                        self.proj.views[vi].detail = n;
                        self.status = format!("{}: {}", t("상세 수준", "Detail level"), n.name());
                    }
                    2 => {
                        self.style3d = self.style3d.next();
                        self.status = format!("{}: {}", t("비주얼 스타일", "Visual style"), self.style3d.name());
                    }
                    3 => self.proj.views[vi].crop_visible = !self.proj.views[vi].crop_visible,
                    4 => self.hide_selected(),
                    5 => self.show_all_again(),
                    6 => {
                        self.all_levels_3d = !self.all_levels_3d;
                        self.cam3d_init = false;
                    }
                    _ => {}
                }
            }
        }
        if !self.temp_hidden.is_empty() || self.nw.hides_for_now() {
            painter.text(egui::pos2(x + 6.0, bar.center().y), egui::Align2::LEFT_CENTER, t("임시 숨기기 적용됨", "Temporary hide on"), theme::font(11.0), Color32::from_rgb(0x1E, 0x8E, 0x9E));
        }
        // scroll-bar look on the right
        let sb = egui::Rect::from_min_size(egui::pos2(bar.center().x - 30.0, bar.top() + 5.0), egui::vec2(60.0, bar.height() - 10.0));
        painter.rect(sb, 2.0, Color32::from_rgb(0xE4, 0xE8, 0xEE), egui::Stroke::new(1.0, Color32::from_rgb(0xC8, 0xD0, 0xDA)), egui::StrokeKind::Inside);
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.demo_feed(raw_input);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame_no += 1;
        #[cfg(not(target_arch = "wasm32"))]
        self.poll_mcp_bridge();
        // Walkthroughs click spots laid out for a 1600×900 window. On a smaller
        // screen draw smaller, so the layout (in points) stays the same.
        if self.demo.is_some() && self.shot.is_some() {
            if self.frame_no == 1 {
                let phys = ctx.screen_rect().size() * ctx.pixels_per_point();
                let native = ctx.native_pixels_per_point().unwrap_or(1.0);
                let z = ((phys.x / 1600.0).min(phys.y / 900.0) / native).min(1.0);
                if z < 0.99 {
                    ctx.set_zoom_factor(z);
                }
            } else if self.frame_no == 2 && ctx.zoom_factor() < 0.99 {
                // frame the views again for the new size, as at start-up
                self.plan_cam_init = false;
                self.cam3d_init = false;
                self.first_fit = [true, true];
            }
        }
        crate::drawcheck::lap("");
        // files picked in the browser arrive a frame later
        for p in crate::platform::take_picked() {
            self.file_opened(Ok(p));
        }
        self.take_drops(ctx);
        // part meshes and names, and the sizes of placed parts
        crate::parts::sync(&self.proj.parts);
        self.sync_part_sizes();
        crate::drawcheck::lap("parts");
        self.ensure_joins();
        self.ensure_plan_index();
        crate::drawcheck::lap("joins");
        self.ensure_room_tags();
        crate::drawcheck::lap("room tags");
        self.nw_prepare();
        crate::drawcheck::lap("nwd");
        self.handle_keys(ctx);
        self.handle_close(ctx);
        self.update_title(ctx);
        crate::drawcheck::lap("keys");

        egui::TopBottomPanel::top("title_bar").exact_height(30.0).frame(Frame::new().fill(theme::TITLE_BG)).show(ctx, |ui| self.title_bar(ui));
        egui::TopBottomPanel::top("tab_row").exact_height(25.0).frame(Frame::new().fill(theme::TAB_ROW_BG)).show(ctx, |ui| self.tab_row(ui));
        egui::TopBottomPanel::top("ribbon").exact_height(98.0).frame(Frame::new().fill(theme::RIBBON_BG)).show(ctx, |ui| self.ribbon(ui));
        egui::TopBottomPanel::top("options").exact_height(27.0).frame(Frame::new().fill(theme::OPTIONS_BG).inner_margin(Margin::symmetric(6, 2))).show(ctx, |ui| self.options_bar(ui));
        egui::TopBottomPanel::bottom("status").exact_height(25.0).frame(Frame::new().fill(theme::STATUS_BG).inner_margin(Margin::symmetric(6, 2))).show(ctx, |ui| self.status_bar(ui));
        egui::TopBottomPanel::bottom("cmdbar")
            .frame(Frame::new().fill(Color32::from_rgb(0x1E, 0x22, 0x2A)).inner_margin(Margin::symmetric(6, 3)))
            .show(ctx, |ui| self.command_bar(ui));
        if self.show_props || self.show_browser {
            // a small window starts with a narrower panel (and keeps its own width)
            let small = ctx.screen_rect().width() < 1250.0;
            egui::SidePanel::left(if small { "dock_small" } else { "dock" })
                .default_width(if small { 214.0 } else { 282.0 })
                .width_range(200.0..=460.0)
                .resizable(true)
                .frame(Frame::new().fill(theme::DOCK_BG).inner_margin(Margin { left: 3, right: 2, top: 3, bottom: 3 }))
                .show(ctx, |ui| self.dock(ui));
        }
        crate::drawcheck::lap("ribbon, panels");
        egui::CentralPanel::default().frame(Frame::new().fill(theme::MDI_BG).inner_margin(Margin::same(5))).show(ctx, |ui| self.central(ui));
        crate::drawcheck::lap("views");
        self.windows(ctx);
        self.copilot_window(ctx);
        crate::drawcheck::lap("windows");

        let pending = std::mem::take(&mut self.pending);
        for a in pending {
            self.run(a);
        }
        self.screenshot_step(ctx);
        crate::drawcheck::report(ctx, self.frame_no);
        crate::drawcheck::lap("rest");
        // never more to draw than the graphics card takes: past that the program would stop
        let (points, less) = crate::drawcheck::guard(ctx);
        crate::drawcheck::lap("guard");
        if less && !self.drew_less {
            self.status = t("여기에는 한 번에 그리기에 너무 많은 요소가 있어 일부를 생략했습니다. 확대하거나 일부를 숨기면 모두 보입니다.", "There is too much here to draw at once, so some of it is left out. Zoom in or hide some to see all of it.").into();
        }
        self.drew_less = less;
        self.drew_points = points;
    }
}

pub fn save_png(path: &Path, img: &egui::ColorImage) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(dir);
        }
    }
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let w = std::io::BufWriter::new(file);
    let mut enc = png::Encoder::new(w, img.size[0] as u32, img.size[1] as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    let mut data = Vec::with_capacity(img.pixels.len() * 4);
    for c in &img.pixels {
        let [r, g, b, _] = c.to_srgba_unmultiplied();
        data.extend_from_slice(&[r, g, b, 255]);
    }
    writer.write_image_data(&data).map_err(|e| e.to_string())?;
    Ok(())
}
