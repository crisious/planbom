//! Start screen shown when the program opens.
//!
//! New project settings (discipline, levels, building size, grid and exterior
//! walls, window layout, language), plus open / recent files / sample. The
//! choices are kept between runs: a settings file on the desktop, the browser's
//! storage on the web. Screenshot and walkthrough runs never read or write them.

use crate::app::{App, Pane, Tab};
use crate::i18n::{is_english, set_english, t};
use crate::icons::{self, Icon};
use crate::model::*;
use crate::theme;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, RichText, Sense, Shape, Stroke, UiBuilder};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

/// Which drawings a new project opens on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Template {
    Mech,
    Plumb,
    Elec,
    Arch,
}

impl Template {
    pub const ALL: [Template; 4] = [Template::Mech, Template::Plumb, Template::Elec, Template::Arch];
    pub fn name(self) -> &'static str {
        match self {
            Template::Mech => t("기계 (HVAC)", "Mechanical (HVAC)"),
            Template::Plumb => t("배관·위생", "Plumbing"),
            Template::Elec => t("전기", "Electrical"),
            Template::Arch => t("건축", "Architecture"),
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Template::Mech => t("1층 HVAC 평면과 시스템 탭에서 시작합니다 (덕트·공조 장비).", "Opens on the Level 1 HVAC plan and the Systems tab (ducts, air equipment)."),
            Template::Plumb => t("1층 배관 평면과 시스템 탭에서 시작합니다 (배관·스프링클러).", "Opens on the Level 1 plumbing plan and the Systems tab (pipes, sprinklers)."),
            Template::Elec => t("1층 전력 평면과 시스템 탭에서 시작합니다 (트레이·조명·분전반).", "Opens on the Level 1 power plan and the Systems tab (trays, lights, panels)."),
            Template::Arch => t("1층 건축 평면과 건축 탭에서 시작합니다 (벽·문·창·룸).", "Opens on the Level 1 architectural plan and tab (walls, doors, windows, rooms)."),
        }
    }
    pub fn disc(self) -> Discipline {
        match self {
            Template::Mech => Discipline::Mech,
            Template::Plumb => Discipline::Plumb,
            Template::Elec => Discipline::Elec,
            Template::Arch => Discipline::Arch,
        }
    }
    pub fn tab(self) -> Tab {
        match self {
            Template::Arch => Tab::Arch,
            _ => Tab::Systems,
        }
    }
}

/// How the views are arranged when the program opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    Tile,
    Plan,
    ThreeD,
}

impl Layout {
    pub const ALL: [Layout; 3] = [Layout::Tile, Layout::Plan, Layout::ThreeD];
    pub fn name(self) -> &'static str {
        match self {
            Layout::Tile => t("3D + 평면 나란히", "3D + plan side by side"),
            Layout::Plan => t("평면만", "Plan only"),
            Layout::ThreeD => t("3D만", "3D only"),
        }
    }
}

/// Values for a new project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewProj {
    pub name: String,
    pub template: Template,
    /// levels above ground
    pub floors: u32,
    /// floor to floor height (mm)
    pub floor_h: f32,
    /// add a roof level on top
    pub roof: bool,
    pub grid: bool,
    /// bays and bay size along X (mm)
    pub nx: u32,
    pub sx: f32,
    /// bays and bay size along Y (mm)
    pub ny: u32,
    pub sy: f32,
    /// exterior walls around the building (parapets on the roof)
    pub walls: bool,
}

impl Default for NewProj {
    fn default() -> Self {
        NewProj { name: String::new(), template: Template::Mech, floors: 2, floor_h: 4000.0, roof: true, grid: true, nx: 6, sx: 8000.0, ny: 2, sy: 8000.0, walls: true }
    }
}

impl NewProj {
    /// Building size (mm).
    pub fn size(&self) -> (f32, f32) {
        (self.nx.max(1) as f32 * self.sx.max(1.0), self.ny.max(1) as f32 * self.sy.max(1.0))
    }
}

/// Kept between runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub show_start: bool,
    pub english: bool,
    pub layout: Layout,
    pub show_props: bool,
    pub show_browser: bool,
    /// recently opened or saved project files (desktop)
    pub recent: Vec<String>,
    pub new_proj: NewProj,
    /// BOM draft defaults: fill empty prices with example prices, include architecture
    pub bom_prices: bool,
    pub bom_arch: bool,
    /// AI BOM draft (optional, off until switched on in Options): Claude model,
    /// the API key when the person asked to keep it, and the fingerprint of the
    /// key and model that passed the setup check
    pub ai_enabled: bool,
    pub ai_model: String,
    pub ai_key: String,
    pub ai_remember: bool,
    pub ai_verified: String,
    /// AI connection mode: local multi-CLI (Claude/Codex/Antigravity) or API key
    pub ai_mode: crate::aicli::AiMode,
    /// Per-CLI configuration (Claude, Codex, Antigravity)
    pub cli: [crate::aicli::CliConfig; 3],
    /// Stage 5 O8: the COBie contact of the last export, the start value of a new project
    pub cobie: crate::model::CobieInfo,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            show_start: true,
            english: false,
            layout: Layout::Tile,
            show_props: true,
            show_browser: true,
            recent: vec![],
            new_proj: NewProj::default(),
            bom_prices: true,
            bom_arch: true,
            ai_enabled: false,
            ai_model: String::new(),
            ai_key: String::new(),
            // the key is only written to disk when the person asks for it
            ai_remember: false,
            ai_verified: String::new(),
            ai_mode: crate::aicli::AiMode::LocalCli,
            cli: Default::default(),
            cobie: Default::default(),
        }
    }
}

