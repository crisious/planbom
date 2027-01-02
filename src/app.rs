//! Application state, commands, file handling and the main layout.

use crate::i18n::{is_english, set_english, t};
use crate::icons::Icon;
use crate::model::*;
use crate::plan::{DragOp, PlanCam, SnapHit};
use crate::platform::{Picked, Purpose};
use crate::schedule::Sched;
use crate::theme;
use crate::view3d::{in_range, Cam3d, HeatmapMode, SectionBox, VisualStyle, FAR_FROM_MODEL};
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
    /// 4C W2b: the system new trays are drawn with (power unless chosen)
    pub tray_sys: TraySys,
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
            tray_sys: TraySys::Power,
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
    pub undo_stack: Vec<crate::model::UndoEntry>,
    pub redo_stack: Vec<crate::model::UndoEntry>,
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
    /// 5B V8: the values of the heatmap that is on, and what they were worked out for
    pub heat: Option<(u64, std::sync::Arc<crate::heat::HeatMap>)>,
    pub view3d_name: String,
    pub active_pane: Pane,
    pub maximized: Option<Pane>,
    pub split: f32,
    pub show_props: bool,
    pub show_browser: bool,
    pub schedule: Option<Sched>,
    pub sched_level: Option<usize>,
    /// Goes up with every undo step pushed, undone or redone (2c 3.4).
    pub undo_seq: u64,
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
    /// stage 5 O10: the BCF file read (not saved in the project)
    pub bcf: crate::openbim::BcfState,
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
    pub(crate) file_requests: crate::underlay::FileRequests,
    /// The automatic design run this model came from (item 2): delivery and BIMCHECK
    /// score with it; undo brings back the one of the model it restores.
    pub run_record: Option<std::sync::Arc<crate::autobim::RunRecord>>,
    pub dirty: bool,
    pub shot: Option<ShotState>,
    pub korean_font: bool,
    pub text_input: Option<(P2, String, bool)>,
    pub search: String,
    pub drag: Option<DragOp>,
    /// The last edit of a field: the next one of the same field may be the same step.
    pub last_edit: Option<crate::undo::EditMark>,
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
    /// The faces the 3D view shows (heatmap colours, cut by the section box) and their number
    /// (see `shown_faces`)
    pub shown3d: Option<(u64, std::sync::Arc<Vec<crate::view3d::Face>>)>,
    pub shown3d_info: crate::view3d::ShownInfo,
    /// The section box's handles and numbers while they move
    pub box_ui: crate::view3d::BoxUi,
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
    fn poll_mcp_bridge(&mut self, ctx:&egui::Context) {
        if self.drag.is_some() {return;}
        while let Some(mut job)=self.mcp_bridge.as_ref().and_then(|b|b.finished.try_recv().ok()){
            if self.autobim.running || self.undo_seq!=job.seq || self.rev!=job.revision || !self.proj.same_model(&job.original) {
                job.req.reject("자동 설계 중이거나 모델이 바뀌었습니다. 다시 확인하세요.");
                continue;
            }
            if !job.next.replaced {job.next.selected=self.sel.iter().copied().collect();}
            let resp=self.finish_bridge(&job.req.raw_json,job.next,job.response);
            let _=job.req.reply_tx.send(resp);
        }
        while let Some(req)=self.mcp_bridge.as_ref().and_then(|b|b.try_recv()){
            if !req.begin(){continue;}
            let tool=crate::mcp::request_tool(&req.raw_json);
            let read=tool.as_deref().and_then(crate::mcp::effect)==Some(crate::mcp::Effect::Read);
            let heavy=matches!(tool.as_deref(),Some("run_auto_bim_macro"|"run_autonomous_bim"));
            if read || (heavy && !self.autobim.running){
                let mut next=self.bridge_host(!read);
                let (revision,seq)=(self.rev,self.undo_seq);
                let send=self.mcp_bridge.as_ref().unwrap().send.clone();
                let ctx=ctx.clone();
                std::thread::spawn(move||{
                    crate::parts::sync(&next.proj.parts);
                    let original=if read{None}else{Some(next.proj.clone())};
                    let response=next.handle_json_str(&req.raw_json).map(|v|v.to_string());
                    if let Some(original)=original{
                        let _=send.send(crate::mcp::Completed{req,response,next,original,revision,seq});
                        ctx.request_repaint();
                    }else{let _=req.reply_tx.send(response);}
                });
            }else{
                let resp=self.bridge_request(&req.raw_json);
                let _=req.reply_tx.send(resp);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn bridge_host(&self,history:bool)->crate::mcp::McpServer {
        let mut srv=crate::mcp::McpServer::new(self.proj.clone());
        srv.live_editor=true;
        srv.cur_level=self.level();
        srv.selected=self.sel.iter().copied().collect();
        srv.run=self.run_record.clone();
        srv.file=self.file.clone();
        srv.cur_view=self.cur_view;
        srv.dirty=self.dirty;
        srv.running=self.autobim.running;
        if history {srv.set_stacks(self.undo_stack.clone(),self.redo_stack.clone());}
        srv
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn bridge_request(&mut self,raw:&str)->Option<String>{
        let mut srv=self.bridge_host(true);
        let resp=srv.handle_json_str(raw).map(|v|v.to_string());
        self.finish_bridge(raw,srv,resp)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn finish_bridge(&mut self,raw:&str,mut srv:crate::mcp::McpServer,resp:Option<String>)->Option<String>{
        let tool=crate::mcp::request_tool(raw);
        let success=resp.as_deref().and_then(|s|serde_json::from_str::<serde_json::Value>(s).ok()).is_some_and(|v|v["result"]["isError"]==false);
        if !success||!matches!(tool.as_deref().and_then(crate::mcp::effect),Some(crate::mcp::Effect::Edit|crate::mcp::Effect::Project)){return resp;}
        if tool.as_deref()==Some("save_project"){self.dirty=srv.dirty;return resp;}
        let (undo, redo) = srv.take_stacks();
        // Failed or empty history operations and unchanged or rejected opens preserve
        // the merge boundary, selection and dirty state as well as the lists.
        if matches!(tool.as_deref(), Some("undo" | "redo" | "load_project")) && !srv.replaced && srv.moved.is_none() {
            self.undo_stack = undo;
            self.redo_stack = redo;
            return resp;
        }

        let same_run = match (&srv.run, &self.run_record) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        // A whole replacement also swaps views and the identity of every CAD link.
        let changed = srv.replaced || !same_content(&srv.proj, &self.proj) || !same_run || srv.file != self.file;
        // 2c records-0: judged by what the tool did, not by its name: a whole new
        // project (a new model, an IFC, a file, the undo or redo of one) is swapped in
        // like a file the App opens, with its own path (none for a new model)
        let whole = srv.replaced;
        let opened = whole && tool.as_deref() == Some("load_project");
        // the lists first: swapping a project keeps the links they can bring back
        self.undo_stack = undo;
        self.redo_stack = redo;
        if changed {
            self.undo_seq+=1;
            let delta=crate::planscript::compute_delta(&self.proj,&srv.proj);
            if whole {
                self.swap_project(srv.proj, srv.file);
            } else {
                let picks = self.drawing_picks();
                self.proj = srv.proj;
                self.cur_view = srv.cur_view;
                if let Some(map) = &srv.moved {
                    self.follow_drawings(picks);
                    self.levels_moved(map);
                }
            }
            self.run_record = srv.run;
            self.after_restore();
            self.levels_changed();
            if opened {
                self.dirty = srv.dirty;
            }
            self.cmdbar.push_echo(crate::planscript::EchoSource::Ai, format!("MCP {} +{} / ~{} / -{}",tool.as_deref().unwrap_or_default(),delta.added.len(),delta.modified.len(),delta.deleted.len()),false);
        }
        if !whole && tool.as_deref()==Some("run_planscript") {
            self.focus_script_level(srv.cur_level);
        }
        if !whole && (srv.dropped_history || srv.moved.is_some()) {
            self.prune_uploads();
        }
        let ids: BTreeSet<u64> = self.proj.elements.iter().map(|e| e.id).collect();
        self.sel = srv.selected.into_iter().filter(|i| ids.contains(i)).collect();
        resp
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
        // the start-up sample is a model of its own (5A-1 review A1)
        let mut proj = crate::sample::sample_project();
        proj.ensure_guid();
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
            heat: None,
            view3d_name: "{3D}".into(),
            active_pane: Pane::Plan,
            maximized: None,
            split: 0.5,
            show_props: true,
            show_browser: true,
            schedule: None,
            sched_level: None,
            undo_seq: 0,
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
            bcf: Default::default(),
            mepeng: Default::default(),
            autobim: Default::default(),
            revdiff: Default::default(),
            defaults: Defaults::default(),
            status: String::new(),
            measure: None,
            key_buf: String::new(),
            file: None,
            file_requests: Default::default(),
            run_record: None,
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
            shown3d: None,
            shown3d_info: Default::default(),
            box_ui: Default::default(),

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
        self.push_entry(crate::model::UndoEntry::Elements(self.proj.elements.clone(), self.proj.next_id));
    }

    /// Push one undo step (the list keeps 200), clear redo, count the step (2c 3.4) and
    /// mark the project unsaved.
    pub fn push_entry(&mut self, e: crate::model::UndoEntry) {
        let whole = matches!(e, crate::model::UndoEntry::Whole(..));
        let dropped = e.push_on(&mut self.undo_stack, &mut self.redo_stack);
        if whole || dropped {
            self.prune_uploads();
        }
        self.undo_seq += 1;
        self.dirty = true;
    }

    /// Is an edit of `field` of `ids` at `now` (s) one step with the last edit (undo-spec
    /// 1.3)? The mark goes to `last_edit` once the edit's step is pushed.
    pub fn joins_last_edit(&self, field: &str, ids: Vec<u64>, now: f64) -> (bool, crate::undo::EditMark) {
        let mark = crate::undo::EditMark { field: field.to_string(), ids, seq: self.undo_seq, beside: crate::undo::beside_steps(&self.proj), time: now };
        (self.last_edit.as_ref().is_some_and(|l| l.joins(&mark)), mark)
    }

    /// Mark the model as changed (redraw derived data).
    pub fn changed(&mut self) {
        self.rev += 1;
    }

    /// Move the old model into the return step without copying its elements.
    /// The caller must put this step on its stack before collecting uploads.
    fn exchange_whole(&mut self, p: Project, file: Option<PathBuf>, record: Option<std::sync::Arc<crate::autobim::RunRecord>>) -> crate::model::UndoEntry {
        let old_file = self.file.take();
        let old_run = self.run_record.take();
        let old = self.exchange_project(p, file);
        self.run_record = record;
        self.dirty = true;
        crate::model::UndoEntry::Whole(Box::new(old), old_file, old_run)
    }

    /// Finish the transfer before deciding which browser uploads are unreachable.
    fn restore_entry(&mut self, e: crate::model::UndoEntry, undo: bool) -> bool {
        use crate::model::{UndoEntry, UndoSide};
        let back = match e {
            UndoEntry::Whole(p, file, rec) => self.exchange_whole(*p, file, rec),
            e => {
                let map = e.map(&self.proj);
                let picks = self.drawing_picks();
                let side = UndoSide { cur_view: &mut self.cur_view, run: &mut self.run_record };
                let back = match e.try_swap_into(&mut self.proj, side) {
                    Ok(back) => back,
                    Err(entry) => {
                        if undo { self.undo_stack.push(entry); } else { self.redo_stack.push(entry); }
                        self.status = t("도면 또는 물량이 달라 이 단계를 복원하지 못했습니다. 이력은 유지됩니다.",
                            "The drawing or quantity changed. This step could not be restored. History was kept.").into();
                        return false;
                    }
                };
                self.follow_drawings(picks);
                if matches!(back, UndoEntry::Quantity(..)) {
                    self.dirty = true;
                    self.changed();
                    self.cadqty.pick = None;
                } else {
                    self.levels_moved(&map);
                    self.after_restore();
                    self.levels_changed();
                }
                back
            }
        };
        let drawings = !matches!(back, UndoEntry::Elements(..) | UndoEntry::Quantity(..));
        if undo {
            self.redo_stack.push(back);
        } else {
            self.undo_stack.push(back);
        }
        if drawings {
            self.prune_uploads();
        }
        self.undo_seq += 1;
        true
    }

    pub fn undo(&mut self) {
        if let Some(e) = self.undo_stack.pop() {
            if !self.restore_entry(e, true) { return; }
            self.cadqty.built = false;
            self.status = t("실행 취소했습니다.", "Undone.").into();
        }
    }

    pub fn redo(&mut self) {
        if let Some(e) = self.redo_stack.pop() {
            if !self.restore_entry(e, false) { return; }
            self.status = t("다시 실행했습니다.", "Redone.").into();
        }
    }


    /// Apply a whole new project as one undo step (automatic design): the old project,
    /// its path and its run record go on the undo stack; the result is unsaved and
    /// keeps `record`.
    pub fn apply_whole_project(&mut self, p: Project, keep_file: bool, record: Option<std::sync::Arc<crate::autobim::RunRecord>>) {
        let file = if keep_file { self.file.clone() } else { None };
        let e = self.exchange_whole(p, file, record);
        self.push_entry(e);
    }

    /// After the number of storeys may have changed (2c 3.3): the schedule's storey, the
    /// view shown and the selection only keep what still exists; a schedule storey that
    /// is gone becomes all levels.
    pub fn levels_changed(&mut self) {
        let n = self.proj.levels.len();
        if self.sched_level.is_some_and(|l| l >= n) {
            self.sched_level = None;
        }
        if self.cur_view >= self.proj.views.len() {
            self.cur_view = 0;
        }
        let ids: BTreeSet<u64> = self.proj.elements.iter().filter(|e| e.level < n).map(|e| e.id).collect();
        self.sel.retain(|i| ids.contains(i));
        self.temp_hidden.retain(|i| ids.contains(i));
    }

    /// The storey numbers the windows hold follow the storeys that were added or removed
    /// (undo-spec 1.1): a choice of a storey that is gone becomes all levels (none).
    fn levels_moved(&mut self, map: &crate::undo::LevelMap) {
        let m = &mut self.mepeng;
        for l in [&mut self.sched_level, &mut self.aibom.level, &mut m.hydro_cfg.level, &mut m.tray_cfg.level] {
            *l = l.and_then(|l| map.get(l));
        }
        m.last_bwo.retain_mut(|o| map.get(o.level).map(|l| o.level = l).is_some());
        // these name one storey: the one now in the place of one that is gone
        let near = |l: &mut usize| *l = map.get(*l).unwrap_or((*l).min(map.to.saturating_sub(1)));
        near(&mut m.riser_from);
        near(&mut m.riser_to);
        if let Some(d) = self.cad_import.as_mut() {
            near(&mut d.level);
        }
        // the automatic BIM window on the open model: a new storey on top instead of one
        // that is gone
        let rb = &mut self.autobim.rb;
        if rb.base == Some(crate::brief::BriefBase::Current) {
            let b = &mut rb.brief;
            for l in std::iter::once(&mut b.level).chain(b.tie_ins.iter_mut().map(|t| &mut t.level)).chain(b.external_obstacles.iter_mut().map(|o| &mut o.level)) {
                *l = map.get(*l).unwrap_or(map.to);
            }
        }
    }

    /// Remove storey `i` as one undo step (2c 3.2): with it the elements, views,
    /// underlays and CAD quantities on it; the run record's storeys move with the model
    /// (a run with none left is dropped).
    pub fn remove_level(&mut self, i: usize) {
        let n = self.proj.levels.len();
        if i >= n || n < 2 {
            return;
        }
        let map = crate::undo::LevelMap::removed(n, i);
        let snap = crate::model::ModelSnap { at: i, ..crate::model::ModelSnap::of(&self.proj, self.run_record.clone()) };
        self.push_entry(crate::model::UndoEntry::Model(Box::new(snap)));
        let gone: Vec<String> = [(t("밑그림", "drawings"), self.proj.underlays.iter().filter(|u| u.level == i).count()), (t("CAD 물량", "CAD quantities"), self.proj.cad_qty.iter().filter(|q| q.level == i).count())]
            .into_iter()
            .filter(|x| x.1 > 0)
            .map(|(what, n)| format!("{what} {n}{}", t("개", "")))
            .collect();
        if !gone.is_empty() {
            self.status = format!("'{}' {} {}", self.proj.level_name(i), t("층과 함께 빠졌습니다 (Ctrl+Z로 되돌리기):", "was deleted with what is on it (Ctrl+Z to undo):"), gone.join(", "));
        }
        let seen = self.proj.view_place(self.cur_view);
        let picks = self.drawing_picks();
        self.proj.remove_level(i);
        self.follow_drawings(picks);
        self.cur_view = self.proj.view_after(seen, &map);
        self.run_record = self.run_record.as_deref().and_then(|r| r.without_level(i)).map(std::sync::Arc::new);
        self.levels_moved(&map);
        self.levels_changed();
        self.changed();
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

    /// 5B: which elements are hidden for a while (not only how many): the pictures and
    /// results that leave them out change when another one is hidden.
    pub fn hidden_stamp(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.temp_hidden.len().hash(&mut h);
        for id in &self.temp_hidden {
            id.hash(&mut h);
        }
        h.finish()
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
            Purpose::OpenProject(id) => {
                if self.file_requests.open == Some(id) {
                    self.file_requests.open = None;
                    self.load_bytes(&p.name, p.path, &p.bytes);
                }
            }
            Purpose::ImportCad(id) => {
                if self.file_requests.import == Some(id) {
                    self.file_requests.import = None;
                    self.import_cad_bytes(&p.name, p.path.as_deref(), &p.bytes);
                }
            }
            Purpose::CadRelink(id) => self.finish_cad_relink(id, &p.name, p.path.as_deref(), &p.bytes),
            Purpose::Parts => self.import_parts(&p.name, &p.bytes),
            Purpose::Nwd => self.import_nwd_bytes(&p.name, p.path.as_deref(), p.bytes),
            Purpose::NwdRelink(i) => self.relink_nwd(i, &p.name, p.path.as_deref(), p.bytes),
            Purpose::Bcf => self.open_bcf(&p.name, &p.bytes),
            Purpose::Ifc => self.open_ifc(&p.name, &p.bytes),
        }
    }

    /// Save bytes (desktop: save dialog; browser: download). Returns where it went.
    /// Stage 5 O8: what the OpenBIM window asked for.
    pub fn openbim_action(&mut self, a: crate::openbim::OpenBimAction) {
        use crate::openbim::OpenBimAction as A;
        match a {
            // like the project name: no undo step, the project is unsaved
            A::SetCobie(c) => {
                self.proj.cobie = c;
                self.dirty = true;
            }
            A::ExportCobie => {
                self.proj.ensure_guid();
                let on = crate::openbim::cobie_created_on_now();
                let name = self.proj.name.clone();
                let (summary, _) = crate::openbim::export_cobie24_json(&self.proj, &name, &on);
                match crate::openbim::export_cobie24_zip(&self.proj, &name, &on) {
                    Ok(zip) => {
                        let file = format!("{}-cobie.zip", crate::parts::safe_file_name(&name));
                        if self.save_file(t("COBie 2.4 내보내기", "Export COBie 2.4"), &file, ("ZIP", &["zip"]), &zip).is_some() {
                            // the last contact is the start value of a new project
                            self.settings.cobie = self.proj.cobie.clone();
                            self.save_settings();
                        }
                    }
                    Err(e) => self.status = format!("{} {e}", t("COBie ZIP을 만들지 못함:", "Could not make the COBie ZIP:")),
                }
                // the summary holds counts and cell names only, never the email
                self.openbim.last_status = summary.line();
            }
            A::ExportBcf => {
                self.proj.ensure_guid();
                let card = crate::autobim::score_current(&self.proj, self.run_record.as_deref());
                let name = crate::parts::safe_file_name(&self.proj.name);
                let issues = crate::openbim::issues_from_defects(&self.proj, &card.defects, &format!("{name}.ifc"));
                let cut = crate::openbim::bcf_cut_note(card.defects.len());
                self.save_bcf(&issues, &format!("{name}-issues.bcfzip"));
                self.openbim.last_status = cut.unwrap_or_else(|| format!("{} {}", t("BCF 이슈", "BCF issues"), issues.len()));
            }
            A::OpenBcf => {
                if let Some(r) = crate::platform::pick(Purpose::Bcf, t("BCF 열기", "Open BCF"), ("BCF", &["bcfzip", "bcf"])) {
                    self.file_opened(r);
                }
            }
            A::OpenIfc => {
                if !self.confirm_discard() {
                    return;
                }
                if let Some(r) = crate::platform::pick(Purpose::Ifc, t("IFC 열기", "Open IFC"), ("IFC", &["ifc"])) {
                    self.file_opened(r);
                }
            }
            A::ExportIfc => {
                self.proj.ensure_guid();
                let name = crate::parts::safe_file_name(&self.proj.name);
                let ifc = crate::openbim::export_ifc4(&self.proj, &self.proj.name);
                self.save_file(t("IFC4 내보내기", "Export IFC4"), &format!("{name}.ifc"), ("IFC", &["ifc"]), ifc.as_bytes());
            }
            A::ShowIssue(i, v) => self.show_bcf_issue(i, v),
            A::ExportBcfView => {
                self.proj.ensure_guid();
                let name = crate::parts::safe_file_name(&self.proj.name);
                // the height of the 3D view last drawn (the 3D view has no size before)
                let h = self.marks.get("view3d").map_or(600.0, |r| r.height());
                let picked: Vec<u64> = self.sel.iter().copied().collect();
                let issue = crate::openbim::issue_of_view(&self.proj, &self.cam3d, h, &picked, &format!("{name}.ifc"));
                self.save_bcf(&[issue], &format!("{name}-view.bcfzip"));
                self.openbim.last_status = format!("{} {}", t("현재 3D 시점, 고른 요소", "Current 3D view, picked elements"), picked.len());
            }
        }
    }

    /// Stage 5 O10: read a BCF file and list its issues in the OpenBIM window.
    pub fn open_bcf(&mut self, name: &str, bytes: &[u8]) {
        match read_guarded(|| {
            #[cfg(test)]
            if bytes == TEST_PANIC {
                panic!("test fault");
            }
            crate::openbim::import_bcf(bytes)
        }) {
            Ok(imp) => {
                self.status = format!("{} {name}: {} {}", t("BCF를 읽었습니다:", "Read the BCF:"), t("이슈", "issues"), imp.topics.len());
                self.bcf = crate::openbim::BcfState { file: name.to_string(), import: Some(imp), picked: None, notes: vec![] };
                self.openbim.open = true;
            }
            Err(e) => self.status = format!("{} {e}", t("BCF를 읽지 못함:", "Could not read the BCF:")),
        }
    }

    /// Stage 5 O10: open an IFC file as the project (the caller asked first).
    pub fn open_ifc(&mut self, name: &str, bytes: &[u8]) {
        match read_guarded(|| {
            #[cfg(test)]
            if bytes == TEST_PANIC {
                panic!("test fault");
            }
            crate::openbim::import_ifc(&String::from_utf8_lossy(bytes))
        }) {
            Ok(mut p) => {
                if p.name.trim().is_empty() {
                    p.name = name.trim_end_matches(".ifc").to_string();
                }
                self.replace_project(p, None);
                // read from IFC: not saved as a project yet
                self.dirty = true;
                self.status = format!("{} {name}", t("IFC를 열었습니다:", "Opened the IFC:"));
            }
            Err(e) => self.status = format!("{} {e}", t("IFC를 열 수 없습니다:", "Could not open the IFC:")),
        }
    }

    /// Stage 5 O10 (8): pick the elements of BCF issue `i`, go to their level plan
    /// and set the 3D camera of viewpoint `v`.
    pub fn show_bcf_issue(&mut self, i: usize, v: usize) {
        let Some(topic) = self.bcf.import.as_ref().and_then(|b| b.topics.get(i)).cloned() else { return };
        let (found, notes) = crate::openbim::bcf_attach(&self.proj, &topic, v);
        self.bcf.picked = Some((i, v));
        self.bcf.notes = notes.clone();
        self.sel.clear();
        self.nwv.sel.clear();
        self.sel.extend(found.iter().copied());
        if let Some(level) = found.first().and_then(|&id| self.proj.get(id)).map(|e| e.level) {
            if self.level() != level {
                let disc = self.view().disc;
                let views = &self.proj.views;
                if let Some(k) = views.iter().position(|w| w.level == level && !w.ceiling && w.disc == disc).or_else(|| views.iter().position(|w| w.level == level && !w.ceiling)) {
                    self.cur_view = k;
                }
            }
        }
        let found_box = crate::openbim::bcf_elements_box(&self.proj, &found);
        let mut notes = notes;
        let mut cam_ok = false;
        if let Some(cam) = topic.viewpoints.get(v).and_then(|w| w.camera.as_ref()) {
            let r = self.marks.get("view3d").copied().unwrap_or(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)));
            let c = crate::openbim::cam3d_of_bcf(cam, found_box, r.width(), r.height());
            // 5B-1 (review 2): a viewpoint camera with values that are not numbers, or
            // infinite, would break the 3D view and the plan: the cameras stay.
            let p = c.target;
            if ![c.yaw, c.pitch, c.scale, p.x, p.y, p.z].iter().all(|v| v.is_finite()) {
                notes.push(t("시점 카메라 값이 숫자가 아니라 화면을 옮기지 않음", "The viewpoint camera is not a number: the view did not move").into());
            } else if let Some((lo, hi)) = self.model_bounds_all() {
                // 5B-1 (review 3): a viewpoint from which the model is off the screen (geo
                // coordinates, far away) would leave an empty view: the cameras stay. What
                // counts is the picture, not the target: a view from 30 m outside looks in.
                if crate::view3d::sees_box(&c, r, lo, hi) {
                    self.cam3d = c;
                    self.cam3d_init = true;
                    self.plan_cam.center = crate::model::p2(p.x, p.y);
                    self.plan_cam_init = true;
                    cam_ok = true;
                } else {
                    notes.push(t("이 시점에서는 모델이 화면에 들어오지 않아 화면을 옮기지 않음", "The model is not in the picture of this viewpoint: the view did not move").into());
                }
            } else if self.section_box.enabled && found_box.is_none() {
                // no model at all: nothing to look at and nothing the target can be in
                notes.push(t(FAR_FROM_MODEL.0, FAR_FROM_MODEL.1).into());
            } else {
                notes.push(t("이 시점에서는 모델이 화면에 들어오지 않아 화면을 옮기지 않음", "The model is not in the picture of this viewpoint: the view did not move").into());
            }
        }
        // 5B V7 (review, must 1): like the clash and NWD paths, the section box opens
        // far enough to show the issue: its elements, or else the viewpoint's target.
        // 5B-1 (review 2): a viewpoint alone opens the box only when its target is in the
        // model (what is shown and the linked models, 500 mm round); a point far off (geo
        // coordinates) would make the box huge and the user's box would be gone.
        if self.section_box.enabled {
            let tg = self.cam3d.target;
            match found_box {
                Some((lo, hi)) => {
                    self.section_box.grow_to(lo, hi);
                }
                None if cam_ok => {
                    // 5B-1 (review 3): the model is every level's elements (shown or not) and
                    // the linked models; a target on a hidden level opens the box and says so
                    let p = [tg.x, tg.y, tg.z];
                    if self.in_model_range(p) {
                        self.section_box.grow_to(p, p);
                        if !self.view_bounds_3d().is_some_and(|(lo, hi)| in_range(p, lo, hi)) {
                            notes.push(t("시점의 목표점이 지금 보이는 요소 밖에 있음", "The viewpoint's target is away from what is shown").into());
                        }
                    } else {
                        notes.push(t(FAR_FROM_MODEL.0, FAR_FROM_MODEL.1).into());
                    }
                }
                None => {}
            }
        }
        self.bcf.notes = notes.clone();
        let mut s = topic.title.chars().take(60).collect::<String>();
        for n in notes {
            s.push_str(&format!(" ({n})"));
        }
        self.status = s;
    }

    fn save_bcf(&mut self, issues: &[crate::openbim::BcfIssue], file: &str) {
        match crate::openbim::export_bcf_zip(issues) {
            Ok(zip) => {
                self.save_file(t("BCF 2.1 내보내기", "Export BCF 2.1"), file, ("BCF", &["bcfzip", "bcf"]), &zip);
            }
            Err(e) => self.status = format!("{} {e}", t("BCF 파일을 만들지 못함:", "Could not make the BCF file:")),
        }
    }

    pub fn save_file(&mut self, title: &str, default_name: &str, filter: crate::platform::Filter, bytes: &[u8]) -> Option<String> {
        self.file_saved(crate::platform::save(title, default_name, filter, None, bytes))
    }

    fn file_saved(&mut self, result: Result<Option<String>, String>) -> Option<String> {
        match result {
            Ok(Some(w)) => {
                self.status = format!("{} {}", if crate::platform::WEB { t("내려받았습니다:", "Downloaded:") } else { t("저장했습니다:", "Saved:") }, w);
                Some(w)
            }
            Ok(None) => {self.status=t("저장하지 않음","Not saved").into(); None},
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

    pub(crate) fn replace_project(&mut self, mut p: Project, file: Option<PathBuf>) {
        // Stage 5 O1: a new or sample project gets its own GUID.
        p.ensure_guid();
        // nothing can bring the old project back: its link files are let go (undo-8)
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.proj.nwlinks.clear();
        self.swap_project(p, file);
        self.dirty = false;
    }

    /// Show another project in place of this one (views, tools and check results are
    /// reset); the undo stacks and `dirty` are left to the caller.
    pub(crate) fn swap_project(&mut self, p: Project, file: Option<PathBuf>) {
        self.exchange_project(p, file);
        self.prune_uploads();
        // 5B V6: a box and colours made for the other project would hide or mislead
        self.section_box = SectionBox::default();
        self.heatmap_mode = HeatmapMode::None;
        self.box_ui = Default::default();
    }


    /// The outgoing project may still be on its way to the other history stack.
    fn exchange_project(&mut self, mut p: Project, file: Option<PathBuf>) -> Project {
        // 5A-1 review A1: every project the editor holds has a GUID (a generated one
        // may come without), so the MCP bridge's copies all export the same GlobalIds.
        p.ensure_guid();
        let old = std::mem::replace(&mut self.proj, p);
        self.file = file;
        // a new or opened project has no run of its own (callers that restore one set it)
        self.run_record = None;
        self.sel.clear();
        self.temp_hidden.clear();
        self.cur_view = 0;

        self.plan_cam_init = false;
        self.cam3d_init = false;
        self.tool = Tool::Select;
        self.pts.clear();
        self.drag = None;
        self.cad_import = None;
        // A whole-project swap also ends the document lifetime of all outstanding file reads.
        self.file_requests = Default::default();
        self.cad.placed.clear();
        self.cadqty = Default::default();
        self.cad_scale = Default::default();
        self.dxf = Default::default();
        self.parts_ui = Default::default();
        // studio-18: the files of links that undo or redo can bring back stay read; the
        // project being replaced is one of them (2c 3.5)
        let mut keep: std::collections::HashSet<String> = self.proj.nwlinks.iter().chain(&old.nwlinks).map(|l| l.path.clone()).collect();
        for e in self.undo_stack.iter().chain(&self.redo_stack) {
            if let crate::model::UndoEntry::Whole(p, ..) = e {
                keep.extend(p.nwlinks.iter().map(|l| l.path.clone()));
            }
        }
        self.nw.clear_keeping(&keep);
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
        // studio-10: results worked out on the other project, and what was being typed
        self.mepeng.hydro_report = None;
        self.mepeng.tray_report = None;
        self.mepeng.last_crossing = None;
        self.mepeng.last_bwo.clear();
        self.mepeng.pending_before = None;
        self.levels_changed();
        self.text_input = None;
        self.last_edit = None;
        crate::parts::sync(&self.proj.parts);
        self.changed();
        old
    }

    /// Apply a finished automatic design (4.2, studio-2, studio-5; 2c 3.1, 4.2). A
    /// `새 모델` result replaces the whole project (`Whole` undo step, no check). A
    /// `현재 모델` result is refused when the elements, storeys or prices moved on since
    /// the run started; it changes only the model part (`Model` undo step), keeps the
    /// views and their settings and adds views for new storeys.
    pub fn apply_run_result(&mut self, project: Project, on_current: bool, start: Option<&Project>, record: std::sync::Arc<crate::autobim::RunRecord>) -> Result<(), String> {
        if !on_current {
            self.apply_whole_project(project, false, Some(record));
            self.after_apply();
            return Ok(());
        }
        if start.is_some_and(|s| !s.same_model(&self.proj)) {
            return Err(t(
                "자동 설계를 시작한 뒤 현재 모델이 바뀌어 결과를 적용하지 않았습니다. 다시 실행해 주세요.",
                "The model changed after the automatic design started, so the result was not applied. Run it again.",
            )
            .to_string());
        }
        // 1.1: on the current model the earlier runs stay in the record
        let record = std::sync::Arc::new(std::sync::Arc::unwrap_or_clone(record).finish());
        let had = start.unwrap_or(&self.proj).underlays.len();
        let e = self.proj.take_model(project, had, self.run_record.clone());
        self.push_entry(e);
        self.run_record = Some(record);
        let ids: BTreeSet<u64> = self.proj.elements.iter().map(|e| e.id).collect();
        self.sel.retain(|i| ids.contains(i));
        self.levels_changed();
        self.after_apply();
        Ok(())
    }

    /// After a run was applied: show the plan view of its first storey (2c 4.3).
    fn after_apply(&mut self) {
        if let Some(first) = self.run_record.as_ref().and_then(|r| r.levels.lowest()) {
            if let Some(v) = self.proj.views.iter().position(|v| v.level == first && !v.ceiling) {
                self.cur_view = v;
            }
        }
        self.changed();
    }

    /// The Levels window changed the storeys from `levels`/`views` (or is about to add
    /// one, `structural`): one undo step of the model part, edits of the same cell in a
    /// row being one step; unsaved and changed (studio-11, undo-spec 1.3).
    pub fn record_level_edit(&mut self, levels: Vec<crate::model::Level>, views: Vec<crate::model::ViewDef>, structural: bool) {
        // the cells that changed: name, elevation and height of each storey
        let cells = |l: &crate::model::Level| [l.name.clone(), l.elev.to_bits().to_string(), l.height.to_bits().to_string()];
        let edited: Vec<u64> = (0u64..).zip(levels.iter().flat_map(cells).zip(self.proj.levels.iter().flat_map(cells))).filter(|(_, (a, b))| a != b).map(|x| x.0).collect();
        if edited.is_empty() && !structural {
            return;
        }
        // (however long one cell takes: the window has no clock)
        let (joins, mark) = self.joins_last_edit("levels", edited, 0.0);
        if structural || !joins {
            let snap = crate::model::ModelSnap { levels, views, ..crate::model::ModelSnap::of(&self.proj, self.run_record.clone()) };
            self.push_entry(crate::model::UndoEntry::Model(Box::new(snap)));
        }
        self.dirty = true;
        self.changed();
        self.last_edit = (!structural).then(|| crate::undo::EditMark { seq: self.undo_seq, ..mark });
    }

    /// One undo step from `before` to the project now, when something changed (the MEP
    /// window's buttons, studio-11); marks the project unsaved and changed.
    pub fn push_undo_from(&mut self, before: &Project) {
        let elements = serde_json::to_string(&before.elements).ok() != serde_json::to_string(&self.proj.elements).ok();
        if let Some(e) = crate::model::UndoEntry::for_change(before, &self.proj, elements, self.cur_view, self.run_record.clone()) {
            self.push_entry(e);
            self.levels_changed();
            self.changed();
        }
    }

    pub fn open_project(&mut self) {
        if !self.confirm_discard() {
            return;
        }
        // a Navisworks model can be opened too: it asks what to do with it
        let filter: crate::platform::Filter = (t("PlanBOM 프로젝트 또는 NWD 모델", "PlanBOM project or NWD model"), &["pbom", "json", "nwd", "nwc"]);
        let id = self.file_requests.start_open();
        if let Some(r) = crate::platform::pick(Purpose::OpenProject(id), t("프로젝트 열기", "Open project"), filter) {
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
        match crate::model::read_project_report(bytes) {
            Ok((mut p,lost)) => {
                if let Some(path) = &path {
                    self.note_recent(path);
                }
                // the file that is open, as it is now: nothing to undo or lose (tests-20)
                p.web_file = path.is_none().then(|| name.to_string());
                if path == self.file && (path.is_some() || self.proj.web_file == p.web_file) && same_as_file(&self.proj, &p) {
                    self.dirty = false;
                } else {
                    self.replace_project(p, path);
                }
                self.status = format!("{} {}", t("열었습니다:", "Opened:"), name);
                if lost { self.status.push_str(crate::model::RUN_WARNING);self.file=None;self.dirty=true; }
            }
            Err(e) => {
                self.status = format!("{} {}", t("파일을 열 수 없습니다:", "Could not open the file:"), e);
            }
        }
    }

    pub fn save_project(&mut self, save_as: bool) {
        let text = match self.proj.as_saved(serde_json::to_string_pretty) {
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
                if crate::platform::WEB && self.proj.web_file.is_none() {
                    self.proj.web_file = Some(w.clone());
                }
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
        self.poll_mcp_bridge(ctx);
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
        self.cli_approval(ctx);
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
        // after everything this frame changed or saved
        crate::platform::set_unsaved(self.dirty);
    }
}

/// The bytes that make a file reader panic in tests (5A-3).
#[cfg(test)]
const TEST_PANIC: &[u8] = b"__TEST_PANIC__";

/// 5A-3: run a file reader so that a panic inside it (a fault of the program,
/// like the one `xmlmini::unescape` had) comes back as an error, as MCP does.
/// The reader only returns what it read; the caller changes the app after it
/// returns, so a caught panic leaves the model, the selection and the undo
/// history as they were. A web build (wasm32) cannot catch a panic: it aborts
/// there, and the page has to be loaded again.
pub(crate) fn read_guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let why = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
        Err(format!("{} ({})", t("파일을 읽다가 앱 내부 오류가 났습니다. 모델은 그대로입니다.", "An internal error stopped the reading. The model is unchanged."), crate::p21::clip(&why)))
    })
}

/// Establish a usable viewport before comparing files or changing editor history.
pub(crate) fn prepare_editor_project(mut p: Project) -> Result<Project, String> {
    if p.levels.is_empty() {
        p.levels.push(Level { name: t("1층", "Level 1").into(), elev: 0.0, height: 4000.0 });
    }
    if p.views.is_empty() {
        p.make_default_views();
    }
    if let Some(view) = p.views.iter().find(|v| v.level >= p.levels.len()) {
        return Err(format!("{} {}", t("없는 층을 참조하는 뷰입니다.", "View refers to a missing level."), view.name));
    }
    if let Some(e) = p.elements.iter().find(|e| e.level >= p.levels.len()) {
        return Err(format!("{} #{} (level={})", t("없는 층을 참조하는 요소입니다.", "Element refers to a missing level."), e.id, e.level));
    }
    Ok(p)
}

/// Two projects with the same content; their views (how they are shown) are left out.
pub fn same_content(a: &Project, b: &Project) -> bool {
    let strip = |p: &Project| {
        let mut v = serde_json::to_value(p).unwrap_or_default();
        if let Some(o) = v.as_object_mut() {
            o.remove("views");
            // Read GUIDs of removed elements stay until the next save or load
            // (stage 5 O1); they are not content.
            let ids: std::collections::BTreeSet<String> = o.get("elements").and_then(|e| e.as_array()).into_iter().flatten()
                .filter_map(|e| e.get("id").map(|i| i.to_string())).collect();
            if let Some(g) = o.get_mut("ifc_guids").and_then(|g| g.as_object_mut()) {
                g.retain(|id, _| ids.contains(id));
            }
            if o.get("ifc_guids").and_then(|g| g.as_object()).is_some_and(|g| g.is_empty()) {
                o.remove("ifc_guids");
            }
        }
        v
    };
    strip(a) == strip(b)
}

/// `open` is what reading its file again gives: `read` (views and all; numbers as a file
/// keeps them).
pub(crate) fn same_as_file(open: &Project, read: &Project) -> bool {
    let mut again = serde_json::to_string(open).ok().and_then(|s| serde_json::from_str::<Project>(&s).ok());
    // Reading prunes stale read GUIDs and gives a GUID-less file one (stage 5 O1).
    if let Some(p) = again.as_mut() {
        p.prune_ifc_guids();
        if p.guid.is_empty() {
            p.guid = read.guid.clone();
        }
    }
    again.and_then(|p| serde_json::to_string(&p).ok()).is_some_and(|s| Some(s) == serde_json::to_string(read).ok())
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

#[cfg(test)]
#[path = "undo_tests.rs"]
mod undo_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// An App with no window (tests-14).
    fn headless() -> App {
        let cc = eframe::CreationContext::_new_kittest(eframe::egui::Context::default());
        App::new(&cc, Some("x.png".into()), None, None)
    }

    /// A headless App with a blank, saved project and no undo history.
    fn blank_app() -> App {
        let mut app = headless();
        app.swap_project(Project::blank(), None);
        app.undo_stack.clear();
        app.redo_stack.clear();
        app
    }

    /// 3.3, records-10, -12, 3.4: the MCP bridge judges tools by name; a run lands as one
    /// `Whole` undo entry with its record; undo brings the old model and record back;
    /// load_project drops the record; a macro keeps the selection; BIMCHECK in
    /// run_planscript scores with the record; a macro that changes nothing adds no step.
    #[test]
    fn the_mcp_bridge_carries_the_run_record() {
        let call = |app: &mut App, name: &str, args: serde_json::Value| -> serde_json::Value {
            let raw = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }).to_string();
            let v: serde_json::Value = serde_json::from_str(&app.bridge_request(&raw).expect("reply")).unwrap();
            serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{name}: {v}"))).unwrap()
        };
        let mut app = blank_app();
        // a name with `undo` in it is not an undo (Gyundong)
        let r = call(&mut app, "run_autonomous_bim", serde_json::json!({ "brief": { "preset": "office", "project_name": "Gyundong", "budget_krw": 1e8 } }));
        assert_eq!(r["verdict"], "미달");
        let rec = app.run_record.clone().expect("record in the App");
        assert_eq!(rec.brief.brief.project_name, "Gyundong");
        assert!(app.proj.elements.len() > 100);
        assert!(matches!(app.undo_stack.last(), Some(crate::model::UndoEntry::Whole(_, _, None))));
        // BIMCHECK through run_planscript scores with the record (budget 1억: 미달)
        let r = call(&mut app, "run_planscript", serde_json::json!({ "script": "BIMCHECK" }));
        assert!(r["messages"][0]["message"].as_str().unwrap().contains("미달"), "{r}");
        // a macro keeps the selection; one that changes nothing adds no undo step
        let id = app.proj.elements.iter().find(|e| matches!(e.kind, Kind::Wall { .. })).unwrap().id;
        app.sel = [id].into_iter().collect();
        let steps = app.undo_stack.len();
        let r = call(&mut app, "run_auto_bim_macro", serde_json::json!({ "macro": "auto_sleeves", "level": 0 }));
        assert_eq!(r["changed"], false, "{r}");
        assert!(r["summary"].as_str().unwrap().contains("바뀐 것 없음"));
        assert_eq!(app.undo_stack.len(), steps);
        assert!(app.sel.contains(&id));
        // undo: the blank model and no record; redo: the run and its record
        call(&mut app, "undo", serde_json::json!({}));
        assert!(app.proj.elements.is_empty() && app.run_record.is_none());
        call(&mut app, "redo", serde_json::json!({}));
        assert!(app.run_record.as_ref().is_some_and(|r| std::sync::Arc::ptr_eq(r, &rec)));
        // load_project drops the record
        let dir = std::env::temp_dir().join(format!("planbom-bridge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.planbom");
        std::fs::write(&path, serde_json::to_string(&Project::blank()).unwrap()).unwrap();
        // 2c records-2: not over unsaved work; once saved, it opens as one undo step
        app.dirty = false;
        call(&mut app, "load_project", serde_json::json!({ "path": path.to_string_lossy() }));
        assert!(app.run_record.is_none() && app.proj.elements.is_empty());
        assert_eq!(app.file.as_deref(), Some(path.as_path()));
        assert!(!app.dirty, "a file just opened is saved");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Frames of the App with no window, drawn to a picture (stage 5: screens are
    /// checked from PNGs); the picture holds the last frame.
    pub(crate) fn shot(app: &mut App, w: f32, h: f32, frames: usize) -> crate::uipng::Shot {
        let ctx = eframe::egui::Context::default();
        crate::theme::setup_fonts(&ctx);
        crate::theme::apply_style(&ctx);
        let mut f = eframe::Frame::_new_kittest();
        let mut shot = crate::uipng::Shot::new(w as usize, h as usize);
        for _ in 0..frames {
            let out = ctx.run(crate::uipng::input(w, h), |ctx| <App as eframe::App>::update(app, ctx, &mut f));
            shot.clear();
            shot.draw(&ctx, out);
        }
        shot
    }

    /// Stage 5 O8: the COBie contact is entered in the OpenBIM window; a wrong address
    /// is flagged there (orange text) and applying the contact is one undo step.
    #[test]
    fn o8_openbim_window_takes_the_cobie_contact() {
        let mut app = blank_app();
        app.start.open = false;
        app.openbim.open = true;
        app.proj.cobie.email = "not-an-address".into();
        let bad = shot(&mut app, 1280., 860., 3);
        bad.save("o8-openbim-bad-email.png");
        app.proj.cobie.email = "a@example.com".into();
        let good = shot(&mut app, 1280., 860., 3);
        good.save("o8-openbim-contact.png");
        // the ribbon has orange icons of its own: the warning adds to them
        let orange = |[r, g, b]: [u8; 3]| r as i32 - g as i32 > 40 && g as i32 - b as i32 > 20 && r > 120;
        let (b, g) = (bad.count_by(orange), good.count_by(orange));
        assert!(b >= g + 100, "the warning is drawn only for a wrong address: {b} {g}");
        assert!(good.count([0, 0, 0], 90, None) > 2000, "text is drawn");
        let mut c = app.proj.cobie.clone();
        c.site_name = "S".into();
        let undo = app.undo_stack.len();
        app.dirty = false;
        app.openbim_action(crate::openbim::OpenBimAction::SetCobie(c.clone()));
        // like the project name: kept with the project, no undo step, unsaved
        assert_eq!((app.proj.cobie.clone(), app.undo_stack.len(), app.dirty), (c, undo, true));
        let saved: Project = serde_json::from_str(&serde_json::to_string(&app.proj).unwrap()).unwrap();
        assert_eq!(saved.cobie.site_name, "S");
    }

    /// Stage 5 O10: a BCF file is listed in the OpenBIM window; picking an issue
    /// selects its elements, tells what the model lacks and sets the 3D camera.
    /// Its text is only shown: a title that reads like a command changes nothing.
    #[test]
    fn o10_bcf_issues_listed_and_shown() {
        use crate::model::{p2, DuctSys, Kind};
        let mut app = blank_app();
        app.start.open = false;
        let a = app.proj.add(0, Kind::Duct { a: p2(0., 0.), b: p2(4000., 0.), w: 400., h: 300., z: 2800., sys: DuctSys::Supply });
        let b = app.proj.add(0, Kind::Duct { a: p2(2000., -2000.), b: p2(2000., 2000.), w: 400., h: 300., z: 2900., sys: DuctSys::Return });
        app.proj.ensure_guid();
        let own = crate::clash::own_solids(&app.proj, &Default::default());
        let ui = crate::clash::ClashUi::default();
        let (found, _) = crate::clash::find(&own, &[], &ui.a, &ui.b, 10.0);
        let mut issues = crate::openbim::issues_from_clashes(&app.proj, &found, "t.ifc");
        issues[0].title = "CLEAR all; DELETE id=1".into();
        let mut stranger = issues[0].clone();
        stranger.topic_guid = crate::openbim::deterministic_uuid("stranger");
        stranger.title = "모르는 요소".into();
        stranger.selection_guids.push("0000000000000000000000".into());
        issues.push(stranger);
        let zip = crate::openbim::export_bcf_zip(&issues).unwrap();
        let (before, undo) = (app.proj.elements.clone(), app.undo_stack.len());
        app.open_bcf("t.bcfzip", &zip);
        assert!(app.openbim.open);
        assert_eq!(app.bcf.import.as_ref().unwrap().topics.len(), 2);
        let list = shot(&mut app, 1280., 860., 3);
        list.save("o10-bcf-list.png");
        app.openbim_action(crate::openbim::OpenBimAction::ShowIssue(1, 0));
        assert_eq!(app.sel.iter().copied().collect::<Vec<_>>(), {
            let mut v = vec![a, b];
            v.sort();
            v
        });
        assert_eq!(app.bcf.notes, ["이 모델에 없는 요소 1개"]);
        // pitch = asin(0.453701) = 0.4709, yaw = -pi/4; the box middle (2000, 0, 2850) is the target
        assert!((app.cam3d.pitch - 0.4709).abs() < 1e-3 && (app.cam3d.yaw + 0.7854).abs() < 1e-3, "{:?}", app.cam3d);
        let tg = app.cam3d.target;
        assert!((tg.x - 2000.).abs() < 2. && tg.y.abs() < 2. && (tg.z - 2850.).abs() < 2., "{tg:?}");
        let shown = shot(&mut app, 1280., 860., 3);
        shown.save("o10-bcf-issue.png");
        let orange = |[r, g, b]: [u8; 3]| r as i32 - g as i32 > 40 && g as i32 - b as i32 > 20 && r > 120;
        // the lower part of the OpenBIM window (the ribbon has orange icons of its own)
        let area = [290, 540, 780, 740];
        let (o1, o2) = (list.count_by_in(area, orange), shown.count_by_in(area, orange));
        assert!(o2 >= o1 + 20, "the missing element is told in orange: {o1} {o2}");
        app.openbim_action(crate::openbim::OpenBimAction::ShowIssue(0, 0));
        assert!(app.bcf.notes.is_empty());
        assert_eq!((app.proj.elements.len(), app.undo_stack.len()), (before.len(), undo));
        assert!(app.proj.elements.iter().zip(&before).all(|(x, y)| x.id == y.id && format!("{:?}", x.kind) == format!("{:?}", y.kind)));
        // the imported issues are not saved with the project
        assert!(!serde_json::to_string(&app.proj).unwrap().contains("모르는 요소"));
    }

    /// One frame of the App with no window.
    fn frame(app: &mut App) {
        let ctx = eframe::egui::Context::default();
        crate::theme::setup_fonts(&ctx);
        let mut f = eframe::Frame::_new_kittest();
        let _ = ctx.run(Default::default(), |ctx| <App as eframe::App>::update(app, ctx, &mut f));
    }

    fn bridge(app: &mut App, name: &str, args: serde_json::Value) -> serde_json::Value {
        let raw = serde_json::json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": name, "arguments": args } }).to_string();
        serde_json::from_str(&app.bridge_request(&raw).expect("reply")).unwrap()
    }

    /// 2c records-0: a new model or an IFC through MCP with any view open: no panic on
    /// the next frame, no file (Ctrl+S cannot write over the one that was open), the
    /// screen state of the old project gone; undo brings the path back.
    #[test]
    fn mcp_new_model_is_swapped_in_like_a_new_file() {
        let dir = std::env::temp_dir().join(format!("planbom-2c-r0-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hospital.pbom");
        let mut start = Project::blank();
        start.name = "강남병원 본관".into();
        start.add(0, Kind::Wall { a: crate::model::p2(0.0, 0.0), b: crate::model::p2(5000.0, 0.0), t: 200.0, h: 4000.0, wt: crate::model::WallType::Int200 });
        std::fs::write(&path, serde_json::to_string_pretty(&start).unwrap()).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let views = start.views.len();
        assert!(views >= 12, "{views}");
        let ifc = crate::openbim::export_ifc4(&crate::sample::sample_project(), "x");
        for (tool, args) in [("run_autonomous_bim", serde_json::json!({ "brief": { "preset": "office" }, "base": "new" })), ("import_ifc", serde_json::json!({ "ifc": ifc }))] {
            for v in 0..views {
                let mut app = headless();
                app.swap_project(start.clone(), Some(path.clone()));
                app.dirty = false;
                app.cur_view = v;
                app.temp_hidden = [1].into_iter().collect();
                app.sched_level = Some(1);
                // stage 5 decision 8: import_ifc is a tool again
                let r=bridge(&mut app,tool,args.clone());
                assert!(r.get("error").is_none(), "{tool}: {r}");
                frame(&mut app);
                assert_eq!(app.file, None, "{tool} view {v}");
                assert!(app.cur_view < app.proj.views.len() && app.temp_hidden.is_empty(), "{tool} view {v}");
                if v == 0 {
                    // Ctrl+S has no file to write to (it asks where, a dialog the test
                    // cannot open); the one that was open is as it was
                    assert_eq!(std::fs::read(&path).unwrap(), bytes, "{tool}");
                    bridge(&mut app, "undo", serde_json::json!({}));
                    frame(&mut app);
                    assert_eq!(app.file.as_deref(), Some(path.as_path()), "{tool}: undo brings the path back");
                    assert_eq!(app.proj.name, "강남병원 본관");
                }
            }
        }
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 2c records-2: load_project over unsaved work is refused and changes nothing;
    /// saved, it opens as one undo step that brings the old project back.
    #[test]
    fn mcp_load_project_keeps_unsaved_work() {
        let dir = std::env::temp_dir().join(format!("planbom-2c-r2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let other = dir.join("other.pbom");
        let mut o = Project::blank();
        o.add(0, Kind::Column { p: crate::model::p2(0.0, 0.0), w: 400.0, d: 400.0, h: 4000.0 });
        std::fs::write(&other, serde_json::to_string(&o).unwrap()).unwrap();
        let mut app = blank_app();
        for i in 0..10 {
            run(&mut app, &format!("WALL p1=(0,{}) p2=(5000,{})", i * 1000, i * 1000));
        }
        app.undo();
        let state = |a: &App| (serde_json::to_string(&a.proj.elements).unwrap(), a.undo_stack.len(), a.redo_stack.len());
        let before = state(&app);
        assert_eq!((app.proj.elements.len(), before.1, before.2), (9, 9, 1));
        let r = bridge(&mut app, "load_project", serde_json::json!({ "path": other.to_string_lossy() }));
        assert!(r["result"]["isError"]==true&&r["result"]["content"][0]["text"].as_str().is_some_and(|m| m.contains("저장하지 않은 변경")), "{r}");
        assert_eq!(state(&app), before, "the model, undo and redo are as they were");
        assert!(app.dirty);
        // saved: it opens, unsaved mark off, and one undo brings the nine walls back
        app.dirty = false;
        bridge(&mut app, "load_project", serde_json::json!({ "path": other.to_string_lossy() }));
        assert_eq!(app.proj.elements.len(), 1);
        assert!(!app.dirty);
        assert_eq!(app.file.as_deref(), Some(other.as_path()));
        app.undo();
        assert_eq!(serde_json::to_string(&app.proj.elements).unwrap(), before.0);
        assert_eq!(app.file, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn run(app: &mut App, s: &str) {
        crate::planscript::apply_script(app, s, crate::planscript::EchoSource::User, "test");
    }

    /// commands-0 and studio-0: UNDO and REDO typed on the command line run first and the
    /// rest is worked out on the model they leave, so storey changes undo and redo keeps
    /// its entries.
    #[test]
    fn typed_undo_and_redo_after_level_and_shaft() {
        let mut app = blank_app();
        let h0 = app.proj.levels[0].height;
        let name0 = app.proj.levels[0].name.clone();
        run(&mut app, "WALL p1=(0,0) p2=(5000,0)");
        run(&mut app, &format!("LEVEL \"{name0}\" h=3000"));
        assert_eq!(app.proj.levels[0].height, 3000.0);
        run(&mut app, "UNDO");
        assert_eq!((app.proj.levels[0].height, app.proj.elements.len()), (h0, 1), "first UNDO undoes the storey height");
        run(&mut app, "UNDO");
        assert_eq!((app.proj.levels[0].height, app.proj.elements.len()), (4000.0, 0), "second UNDO removes the wall");
        assert_eq!(app.redo_stack.len(), 2);

        // SHAFT adds storeys; UNDO takes the elements and the storeys back
        let mut app = blank_app();
        let before = serde_json::to_string(&(&app.proj.elements, &app.proj.levels, app.proj.next_id)).unwrap();
        run(&mut app, "SHAFT pos=(1000,1000) levels=4");
        assert_eq!(app.proj.levels.len(), 4);
        assert!(!app.proj.elements.is_empty());
        let after = serde_json::to_string(&(&app.proj.elements, &app.proj.levels, app.proj.next_id)).unwrap();
        run(&mut app, "UNDO");
        assert_eq!(serde_json::to_string(&(&app.proj.elements, &app.proj.levels, app.proj.next_id)).unwrap(), before, "UNDO after SHAFT");
        // tests-21 U5: redo keeps the storeys SHAFT added, and the same elements
        run(&mut app, "REDO");
        assert_eq!(serde_json::to_string(&(&app.proj.elements, &app.proj.levels, app.proj.next_id)).unwrap(), after, "REDO after SHAFT");

        // Ctrl+Z three times, then a typed REDO: one step comes back and two stay to redo
        let mut app = blank_app();
        run(&mut app, &format!("LEVEL \"{name0}\" h=3000"));
        run(&mut app, "WALL p1=(0,0) p2=(5000,0)");
        run(&mut app, "WALL p1=(0,1000) p2=(5000,1000)");
        for _ in 0..3 {
            app.undo();
        }
        assert_eq!(app.redo_stack.len(), 3);
        run(&mut app, "REDO");
        assert_eq!(app.redo_stack.len(), 2, "REDO must not clear the redo list");
        assert_eq!((app.proj.levels[0].height, app.proj.elements.len()), (3000.0, 0));
        app.redo();
        app.redo();
        assert_eq!(app.proj.elements.len(), 2);
        // a script of UNDO with nothing else changes nothing more
        let n = app.undo_stack.len();
        run(&mut app, "UNDO\nBIMCHECK");
        assert_eq!((app.undo_stack.len(), app.redo_stack.len()), (n - 1, 1));
    }

    /// tests-21 (U2a, U2b, U3, U7, U4, U6): a change of a storey name alone, or its floor
    /// height alone, is applied and undone; next_id comes back; when storeys go away
    /// the views and the current storey stay in range.
    #[test]
    fn storey_only_changes_undo_and_stay_in_range() {
        let mut app = blank_app();
        let name1 = app.proj.levels[1].name.clone();
        run(&mut app, &format!("LEVEL \"{name1}\"\nLEVEL name=\"{name1}\" elev=4500"));
        assert_eq!(app.proj.levels[1].elev, 4500.0, "U2b: floor height alone is applied");
        app.undo();
        assert_eq!(app.proj.levels[1].elev, 4000.0, "U2b: and undone");
        let mut p = app.proj.clone();
        p.levels[1].name = "XX".into();
        // the name change alone, through the same entry the command line uses
        let e = crate::model::UndoEntry::for_change(&app.proj, &p, false, 0, None).expect("U2a: a name change is a change");
        let mut q = p.clone();
        let (mut cv, mut rec) = (0, None);
        let back = e.swap_into(&mut q, crate::model::UndoSide { cur_view: &mut cv, run: &mut rec });
        assert_eq!(q.levels[1].name, name1, "U2a: undone");
        let mut r = q.clone();
        back.swap_into(&mut r, crate::model::UndoSide { cur_view: &mut cv, run: &mut rec });
        assert_eq!(r.levels[1].name, "XX", "U2a: redone");
        // next_id comes back with the elements (U3) and with the storeys (U7)
        let id0 = app.proj.next_id;
        run(&mut app, "WALL p1=(0,0) p2=(5000,0)");
        assert!(app.proj.next_id > id0);
        app.undo();
        assert_eq!(app.proj.next_id, id0, "U3");
        run(&mut app, "SHAFT pos=(1000,1000) levels=4");
        // look at the top storey, then undo: the storeys shrink back to 2
        let top = app.proj.levels.len() - 1;
        let v = app.cur_view;
        app.proj.views[v].level = top;
        for i in 0..app.proj.views.len() {
            app.proj.views[i].level = top;
        }
        app.undo();
        assert_eq!(app.proj.next_id, id0, "U7");
        assert_eq!(app.proj.levels.len(), 2);
        assert!(app.proj.views.iter().all(|v| v.level < 2), "U4: views on a storey that is gone");
        assert!(app.level() < app.proj.levels.len() && app.cur_view < app.proj.views.len(), "U6: current storey in range");
    }

    /// 7.4 and 4.2 (studio-2, studio-5): a result is refused when the open project
    /// changed after the run started, whatever changed (prices, storeys, risers,
    /// underlays, parts); views alone do not count; nothing of the user's is lost.
    #[test]
    fn apply_refuses_a_changed_model() {
        let mut app = headless();
        app.swap_project(crate::sample::sample_project(), Some(PathBuf::from("mine.planbom")));
        let start = app.proj.clone();
        let mut b = crate::autobim::BimProgramBrief::default();
        b.level = start.levels.len();
        let mut rb = crate::brief::ResolvedBrief { brief: b, ..Default::default() };
        rb.base = Some(crate::brief::BriefBase::Current);
        let res = crate::autobim::run_autonomous_bim_loop(&start, &rb, &crate::autobim::AutoBimConfig { offline_mode: true, ..Default::default() }, None);
        assert!(res.built, "{:?}", res.issues);
        let rec = || std::sync::Arc::new(crate::autobim::RunRecord::of(&res, None, &crate::bimcheck::BimCheckConfig::default()));
        let edits: Vec<(&str, Box<dyn Fn(&mut Project)>)> = vec![
            ("price", Box::new(|p: &mut Project| {
                p.prices.insert("x".into(), 123_456.0);
            })),
            ("storey", Box::new(|p: &mut Project| {
                p.push_level("new".into(), 4_000.0);
            })),
            ("riser", Box::new(|p: &mut Project| {
                crate::mepeng::create_vertical_riser(p, crate::mepeng::RiserKind::Tray, 500.0, 500.0, 0, 1);
            })),
        ];
        for (what, edit) in edits {
            let mut a = headless();
            a.swap_project(start.clone(), Some(PathBuf::from("mine.planbom")));
            edit(&mut a.proj);
            let mine = serde_json::to_string(&a.proj).unwrap();
            let r = a.apply_run_result(res.project.clone(), true, Some(&start), rec());
            assert!(r.is_err(), "{what}: applied over a changed model");
            assert_eq!(serde_json::to_string(&a.proj).unwrap(), mine, "{what}: the user's work is kept");
        }
        // 2c 4.2: an underlay or a part is not the model; applied, and kept
        let kept: Vec<(&str, Box<dyn Fn(&mut Project)>)> = vec![
            ("underlay", Box::new(|p: &mut Project| {
                p.underlays.push(crate::underlay::Underlay { path: "a.dxf".into(), name: "a".into(), level: 0, unit_mm: 1.0, offset: [0.0, 0.0], rot_deg: 0.0, visible: true, halftone: true, snap: true, hidden_layers: vec![] });
            })),
            ("part", Box::new(|p: &mut Project| {
                let part = p.parts.first().cloned().expect("the sample has parts");
                p.parts.push(part);
            })),
        ];
        for (what, edit) in kept {
            let mut a = headless();
            a.swap_project(start.clone(), Some(PathBuf::from("mine.planbom")));
            edit(&mut a.proj);
            let (u, pa) = (a.proj.underlays.len(), a.proj.parts.len());
            a.apply_run_result(res.project.clone(), true, Some(&start), rec()).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!((a.proj.underlays.len(), a.proj.parts.len()), (u, pa), "{what}: kept after apply");
            assert_eq!(a.proj.elements.len(), res.project.elements.len(), "{what}");
        }
        // a view setting only: applied
        let mut a = headless();
        a.swap_project(start.clone(), Some(PathBuf::from("mine.planbom")));
        a.proj.views[0].name.push('*');
        a.apply_run_result(res.project.clone(), true, Some(&start), rec()).expect("views do not count");
        assert_eq!(a.file, Some(PathBuf::from("mine.planbom")));
        assert_eq!(a.proj.elements.len(), res.project.elements.len());
    }

    /// studio-10, studio-11: a whole new project clears the MEP window's tables and a
    /// storey choice past its storeys; the recommended sizes change only the pipe they
    /// were worked out for; the MEP buttons and the Levels window leave undo steps and
    /// mark the project unsaved.
    #[test]
    fn screen_state_cleared_and_window_edits_undo() {
        let mut app = headless();
        let mut tagged=crate::sample::sample_project();
        for e in &mut tagged.elements{if matches!(e.kind,Kind::Pipe{..}){e.note="Q=100LPM".into()}}
        app.swap_project(tagged.clone(), None);
        app.mepeng.hydro_report = Some(crate::mepeng::analyze_hydronics(&app.proj, &app.mepeng.hydro_cfg));
        app.sched_level = Some(2);
        let mut rep = app.mepeng.hydro_report.clone().unwrap();
        assert!(!rep.rows.is_empty(), "the sample has pipes");
        for r in rep.rows.iter_mut() {
            r.recommended_dn = r.current_dn + 50.0;
        }
        let n = rep.rows.len();
        app.apply_whole_project(Project::blank(), false, None);
        assert!(app.mepeng.hydro_report.is_none() && app.mepeng.last_bwo.is_empty(), "old tables");
        assert_eq!(app.sched_level, None, "storey 3 of a 2-storey model");
        // the old table on a new model with the same ids changes nothing
        let mut other = tagged.clone();
        for e in other.elements.iter_mut() {
            if let Kind::Pipe { dia, .. } = &mut e.kind {
                *dia += 7.0;
            }
        }
        assert_eq!(crate::mepeng::apply_recommended_pipe_sizes(&mut other, &rep), 0);
        // on the model it was made for, every row applies
        assert_eq!(crate::mepeng::apply_recommended_pipe_sizes(&mut tagged, &rep), n);
        // a MEP button: one undo step, unsaved
        let mut app = blank_app();
        app.dirty = false;
        let before = app.proj.clone();
        crate::mepeng::create_vertical_riser(&mut app.proj, crate::mepeng::RiserKind::Tray, 500.0, 500.0, 0, 1);
        app.push_undo_from(&before);
        assert!(app.dirty && app.undo_stack.len() == 1);
        app.undo();
        assert!(app.proj.elements.is_empty());
        // the Levels window: three edits in a row are one step; adding is another
        let mut app = blank_app();
        app.dirty = false;
        for h in [3_000.0, 3_100.0, 3_200.0] {
            let (l, v) = (app.proj.levels.clone(), app.proj.views.clone());
            app.proj.levels[0].height = h;
            app.record_level_edit(l, v, false);
        }
        assert!(app.dirty);
        assert_eq!(app.undo_stack.len(), 1, "edits in a row are one step");
        let (l, v) = (app.proj.levels.clone(), app.proj.views.clone());
        app.record_level_edit(l, v, true);
        app.proj.push_level("3F".into(), 4_000.0);
        assert_eq!(app.undo_stack.len(), 2);
        app.undo();
        assert_eq!((app.proj.levels.len(), app.proj.levels[0].height), (2, 3_200.0));
        app.undo();
        assert_eq!(app.proj.levels[0].height, 4_000.0);
    }

    /// studio-18: undo after applying keeps the read file of a link the project brings back.
    #[test]
    fn swap_keeps_link_files_undo_can_bring_back() {
        let mut app = blank_app();
        app.proj.nwlinks.push(serde_json::from_value(serde_json::json!({ "path": "web:x.nwd", "name": "x", "unit_mm": 1.0, "offset": [0.0, 0.0, 0.0] })).expect("link"));
        let f = std::sync::Arc::new(crate::nwlink::Loaded::read(&crate::examples::builtin("coordination.nwd").unwrap()).unwrap());
        app.nw.put("web:x.nwd", f.clone());
        app.nw.put("web:gone.nwd", f);
        app.apply_whole_project(Project::blank(), false, None);
        // undo can bring back x.nwd: its file stays read; the other one is let go
        assert!(matches!(app.nw.file("web:x.nwd"), Some(Ok(_))), "the file of a link undo brings back");
        assert!(matches!(app.nw.file("web:gone.nwd"), Some(Err(_))), "a file no project has");
        app.undo();
        assert_eq!(app.proj.nwlinks.len(), 1);
        assert!(matches!(app.nw.file("web:x.nwd"), Some(Ok(_))), "after undo");
    }

    /// tests-14 (501 to 503) and item 2: applying a new model clears the file path and
    /// keeps the run record; undo brings back the model, its levels, file path and
    /// record; redo the applied ones; BIMCHECK scores with the record.
    #[test]
    fn apply_undo_redo_keep_file_levels_and_run_record() {
        let mut app = headless();
        let mut first = Project::blank();
        first.levels.push(crate::model::Level { name: "L2".into(), elev: 4000.0, height: 4000.0 });
        first.levels.push(crate::model::Level { name: "L3".into(), elev: 8000.0, height: 4000.0 });
        first.add(0, Kind::Wall { a: crate::model::p2(-9000.0, 0.0), b: crate::model::p2(-9000.0, 5000.0), t: 200.0, h: 4000.0, wt: crate::model::WallType::Ext300 });
        app.swap_project(first.clone(), Some(PathBuf::from("mine.planbom")));
        app.dirty = false;
        let json0 = serde_json::to_string(&app.proj).unwrap();
        let mut b = crate::autobim::BimProgramBrief::from_preset(crate::autobim::BriefPreset::OfficeStandard);
        b.budget_krw = Some(100_000_000.0);
        let rb = crate::brief::ResolvedBrief { brief: b, ..Default::default() };
        let res = crate::autobim::run_autonomous_bim_loop(&Project::blank(), &rb, &crate::autobim::AutoBimConfig { offline_mode: true, ..Default::default() }, None);
        let rec = crate::autobim::RunRecord::of(&res, None, &crate::bimcheck::BimCheckConfig::default());
        let built = serde_json::to_string(&res.project).unwrap();
        app.apply_whole_project(res.project.clone(), false, Some(std::sync::Arc::new(rec)));
        assert_eq!(app.file, None, "501: a new model must not keep the old file");
        assert!(app.dirty && app.run_record.is_some());
        // BIMCHECK with the record: the run's verdict (budget over)
        let out = crate::planscript::preview_script_with(&app.proj, 0, "BIMCHECK", app.run_record.as_deref());
        let line = out.outcomes.iter().map(|o| o.message.clone()).collect::<Vec<_>>().join(" ");
        assert!(line.contains("verdict=미달") && line.contains("quality_score=") && line.contains("grade="), "{line}");
        app.undo();
        assert_eq!(serde_json::to_string(&app.proj).unwrap(), json0);
        assert_eq!(app.proj.levels.len(), first.levels.len(), "502: the levels come back");
        assert_eq!(app.file, Some(PathBuf::from("mine.planbom")), "503: the file path comes back");
        assert!(app.run_record.is_none());
        let out = crate::planscript::preview_script_with(&app.proj, 0, "BIMCHECK", app.run_record.as_deref());
        assert!(out.outcomes.iter().any(|o| o.message.contains(crate::autobim::NO_BRIEF_LINE)), "{:?}", out.outcomes.iter().map(|o| &o.message).collect::<Vec<_>>());
        app.redo();
        assert_eq!(serde_json::to_string(&app.proj).unwrap(), built);
        assert_eq!(app.file, None);
        assert!(app.run_record.is_some());
        // opening another project drops the record
        app.swap_project(Project::blank(), None);
        assert!(app.run_record.is_none());
    }

    /// What undo must never touch (2c 3.1): prices, underlays, links, parts, name, path.
    fn settings_of(app: &App) -> String {
        let p = &app.proj;
        serde_json::to_string(&(&p.prices, &p.underlays, &p.nwlinks, &p.parts, &p.name, &app.file)).unwrap()
    }

    /// Everything else done between the steps of (가) and (나): save as, a price, an
    /// underlay, a link, a part, a new name.
    fn other_work(app: &mut App) {
        app.file = Some(PathBuf::from("B.planbom"));
        app.proj.prices.insert("WALL".into(), 77_000.0);
        app.proj.underlays.push(crate::underlay::Underlay { path: "a.dxf".into(), name: "a".into(), level: 0, unit_mm: 1.0, offset: [0.0, 0.0], rot_deg: 0.0, visible: true, halftone: true, snap: true, hidden_layers: vec![] });
        app.proj.nwlinks.push(serde_json::from_value(serde_json::json!({ "path": "web:y.nwd", "name": "y", "unit_mm": 1.0, "offset": [0.0, 0.0, 0.0] })).unwrap());
        let part = crate::sample::sample_project().parts.first().cloned().expect("the sample has parts");
        app.proj.parts.push(part);
        app.proj.name = "renamed".into();
    }

    /// cli-6: the checked assertions on undo, the apply record, storey edits, push_undo_from
    /// and swapping the project (numbers as the review gave them).
    #[test]
    fn undo_record_and_level_edit_values() {
        // UNDO and REDO on several lines each count
        let mut app = blank_app();
        run(&mut app, "WALL p1=(0,0) p2=(5000,0)");
        run(&mut app, "WALL p1=(0,1000) p2=(5000,1000)");
        run(&mut app, "UNDO\nUNDO");
        assert_eq!((app.proj.elements.len(), app.redo_stack.len()), (0, 2));
        run(&mut app, "REDO\nREDO");
        assert_eq!((app.proj.elements.len(), app.undo_stack.len()), (2, 2));
        // the record goes with the model a script undoes to (budget 1억: 미달)
        let mut app = blank_app();
        bridge(&mut app, "run_autonomous_bim", serde_json::json!({ "brief": { "preset": "office", "budget_krw": 1e8 } }));
        assert!(app.run_record.is_some(), "apply_run_result keeps the record");
        run(&mut app, "WALL p1=(0,0) p2=(5000,0)");
        let r = crate::planscript::apply_script(&mut app, "UNDO\nBIMCHECK", crate::planscript::EchoSource::User, "test");
        assert!(r.outcomes.iter().any(|o| o.message.contains("verdict=미달")), "{:?}", r.outcomes.iter().map(|o| &o.message).collect::<Vec<_>>());
        // same_content sees the name, the links and storey values
        let a = Project::blank();
        let mut b = a.clone();
        b.name.push('x');
        assert!(!same_content(&a, &b));
        let mut b = a.clone();
        b.nwlinks.push(serde_json::from_value(serde_json::json!({ "path": "web:y.nwd", "name": "y", "unit_mm": 1.0, "offset": [0.0, 0.0, 0.0] })).unwrap());
        assert!(!same_content(&a, &b));
        let a = blank_app().proj;
        let mut b = a.clone();
        b.levels[1].height += 100.0;
        assert!(!same_content(&a, &b));
        // a height edit after an undo is a step of its own; undoing it keeps the file
        let edit = |app: &mut App, i: usize, h: f32| {
            let (l, v) = (app.proj.levels.clone(), app.proj.views.clone());
            app.proj.levels[i].height = h;
            app.record_level_edit(l, v, false);
        };
        let mut app = blank_app();
        app.file = Some(PathBuf::from("A.planbom"));
        let rev = app.rev;
        edit(&mut app, 0, 3_000.0);
        assert!(app.rev > rev, "the first edit is a change");
        run(&mut app, "WALL p1=(0,0) p2=(5000,0)");
        app.undo();
        edit(&mut app, 0, 3_500.0);
        assert_eq!((app.undo_stack.len(), app.redo_stack.len()), (2, 0));
        app.undo();
        assert_eq!(app.proj.levels[0].height, 3_000.0);
        assert_eq!(app.file, Some(PathBuf::from("A.planbom")));
        // after removing a storey, an edit is its own step
        let mut app = blank_app();
        app.proj.levels.push(crate::model::Level { name: "3층".into(), elev: 99_000.0, height: 4_000.0 });
        let n = app.undo_stack.len();
        app.remove_level(app.proj.levels.len() - 1);
        edit(&mut app, 0, 3_300.0);
        assert_eq!(app.undo_stack.len(), n + 2);
        // edit, undo, redo, edit: two steps
        let mut app = blank_app();
        edit(&mut app, 0, 3_000.0);
        app.undo();
        app.redo();
        edit(&mut app, 0, 3_200.0);
        assert_eq!(app.undo_stack.len(), 2);
        // an edit after an apply, undone: the record stays
        let mut app = blank_app();
        bridge(&mut app, "run_autonomous_bim", serde_json::json!({ "brief": { "preset": "office" } }));
        edit(&mut app, 0, 3_700.0);
        app.undo();
        assert!(app.run_record.is_some());
        // push_undo_from with nothing changed adds no step and keeps the redo list
        let mut app = blank_app();
        run(&mut app, "WALL p1=(0,0) p2=(5000,0)");
        app.undo();
        let same = app.proj.clone();
        app.push_undo_from(&same);
        assert_eq!((app.undo_stack.len(), app.redo_stack.len()), (0, 1));
        let before = app.proj.clone();
        let rev = app.rev;
        app.proj.add(0, Kind::Pipe { a: crate::model::p2(0.0, 0.0), b: crate::model::p2(0.0, 0.0), dia: 100.0, z: 0.0, sys: crate::model::PipeSys::ColdWater });
        app.push_undo_from(&before);
        assert_eq!((app.undo_stack.len(), app.redo_stack.len()), (1, 0));
        assert!(app.rev > rev);
        // swapping the project clears typing and the crossing table
        let mut app = blank_app();
        app.text_input = Some((crate::model::p2(0.0, 0.0), "x".into(), true));
        app.mepeng.last_crossing = Some(Default::default());
        app.swap_project(Project::blank(), None);
        assert!(app.text_input.is_none() && app.mepeng.last_crossing.is_none());
    }

    /// 2c 3.1 (가): a storey height edit and a wall undone; the other work and the path stay.
    #[test]
    fn undo_of_a_level_edit_keeps_settings_and_path() {
        let mut app = blank_app();
        app.file = Some(PathBuf::from("A.planbom"));
        let h0 = app.proj.levels[0].height;
        let (l, v) = (app.proj.levels.clone(), app.proj.views.clone());
        app.proj.levels[0].height = 3_600.0;
        app.record_level_edit(l, v, false);
        other_work(&mut app);
        let kept = settings_of(&app);
        run(&mut app, "WALL p1=(0,0) p2=(5000,0)");
        assert_eq!(app.proj.elements.len(), 1);
        app.undo();
        app.undo();
        assert_eq!((app.proj.levels[0].height, app.proj.elements.len()), (h0, 0), "the height and the wall come back");
        assert_eq!(settings_of(&app), kept, "prices, underlays, links, parts, name and path stay");
        app.redo();
        assert_eq!(app.proj.levels[0].height, 3_600.0);
        assert_eq!(settings_of(&app), kept);
    }

    /// A finished `현재 모델` run on `start` (2F on its top).
    fn current_run(start: &Project) -> (Project, std::sync::Arc<crate::autobim::RunRecord>) {
        let mut b = crate::autobim::BimProgramBrief::default();
        b.level = start.levels.len();
        let mut rb = crate::brief::ResolvedBrief { brief: b, ..Default::default() };
        rb.base = Some(crate::brief::BriefBase::Current);
        let res = crate::autobim::run_autonomous_bim_loop(start, &rb, &crate::autobim::AutoBimConfig { offline_mode: true, ..Default::default() }, None);
        assert!(res.built, "{:?}", res.issues);
        let rec = std::sync::Arc::new(crate::autobim::RunRecord::of(&res, None, &crate::bimcheck::BimCheckConfig::default()));
        (res.project, rec)
    }

    /// 2c 3.1 (나): the same with a `base=current` apply; also 4.2 (the views and their
    /// settings stay, views for new storeys are added) and 4.3 (the plan of the first
    /// target storey is shown).
    #[test]
    fn undo_of_a_current_apply_keeps_settings_and_path() {
        let mut app = blank_app();
        app.file = Some(PathBuf::from("A.planbom"));
        app.proj.views[0].hidden.push(crate::model::Cat::Duct);
        let start = app.proj.clone();
        let before = serde_json::to_string(&(&app.proj.elements, &app.proj.levels, &app.proj.views)).unwrap();
        let (p, rec) = current_run(&start);
        let first = rec.levels.lowest().unwrap();
        app.apply_run_result(p.clone(), true, Some(&start), rec).expect("applies");
        assert!(app.proj.views[0].hidden.contains(&crate::model::Cat::Duct), "4.2: view settings stay");
        assert_eq!(serde_json::to_string(&app.proj.views[..start.views.len()]).unwrap(), serde_json::to_string(&start.views).unwrap(), "4.2: the views stay");
        assert!(app.proj.views.iter().all(|v| v.level < app.proj.levels.len()));
        assert!((0..app.proj.levels.len()).all(|l| app.proj.views.iter().any(|v| v.level == l)), "every storey has a view");
        assert_eq!((app.view().level, app.view().ceiling), (first, false), "4.3: the plan of the first target storey");
        assert_eq!(app.file, Some(PathBuf::from("A.planbom")));
        other_work(&mut app);
        let kept = settings_of(&app);
        run(&mut app, "WALL p1=(0,0) p2=(5000,0)");
        app.undo();
        app.undo();
        assert_eq!(serde_json::to_string(&(&app.proj.elements, &app.proj.levels, &app.proj.views)).unwrap(), before, "the model before the run");
        assert!(app.run_record.is_none());
        assert_eq!(settings_of(&app), kept, "prices, underlays, links, parts, name and path stay");
        app.redo();
        assert_eq!(app.proj.elements.len(), p.elements.len());
        assert!(app.run_record.is_some());
        assert_eq!(settings_of(&app), kept);
    }

    /// 2c 3.1 (다): open A, save as B, undo everything, save: A is not written.
    #[test]
    fn undo_after_save_as_does_not_write_the_old_file() {
        let dir = std::env::temp_dir().join(format!("planbom-2c-saveas-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("A.planbom"), dir.join("B.planbom"));
        std::fs::write(&a, serde_json::to_string_pretty(&Project::blank()).unwrap()).unwrap();
        let a_bytes = std::fs::read(&a).unwrap();
        let mut app = blank_app();
        app.file = Some(a.clone());
        let (l, v) = (app.proj.levels.clone(), app.proj.views.clone());
        app.proj.levels[1].height = 3_300.0;
        app.record_level_edit(l, v, false);
        let (p, rec) = current_run(&app.proj.clone());
        let start = app.proj.clone();
        app.apply_run_result(p, true, Some(&start), rec).unwrap();
        app.file = Some(b.clone());
        while !app.undo_stack.is_empty() {
            app.undo();
        }
        assert_eq!(app.file.as_deref(), Some(b.as_path()), "undo keeps the path saved last");
        std::fs::write(app.file.as_ref().unwrap(), serde_json::to_string_pretty(&app.proj).unwrap()).unwrap();
        assert_eq!(std::fs::read(&a).unwrap(), a_bytes, "A is unchanged");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 2c 3.1 (라): SHAFT levels=4, undo, redo: the views match a saved copy.
    #[test]
    fn shaft_undo_redo_brings_views_back() {
        let mut app = blank_app();
        let views = |a: &App| a.proj.views.iter().map(|v| (v.name.clone(), v.level)).collect::<Vec<_>>();
        let before = views(&app);
        run(&mut app, "SHAFT pos=(1000,1000) levels=4");
        let after = views(&app);
        assert!(after.len() > before.len(), "SHAFT made views for its storeys");
        app.undo();
        assert_eq!(views(&app), before);
        app.redo();
        assert_eq!(views(&app), after);
    }

    /// 2c 3.2, 3.3: removing an empty storey below moves the run record with the model:
    /// same verdict and score before, after and after undo; the schedule storey and the
    /// view shown stay in range.
    #[test]
    fn removing_an_empty_storey_keeps_the_run_record() {
        let mut app = blank_app();
        // an empty storey below: B1 under 1F
        app.proj.levels.insert(0, crate::model::Level { name: "B1".into(), elev: -4_000.0, height: 4_000.0 });
        app.proj.make_default_views();
        app.proj.add(1, Kind::Wall { a: crate::model::p2(0.0, 0.0), b: crate::model::p2(5000.0, 0.0), t: 200.0, h: 4000.0, wt: crate::model::WallType::Ext300 });
        let (p, rec) = current_run(&app.proj.clone());
        let start = app.proj.clone();
        app.apply_run_result(p, true, Some(&start), rec).unwrap();
        let card = |a: &App| {
            let r = a.run_record.as_ref().expect("record");
            let out = crate::planscript::preview_script_with(&a.proj, 0, "BIMCHECK", Some(r));
            out.outcomes.iter().map(|o| o.message.clone()).collect::<Vec<_>>().join(" ")
        };
        let c0 = card(&app);
        let lv0 = app.run_record.as_ref().unwrap().levels.clone();
        app.sched_level = Some(app.proj.levels.len() - 1);
        app.cur_view = app.proj.views.len() - 1;
        app.remove_level(0);
        assert_eq!(app.run_record.as_ref().unwrap().levels, crate::model::Storeys::from(lv0.lowest().unwrap() - 1..lv0.top().unwrap()), "the run's storeys move down");
        // tests-1: scored again on the model without B1: the same verdict and score, the
        // B1 riser warning gone, and the card one more edit would give
        let head = |c: &str| c.split(" defects=").next().unwrap().to_string();
        let c1 = card(&app);
        assert_eq!(head(&c1), head(&c0), "same verdict and score after");
        let r = app.run_record.as_ref().unwrap();
        assert!(!r.scorecard.defects.iter().any(|d| d.message.contains("B1")), "{:?}", r.scorecard.defects.iter().map(|d| &d.message).collect::<Vec<_>>());
        let mut edited = app.proj.clone();
        edited.add(0, Kind::Text { p: crate::model::p2(0.0, 0.0), s: "x".into(), size: 300.0 });
        let fresh = r.card_for(&edited);
        assert_eq!((fresh.verdict, fresh.defects.len()), (r.scorecard.verdict, r.scorecard.defects.len()));
        assert!(app.sched_level.is_none_or(|l| l < app.proj.levels.len()));
        assert!(app.cur_view < app.proj.views.len());
        assert!(app.proj.views.iter().all(|v| v.level < app.proj.levels.len()));
        app.undo();
        assert_eq!(app.run_record.as_ref().unwrap().levels, lv0);
        assert_eq!(card(&app), c0, "and after undo");
        // 2f 1.5: a record whose table has only the storey removed is dropped
        let r = (**app.run_record.as_ref().unwrap()).clone();
        assert_eq!(r.model.run_table.rows.len(), 1);
        assert!(r.without_level(r.levels.lowest().unwrap()).is_none());
    }

    /// 2c 3.4: Levels window edits merge only while nothing else happens; undo starts
    /// a new step; a script that changes nothing adds none; deleted elements leave the
    /// selection.
    #[test]
    fn level_edits_merge_by_step_number() {
        let mut app = blank_app();
        let edit = |app: &mut App, h: f32| {
            let (l, v) = (app.proj.levels.clone(), app.proj.views.clone());
            app.proj.levels[0].height = h;
            app.record_level_edit(l, v, false);
        };
        edit(&mut app, 3_000.0);
        edit(&mut app, 3_100.0);
        assert_eq!(app.undo_stack.len(), 1);
        run(&mut app, "WALL p1=(0,0) p2=(5000,0)");
        app.undo();
        // the stack is back to 1 deep, as after the edits; the next edit is a new step
        edit(&mut app, 3_200.0);
        assert_eq!(app.undo_stack.len(), 2, "an undo in between starts a new step");
        app.undo();
        assert_eq!(app.proj.levels[0].height, 3_100.0);
        let n = app.undo_stack.len();
        run(&mut app, "BIMCHECK");
        assert_eq!(app.undo_stack.len(), n, "no change, no step");
        run(&mut app, "WALL p1=(0,0) p2=(5000,0)");
        let id = app.proj.elements[0].id;
        app.sel = [id].into_iter().collect();
        run(&mut app, &format!("DELETE id={id}"));
        assert!(app.proj.elements.is_empty(), "the wall is deleted");
        assert!(app.sel.is_empty(), "and leaves the selection");
    }

    /// 2c 3.5: apply a model with a link, read its file, undo, redo: still read.
    #[test]
    fn link_file_survives_undo_and_redo_of_an_apply() {
        let mut app = blank_app();
        let mut p = Project::blank();
        p.nwlinks.push(serde_json::from_value(serde_json::json!({ "path": "web:z.nwd", "name": "z", "unit_mm": 1.0, "offset": [0.0, 0.0, 0.0] })).unwrap());
        app.apply_whole_project(p, false, None);
        let f = std::sync::Arc::new(crate::nwlink::Loaded::read(&crate::examples::builtin("coordination.nwd").unwrap()).unwrap());
        app.nw.put("web:z.nwd", f);
        app.undo();
        assert!(matches!(app.nw.file("web:z.nwd"), Some(Ok(_))), "after undo (redo can bring it back)");
        app.redo();
        assert!(matches!(app.nw.file("web:z.nwd"), Some(Ok(_))), "after redo");
    }

    /// 5A-1 review A1, reproduction 2: two start-ups of the program are two models; their
    /// files share no GlobalId.
    #[test]
    fn a1_two_start_ups_share_no_global_ids() {
        let gids = |ifc: &str| -> std::collections::BTreeSet<String> {
            ifc.lines()
                .filter_map(|l| l.split_once("('").map(|(_, r)| r))
                .filter_map(|r| r.split_once('\'').map(|(g, _)| g.to_string()))
                .filter(|g| crate::openbim::valid_ifc_guid(g))
                .collect()
        };
        let (a, b) = (headless(), headless());
        assert!(crate::openbim::valid_ifc_guid(&a.proj.guid));
        let (fa, fb) = (gids(&crate::openbim::export_ifc4(&a.proj, "x")), gids(&crate::openbim::export_ifc4(&b.proj, "x")));
        assert!(fa.len() > 1000, "{}", fa.len());
        assert_eq!(fa.intersection(&fb).count(), 0);
    }

    /// 5A-1 review A1: a project the editor takes in without a GUID (a generated one)
    /// gets one; one with a GUID keeps it.
    #[test]
    fn a1_a_project_taken_in_gets_a_guid() {
        let mut app = blank_app();
        app.apply_whole_project(Project::blank(), false, None);
        let g = app.proj.guid.clone();
        assert!(crate::openbim::valid_ifc_guid(&g), "{g}");
        let mut kept = Project::blank();
        kept.guid = "2pgsvCrk7sG5DDih57SI5k".into();
        app.apply_whole_project(kept, false, None);
        assert_eq!(app.proj.guid, "2pgsvCrk7sG5DDih57SI5k");
        app.undo();
        assert_eq!(app.proj.guid, g);
    }

    /// 5A-3 (review, must fix): a file reader that panics is an error on the
    /// status line, as MCP answers it; the model, the selection, both undo
    /// lists, the unsaved mark and the BCF list read before are as they were.
    /// The two files that made the app stop before the fix open now.
    #[test]
    fn f5a3_a_reader_panic_is_an_error_and_changes_nothing() {
        use crate::model::{p2, DuctSys, Kind};
        let mut app = blank_app();
        app.start.open = false;
        app.snapshot();
        let a = app.proj.add(0, Kind::Duct { a: p2(0., 0.), b: p2(4000., 0.), w: 400., h: 300., z: 2800., sys: DuctSys::Supply });
        app.snapshot();
        app.proj.add(0, Kind::Duct { a: p2(0., 2000.), b: p2(4000., 2000.), w: 400., h: 300., z: 2800., sys: DuctSys::Supply });
        app.undo();
        app.sel.insert(a);
        app.proj.ensure_guid();
        let issue = crate::openbim::issue_of_view(&app.proj, &app.cam3d, 600.0, &[a], "t.ifc");
        app.open_bcf("first.bcfzip", &crate::openbim::export_bcf_zip(&[issue]).unwrap());
        assert_eq!(app.bcf.import.as_ref().map(|b| b.topics.len()), Some(1));
        app.dirty = false;
        let state = |app: &App| (serde_json::to_string(&app.proj).unwrap(), app.sel.clone(), app.undo_stack.len(), app.redo_stack.len(), app.undo_seq, app.dirty, app.bcf.file.clone(), app.bcf.import.as_ref().map(|b| b.topics.len()));
        let before = state(&app);
        assert!(before.2 >= 1 && before.3 == 1, "{:?}", (before.2, before.3));
        app.open_bcf("bad.bcfzip", TEST_PANIC);
        assert!(app.status.contains("BCF를 읽지 못함") && app.status.contains("앱 내부 오류") && app.status.contains("모델은 그대로") && app.status.contains("test fault"), "{}", app.status);
        assert_eq!(state(&app), before);
        app.open_ifc("bad.ifc", TEST_PANIC);
        assert!(app.status.contains("IFC를 열 수 없습니다") && app.status.contains("앱 내부 오류"), "{}", app.status);
        assert_eq!(state(&app), before);
        // the guard passes a reader's answer through
        assert_eq!(read_guarded(|| Ok::<_, String>(7)), Ok(7));
        assert_eq!(read_guarded(|| Err::<u8, _>("no".to_string())), Err("no".to_string()));
        // the review's valid file 28 (title 전기&amp;통신실 확인) opens
        let v = r#"<?xml version="1.0" encoding="UTF-8"?><Version VersionId="2.1"><DetailedVersion>2.1</DetailedVersion></Version>"#;
        let m = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Markup><Topic Guid=\"000005a3-0000-4000-8000-00000000001f\" TopicType=\"Clash\" TopicStatus=\"Open\"><Title>전기&amp;통신실 확인</Title></Topic></Markup>";
        let z = crate::ziputil::build_stored_zip(&[("bcf.version", v.as_bytes()), ("000005a3-0000-4000-8000-00000000001f/markup.bcf", m.as_bytes())], None).unwrap();
        app.open_bcf("28.bcfzip", &z);
        assert_eq!(app.bcf.import.as_ref().unwrap().topics[0].title, "전기&통신실 확인");
        assert_eq!((serde_json::to_string(&app.proj).unwrap(), app.sel.clone(), app.undo_stack.len()), (before.0, before.1, before.2));
    }

    /// 5A-1 review B3: import, delete, save, undo: the element keeps the GlobalId it
    /// was read with; the file holds no GlobalId for the deleted element.
    #[test]
    fn b3_undo_after_save_keeps_the_read_global_id() {
        let mut src = Project::blank();
        src.add(0, Kind::Column { p: p2(0., 0.), w: 400., d: 400., h: 3000. });
        let read = crate::openbim::import_ifc(&crate::openbim::export_ifc4(&src, "x")).unwrap();
        let (id, gid) = read.ifc_guids.iter().next().map(|(i, g)| (*i, g.clone())).unwrap();
        let dir = std::env::temp_dir().join(format!("planbom-b3-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.pbom");
        let mut app = blank_app();
        app.swap_project(read, None);
        app.undo_stack.clear();
        app.file = Some(file.clone());
        app.sel = [id].into_iter().collect();
        app.delete_selected();
        app.save_project(false);
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(!saved.contains(&gid), "the file holds only GlobalIds of elements it has");
        app.undo();
        assert!(app.proj.elements.iter().any(|e| e.id == id));
        assert_eq!(app.proj.ifc_guids.get(&id), Some(&gid));
        assert!(crate::openbim::export_ifc4(&app.proj, "x").contains(&format!("('{gid}'")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