pub fn parse_settings(s: &str) -> Settings {
    serde_json::from_str(s).unwrap_or_default()
}

/// Start screen state.
#[derive(Default)]
pub struct StartUi {
    pub open: bool,
    /// values being edited (copied from the settings when the screen opens)
    pub form: NewProj,
}

// ---------------------------------------------------------------------------
// New project
// ---------------------------------------------------------------------------

fn level_name(i: u32) -> String {
    if is_english() {
        format!("Level {}", i + 1)
    } else {
        format!("{}층", i + 1)
    }
}

/// Grid column label: A, B, ... Z, AA, AB, ...
pub fn col_label(i: u32) -> String {
    let mut n = i + 1;
    let mut s = String::new();
    while n > 0 {
        n -= 1;
        s.insert(0, (b'A' + (n % 26) as u8) as char);
        n /= 26;
    }
    s
}

/// A project made from the start screen settings.
pub fn build_project(f: &NewProj) -> Project {
    let mut p = Project::blank();
    p.name = if f.name.trim().is_empty() { t("새 프로젝트", "New Project").to_string() } else { f.name.trim().to_string() };
    let floors = f.floors.clamp(1, 60);
    let h = f.floor_h.clamp(2000.0, 12000.0);
    p.levels = (0..floors).map(|i| Level { name: level_name(i), elev: i as f32 * h, height: h }).collect();
    if f.roof {
        p.levels.push(Level { name: t("지붕", "Roof").into(), elev: floors as f32 * h, height: 3000.0 });
    }
    p.make_default_views();
    let (w, d) = f.size();
    let (nx, ny) = (f.nx.clamp(1, 60), f.ny.clamp(1, 60));
    if f.grid {
        for i in 0..=nx {
            let x = i as f32 * f.sx;
            p.add(0, Kind::Grid { a: p2(x, -3200.0), b: p2(x, d + 3200.0), label: col_label(i) });
        }
        for j in 0..=ny {
            let y = j as f32 * f.sy;
            p.add(0, Kind::Grid { a: p2(-3200.0, y), b: p2(w + 3200.0, y), label: format!("{}", j + 1) });
        }
    }
    if f.walls {
        let c = [p2(0.0, 0.0), p2(w, 0.0), p2(w, d), p2(0.0, d)];
        for lvl in 0..floors as usize {
            for k in 0..4 {
                p.add(lvl, Kind::Wall { a: c[k], b: c[(k + 1) % 4], t: WallType::Ext300.thickness(), h, wt: WallType::Ext300 });
            }
        }
        if f.roof {
            for k in 0..4 {
                p.add(floors as usize, Kind::Wall { a: c[k], b: c[(k + 1) % 4], t: WallType::Parapet.thickness(), h: 1100.0, wt: WallType::Parapet });
            }
        }
    }
    p
}

// ---------------------------------------------------------------------------
// Drawing helpers
// ---------------------------------------------------------------------------

const LINE: Color32 = Color32::from_rgb(0xC8, 0xCE, 0xD6);
const NAV_BG: Color32 = Color32::from_rgb(0xE8, 0xEC, 0xF1);
const SIDE_BG: Color32 = Color32::from_rgb(0xF0, 0xF2, 0xF5);
const BODY_BG: Color32 = Color32::from_rgb(0xFA, 0xFB, 0xFC);
const BLUE: Color32 = theme::FILE_TAB;
const BLUE_HOVER: Color32 = Color32::from_rgb(0x2A, 0x72, 0xCC);

fn elide_left(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        s.to_string()
    } else {
        let tail: String = s.chars().skip(n - (max - 1)).collect();
        format!("…{}", tail)
    }
}

/// Plan and section sketch of the new building.
fn preview(p: &egui::Painter, r: Rect, f: &NewProj) {
    p.rect(r, 3.0, Color32::WHITE, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
    let dim = theme::TEXT_DIM;
    let ink = Color32::from_rgb(0x4A, 0x4F, 0x57);
    let gridc = Color32::from_rgb(0x7E, 0x9C, 0xC4);
    let plan_r = Rect::from_min_max(r.min + vec2(10.0, 22.0), pos2(r.left() + r.width() * 0.66, r.bottom() - 24.0));
    let sec_r = Rect::from_min_max(pos2(r.left() + r.width() * 0.70, r.top() + 22.0), r.max - vec2(12.0, 24.0));
    p.text(r.min + vec2(10.0, 5.0), Align2::LEFT_TOP, t("평면", "Plan"), theme::font(10.5), dim);
    p.text(pos2(sec_r.left(), r.top() + 5.0), Align2::LEFT_TOP, t("단면 (레벨)", "Section (levels)"), theme::font(10.5), dim);
    let (w, d) = f.size();
    let m = 16.0;
    let s = ((plan_r.width() - 2.0 * m) / w).min((plan_r.height() - 2.0 * m) / d);
    let c = plan_r.center();
    let map = |x: f32, y: f32| pos2(c.x + (x - w * 0.5) * s, c.y - (y - d * 0.5) * s);
    let foot = Rect::from_two_pos(map(0.0, 0.0), map(w, d));
    p.rect_filled(foot, 0.0, Color32::from_rgb(0xF2, 0xF4, 0xF7));
    if f.grid {
        let ext = 9.0;
        let nx = f.nx.clamp(1, 60);
        let ny = f.ny.clamp(1, 60);
        let step_x = ((nx as f32) / 12.0).ceil().max(1.0) as u32;
        let step_y = ((ny as f32) / 8.0).ceil().max(1.0) as u32;
        for i in 0..=nx {
            let x = map(i as f32 * f.sx, 0.0).x;
            p.extend(Shape::dashed_line(&[pos2(x, foot.top() - ext), pos2(x, foot.bottom() + ext)], Stroke::new(0.8, gridc), 4.0, 2.0));
            if i % step_x == 0 || i == nx {
                let b = pos2(x, foot.top() - ext - 6.0);
                p.circle(b, 6.0, Color32::WHITE, Stroke::new(0.8, gridc));
                p.text(b, Align2::CENTER_CENTER, col_label(i), theme::font(8.0), ink);
            }
        }
        for j in 0..=ny {
            let y = map(0.0, j as f32 * f.sy).y;
            p.extend(Shape::dashed_line(&[pos2(foot.left() - ext, y), pos2(foot.right() + ext, y)], Stroke::new(0.8, gridc), 4.0, 2.0));
            if j % step_y == 0 || j == ny {
                let b = pos2(foot.left() - ext - 6.0, y);
                p.circle(b, 6.0, Color32::WHITE, Stroke::new(0.8, gridc));
                p.text(b, Align2::CENTER_CENTER, format!("{}", j + 1), theme::font(8.0), ink);
            }
        }
    }
    if f.walls {
        p.rect_stroke(foot, 0.0, Stroke::new(2.6, ink), egui::StrokeKind::Middle);
    } else {
        p.rect_stroke(foot, 0.0, Stroke::new(0.8, dim), egui::StrokeKind::Middle);
    }
    // section: the levels stacked
    let floors = f.floors.clamp(1, 60);
    let hh = f.floor_h.clamp(2000.0, 12000.0);
    let total = floors as f32 * hh + if f.roof { 1100.0 } else { 0.0 };
    let ks = (sec_r.height() / total).min(40.0 / hh);
    let bw = sec_r.width() * 0.55;
    let x0 = sec_r.left() + 4.0;
    let base = sec_r.bottom();
    let label_every = ((floors as f32) / 6.0).ceil().max(1.0) as u32;
    for i in 0..floors {
        let y0 = base - i as f32 * hh * ks;
        let y1 = base - (i + 1) as f32 * hh * ks;
        let rr = Rect::from_min_max(pos2(x0, y1), pos2(x0 + bw, y0));
        p.rect(rr, 0.0, if i % 2 == 0 { Color32::from_rgb(0xE4, 0xEA, 0xF2) } else { Color32::from_rgb(0xEE, 0xF2, 0xF7) }, Stroke::new(if f.walls { 1.4 } else { 0.6 }, ink), egui::StrokeKind::Inside);
        if i % label_every == 0 || i + 1 == floors {
            p.line_segment([pos2(x0 + bw, y0), pos2(x0 + bw + 6.0, y0)], Stroke::new(0.8, dim));
            p.text(pos2(x0 + bw + 8.0, y0), Align2::LEFT_CENTER, level_name(i), theme::font(9.5), ink);
        }
    }
    let top = base - floors as f32 * hh * ks;
    if f.roof {
        p.line_segment([pos2(x0, top), pos2(x0 + bw, top)], Stroke::new(1.6, ink));
        if f.walls {
            let ph = (1100.0 * ks).max(2.0);
            p.line_segment([pos2(x0, top), pos2(x0, top - ph)], Stroke::new(1.6, ink));
            p.line_segment([pos2(x0 + bw, top), pos2(x0 + bw, top - ph)], Stroke::new(1.6, ink));
        }
        p.text(pos2(x0 + bw + 8.0, top), Align2::LEFT_CENTER, t("지붕", "Roof"), theme::font(9.5), ink);
    }
    // numbers
    let area = w * d / 1.0e6;
    let txt = format!(
        "{:.1} m × {:.1} m   ·   {} {:.0} m²   ·   {} {:.0} m² ({} {})",
        w / 1000.0,
        d / 1000.0,
        t("바닥", "floor"),
        area,
        t("연면적", "total"),
        area * floors as f32,
        floors,
        t("개 층", "levels")
    );
    p.text(pos2(r.left() + 10.0, r.bottom() - 7.0), Align2::LEFT_BOTTOM, txt, theme::font(11.0), ink);
}

/// Small picture of the sample school for its card.
fn sample_thumb(p: &egui::Painter, r: Rect) {
    p.rect_filled(r, 3.0, Color32::from_rgb(0xEE, 0xF2, 0xF7));
    let q = |x: f32, y: f32| pos2(r.left() + x * r.width(), r.top() + y * r.height());
    let ink = Stroke::new(0.8, Color32::from_rgb(0x5A, 0x60, 0x6A));
    for (k, y) in [0.62, 0.42, 0.22].iter().enumerate() {
        let c = [Color32::from_rgb(0xF4, 0xF4, 0xF2), Color32::from_rgb(0xEA, 0xEA, 0xE8), Color32::from_rgb(0xE0, 0xE2, 0xE4)][k];
        p.add(Shape::convex_polygon(vec![q(0.1, y + 0.12), q(0.55, *y), q(0.9, y + 0.1), q(0.45, y + 0.22)], c, ink));
    }
    p.line_segment([q(0.18, 0.62), q(0.62, 0.5)], Stroke::new(2.2, Color32::from_rgb(0x3A, 0x3E, 0xC8)));
    p.line_segment([q(0.3, 0.68), q(0.74, 0.56)], Stroke::new(2.2, Color32::from_rgb(0xD0, 0x40, 0xC0)));
    p.line_segment([q(0.24, 0.44), q(0.66, 0.33)], Stroke::new(1.6, Color32::from_rgb(0x2E, 0x9A, 0x48)));
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum StartAct {
    Create,
    Open,
    Sample,
    Library,
    Cad,
    Nwd,
    Parts,
    Help,
    Recent(usize),
    Lang(bool),
    Close,
}

// ---------------------------------------------------------------------------
// The screen
// ---------------------------------------------------------------------------

impl App {
    pub fn open_start(&mut self) {
        self.start.form = self.settings.new_proj.clone();
        self.start.open = true;
    }

    pub fn save_settings(&self) {
        if !self.persist {
            return;
        }
        if let Ok(s) = serde_json::to_string_pretty(&self.settings) {
            crate::platform::save_settings(&s);
        }
    }

    /// Arrange the views and palettes as in the settings.
    pub fn apply_layout(&mut self) {
        self.maximized = match self.settings.layout {
            Layout::Tile => None,
            Layout::Plan => Some(Pane::Plan),
            Layout::ThreeD => Some(Pane::ThreeD),
        };
        self.show_props = self.settings.show_props;
        self.show_browser = self.settings.show_browser;
    }

    pub fn start_set_layout(&mut self, l: Layout) {
        self.settings.layout = l;
        self.apply_layout();
    }

    /// Remember a project file in the recent list.
    pub fn note_recent(&mut self, path: &std::path::Path) {
        let s = path.display().to_string();
        self.settings.recent.retain(|r| *r != s);
        self.settings.recent.insert(0, s);
        self.settings.recent.truncate(8);
        self.save_settings();
    }

    /// Replace the project with a new one made from `f`.
    pub fn create_project(&mut self, f: &NewProj) {
        let mut p = build_project(f);
        p.cobie = self.settings.cobie.clone();
        let walls = p.elements.iter().filter(|e| matches!(e.kind, Kind::Wall { .. })).count();
        let grids = p.elements.iter().filter(|e| matches!(e.kind, Kind::Grid { .. })).count();
        self.replace_project(p, None);
        // frame the whole new building (not the sample's start-up close-up)
        self.first_fit = [false, false];
        if let Some(vi) = self.proj.views.iter().position(|v| v.level == 0 && v.disc == f.template.disc() && !v.ceiling) {
            self.cur_view = vi;
        }
        self.tab = f.template.tab();
        self.tab_before_ctx = self.tab;
        self.apply_layout();
        self.status = format!(
            "{} '{}' - {} {}, {} {}, {} {}",
            t("새 프로젝트를 만들었습니다:", "New project created:"),
            self.proj.name,
            self.proj.levels.len(),
            t("개 레벨", "levels"),
            grids,
            t("개 그리드", "grid lines"),
            walls,
            t("개 벽", "walls")
        );
    }

    /// "Create project" on the start screen.
    pub fn start_create(&mut self) {
        if !self.confirm_discard() {
            return;
        }
        let f = self.start.form.clone();
        self.settings.new_proj = f.clone();
        self.create_project(&f);
        self.start.open = false;
        self.save_settings();
    }

    fn start_act(&mut self, a: StartAct) {
        match a {
            StartAct::Create => self.start_create(),
            StartAct::Lang(en) => {
                if self.korean_font || en {
                    set_english(en);
                    self.settings.english = en;
                    self.changed();
                    self.save_settings();
                }
            }
            StartAct::Close => {
                self.start.open = false;
                self.save_settings();
            }
            other => {
                self.start.open = false;
                self.save_settings();
                match other {
                    StartAct::Open => self.open_project(),
                    StartAct::Sample => self.load_sample(),
                    StartAct::Library => self.open_examples(0),
                    StartAct::Cad => {
                        if self.confirm_discard() {
                            let mut f = self.start.form.clone();
                            f.grid = false;
                            f.walls = false;
                            self.create_project(&f);
                            self.link_cad();
                        }
                    }
                    StartAct::Nwd => self.link_nwd(),
                    StartAct::Parts => self.part_edit(),
                    StartAct::Help => self.help_open = true,
                    StartAct::Recent(i) => {
                        let Some(path) = self.settings.recent.get(i).cloned() else { return };
                        if !self.confirm_discard() {
                            return;
                        }
                        let pb = std::path::PathBuf::from(&path);
                        self.load_from(&pb);
                        if self.file.as_deref() != Some(pb.as_path()) {
                            // gone or unreadable: drop it from the list
                            self.settings.recent.retain(|r| *r != path);
                            self.save_settings();
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn start_window(&mut self, ctx: &egui::Context) {
        if !self.start.open {
            return;
        }
        let screen = ctx.screen_rect();
        let w = (screen.width() - 40.0).clamp(640.0, 1000.0);
        let h = (screen.height() - 40.0).clamp(470.0, 640.0);
        let korean_font = self.korean_font;
        let mut act: Option<StartAct> = None;
        let mut layout = self.settings.layout;
        let mut show_props = self.settings.show_props;
        let mut show_browser = self.settings.show_browser;
        let mut show_start = self.settings.show_start;
        let recent = self.settings.recent.clone();
        let form = &mut self.start.form;
        let marks = &mut self.marks;
        let frame = egui::Frame::new()
            .fill(BODY_BG)
            .stroke(Stroke::new(1.0, Color32::from_rgb(0x50, 0x56, 0x5E)))
            .corner_radius(4.0)
            .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(80) });
        let resp = egui::Modal::new(egui::Id::new("start_screen")).backdrop_color(Color32::from_black_alpha(105)).frame(frame).show(ctx, |ui| {
            let (full, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
            let painter = ui.painter().clone();

            // ---- header ----
            let hr = Rect::from_min_size(full.min, vec2(w, 56.0));
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(hr.left_top(), theme::TITLE_BG2);
            mesh.colored_vertex(hr.right_top(), theme::TITLE_BG2);
            mesh.colored_vertex(hr.right_bottom(), theme::TITLE_BG);
            mesh.colored_vertex(hr.left_bottom(), theme::TITLE_BG);
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            painter.add(Shape::mesh(mesh));
            let lr = Rect::from_center_size(pos2(hr.left() + 32.0, hr.center().y), vec2(30.0, 30.0));
            painter.rect_filled(lr, 4.0, Color32::from_rgb(0x1E, 0x6E, 0xD0));
            painter.rect_stroke(lr.shrink(6.0), 0.0, Stroke::new(1.6, Color32::WHITE), egui::StrokeKind::Middle);
            painter.line_segment([pos2(lr.center().x, lr.top() + 6.0), pos2(lr.center().x, lr.bottom() - 6.0)], Stroke::new(1.4, Color32::WHITE));
            painter.line_segment([pos2(lr.left() + 6.0, lr.center().y), pos2(lr.center().x, lr.center().y)], Stroke::new(1.4, Color32::WHITE));
            painter.text(pos2(lr.right() + 12.0, hr.top() + 11.0), Align2::LEFT_TOP, "PlanBOM 2026", theme::bold_font(18.0), Color32::WHITE);
            painter.text(
                pos2(lr.right() + 12.0, hr.bottom() - 10.0),
                Align2::LEFT_BOTTOM,
                t("시작 화면 - 새 프로젝트를 만들거나 파일을 여세요", "Start - create a new project or open a file"),
                theme::font(11.5),
                Color32::from_rgb(0xB4, 0xBA, 0xC2),
            );
            // language
            let mut x = hr.right() - 16.0;
            for (en, label) in [(true, "English"), (false, "한국어")] {
                let gw = painter.layout_no_wrap(label.to_string(), theme::font(12.0), Color32::WHITE).size().x + 22.0;
                let br = Rect::from_min_size(pos2(x - gw, hr.center().y - 12.0), vec2(gw, 24.0));
                x -= gw;
                let enabled = en || korean_font;
                let r = ui.interact(br, egui::Id::new(("start_lang", en)), if enabled { Sense::click() } else { Sense::hover() });
                marks.insert(if en { "start_lang_en" } else { "start_lang_ko" }, br);
                let active = is_english() == en;
                let fill = if active { BLUE } else if r.hovered() && enabled { Color32::from_rgb(0x55, 0x58, 0x5E) } else { Color32::from_rgb(0x3C, 0x3F, 0x44) };
                painter.rect(br, 3.0, fill, Stroke::new(1.0, Color32::from_rgb(0x66, 0x6A, 0x70)), egui::StrokeKind::Inside);
                painter.text(br.center(), Align2::CENTER_CENTER, label, theme::font(12.0), if enabled { Color32::WHITE } else { Color32::GRAY });
                if r.clicked() && enabled && !active {
                    act = Some(StartAct::Lang(en));
                }
            }
            painter.text(pos2(x - 10.0, hr.center().y), Align2::RIGHT_CENTER, t("언어", "Language"), theme::font(11.5), Color32::from_rgb(0xB4, 0xBA, 0xC2));

            // ---- footer ----
            let fr = Rect::from_min_max(pos2(full.left(), full.bottom() - 48.0), full.max);
            painter.rect_filled(fr, egui::CornerRadius { nw: 0, ne: 0, sw: 4, se: 4 }, Color32::from_rgb(0xEC, 0xEE, 0xF2));
            painter.line_segment([fr.left_top(), fr.right_top()], Stroke::new(1.0, LINE));
            let mut fui = ui.new_child(UiBuilder::new().max_rect(fr.shrink2(vec2(18.0, 12.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            fui.checkbox(&mut show_start, t("프로그램을 열 때 이 화면 보이기", "Show this screen when the program opens"));
            fui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let r = ui.add(egui::Button::new(t("닫기", "Close")).min_size(vec2(96.0, 26.0)));
                marks.insert("start_close", r.rect);
                if r.on_hover_text(t("지금 열린 프로젝트로 계속합니다 (ESC)", "Carry on with the open project (ESC)")).clicked() {
                    act = Some(StartAct::Close);
                }
                ui.label(RichText::new(t("설정은 다음에 열 때도 그대로 쓰입니다.", "Your choices are kept for next time.")).color(theme::TEXT_DIM));
            });

            // ---- body columns ----
            let body = Rect::from_min_max(pos2(full.left(), hr.bottom()), pos2(full.right(), fr.top()));
            let nav = Rect::from_min_max(body.min, pos2(body.left() + 214.0, body.bottom()));
            let side = Rect::from_min_max(pos2(body.right() - 286.0, body.top()), body.max);
            let mid = Rect::from_min_max(pos2(nav.right(), body.top()), pos2(side.left(), body.bottom()));
            painter.rect_filled(nav, 0.0, NAV_BG);
            painter.line_segment([nav.right_top(), nav.right_bottom()], Stroke::new(1.0, LINE));
            painter.rect_filled(side, 0.0, SIDE_BG);
            painter.line_segment([side.left_top(), side.left_bottom()], Stroke::new(1.0, LINE));

            // ---- left: what to do ----
            let items: [(Icon, &str, &str, Option<StartAct>, &'static str); 7] = [
                (Icon::New, t("새 프로젝트", "New project"), t("오른쪽 설정으로 만들기", "From the settings on the right"), None, "start_new"),
                (Icon::Open, t("열기...", "Open..."), t("저장한 프로젝트 (.pbom)", "A saved project (.pbom)"), Some(StartAct::Open), "start_open"),
                (Icon::Sample, t("예제 프로젝트", "Sample project"), t("학교 증축 - 기계설비", "School extension - MEP"), Some(StartAct::Sample), "start_sample_nav"),
                (Icon::LinkCad, t("CAD 도면으로 시작...", "Start from CAD..."), t("DWG/DXF 위에 그리기", "Draw over a DWG/DXF"), Some(StartAct::Cad), "start_cad"),
                (Icon::LinkNwd, t("NWD 모델로 시작...", "Start from NWD..."), t("Navisworks 모델 가져오기", "Import a Navisworks model"), Some(StartAct::Nwd), "start_nwd"),
                (Icon::Part, t("부품 모델링", "Part modeling"), t("매개변수 3D 부품 만들기", "Make parametric 3D parts"), Some(StartAct::Parts), "start_parts"),
                (Icon::Help, t("도움말", "Help"), t("사용 방법과 단축키", "How-to and shortcuts"), Some(StartAct::Help), "start_help"),
            ];
            painter.text(nav.min + vec2(16.0, 14.0), Align2::LEFT_TOP, t("시작하기", "Get started"), theme::bold_font(12.5), theme::RIBBON_LABEL_TEXT);
            let mut y = nav.top() + 38.0;
            // closer together in a low window
            let step = ((nav.height() - 42.0) / items.len() as f32).clamp(40.0, 52.0);
            let pad = if step < 49.0 { 5.0 } else { 8.0 };
            for (k, (icon, label, sub, a, mark)) in items.iter().enumerate() {
                let rr = Rect::from_min_size(pos2(nav.left() + 8.0, y), vec2(nav.width() - 16.0, step - 4.0));
                y += step;
                let r = ui.interact(rr, egui::Id::new(("start_nav", k)), Sense::click());
                marks.insert(*mark, rr);
                let selected = a.is_none();
                if selected {
                    painter.rect(rr, 3.0, theme::BTN_ACTIVE, Stroke::new(1.0, theme::BTN_ACTIVE_STROKE), egui::StrokeKind::Inside);
                } else if r.hovered() {
                    painter.rect(rr, 3.0, theme::BTN_HOVER, Stroke::new(1.0, theme::BTN_HOVER_STROKE), egui::StrokeKind::Inside);
                }
                icons::draw(&painter, Rect::from_center_size(pos2(rr.left() + 22.0, rr.center().y), vec2(26.0, 26.0)), *icon, true);
                painter.text(pos2(rr.left() + 44.0, rr.top() + pad), Align2::LEFT_TOP, *label, theme::bold_font(13.0), theme::TEXT);
                painter.text(pos2(rr.left() + 44.0, rr.bottom() - pad), Align2::LEFT_BOTTOM, *sub, theme::font(11.0), theme::TEXT_DIM);
                if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    if let Some(a) = a {
                        act = Some(*a);
                    }
                }
            }

            // ---- right: recent files and the sample ----
            let mut ry = side.top() + 14.0;
            painter.text(pos2(side.left() + 16.0, ry), Align2::LEFT_TOP, t("최근 프로젝트", "Recent projects"), theme::bold_font(12.5), theme::RIBBON_LABEL_TEXT);
            ry += 26.0;
            if recent.is_empty() {
                let msg = if crate::platform::WEB {
                    t("웹에서는 최근 파일 목록이 없습니다.\n'열기'로 프로젝트 파일을 고르세요.", "The web version keeps no recent list.\nUse Open to pick a project file.")
                } else {
                    t("아직 없습니다. 열거나 저장한\n프로젝트가 여기에 나옵니다.", "None yet. Projects you open\nor save show up here.")
                };
                let g = painter.layout(msg.to_string(), theme::font(11.5), theme::TEXT_DIM, side.width() - 32.0);
                let gh = g.size().y;
                painter.galley(pos2(side.left() + 16.0, ry), g, theme::TEXT_DIM);
                ry += gh + 12.0;
            } else {
                // as many as leave room for the examples below
                let fit = ((side.height() - 246.0) / 42.0).clamp(2.0, 5.0) as usize;
                for (i, path) in recent.iter().take(fit).enumerate() {
                    let rr = Rect::from_min_size(pos2(side.left() + 8.0, ry), vec2(side.width() - 16.0, 40.0));
                    ry += 42.0;
                    let r = ui.interact(rr, egui::Id::new(("start_recent", i)), Sense::click());
                    marks.insert(["start_recent_0", "start_recent_1", "start_recent_2", "start_recent_3", "start_recent_4"][i], rr);
                    if r.hovered() {
                        painter.rect(rr, 3.0, theme::BTN_HOVER, Stroke::new(1.0, theme::BTN_HOVER_STROKE), egui::StrokeKind::Inside);
                    }
                    let pb = std::path::Path::new(path);
                    let name = pb.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| path.clone());
                    let dir = pb.parent().map(|d| d.display().to_string()).unwrap_or_default();
                    icons::draw(&painter, Rect::from_center_size(pos2(rr.left() + 16.0, rr.center().y), vec2(20.0, 20.0)), Icon::Open, true);
                    painter.text(pos2(rr.left() + 32.0, rr.top() + 5.0), Align2::LEFT_TOP, elide_left(&name, 30), theme::bold_font(12.0), theme::TEXT);
                    painter.text(pos2(rr.left() + 32.0, rr.bottom() - 5.0), Align2::LEFT_BOTTOM, elide_left(&dir, 38), theme::font(10.5), theme::TEXT_DIM);
                    if r.on_hover_text(path).clicked() {
                        act = Some(StartAct::Recent(i));
                    }
                }
                ry += 6.0;
            }
            painter.line_segment([pos2(side.left() + 12.0, ry), pos2(side.right() - 12.0, ry)], Stroke::new(1.0, LINE));
            ry += 12.0;
            painter.text(pos2(side.left() + 16.0, ry), Align2::LEFT_TOP, t("예제", "Sample"), theme::bold_font(12.5), theme::RIBBON_LABEL_TEXT);
            ry += 26.0;
            let card = Rect::from_min_size(pos2(side.left() + 12.0, ry), vec2(side.width() - 24.0, 92.0));
            let r = ui.interact(card, egui::Id::new("start_sample_card"), Sense::click());
            marks.insert("start_sample", card);
            painter.rect(card, 4.0, if r.hovered() { theme::BTN_HOVER } else { Color32::WHITE }, Stroke::new(1.0, if r.hovered() { theme::BTN_HOVER_STROKE } else { LINE }), egui::StrokeKind::Inside);
            sample_thumb(&painter, Rect::from_min_size(card.min + vec2(8.0, 8.0), vec2(84.0, 76.0)));
            let tx = card.left() + 102.0;
            painter.text(pos2(tx, card.top() + 10.0), Align2::LEFT_TOP, t("학교 증축 - 기계설비", "School Extension - MEP"), theme::bold_font(12.5), theme::TEXT);
            let desc = painter.layout(
                t("3개 레벨 · 덕트·배관·전기·장비\n단가와 금액 · 부품 4개", "3 levels · ducts, pipes, power,\nequipment · prices · 4 parts").to_string(),
                theme::font(11.0),
                theme::TEXT_DIM,
                card.right() - tx - 8.0,
            );
            painter.galley(pos2(tx, card.top() + 32.0), desc, theme::TEXT_DIM);
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                act = Some(StartAct::Sample);
            }
            // the other examples: real drawings, a small office, checked quantities
            let more = Rect::from_min_size(pos2(card.left(), card.bottom() + 8.0), vec2(card.width(), 44.0));
            let r = ui.interact(more, egui::Id::new("start_library"), Sense::click());
            marks.insert("start_library", more);
            painter.rect(more, 4.0, if r.hovered() { theme::BTN_HOVER } else { Color32::WHITE }, Stroke::new(1.0, if r.hovered() { theme::BTN_HOVER_STROKE } else { LINE }), egui::StrokeKind::Inside);
            icons::draw(&painter, Rect::from_center_size(pos2(more.left() + 22.0, more.center().y), vec2(26.0, 26.0)), Icon::Examples, true);
            painter.text(pos2(more.left() + 44.0, more.top() + 6.0), Align2::LEFT_TOP, t("예제 자료실", "Example library"), theme::bold_font(12.5), theme::TEXT);
            painter.text(pos2(more.left() + 44.0, more.bottom() - 6.0), Align2::LEFT_BOTTOM, t("실무·공개 도면과 직접 만든 예제", "Real, published and made-up drawings"), theme::font(11.0), theme::TEXT_DIM);
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                act = Some(StartAct::Library);
            }

            // ---- middle: new project settings ----
            let inner = mid.shrink2(vec2(22.0, 14.0));
            let btn = Rect::from_min_size(pos2(inner.right() - 176.0, inner.bottom() - 36.0), vec2(176.0, 36.0));
            let form_r = Rect::from_min_max(inner.min, pos2(inner.right(), btn.top() - 10.0));
            let mut mui = ui.new_child(UiBuilder::new().max_rect(form_r).layout(egui::Layout::top_down(egui::Align::Min)));
            egui::ScrollArea::vertical().id_salt("start_form").auto_shrink([false, false]).max_height(form_r.height()).show(&mut mui, |ui| {
                ui.label(RichText::new(t("새 프로젝트", "New project")).font(theme::bold_font(17.0)).color(theme::TEXT));
                ui.label(RichText::new(t("설정을 고르고 '프로젝트 만들기'를 누르세요. 레벨과 그리드는 나중에도 바꿀 수 있습니다.", "Pick the settings and press Create project. Levels and grids can be changed later.")).color(theme::TEXT_DIM));
                ui.add_space(8.0);
                egui::Grid::new("start_grid").num_columns(2).spacing([14.0, 9.0]).show(ui, |ui| {
                    ui.label(t("프로젝트 이름", "Project name"));
                    let r = ui.add_sized([300.0, 22.0], egui::TextEdit::singleline(&mut form.name).hint_text(t("새 프로젝트", "New Project")));
                    marks.insert("start_name", r.rect);
                    ui.end_row();

                    ui.label(t("시작 분야", "Discipline"));
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            for (i, tp) in Template::ALL.into_iter().enumerate() {
                                let r = ui.selectable_value(&mut form.template, tp, tp.name());
                                marks.insert(["start_tpl_0", "start_tpl_1", "start_tpl_2", "start_tpl_3"][i], r.rect);
                            }
                        });
                        ui.label(RichText::new(form.template.hint()).small().color(theme::TEXT_DIM));
                    });
                    ui.end_row();

                    ui.label(t("레벨", "Levels"));
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut form.floors).range(1..=60).speed(0.05).suffix(t(" 개 층", " floors")));
                        ui.label(t("층고", "floor height"));
                        ui.add(egui::DragValue::new(&mut form.floor_h).range(2000.0..=12000.0).speed(50.0).max_decimals(0).suffix(" mm"));
                        ui.checkbox(&mut form.roof, t("지붕 레벨", "Roof level"));
                    });
                    ui.end_row();

                    ui.label(t("건물 크기", "Building size"));
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t("가로 (X)", "Width (X)")).color(theme::TEXT_DIM));
                            ui.add(egui::DragValue::new(&mut form.nx).range(1..=60).speed(0.05).suffix(t(" 칸", " bays")));
                            ui.label("×");
                            ui.add(egui::DragValue::new(&mut form.sx).range(1000.0..=30000.0).speed(50.0).max_decimals(0).suffix(" mm"));
                        });
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t("세로 (Y)", "Depth (Y)")).color(theme::TEXT_DIM));
                            ui.add(egui::DragValue::new(&mut form.ny).range(1..=60).speed(0.05).suffix(t(" 칸", " bays")));
                            ui.label("×");
                            ui.add(egui::DragValue::new(&mut form.sy).range(1000.0..=30000.0).speed(50.0).max_decimals(0).suffix(" mm"));
                        });
                    });
                    ui.end_row();

                    ui.label(t("자동으로 그리기", "Draw for me"));
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut form.grid, t("그리드 (A, B… / 1, 2…)", "Grid (A, B… / 1, 2…)"));
                        ui.checkbox(&mut form.walls, t("외벽 (지붕은 파라펫)", "Exterior walls (parapet on the roof)"));
                    });
                    ui.end_row();

                    ui.label(t("화면 배치", "Window layout"));
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            for (i, l) in Layout::ALL.into_iter().enumerate() {
                                let r = ui.radio_value(&mut layout, l, l.name());
                                marks.insert(["start_layout_0", "start_layout_1", "start_layout_2"][i], r.rect);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut show_props, t("속성 창", "Properties"));
                            ui.checkbox(&mut show_browser, t("프로젝트 탐색기", "Project Browser"));
                        });
                    });
                    ui.end_row();
                });
                ui.add_space(10.0);
                let pw = ui.available_width().min(560.0);
                // fill the space that is left (scrolls when the window is very small)
                let ph = (form_r.bottom() - ui.cursor().top() - 4.0).clamp(130.0, 210.0);
                let (pr, _) = ui.allocate_exact_size(vec2(pw, ph), Sense::hover());
                preview(ui.painter(), pr, form);
            });
            // primary button
            let r = ui.interact(btn, egui::Id::new("start_create_btn"), Sense::click());
            marks.insert("start_create", btn);
            painter.rect_filled(btn, 4.0, if r.hovered() { BLUE_HOVER } else { BLUE });
            painter.text(btn.center(), Align2::CENTER_CENTER, t("프로젝트 만들기", "Create project"), theme::bold_font(14.0), Color32::WHITE);
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                act = Some(StartAct::Create);
            }
            let summary = format!("{} · {}", form.template.name(), if form.name.trim().is_empty() { t("새 프로젝트", "New Project") } else { form.name.trim() });
            painter.text(pos2(inner.left(), btn.center().y), Align2::LEFT_CENTER, summary, theme::font(11.5), theme::TEXT_DIM);
        });
        if act.is_none() && resp.should_close() {
            act = Some(StartAct::Close);
        }
        if layout != self.settings.layout || show_props != self.settings.show_props || show_browser != self.settings.show_browser {
            self.settings.layout = layout;
            self.settings.show_props = show_props;
            self.settings.show_browser = show_browser;
            self.apply_layout();
        }
        if show_start != self.settings.show_start {
            self.settings.show_start = show_start;
            self.save_settings();
        }
        if let Some(a) = act {
            self.start_act(a);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(col_label(0), "A");
        assert_eq!(col_label(25), "Z");
        assert_eq!(col_label(26), "AA");
        assert_eq!(col_label(27), "AB");
    }

    #[test]
    fn new_project_from_settings() {
        let f = NewProj { name: "Test".into(), template: Template::Mech, floors: 3, floor_h: 3600.0, roof: true, grid: true, nx: 5, sx: 7200.0, ny: 2, sy: 8400.0, walls: true };
        let p = build_project(&f);
        assert_eq!(p.name, "Test");
        assert_eq!(p.levels.len(), 4);
        assert_eq!(p.levels[2].elev, 7200.0);
        assert_eq!(p.levels[3].elev, 3.0 * 3600.0);
        let grids: Vec<&Element> = p.elements.iter().filter(|e| matches!(e.kind, Kind::Grid { .. })).collect();
        assert_eq!(grids.len(), 6 + 3);
        assert!(matches!(&grids[5].kind, Kind::Grid { label, a, .. } if label == "F" && (a.x - 36000.0).abs() < 0.1));
        let walls: Vec<&Element> = p.elements.iter().filter(|e| matches!(e.kind, Kind::Wall { .. })).collect();
        assert_eq!(walls.len(), 3 * 4 + 4);
        assert!(walls.iter().filter(|e| e.level == 3).all(|e| matches!(e.kind, Kind::Wall { wt: WallType::Parapet, .. })));
        assert!(p.views.iter().any(|v| v.level == 0 && v.disc == Discipline::Mech && !v.ceiling));
        let empty = build_project(&NewProj { grid: false, walls: false, roof: false, floors: 1, ..NewProj::default() });
        assert!(empty.elements.is_empty());
        assert_eq!(empty.levels.len(), 1);
    }

    #[test]
    fn settings_keep_unknown_and_missing_fields_safe() {
        let s = parse_settings(r#"{"english": true, "layout": "Plan"}"#);
        assert!(s.english && s.layout == Layout::Plan && s.show_start && s.new_proj.floors == 2);
        let back = parse_settings(&serde_json::to_string(&s).unwrap());
        assert_eq!(back, s);
        assert_eq!(parse_settings("not json"), Settings::default());
    }
}
