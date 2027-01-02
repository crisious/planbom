//! Pure Rust multi-page vector PDF 1.4 shop drawing plotter and riser diagram exporter.
//!
//! No external C/PDF crates or `std::fs` calls are used, so this module compiles
//! cleanly on both desktop and `wasm32` targets.

use crate::model::{band, p2, rect_corners, Cat, DuctSys, Element, Kind, P2, PipeSys, Project};
use std::collections::BTreeMap;
use std::fmt::Write as _;

const MM_TO_PT: f64 = 72.0 / 25.4;

/// ISO landscape paper sizes for plotted drawing sheets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PaperSize {
    A3Landscape,
    A1Landscape,
}

impl PaperSize {
    /// Width and height in millimetres.
    pub fn size_mm(self) -> (f64, f64) {
        match self {
            PaperSize::A3Landscape => (420.0, 297.0),
            PaperSize::A1Landscape => (841.0, 594.0),
        }
    }

    /// Width and height in PDF points (1/72 inch).
    pub fn size_pt(self) -> (f64, f64) {
        let (w, h) = self.size_mm();
        (w * MM_TO_PT, h * MM_TO_PT)
    }

    pub fn code(self) -> &'static str {
        match self {
            PaperSize::A3Landscape => "A3",
            PaperSize::A1Landscape => "A1",
        }
    }
}

/// Configuration for multi-page vector PDF export.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PdfPlotConfig {
    pub paper: PaperSize,
    pub scale_denom: u32,
    pub project_title: String,
    pub include_riser_diagram: bool,
    pub include_schedule_sheet: bool,
}

impl Default for PdfPlotConfig {
    fn default() -> Self {
        Self {
            paper: PaperSize::A3Landscape,
            scale_denom: 100,
            project_title: "PlanBOM MEP Shop Drawings".to_string(),
            include_riser_diagram: true,
            include_schedule_sheet: true,
        }
    }
}

/// Export the project to a multi-page vector PDF 1.4 byte vector: the sheets of
/// `cfg` only (plans, riser diagram, quantity table), through the one sheet list.
pub fn export_project_pdf(proj: &Project, cfg: &PdfPlotConfig) -> Vec<u8> {
    export_project_pdf_ext(proj, &PdfPlotExtOptions::from_config(cfg))
}

/// Text rendering mode for PDF vector output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PdfTextMode {
    Base14Ascii,
    VectorHangulOutline,
}

/// Cutting plane axis for cross-section sheets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SectionAxis {
    LongitudinalX,
    TransverseY,
}

fn yes() -> bool {
    true
}

fn hundred() -> u32 {
    100
}

/// The one set of drawing choices every way out uses (5B-2 V10): the ribbon, MCP
/// `export_pdf_plot`, PlanScript `PDFPLOT`, the delivery package and the studio's sheet
/// count all read the sheet list [`plan_sheets`] made from these.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PdfPlotExtOptions {
    pub project_name: String,
    pub include_sections: bool,
    pub include_mech_detail: bool,
    pub include_spool_iso: bool,
    pub include_sld: bool,
    pub max_spool_sheets: usize,
    pub text_mode: PdfTextMode,
    /// The riser diagram (drawn only when the model has `RISER ` stubs).
    #[serde(default = "yes")]
    pub include_riser: bool,
    /// The quantity table and legend (continued on as many sheets as it needs).
    #[serde(default = "yes")]
    pub include_schedule: bool,
    /// The paper the user chose; `None` is the default (A3).
    #[serde(default)]
    pub paper: Option<PaperSize>,
    /// The scale asked for (1:`scale_denom`).
    #[serde(default = "hundred")]
    pub scale_denom: u32,
}

impl Default for PdfPlotExtOptions {
    fn default() -> Self {
        Self {
            project_name: "기계설비 시공도".to_string(),
            include_sections: true,
            include_mech_detail: true,
            include_spool_iso: true,
            include_sld: true,
            max_spool_sheets: 4,
            text_mode: PdfTextMode::VectorHangulOutline,
            include_riser: true,
            include_schedule: true,
            paper: None,
            scale_denom: 100,
        }
    }
}

impl PdfPlotExtOptions {
    /// The sheets of a [`PdfPlotConfig`]: plans, riser diagram and quantity table.
    pub fn from_config(cfg: &PdfPlotConfig) -> Self {
        Self {
            project_name: cfg.project_title.clone(),
            include_sections: false,
            include_mech_detail: false,
            include_spool_iso: false,
            include_sld: false,
            include_riser: cfg.include_riser_diagram,
            include_schedule: cfg.include_schedule_sheet,
            paper: Some(cfg.paper),
            scale_denom: cfg.scale_denom,
            ..Self::default()
        }
    }

    /// `text_mode` as the MCP tool and `PDFPLOT` write it (`outline`, `ascii`, `base14`).
    pub fn text_mode_of(word: &str) -> PdfTextMode {
        match word.to_ascii_lowercase().as_str() {
            "ascii" | "base14" => PdfTextMode::Base14Ascii,
            _ => PdfTextMode::VectorHangulOutline,
        }
    }
}

/// What one sheet of the drawing set shows.
#[derive(Debug, Clone, PartialEq)]
pub enum SheetKind {
    Plan { level: usize },
    /// Riser diagram, `page` of `pages` (columns that do not fit go on).
    Riser { page: usize, pages: usize },
    /// Quantity table and legend, `page` of `pages`.
    Schedule { page: usize, pages: usize },
    Section(SectionAxis),
    /// Enlarged detail of one room with equipment (5B-2 V9), `index` into the details.
    MechDetail { index: usize },
    /// The tag table of a detail going on (5B-2 fix), `page` from 1 of `pages` (the detail
    /// sheet itself is page 0).
    MechTags { index: usize, page: usize, pages: usize },
    /// Spool isometric sheet (4 spools a sheet), `page` from 0.
    Spool { page: usize },
    /// Single-line diagram sheet (the 4C W5 split), `page` from 0.
    Sld { page: usize },
}

/// One sheet of the drawing set: what it shows and its title.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub kind: SheetKind,
    pub title: String,
}

/// A PDF and what went into it.
#[derive(Debug, Clone)]
pub struct PdfExport {
    pub bytes: Vec<u8>,
    pub sheets: Vec<Sheet>,
    /// Sentences for the result text (spools left out and the like).
    pub notes: Vec<String>,
}

impl PdfExport {
    /// `. note. note` for a result sentence, or nothing.
    pub fn notes_text(&self) -> String {
        if self.notes.is_empty() {
            String::new()
        } else {
            format!(". {}", self.notes.join(". "))
        }
    }
}

/// One riser column: the stubs of one system at one place, by storey.
#[derive(Debug, Clone, PartialEq)]
struct RiserCol {
    class: crate::mepnet::RunClass,
    at: (i64, i64),
    /// (level, size text) from the lowest storey up.
    sizes: Vec<(usize, String)>,
}

const SPOOLS_PER_SHEET: usize = 4;

/// Everything the sheets need, worked out once for the list and the drawing.
struct SheetPlan {
    sheets: Vec<Sheet>,
    cfg: PdfPlotConfig,
    rows: Vec<[String; 4]>,
    risers: Vec<RiserCol>,
    riser_cols: usize,
    spools: Vec<crate::fabspool::SpoolIsoView>,
    spool_total: usize,
    kec: Option<crate::kecpanel::KecProjectReport>,
    sld: Vec<SldPage>,
    bwo: BTreeMap<u64, usize>,
    notes: Vec<String>,
    /// One view for all plans (5B-2 V9: every storey at the same scale and place).
    plan_view: View2d,
    /// The longitudinal and the transverse section.
    sec_views: [View2d; 2],
    /// Where they cut: [y of A-A (X-Z), x of B-B (Y-Z)], mm.
    sec_at: [f32; 2],
    details: Vec<Detail>,
}

// ---------------------------------------------------------------------------
// One mapping from model mm to sheet points at a true scale (5B-2 V9)
// ---------------------------------------------------------------------------

/// Scales a plan or a section may take; the smallest that fits is used when the asked
/// one does not.
const PLAN_SCALES: [u32; 10] = [50, 100, 200, 300, 500, 600, 1000, 1200, 2000, 5000];
/// Scales of an enlarged detail (then the plan scales above 1:100).
const DETAIL_SCALES: [u32; 4] = [10, 20, 50, 100];
/// Paper kept clear around a drawing, mm on paper on each side.
const VIEW_MARGIN_MM: f64 = 8.0;
/// Room above a plan or detail for the sheet banner, points.
const BANNER_STRIP: f64 = 14.0;

/// Model mm to sheet points at 1:`denom`: `k` = 72 / 25.4 / denom points a mm, the model
/// point `mid` at the middle of `clip`, and the drawing kept inside `clip`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct View2d {
    denom: u32,
    k: f64,
    mid: (f64, f64),
    /// [left, bottom, right, top] in points.
    clip: [f64; 4],
}

impl View2d {
    fn map(&self, x: f64, y: f64) -> (f64, f64) {
        ((self.clip[0] + self.clip[2]) * 0.5 + (x - self.mid.0) * self.k, (self.clip[1] + self.clip[3]) * 0.5 + (y - self.mid.1) * self.k)
    }

    fn pt(&self, p: P2) -> (f64, f64) {
        self.map(f64::from(p.x), f64::from(p.y))
    }

    /// `q <clip> re W n`: what is drawn until the matching `Q` stays in the viewport.
    fn begin_clip(&self, s: &mut PdfStream) {
        s.save();
        let c = self.clip;
        s.clip_rect(c[0], c[1], c[2] - c[0], c[3] - c[1]);
    }
}

/// Whether `bounds` (mm) fit `area` (points) at 1:`denom` with the margin on each side.
fn view_fits(bounds: [f64; 4], area: [f64; 4], denom: u32) -> bool {
    let d = f64::from(denom.max(1));
    let room_w = (area[2] - area[0]) / MM_TO_PT;
    let room_h = (area[3] - area[1]) / MM_TO_PT;
    (bounds[2] - bounds[0]) / d + 2.0 * VIEW_MARGIN_MM <= room_w + 1e-9 && (bounds[3] - bounds[1]) / d + 2.0 * VIEW_MARGIN_MM <= room_h + 1e-9
}

/// The view of `bounds` (model mm [x0, y0, x1, y1]) in `area` (points): 1:`want` when it
/// fits, else the smallest of `scales` that fits (the last when none does). The flag
/// is false when `want` was not used.
fn view2d(bounds: [f64; 4], area: [f64; 4], want: u32, scales: &[u32]) -> (View2d, bool) {
    let want = want.max(1);
    let (denom, used) = if view_fits(bounds, area, want) {
        (want, true)
    } else {
        (scales.iter().copied().find(|&d| view_fits(bounds, area, d)).unwrap_or(scales[scales.len() - 1]), false)
    };
    let k = MM_TO_PT / f64::from(denom);
    (View2d { denom, k, mid: ((bounds[0] + bounds[2]) * 0.5, (bounds[1] + bounds[3]) * 0.5), clip: area }, used)
}

/// The viewport of a plan or detail: the frame's, less the banner strip at the top.
fn drawing_area(pw: f64, ph: f64) -> [f64; 4] {
    let (l, b, r, t) = frame_viewport(pw, ph);
    [l, b, r, t - BANNER_STRIP]
}

/// The viewport of a section: room on the left for the level names.
fn section_area(pw: f64, ph: f64) -> [f64; 4] {
    let a = drawing_area(pw, ph);
    [a[0] + 60.0, a[1], a[2], a[3]]
}

fn grow(b: &mut Option<[f64; 4]>, p: P2) {
    let (x, y) = (f64::from(p.x), f64::from(p.y));
    let v = b.get_or_insert([x, y, x, y]);
    *v = [v[0].min(x), v[1].min(y), v[2].max(x), v[3].max(y)];
}

/// The real outline (mm) of an element for the bounds: walls and columns by their
/// faces, equipment turned by its `rot`, runs by their width. Text, grids and
/// dimensions (and rooms, doors and windows, which sit in walls) are not counted.
fn outline_points(e: &Element) -> Vec<P2> {
    match &e.kind {
        Kind::Wall { a, b, t, .. } => band(*a, *b, *t, 0.0, 0.0).to_vec(),
        Kind::Duct { a, b, w, .. } | Kind::Tray { a, b, w, .. } => band(*a, *b, *w, 0.0, 0.0).to_vec(),
        Kind::Pipe { a, b, .. } => vec![*a, *b],
        Kind::Column { p, w, d, .. } => rect_corners(*p, *w, *d, 0.0).to_vec(),
        Kind::Equip { p, w, d, rot, .. } | Kind::Panel { p, w, d, rot, .. } | Kind::Light { p, w, d, rot, .. } => rect_corners(*p, *w, *d, *rot).to_vec(),
        Kind::Terminal { p, size, .. } => rect_corners(*p, *size, *size, 0.0).to_vec(),
        Kind::Sprinkler { p, .. } => vec![*p],
        _ => Vec::new(),
    }
}

/// The points of rooms, notes, grids and dimensions, which the bounds leave out.
fn mark_points(e: &Element) -> Vec<P2> {
    match &e.kind {
        Kind::Room { a, b, .. } | Kind::Grid { a, b, .. } | Kind::Dim { a, b, .. } => vec![*a, *b],
        Kind::Text { p, .. } => vec![*p],
        _ => Vec::new(),
    }
}

/// With nothing built, the bounds of the rooms, notes, grids and dimensions (5B-2 fix).
fn marked_bounds(proj: &Project) -> Option<[f64; 4]> {
    let mut b = None;
    for e in &proj.elements {
        for p in mark_points(e) {
            grow(&mut b, p);
        }
    }
    b
}

/// Rooms, notes, grids and dimensions wholly outside what the plans show, to be told.
fn outside_plan(proj: &Project, view: &View2d) -> usize {
    let c = view.clip;
    proj.elements
        .iter()
        .filter(|e| {
            let pts = mark_points(e);
            if pts.is_empty() {
                return false;
            }
            let q: Vec<(f64, f64)> = pts.iter().map(|p| view.pt(*p)).collect();
            let (x0, x1) = q.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0)));
            let (y0, y1) = q.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
            x1 < c[0] || x0 > c[2] || y1 < c[1] || y0 > c[3]
        })
        .count()
}

/// The bounds of what is drawn on the levels `on` says yes to.
fn drawn_bounds(proj: &Project, on: impl Fn(usize) -> bool) -> Option<[f64; 4]> {
    let mut b = None;
    for e in proj.elements.iter().filter(|e| on(e.level)) {
        for p in outline_points(e) {
            grow(&mut b, p);
        }
    }
    b
}

/// The building's outline on a level: the outer faces of its walls and columns (what
/// the overall dimension measures); `None` without either.
fn building_bounds(proj: &Project, level: usize) -> Option<[f64; 4]> {
    let mut b = None;
    for e in proj.elements.iter().filter(|e| e.level == level && matches!(e.kind, Kind::Wall { .. } | Kind::Column { .. })) {
        for p in outline_points(e) {
            grow(&mut b, p);
        }
    }
    b
}

/// 50 mm on paper, reading 50 x denom mm: '5 m' at 1:100.
fn draw_scale_bar(s: &mut PdfStream, x: f64, y: f64, denom: u32) -> f64 {
    let bar = 50.0 * MM_TO_PT;
    let metres = 50.0 * f64::from(denom) / 1000.0;
    let label = if (metres - metres.round()).abs() < 1e-9 { format!("{metres:.0} m") } else { format!("{metres} m") };
    s.stroke_rgb(0.15, 0.18, 0.22);
    s.line_width(1.0);
    s.line(x, y, x + bar, y);
    s.line(x, y - 3.0, x, y + 3.0);
    s.line(x + bar, y - 3.0, x + bar, y + 3.0);
    s.fill_rgb(0.15, 0.18, 0.22);
    s.text(x, y + 5.0, 6.5, "F2", "0");
    s.text(x + bar - text_w(&label, 6.5, "F2", PdfTextMode::Base14Ascii), y + 5.0, 6.5, "F2", &label);
    bar
}

/// One enlarged detail: a room (or the units' outline + 1,000 mm) with equipment, on the
/// storeys whose contents there are the same.
#[derive(Debug, Clone, PartialEq)]
struct Detail {
    levels: Vec<usize>,
    /// [x0, y0, x1, y1] in mm.
    area: [f64; 4],
    room: Option<String>,
    /// What the sheet shows (mm): the room and 1,000 mm round it, or the units' outline
    /// and 1,000 mm (then the same as `area`). The view's clip is this, no more.
    shown: [f64; 4],
    view: View2d,
    /// 5B-2 fix: the heads of the tagged things it shows (rooms, units), and their tags
    /// on each of `levels`, in the same order.
    tag_heads: Vec<String>,
    tags: Vec<Vec<String>>,
}

/// What a detail draws of an element, its tag (a unit's or a panel's name, a room's
/// name and number) left out, and the tag (5B-2 fix): storeys are one sheet only when
/// the first is the same for everything they show there. A door or window by its place,
/// not by its wall's number.
fn detail_key(proj: &Project, e: &Element) -> (String, Option<String>) {
    let mut k = e.kind.clone();
    let tag = match &mut k {
        Kind::Equip { name, .. } | Kind::Panel { name, .. } => Some(std::mem::take(name)),
        Kind::Room { name, num, .. } => {
            // 5B-2 fix3: name and number apart, for the table to write as the drawing does
            let t = format!("{}{TAG_SEP}{}", name.trim(), num.trim());
            name.clear();
            num.clear();
            Some(t)
        }
        _ => None,
    };
    let key = match &e.kind {
        Kind::Door { host, d, w, h, flip } => format!("Door {:?} {w} {h} {flip}", proj.host_frame(*host, *d).map(|f| f.0)),
        Kind::Window { host, d, w, h, sill } => format!("Window {:?} {w} {h} {sill}", proj.host_frame(*host, *d).map(|f| f.0)),
        _ => format!("{k:?}"),
    };
    (key, tag)
}

/// The head of a tagged thing's column in a detail's tag table.
fn tag_head(e: &Element) -> String {
    match &e.kind {
        Kind::Equip { et, .. } => format!("{et:?}").to_uppercase(),
        Kind::Panel { .. } => "PANEL".to_string(),
        Kind::Room { .. } => "ROOM".to_string(),
        _ => "-".to_string(),
    }
}

/// Whether what a detail draws of `e` reaches into `a` (mm): its outline, a door or window
/// by its place in its wall, a room by its corners; grids always.
fn reaches_area(proj: &Project, e: &Element, a: [f64; 4]) -> bool {
    let pts = match &e.kind {
        Kind::Door { host, d, .. } | Kind::Window { host, d, .. } => proj.host_frame(*host, *d).map(|f| vec![f.0]).unwrap_or_default(),
        Kind::Grid { .. } => return true,
        Kind::Room { .. } | Kind::Text { .. } | Kind::Dim { .. } => mark_points(e),
        _ => outline_points(e),
    };
    let mut b = None;
    for p in pts {
        grow(&mut b, p);
    }
    b.is_some_and(|b| b[0] <= a[2] && b[2] >= a[0] && b[1] <= a[3] && b[3] >= a[1])
}

/// Round a room, the detail shows this much of its neighbours (mm).
const DETAIL_AROUND: f64 = 1000.0;

/// The details of a model (5B-2 V9): one for each room with a unit in it, and one for
/// the units of a storey in no room; storeys alike are one detail.
fn mech_details(proj: &Project, area: [f64; 4]) -> Vec<Detail> {
    let mut out: Vec<Detail> = Vec::new();
    let mut sigs: Vec<String> = Vec::new();
    let unit = |e: &Element| match &e.kind {
        Kind::Equip { p, w, d, rot, et, .. } => Some((*p, *w, *d, *rot, format!("{et:?}"))),
        Kind::Panel { p, w, d, rot, .. } => Some((*p, *w, *d, *rot, "PANEL".to_string())),
        _ => None,
    };
    for li in proj.levels_by_height() {
        let units: Vec<&Element> = proj.elements.iter().filter(|e| e.level == li && unit(e).is_some()).collect();
        if units.is_empty() {
            continue;
        }
        let rooms: Vec<([f64; 4], String)> = proj
            .elements
            .iter()
            .filter(|e| e.level == li)
            .filter_map(|e| match &e.kind {
                Kind::Room { a, b, name, .. } => {
                    let r = [f64::from(a.x.min(b.x)), f64::from(a.y.min(b.y)), f64::from(a.x.max(b.x)), f64::from(a.y.max(b.y))];
                    Some((r, name.clone()))
                }
                _ => None,
            })
            .collect();
        let inside = |r: &[f64; 4], p: P2| f64::from(p.x) >= r[0] && f64::from(p.x) <= r[2] && f64::from(p.y) >= r[1] && f64::from(p.y) <= r[3];
        let mut groups: Vec<([f64; 4], Option<String>, Vec<&Element>)> = Vec::new();
        let mut loose: Vec<&Element> = Vec::new();
        for u in &units {
            let (p, ..) = unit(u).unwrap();
            match rooms.iter().find(|(r, _)| inside(r, p)) {
                Some((r, name)) => match groups.iter_mut().find(|g| g.1.as_deref() == Some(name.as_str()) && g.0 == *r) {
                    Some(g) => g.2.push(u),
                    None => groups.push((*r, Some(name.clone()), vec![u])),
                },
                None => loose.push(u),
            }
        }
        if !loose.is_empty() {
            let mut b = None;
            for u in &loose {
                for p in outline_points(u) {
                    grow(&mut b, p);
                }
            }
            let b = b.unwrap();
            groups.push(([b[0] - DETAIL_AROUND, b[1] - DETAIL_AROUND, b[2] + DETAIL_AROUND, b[3] + DETAIL_AROUND], None, loose));
        }
        for (r, room, _) in groups {
            // 5B-2 fix: the area and everything the sheet draws there (kind, place, size,
            // turn, height above the floor, flow), not the tags, which go in a table
            let g = if room.is_some() { DETAIL_AROUND } else { 0.0 };
            let shown = [r[0] - g, r[1] - g, r[2] + g, r[3] + g];
            let mut keys: Vec<(String, Option<String>, String)> = proj
                .elements
                .iter()
                .filter(|e| e.level == li && !matches!(e.kind, Kind::Grid { .. }) && reaches_area(proj, e, shown))
                .map(|e| {
                    let (k, t) = detail_key(proj, e);
                    (k, t, tag_head(e))
                })
                .collect();
            keys.sort_unstable();
            let sig = format!("{:.0} {:.0} {:.0} {:.0} | {}", r[0], r[1], r[2], r[3], keys.iter().map(|k| k.0.as_str()).collect::<Vec<_>>().join(" | "));
            let tagged: Vec<&(String, Option<String>, String)> = keys.iter().filter(|k| k.1.is_some()).collect();
            let tags: Vec<String> = tagged.iter().map(|k| k.1.clone().unwrap_or_default()).collect();
            match sigs.iter().position(|s| *s == sig) {
                Some(i) => {
                    out[i].levels.push(li);
                    out[i].tags.push(tags);
                }
                None => {
                    // the room and its round (the loose units' area has it already), at the
                    // largest scale it fits, and clipped to it
                    let scales: Vec<u32> = DETAIL_SCALES.iter().chain(PLAN_SCALES.iter().filter(|d| **d > 100)).copied().collect();
                    let (mut view, _) = view2d(shown, area, scales[0], &scales);
                    let (lo, hi) = (view.map(shown[0], shown[1]), view.map(shown[2], shown[3]));
                    view.clip = [lo.0.max(area[0]), lo.1.max(area[1]), hi.0.min(area[2]), hi.1.min(area[3])];
                    sigs.push(sig);
                    // the heads: the kind, numbered where it comes more than once
                    let mut heads: Vec<String> = Vec::new();
                    for k in &tagged {
                        let n = tagged.iter().filter(|o| o.2 == k.2).count();
                        let seen = heads.iter().filter(|h| h.split(' ').next() == Some(k.2.as_str())).count();
                        heads.push(if n > 1 { format!("{} {}", k.2, seen + 1) } else { k.2.clone() });
                    }
                    out.push(Detail { levels: vec![li], area: r, room, shown, view, tag_heads: heads, tags: vec![tags] });
                }
            }
        }
    }
    out
}

/// '1F', '1F-10F SAME' / '1F-10F 동일', or '1F, 3F SAME' when they are not one run.
fn detail_levels(proj: &Project, levels: &[usize], mode: PdfTextMode) -> String {
    let label = |l: usize| user_label(&proj.level_name(l), &format!("L{}", l + 1), mode);
    // two storeys whose names differ only in Hangul (지상1, 지하1) are both '1(KR)' in
    // ASCII: those get their floor height as well
    let name = |l: usize| {
        let own = label(l);
        let twin = (0..proj.levels.len()).any(|o| o != l && label(o) == own);
        if twin { format!("{own}[{}]", fl_text(proj.levels.get(l).map_or(0.0, |v| v.elev))) } else { own }
    };
    let same = if mode == PdfTextMode::VectorHangulOutline { "동일" } else { "SAME" };
    if levels.len() == 1 {
        return name(levels[0]);
    }
    let order = proj.levels_by_height();
    let pos: Vec<usize> = levels.iter().map(|l| order.iter().position(|x| x == l).unwrap_or(*l)).collect();
    if pos.windows(2).all(|w| w[1] == w[0] + 1) {
        format!("{}-{} {same}", name(levels[0]), name(levels[levels.len() - 1]))
    } else if levels.len() <= 4 {
        format!("{} {same}", levels.iter().map(|l| name(*l)).collect::<Vec<_>>().join(", "))
    } else {
        format!("{}, {} +{} {same}", name(levels[0]), name(levels[1]), levels.len() - 2)
    }
}

/// 'FL+3900', 'FL+0', 'FL-3900' (a basement floor was written 'FL+-3900').
fn fl_text(elev: f32) -> String {
    let v = elev.round();
    if v < 0.0 { format!("FL-{:.0}", -v) } else { format!("FL+{:.0}", v.abs()) }
}

/// The sheet list of the drawing set (5B-2 V10). The total sheet count is its length;
/// it is worked out without drawing the PDF.
pub fn plan_sheets(proj: &Project, opts: &PdfPlotExtOptions) -> Vec<Sheet> {
    sheet_plan(proj, opts).sheets
}

fn size_text(class: crate::mepnet::RunClass, e: &Element) -> String {
    use crate::mepnet::RunClass;
    match (&e.kind, class) {
        (Kind::Pipe { dia, .. }, _) => format!("DN{dia:.0}"),
        (Kind::Duct { w, h, .. }, _) | (Kind::Tray { w, h, .. }, _) => format!("{w:.0}x{h:.0}"),
        (_, RunClass::Pipe(_)) => String::new(),
        _ => String::new(),
    }
}

fn class_code(class: crate::mepnet::RunClass) -> String {
    use crate::mepnet::RunClass;
    match class {
        RunClass::Duct(sys) => format!("{} DUCT", duct_code(sys)),
        RunClass::Pipe(sys) => format!("{} PIPE", pipe_code(sys)),
        RunClass::Tray(crate::model::TraySys::Comm) => "COMM TRAY".to_string(),
        RunClass::Tray(_) => "CT TRAY".to_string(),
    }
}

fn class_rgb(class: crate::mepnet::RunClass) -> (f64, f64, f64) {
    use crate::mepnet::RunClass;
    match class {
        RunClass::Duct(sys) => duct_rgb(sys),
        RunClass::Pipe(sys) => pipe_rgb(sys),
        RunClass::Tray(_) => (0.45, 0.35, 0.12),
    }
}

/// The model's risers: `RISER ` stubs grouped by their system (from the element kind,
/// never from the note's words) and their outer end rounded to 1 mm.
fn riser_columns(proj: &Project) -> Vec<RiserCol> {
    let order = proj.levels_by_height();
    let rank = |l: usize| order.iter().position(|&x| x == l).unwrap_or(l);
    let mut groups: BTreeMap<(crate::mepnet::RunClass, i64, i64), BTreeMap<usize, String>> = BTreeMap::new();
    for e in &proj.elements {
        let Some(r) = crate::mepnet::run_of(e) else { continue };
        if !r.riser {
            continue;
        }
        let at = r.out.unwrap_or(r.b);
        let key = (r.class, at.x.round() as i64, at.y.round() as i64);
        groups.entry(key).or_default().entry(rank(e.level)).or_insert_with(|| size_text(r.class, e));
    }
    groups
        .into_iter()
        .map(|((class, x, y), by)| RiserCol {
            class,
            at: (x, y),
            sizes: by.into_iter().map(|(k, s)| (order.get(k).copied().unwrap_or(k), s)).collect(),
        })
        .collect()
}

/// Spools for the sheets: one of each (system, size) first, then the rest in order;
/// riser stubs of 200 mm or less are left out. Returns (chosen, all there are).
fn choose_spools(proj: &Project, views: Vec<crate::fabspool::SpoolIsoView>, room: usize) -> (Vec<crate::fabspool::SpoolIsoView>, usize) {
    let stub = |v: &crate::fabspool::SpoolIsoView| {
        v.total_length_mm <= 200.0
            && proj.elements.iter().any(|e| {
                e.level == v.level
                    && e.note.starts_with("RISER ")
                    && e.ends().is_some_and(|(a, b)| match (v.segments.first(), v.segments.last()) {
                        (Some(f), Some(l)) => p2(f.start_mm[0], f.start_mm[1]).dist(a) < 1.0 && p2(l.end_mm[0], l.end_mm[1]).dist(b) < 1.0,
                        _ => false,
                    })
            })
    };
    let views: Vec<_> = views.into_iter().filter(|v| !stub(v)).collect();
    let total = views.len();
    let key = |v: &crate::fabspool::SpoolIsoView| {
        (v.system_label.clone(), v.segments.first().map(|s| s.size_label.clone()).unwrap_or_default())
    };
    let mut seen = std::collections::BTreeSet::new();
    let (mut first, mut rest) = (Vec::new(), Vec::new());
    for v in views {
        if seen.insert(key(&v)) {
            first.push(v);
        } else {
            rest.push(v);
        }
    }
    if first.len() >= room {
        first.truncate(room);
        // keep the model's order on the sheets
        return (first, total);
    }
    let more = room - first.len();
    first.extend(rest.into_iter().take(more));
    (first, total)
}

/// Rows of the quantity table: (category, spec, count, length), then the BWO list.
fn schedule_rows(proj: &Project, bwo: &BTreeMap<u64, usize>) -> Vec<[String; 4]> {
    let mut rows: BTreeMap<(&'static str, String), (usize, f64)> = BTreeMap::new();
    for e in &proj.elements {
        if bwo.contains_key(&e.id) {
            continue;
        }
        let (cat_code, spec, len_m) = summarize_element(e);
        let entry = rows.entry((cat_code, spec)).or_insert((0, 0.0));
        entry.0 += 1;
        entry.1 += len_m;
    }
    let mut out: Vec<[String; 4]> = rows
        .into_iter()
        .map(|((c, spec), (n, len))| [c.to_string(), spec, n.to_string(), if len > 0.001 { format!("{len:.2}") } else { "-".to_string() }])
        .collect();
    // the BWO list: one row a kind of opening (same text), with its run of numbers and
    // the levels it is on (a 10-storey model has about 3,000 openings of 20 kinds)
    let mut kinds: BTreeMap<usize, (String, usize, usize, Vec<usize>)> = BTreeMap::new();
    let mut first_of: BTreeMap<String, usize> = BTreeMap::new();
    for e in &proj.elements {
        if let (Some(&n), Kind::Text { s, .. }) = (bwo.get(&e.id), &e.kind) {
            let key = s.trim().to_string();
            let first = *first_of.entry(key.clone()).or_insert(n);
            let k = kinds.entry(first).or_insert_with(|| (key, n, n, Vec::new()));
            k.1 = k.1.min(n);
            k.2 = k.2.max(n);
            if !k.3.contains(&e.level) {
                k.3.push(e.level);
            }
        }
    }
    for (_, (text, lo, hi, mut levels)) in kinds {
        levels.sort_by(|a, b| level_elev(proj, *a).total_cmp(&level_elev(proj, *b)).then(a.cmp(b)));
        let names: Vec<String> = levels.iter().map(|l| proj.level_name(*l)).collect();
        // 5B-2 fix: a range only for storeys next to each other by height; 1F and 3F are
        // '1F, 3F', never '1F-3F'
        let order = proj.levels_by_height();
        let pos: Vec<usize> = levels.iter().map(|l| order.iter().position(|x| x == l).unwrap_or(*l)).collect();
        let on = match names.len() {
            0 => String::new(),
            1 => names[0].clone(),
            n if pos.windows(2).all(|w| w[1] == w[0] + 1) => format!("{}-{}, {n} LEVELS", names[0], names[n - 1]),
            n if n <= 4 => names.join(", "),
            n => format!("{}, {} +{}, {n} LEVELS", names[0], names[1], n - 2),
        };
        let nums = if lo == hi { format!("BWO B{lo}") } else { format!("BWO B{lo}-B{hi}") };
        out.push([nums, format!("{text} ({on})"), (hi - lo + 1).to_string(), "-".to_string()]);
    }
    out
}

/// The BWO numbers no plan had a place for (5B-2 fix), one row each with its storey and
/// place (mm), after the BWO list.
fn lost_rows(proj: &Project, lost: &[(usize, usize, f64, f64)], mode: PdfTextMode) -> Vec<[String; 4]> {
    lost.iter()
        .map(|&(level, n, x, y)| {
            let on = proj.level_name(level);
            let spec = match mode {
                PdfTextMode::VectorHangulOutline => format!("평면에 적지 못한 번호 ({on}, X {x:.0}, Y {y:.0})"),
                PdfTextMode::Base14Ascii => format!("NOT ON PLAN ({on}, X {x:.0}, Y {y:.0})"),
            };
            [format!("BWO B{n}"), spec, "1".to_string(), "-".to_string()]
        })
        .collect()
}

fn level_elev(proj: &Project, l: usize) -> f32 {
    proj.levels.get(l).map_or(0.0, |v| v.elev)
}

/// BWO markers (`BWO-` text) numbered B1, B2, .. by (text, level height, model order),
/// so the markers of one kind are one run of numbers and the list is one row a kind.
fn bwo_numbers(proj: &Project) -> BTreeMap<u64, usize> {
    let mut marks: Vec<(&str, f32, usize, u64)> = proj
        .elements
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match &e.kind {
            Kind::Text { s, .. } if s.trim_start().starts_with("BWO-") => Some((s.trim(), level_elev(proj, e.level), i, e.id)),
            _ => None,
        })
        .collect();
    marks.sort_by(|a, b| a.0.cmp(b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    marks.into_iter().enumerate().map(|(i, m)| (m.3, i + 1)).collect()
}

/// Rows of a table sheet and riser columns of a riser sheet that fit the paper.
fn table_room(ph: f64) -> usize {
    let (_, vp_b, _, vp_t) = frame_viewport(1000.0, ph);
    (((vp_t - 34.0 - (vp_b + 8.0)) / TABLE_ROW_H).floor() as usize).max(1)
}

fn riser_room(pw: f64) -> usize {
    let (vp_l, _, vp_r, _) = frame_viewport(pw, 1000.0);
    (((vp_r - 170.0) - (vp_l + 90.0)) / RISER_COL_W).floor().max(1.0) as usize
}

const TABLE_ROW_H: f64 = 16.0;
const RISER_COL_W: f64 = 64.0;

fn sheet_plan(proj: &Project, opts: &PdfPlotExtOptions) -> SheetPlan {
    let mut notes = Vec::new();
    let want = opts.scale_denom.max(1);
    // one scale and one place for every plan: the union of all storeys; with nothing
    // built, the rooms, notes, grids and dimensions (5B-2 fix: rooms far from the origin)
    let plan_bounds = drawn_bounds(proj, |_| true)
        .or_else(|| marked_bounds(proj))
        .unwrap_or([0.0, 0.0, 12_000.0, 8_000.0]);
    // A3 unless the plans do not fit it at 1:200 (whatever scale was asked); a paper the
    // user chose stays
    let paper = match opts.paper {
        Some(p) => p,
        None => {
            let (w3, h3) = PaperSize::A3Landscape.size_pt();
            let (v3, _) = view2d(plan_bounds, drawing_area(w3, h3), 200, &PLAN_SCALES);
            if v3.denom > 200 {
                notes.push(format!("평면도가 A3에서 1:{}이 되어(1:200에 들어가지 않음) A1으로 그렸습니다", v3.denom));
                PaperSize::A1Landscape
            } else {
                PaperSize::A3Landscape
            }
        }
    };
    let (pw, ph) = paper.size_pt();
    let (plan_view, used) = view2d(plan_bounds, drawing_area(pw, ph), want, &PLAN_SCALES);
    if !used {
        notes.push(format!("평면도: 요청 1:{want}은 {}에 들어가지 않아 1:{}", paper.code(), plan_view.denom));
    }
    let out = outside_plan(proj, &plan_view);
    if out > 0 {
        notes.push(format!("평면도의 그림 범위 밖에 있어 보이지 않는 요소 {out}개 (실, 글, 격자, 치수)"));
    }
    let sec_views = [SectionAxis::LongitudinalX, SectionAxis::TransverseY].map(|axis| {
        let (b, used) = view2d(section_bounds(proj, axis, plan_bounds), section_area(pw, ph), want, &PLAN_SCALES);
        if !used && opts.include_sections {
            let name = if axis == SectionAxis::LongitudinalX { "종단면도" } else { "횡단면도" };
            notes.push(format!("{name}: 요청 1:{want}은 {}에 들어가지 않아 1:{}", paper.code(), b.denom));
        }
        b
    });
    let details = if opts.include_mech_detail { mech_details(proj, drawing_area(pw, ph)) } else { Vec::new() };
    let cfg = PdfPlotConfig {
        paper,
        scale_denom: want,
        project_title: opts.project_name.clone(),
        include_riser_diagram: opts.include_riser,
        include_schedule_sheet: opts.include_schedule,
    };
    let mut sheets = Vec::new();
    // low to high, as the risers, details and sections (5B-2 fix)
    let order = if proj.levels.is_empty() { vec![0] } else { proj.levels_by_height() };
    for &li in &order {
        sheets.push(Sheet { kind: SheetKind::Plan { level: li }, title: format!("PLAN: {}", proj.levels.get(li).map(|l| l.name.clone()).unwrap_or_else(|| format!("LEVEL {}", li + 1))) });
    }
    let risers = if opts.include_riser { riser_columns(proj) } else { Vec::new() };
    let riser_cols = riser_room(pw);
    let rpages = risers.len().div_ceil(riser_cols);
    for page in 0..rpages {
        sheets.push(Sheet { kind: SheetKind::Riser { page, pages: rpages }, title: format!("MEP VERTICAL RISER DIAGRAM{}", of_pages(page, rpages)) });
    }
    if opts.include_riser && risers.is_empty() {
        notes.push("입상(RISER 토막)이 없어 입상도를 만들지 않았습니다".to_string());
    }
    let bwo = bwo_numbers(proj);
    let sec_at = section_cuts(proj, plan_bounds);
    let mut rows = if opts.include_schedule { schedule_rows(proj, &bwo) } else { Vec::new() };
    // 5B-2 fix: the BWO numbers a plan has no place for, near or far, are listed with
    // their storey and place; the plans are drawn once here to find them
    let lost = if bwo.is_empty() { Vec::new() } else { lost_bwo(proj, &cfg, &bwo, &plan_view, opts.include_sections.then_some(sec_at), &order, pw, ph, opts.text_mode) };
    if !lost.is_empty() {
        if opts.include_schedule {
            rows.extend(lost_rows(proj, &lost, opts.text_mode));
        } else {
            notes.push(format!("평면에 자리가 없어 적지 못한 BWO 번호 {}개 (일람표를 켜면 층과 좌표를 적습니다)", lost.len()));
        }
    }
    if opts.include_schedule {
        let pages = rows.len().div_ceil(table_room(ph)).max(1);
        for page in 0..pages {
            sheets.push(Sheet { kind: SheetKind::Schedule { page, pages }, title: format!("SCHEDULE & LEGEND{}", of_pages(page, pages)) });
        }
    }
    if opts.include_sections {
        sheets.push(Sheet { kind: SheetKind::Section(SectionAxis::LongitudinalX), title: "LONGITUDINAL SECTION (X-Z)".to_string() });
        sheets.push(Sheet { kind: SheetKind::Section(SectionAxis::TransverseY), title: "TRANSVERSE SECTION (Y-Z)".to_string() });
    }
    if opts.include_mech_detail && details.is_empty() {
        notes.push("장비나 분전반이 없어 기계실 상세도를 만들지 않았습니다".to_string());
    }
    let mut cut_tags = 0;
    for (index, d) in details.iter().enumerate() {
        let what = d.room.as_deref().map_or("EQUIPMENT".to_string(), |r| user_label(r, "ROOM", PdfTextMode::Base14Ascii));
        let on = detail_levels(proj, &d.levels, PdfTextMode::Base14Ascii);
        sheets.push(Sheet { kind: SheetKind::MechDetail { index }, title: format!("MECH DETAIL: {what} {on}") });
        // 5B-2 fix: the rest of its tag table, when the sheet has no room for all of it
        if let Some(t) = tag_table(proj, d, pw, ph, opts.text_mode) {
            for page in 1..=t.more() {
                sheets.push(Sheet { kind: SheetKind::MechTags { index, page, pages: t.more() + 1 }, title: format!("MECH DETAIL: {what} {on} TAGS{}", of_pages(page, t.more() + 1)) });
            }
            cut_tags += t.cut;
        }
    }
    if cut_tags > 0 {
        notes.push(format!("층별 태그 표의 글 {cut_tags}개는 종이 폭보다 길어 가운데를 ...로 줄였습니다"));
    }
    // with max_spool_sheets 0 the spools are still counted, for the note (5B-2 fix)
    let (spools, spool_total) = if opts.include_spool_iso {
        let report = crate::fabspool::analyze_fab_spools(proj);
        let views = crate::fabspool::build_spool_iso_views(proj, &report);
        choose_spools(proj, views, opts.max_spool_sheets.saturating_mul(SPOOLS_PER_SHEET))
    } else {
        (Vec::new(), 0)
    };
    for page in 0..spools.len().div_ceil(SPOOLS_PER_SHEET) {
        sheets.push(Sheet { kind: SheetKind::Spool { page }, title: format!("SPOOL ISOMETRIC FABRICATION #{:02}", page + 1) });
    }
    if spools.len() < spool_total {
        notes.push(format!("스풀 {spool_total}개 중 {}개를 그렸습니다 (max_spool_sheets {})", spools.len(), opts.max_spool_sheets));
    }
    let kec = opts.include_sld.then(|| crate::kecpanel::evaluate_kec_project(proj, None));
    let sld = kec.as_ref().map(|r| sld_pages(r, sld_bus_w(pw), opts.text_mode)).unwrap_or_default();
    for (page, _) in sld.iter().enumerate() {
        sheets.push(Sheet { kind: SheetKind::Sld { page }, title: "ELECTRICAL SINGLE-LINE DIAGRAM (SLD)".to_string() });
    }
    SheetPlan { sheets, cfg, rows, risers, riser_cols, spools, spool_total, kec, sld, bwo, notes, plan_view, sec_views, sec_at, details }
}

/// What a section shows (mm): along its axis the plans' extent and 1,000 mm more each
/// side; up, from 300 mm under the lowest storey to the top of the highest wall (or of
/// the highest storey).
fn section_bounds(proj: &Project, axis: SectionAxis, plan: [f64; 4]) -> [f64; 4] {
    let (u0, u1) = match axis {
        SectionAxis::LongitudinalX => (plan[0], plan[2]),
        SectionAxis::TransverseY => (plan[1], plan[3]),
    };
    let z0 = proj.levels.iter().map(|l| f64::from(l.elev)).fold(f64::MAX, f64::min);
    let z0 = if z0 == f64::MAX { 0.0 } else { z0 } - 300.0;
    let mut z1 = proj.levels.iter().map(|l| f64::from(l.elev + l.height)).fold(z0 + 3300.0, f64::max);
    for e in &proj.elements {
        if let Kind::Wall { h, .. } = &e.kind {
            z1 = z1.max(f64::from(proj.levels.get(e.level).map_or(0.0, |l| l.elev) + h));
        }
    }
    [u0 - 1000.0, z0, u1 + 1000.0, z1]
}

/// How far a section looks past its cut (5B-2 V9), mm: a deeper one grows the PDF.
const SECTION_DEPTH: f32 = 6000.0;

/// Where the two sections cut, [y of A-A (X-Z), x of B-B (Y-Z)]: the middle of the
/// building (its walls and columns on every storey, else all that is drawn), moved 500 mm
/// at a time (at most 20 times) while it falls inside a wall that runs along the section:
/// toward where the section looks (A-A +y, B-B -x), so the wall is left behind it.
fn section_cuts(proj: &Project, plan: [f64; 4]) -> [f32; 2] {
    let mut b = None;
    for l in 0..proj.levels.len() {
        if let Some(x) = building_bounds(proj, l) {
            grow(&mut b, p2(x[0] as f32, x[1] as f32));
            grow(&mut b, p2(x[2] as f32, x[3] as f32));
        }
    }
    let b = b.unwrap_or(plan);
    let mid = [((b[1] + b[3]) * 0.5) as f32, ((b[0] + b[2]) * 0.5) as f32];
    [0, 1].map(|k| {
        let mut at = mid[k].round();
        for _ in 0..20 {
            if !in_parallel_wall(proj, k, at) {
                break;
            }
            at += if k == 0 { 500.0 } else { -500.0 };
        }
        at
    })
}

/// A wall along the section (`k` 0: along x, cut at y = `at`; 1: along y, cut at x = `at`)
/// whose thickness `at` is in: the cut would run inside it.
fn in_parallel_wall(proj: &Project, k: usize, at: f32) -> bool {
    proj.elements.iter().any(|e| match &e.kind {
        Kind::Wall { a, b, t, .. } => {
            let (da, db, ua, ub) = if k == 0 { (a.y, b.y, a.x, b.x) } else { (a.x, b.x, a.y, b.y) };
            // along the section: across it by less than 1 in 20 of its length
            (db - da).abs() * 20.0 <= (ub - ua).abs() && (at - (da + db) * 0.5).abs() < t * 0.5
        }
        _ => false,
    })
}

/// The faces a section sees (5B-2 V9): every element's solids (`element_solids`, joined as
/// in the 3D view) cut by `view3d::clip_faces` to the box [at, at + 6,000] across it. A-A
/// (X-Z) stands at y = at and looks to +y, so x runs left to right; B-B (Y-Z) stands at
/// x = at and looks to -x (the box is [at - 6,000, at]), so y runs left to right. Only the
/// faces turned to the viewer, far ones first, the cut faces last at their depth.
fn section_faces(proj: &Project, axis: SectionAxis, at: f32) -> (Vec<crate::view3d::Face>, crate::view3d::ClipReport) {
    use crate::view3d::{clip_faces_report, v3, Face, SectionBox, V3};
    use eframe::egui::Color32;
    let far = 1.0e6;
    let (min_mm, max_mm) = match axis {
        SectionAxis::LongitudinalX => ([-far, at, -far], [far, at + SECTION_DEPTH, far]),
        SectionAxis::TransverseY => ([at - SECTION_DEPTH, -far, -far], [at, far, far]),
    };
    let k = if axis == SectionAxis::LongitudinalX { 1 } else { 0 };
    let joins = crate::model::compute_joins(proj);
    let mut faces: Vec<Face> = Vec::new();
    let mut solid = 0u32;
    for e in &proj.elements {
        for s3 in crate::solids::element_solids(proj, Some(&joins), e) {
            solid += 1;
            // a solid wholly out of the band needs no faces (clip_faces would drop it)
            let (lo, hi) = s3.bbox();
            if hi[k] < min_mm[k] || lo[k] > max_mm[k] {
                continue;
            }
            for ring in s3.faces() {
                if ring.len() < 3 {
                    continue;
                }
                let pts: Vec<V3> = ring.iter().map(|p| v3(p[0], p[1], p[2])).collect();
                // Newell's normal: outward, as the loops turn counter-clockwise from outside
                let mut n = V3::default();
                for i in 0..pts.len() {
                    let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                    n.x += (a.y - b.y) * (a.z + b.z);
                    n.y += (a.z - b.z) * (a.x + b.x);
                    n.z += (a.x - b.x) * (a.y + b.y);
                }
                faces.push(Face { pts, n: n.norm(), color: Color32::WHITE, edge: Color32::BLACK, edges: u16::MAX, id: e.id, alpha: 255, lines: None, solid, cut: false });
            }
        }
    }
    let (cut, rep) = clip_faces_report(&faces, &SectionBox { enabled: true, min_mm, max_mm });
    // toward the viewer, and how far from it (mm)
    let toward = |f: &Face| match axis {
        SectionAxis::LongitudinalX => f.n.y < -0.01,
        SectionAxis::TransverseY => f.n.x > 0.01,
    };
    let depth = |f: &Face| {
        let m = f.pts.iter().fold(0.0f64, |s, p| s + f64::from(if axis == SectionAxis::LongitudinalX { p.y - at } else { at - p.x }));
        m / f.pts.len().max(1) as f64
    };
    // 5B-2 fix later-1: a face running obliquely away from the viewer (its depth over
    // more than STRIP_DEPTH mm) is drawn as strips across u, each of depth within
    // STRIP_DEPTH, so two faces overlapping in u are ordered by their depth there rather
    // than by their mean depths
    let x_axis = axis == SectionAxis::LongitudinalX;
    let mut seen: Vec<(f64, Face)> = Vec::new();
    for f in cut.into_iter().filter(|f| toward(f)) {
        for part in depth_strips(f, x_axis, at) {
            seen.push((depth(&part), part));
        }
    }
    seen.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cut.cmp(&b.1.cut)));
    (seen.into_iter().map(|(_, f)| f).collect(), rep)
}

/// Depth change allowed within one strip of an oblique section face, mm.
const STRIP_DEPTH: f64 = 100.0;
/// Most strips one face is cut into.
const STRIP_MAX: usize = 128;
/// The strips' seams sit on multiples of this times a power of two along u, mm (5B-2
/// fix3): two faces that meet are cut at the same places, so which is in front is
/// settled once where they cross rather than in dashes.
const STRIP_GRID: f64 = 25.0;

/// The seams of a face from u0 to u1 whose depth changes by `depth` over it: multiples
/// of `STRIP_GRID` times the largest power of two (from 1/16 up) keeping each strip's
/// depth change within `STRIP_DEPTH`, at most `STRIP_MAX` strips.
fn strip_seams(u0: f64, u1: f64, depth: f64) -> Vec<f64> {
    let width = STRIP_DEPTH * (u1 - u0) / depth;
    let mut step = STRIP_GRID / 16.0;
    while step * 2.0 <= width {
        step *= 2.0;
    }
    if step > width {
        // steeper than the finest grid: equal strips, as before
        let n = ((depth / STRIP_DEPTH).ceil() as usize).clamp(2, STRIP_MAX);
        return (1..n).map(|i| u0 + (u1 - u0) * i as f64 / n as f64).collect();
    }
    while (u1 - u0) / step >= STRIP_MAX as f64 {
        step *= 2.0;
    }
    let first = (u0 / step).floor() as i64 + 1;
    (first..).map(|k| k as f64 * step).take_while(|&c| c < u1 - 1e-6).filter(|&c| c > u0 + 1e-6).collect()
}

/// A seen (not cut) face whose depth from the section plane changes by more than
/// `STRIP_DEPTH` across u, as strips of u (each `lines` its own part of the face's
/// outline, for the drawing to stroke without the seams); other faces as they are.
fn depth_strips(f: crate::view3d::Face, x_axis: bool, at: f32) -> Vec<crate::view3d::Face> {
    use crate::view3d::{v3, V3};
    let u = |p: &V3| f64::from(if x_axis { p.x } else { p.y });
    let d = |p: &V3| f64::from(if x_axis { p.y - at } else { at - p.x });
    if f.cut || f.lines.is_some() || f.pts.len() < 3 {
        return vec![f];
    }
    let (mut u0, mut u1, mut d0, mut d1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for p in &f.pts {
        (u0, u1, d0, d1) = (u0.min(u(p)), u1.max(u(p)), d0.min(d(p)), d1.max(d(p)));
    }
    if d1 - d0 <= STRIP_DEPTH || u1 - u0 < 1.0 {
        return vec![f];
    }
    let seams = strip_seams(u0, u1, d1 - d0);
    let n = seams.len() + 1;
    // a point of segment a-b at u = c
    let at_u = |a: &V3, b: &V3, c: f64| {
        let t = ((c - u(a)) / (u(b) - u(a))) as f32;
        v3(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.z + (b.z - a.z) * t)
    };
    // the polygon kept on one side of u = c (Sutherland-Hodgman)
    let keep = |pts: &[V3], c: f64, above: bool| -> Vec<V3> {
        let inside = |p: &V3| if above { u(p) >= c } else { u(p) <= c };
        let mut out = Vec::new();
        for i in 0..pts.len() {
            let (a, b) = (&pts[i], &pts[(i + 1) % pts.len()]);
            match (inside(a), inside(b)) {
                (true, true) => out.push(*b),
                (true, false) => out.push(at_u(a, b, c)),
                (false, true) => {
                    out.push(at_u(a, b, c));
                    out.push(*b);
                }
                (false, false) => {}
            }
        }
        out
    };
    // the outline's segments between u = a and u = b
    let outline = |a: f64, b: f64| -> Vec<[V3; 2]> {
        let mut out = Vec::new();
        for i in 0..f.pts.len() {
            let (mut p, mut q) = (f.pts[i], f.pts[(i + 1) % f.pts.len()]);
            if u(&p) > u(&q) {
                std::mem::swap(&mut p, &mut q);
            }
            if u(&q) < a || u(&p) > b {
                continue;
            }
            if (u(&q) - u(&p)).abs() < 1e-6 {
                out.push([p, q]);
                continue;
            }
            let p2 = if u(&p) < a { at_u(&p, &q, a) } else { p };
            let q2 = if u(&q) > b { at_u(&p, &q, b) } else { q };
            out.push([p2, q2]);
        }
        out
    };
    let mut parts = Vec::with_capacity(n);
    for i in 0..n {
        let (a, b) = (if i == 0 { u0 } else { seams[i - 1] }, if i + 1 == n { u1 } else { seams[i] });
        // the fill reaches 2 mm past each seam so no hairline shows between two strips
        let pts = keep(&keep(&f.pts, a - 2.0, true), b + 2.0, false);
        if pts.len() < 3 {
            continue;
        }
        let mut part = f.clone();
        part.pts = pts;
        part.lines = Some(outline(a, b));
        parts.push(part);
    }
    parts
}

/// The building's width across a section on a level (5B-2 fix): the x (A-A) or y (B-B)
/// range of its walls and columns, where the slab is drawn thick.
fn slab_span(proj: &Project, level: usize, axis: SectionAxis) -> Option<(f64, f64)> {
    building_bounds(proj, level).map(|b| if axis == SectionAxis::LongitudinalX { (b[0], b[2]) } else { (b[1], b[3]) })
}

/// What a section shows (5B-2 fix), for the elements `want` picks: whether each is cut and
/// the (u, z) box, mm, of its cut or seen faces. A face is seen when one of its sample
/// points (its middle and halfway from it to each corner) lies in no face of another element
/// that is nearer by more than 1 mm; elements with no such face are hidden and left out.
fn section_seen(
    faces: &[crate::view3d::Face],
    axis: SectionAxis,
    at: f32,
    want: impl Fn(u64) -> bool,
) -> std::collections::HashMap<u64, (bool, [f64; 4])> {
    const CELL: f64 = 1000.0;
    let x_axis = axis == SectionAxis::LongitudinalX;
    let polys: Vec<(Vec<(f64, f64)>, f64)> = faces
        .iter()
        .map(|f| {
            let pts: Vec<(f64, f64)> = f.pts.iter().map(|p| (f64::from(if x_axis { p.x } else { p.y }), f64::from(p.z))).collect();
            let d = f.pts.iter().map(|p| f64::from(if x_axis { p.y - at } else { at - p.x })).sum::<f64>() / f.pts.len().max(1) as f64;
            (pts, d)
        })
        .collect();
    let bbox = |pts: &[(f64, f64)]| {
        pts.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)])
    };
    let cell = |v: f64| (v / CELL).floor() as i64;
    let mut grid: std::collections::HashMap<(i64, i64), Vec<usize>> = std::collections::HashMap::new();
    for (i, (pts, _)) in polys.iter().enumerate() {
        let b = bbox(pts);
        for cx in cell(b[0])..=cell(b[2]) {
            for cz in cell(b[1])..=cell(b[3]) {
                grid.entry((cx, cz)).or_default().push(i);
            }
        }
    }
    let inside = |q: (f64, f64), pts: &[(f64, f64)]| {
        let mut c = false;
        let n = pts.len();
        for k in 0..n {
            let (a, b) = (pts[k], pts[(k + 1) % n]);
            if (a.1 > q.1) != (b.1 > q.1) && q.0 < a.0 + (q.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
                c = !c;
            }
        }
        c
    };
    let mut out: std::collections::HashMap<u64, (bool, [f64; 4])> = std::collections::HashMap::new();
    for (i, f) in faces.iter().enumerate() {
        if !want(f.id) || polys[i].0.len() < 3 {
            continue;
        }
        let (pts, d) = &polys[i];
        let n = pts.len() as f64;
        let c = pts.iter().fold((0.0, 0.0), |s, p| (s.0 + p.0 / n, s.1 + p.1 / n));
        let covered = |q: (f64, f64)| {
            grid.get(&(cell(q.0), cell(q.1))).is_some_and(|js| {
                js.iter().any(|&j| faces[j].id != f.id && polys[j].1 < d - 1.0 && inside(q, &polys[j].0))
            })
        };
        let seen = f.cut || std::iter::once(c).chain(pts.iter().map(|p| ((c.0 + p.0) * 0.5, (c.1 + p.1) * 0.5))).any(|q| !covered(q));
        if seen {
            let b = bbox(pts);
            let e = out.entry(f.id).or_insert((false, b));
            e.0 |= f.cut;
            e.1 = [e.1[0].min(b[0]), e.1[1].min(b[1]), e.1[2].max(b[2]), e.1[3].max(b[3])];
        }
    }
    out
}

/// Label places beside a thing drawn over the box p0-p1 (points): along it for a long bar,
/// else above, below, right, left and above right (never on it).
fn box_cands(p0: (f64, f64), p1: (f64, f64), w: f64, size: f64) -> Vec<(f64, f64)> {
    let (x0, x1, y0, y1) = (p0.0.min(p1.0), p0.0.max(p1.0), p0.1.min(p1.1), p0.1.max(p1.1));
    let (bw, bh) = (x1 - x0, y1 - y0);
    let (xm, ym) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
    if bw >= 3.0 * bh && bw > 8.0 {
        run_cands((x0, ym), (x1, ym), bh * 0.5, w, size)
    } else if bh >= 3.0 * bw && bh > 8.0 {
        run_cands((xm, y0), (xm, y1), bw * 0.5, w, size)
    } else {
        point_cands((xm, ym), bw.max(bh) * 0.5, w, size)[1..].to_vec()
    }
}

/// The line colour of an element in a section.
fn section_rgb(k: &Kind) -> (f64, f64, f64) {
    match k {
        Kind::Duct { sys, .. } => duct_rgb(*sys),
        Kind::Pipe { sys, .. } => pipe_rgb(*sys),
        Kind::Tray { .. } => (0.45, 0.35, 0.12),
        Kind::Wall { .. } | Kind::Column { .. } => (0.25, 0.27, 0.32),
        _ => (0.55, 0.57, 0.6),
    }
}

/// ` (1/2)` for a sheet that goes on, nothing for a single sheet.
fn of_pages(page: usize, pages: usize) -> String {
    if pages > 1 {
        format!(" ({}/{pages})", page + 1)
    } else {
        String::new()
    }
}

/// Export extended multi-page vector PDF including Hangul vector outlines,
/// longitudinal/transverse sections, mechanical room detail, and spool isometric sheets.
pub fn export_project_pdf_ext(proj: &Project, opts: &PdfPlotExtOptions) -> Vec<u8> {
    export_pdf(proj, opts).bytes
}

/// The drawing set of [`plan_sheets`], sheet by sheet, with the notes for the result text.
pub fn export_pdf(proj: &Project, opts: &PdfPlotExtOptions) -> PdfExport {
    let plan = sheet_plan(proj, opts);
    let cfg = &plan.cfg;
    let (pw, ph) = cfg.paper.size_pt();
    let total = plan.sheets.len();
    let mode = opts.text_mode;
    let mut doc = PdfDoc::new();
    for (i, sheet) in plan.sheets.iter().enumerate() {
        let no = i + 1;
        let mut s = PdfStream::new();
        match &sheet.kind {
            SheetKind::Plan { level } => {
                let li = *level;
                let level_name = proj
                    .levels
                    .get(li)
                    .map(|l| user_label(&l.name, &format!("LEVEL {}", li + 1), mode))
                    .unwrap_or_else(|| format!("LEVEL {}", li + 1));
                let level_elev = proj.levels.get(li).map(|l| l.elev).unwrap_or(0.0);
                let cuts = opts.include_sections.then_some(plan.sec_at);
                draw_plan_sheet(&mut s, proj, cfg, &plan.bwo, &plan.plan_view, cuts, li, &level_name, level_elev, no, total, pw, ph, mode);
                if mode == PdfTextMode::VectorHangulOutline {
                    draw_hangul_sheet_banner(&mut s, &opts.project_name, &format!("{} 평면도", level_name), pw, ph);
                }
            }
            SheetKind::Riser { page, pages } => {
                let cols = &plan.risers[page * plan.riser_cols..((page + 1) * plan.riser_cols).min(plan.risers.len())];
                draw_riser_sheet(&mut s, proj, cfg, cols, &sheet.title, no, total, pw, ph, mode);
                if mode == PdfTextMode::VectorHangulOutline {
                    draw_hangul_sheet_banner(&mut s, &opts.project_name, &format!("계통 입상도{}", of_pages(*page, *pages)), pw, ph);
                }
            }
            SheetKind::Schedule { page, pages } => {
                draw_schedule_sheet(&mut s, proj, cfg, &plan.rows, *page, *pages, &sheet.title, no, total, pw, ph, mode);
                if mode == PdfTextMode::VectorHangulOutline {
                    draw_hangul_sheet_banner(&mut s, &opts.project_name, &format!("물량표 및 범례{}", of_pages(*page, *pages)), pw, ph);
                }
            }
            SheetKind::Section(axis) => {
                let k = usize::from(*axis == SectionAxis::TransverseY);
                draw_section_sheet(&mut s, proj, cfg, opts, *axis, &plan.sec_views[k], plan.sec_at[k], no, total, pw, ph);
            }
            SheetKind::MechDetail { index } => {
                draw_mech_detail_sheet(&mut s, proj, cfg, opts, &plan.details[*index], &plan.bwo, &sheet.title, no, total, pw, ph);
            }
            SheetKind::MechTags { index, page, pages } => {
                draw_mech_tags_sheet(&mut s, proj, cfg, opts, &plan.details[*index], *page, *pages, &sheet.title, no, total, pw, ph);
            }
            SheetKind::Spool { page } => {
                let start = page * SPOOLS_PER_SHEET;
                let end = (start + SPOOLS_PER_SHEET).min(plan.spools.len());
                draw_spool_iso_sheet(&mut s, cfg, opts, &plan.spools[start..end], page + 1, (plan.spools.len(), plan.spool_total), no, total, pw, ph);
            }
            SheetKind::Sld { page } => {
                if let (Some(report), Some(pg)) = (&plan.kec, plan.sld.get(*page)) {
                    draw_sld_sheet(&mut s, cfg, opts, report, pg, no, total, pw, ph);
                }
            }
        }
        doc.add_page(pw, ph, s.finish());
    }
    PdfExport { bytes: doc.build(), sheets: plan.sheets, notes: plan.notes }
}

/// Count `/Type /Page` entries in a PDF byte slice (excluding `/Type /Pages`).
pub fn count_pdf_pages(pdf_bytes: &[u8]) -> usize {
    let text = String::from_utf8_lossy(pdf_bytes);
    let needle = "/Type /Page";
    let mut count = 0;
    let mut pos = 0;
    while let Some(rel) = text[pos..].find(needle) {
        let end = pos + rel + needle.len();
        let next = text.as_bytes().get(end).copied();
        if !matches!(next, Some(b's') | Some(b'S') | Some(b'a'..=b'z') | Some(b'A'..=b'Z')) {
            count += 1;
        }
        pos = end;
    }
    count
}

// ---------------------------------------------------------------------------
// Text safety for Base14 Helvetica / Courier
// ---------------------------------------------------------------------------

/// Convert arbitrary text into a Base14-safe ASCII string for PDF text operators.
fn pdf_ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            'Ø' | '⌀' | 'ø' => out.push_str("DN"),
            '°' => out.push_str(" deg"),
            '±' => out.push_str("+/-"),
            '²' => out.push('2'),
            '³' => out.push('3'),
            '×' => out.push('x'),
            ' '..='~' => out.push(ch),
            '\t' | '\n' | '\r' => out.push(' '),
            _ => {
                if !out.ends_with('?') && !out.is_empty() {
                    out.push(' ');
                }
            }
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        trimmed.to_string()
    }
}

/// The storey's name in the delivery bundle's plan picture (5B-2 fix): as the ASCII
/// sheets write it, with its floor height, e.g. `PLAN 1(KR) FL+0`.
pub(crate) fn plan_png_label(proj: &Project, level: usize) -> String {
    let (name, elev) = proj.levels.get(level).map_or((String::new(), 0.0), |l| (l.name.clone(), l.elev));
    format!("PLAN {} {}", user_label(&name, &format!("L{}", level + 1), PdfTextMode::Base14Ascii), fl_text(elev))
}

/// What the ASCII mode can write of a user's name (5B-2 fix): an ASCII name as it is;
/// otherwise its ASCII characters (brackets and backslashes too), a space kept between
/// two words only where a left-out character stood between letters or digits, or
/// `fallback` when nothing is left.
fn ascii_part(s: &str, fallback: &str) -> String {
    if s.is_ascii() {
        let a = pdf_ascii(s);
        return if a.is_empty() { fallback.to_string() } else { a };
    }
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for ch in s.chars() {
        let piece = match ch {
            '\t' | '\n' | '\r' => " ".to_string(),
            c if c.is_ascii() => c.to_string(),
            c => pdf_ascii(&c.to_string()),
        };
        if piece.is_empty() {
            gap = true;
            continue;
        }
        if gap && out.ends_with(|c: char| c.is_ascii_alphanumeric()) && piece.starts_with(|c: char| c.is_ascii_alphanumeric()) {
            out.push(' ');
        }
        gap = false;
        if piece == " " && (out.is_empty() || out.ends_with(' ')) {
            continue;
        }
        out.push_str(&piece);
    }
    let t = out.trim();
    if !t.chars().any(|c| c.is_ascii_alphanumeric()) { fallback.to_string() } else { t.to_string() }
}

/// Use `s` if it yields meaningful ASCII, otherwise return `fallback`.
fn safe_label(s: &str, fallback: &str) -> String {
    let a = pdf_ascii(s);
    if a.is_empty() || !a.chars().any(|c| c.is_ascii_alphanumeric()) {
        fallback.to_string()
    } else {
        a
    }
}

/// Escape a PDF literal string `(...)`.
fn pdf_escape(s: &str) -> String {
    let a = pdf_ascii(s);
    let mut out = String::with_capacity(a.len() + 4);
    for ch in a.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            c => out.push(c),
        }
    }
    out
}


/// Helvetica advance widths (1/1000 em) of ASCII 32..=126 (the Base-14 AFM).
const HELVETICA_W: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, // ' '..'/'
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, // '0'..'?'
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, // '@'..'O'
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, // 'P'..'_'
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, // '`'..'o'
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584, // 'p'..'~'
];

/// Width in points of `text` drawn by [`put_text`] with `font` (`F1` Helvetica, `F2`
/// Courier) and `mode`: glyph advances of the outline font for non-ASCII text in the
/// outline mode, Base-14 widths of the text as written otherwise.
fn text_w(text: &str, size: f64, font: &str, mode: PdfTextMode) -> f64 {
    if mode == PdfTextMode::VectorHangulOutline && !text.is_ascii() {
        return hangul_text_w(text, size);
    }
    let a = pdf_ascii(text);
    if font == "F2" {
        return a.chars().count() as f64 * 0.6 * size;
    }
    a.bytes().map(|b| f64::from(HELVETICA_W.get(usize::from(b).wrapping_sub(32)).copied().unwrap_or(556))).sum::<f64>() / 1000.0 * size
}

/// The one text function for drawing text (5B-2 V10): ASCII text with the Base-14
/// `font`; any other text as NanumGothic glyph outlines, unless the mode is
/// `Base14Ascii`, which writes what is left of it in ASCII (as before).
fn put_text(s: &mut PdfStream, x: f64, y: f64, size: f64, font: &str, text: &str, mode: PdfTextMode) {
    if mode == PdfTextMode::Base14Ascii || text.is_ascii() {
        s.text(x, y, size, font, text);
        return;
    }
    let Some(font_ttf) = nanum() else {
        s.text(x, y, size, font, &safe_label(text, "TEXT"));
        return;
    };
    let scale = size / font_ttf.units_per_em as f64;
    let mut pen_x = x;
    for ch in text.chars() {
        if ch == ' ' {
            pen_x += size * 0.35;
            continue;
        }
        if let Some(gid) = font_ttf.glyph_id(ch) {
            if font_ttf.emit_glyph_path(s, gid, scale, pen_x, y, 0) {
                s.buf.push_str("f\n");
            }
            pen_x += font_ttf.advance_width(gid) as f64 * scale;
        } else {
            // a box for a glyph the font does not have
            let w = size * 0.65;
            let _ = writeln!(s.buf, "{pen_x:.2} {y:.2} {w:.2} {:.2} re S", size * 0.8);
            pen_x += w + size * 0.1;
        }
    }
}

/// A user's name or note for the sheet: as it is in the outline mode (trimmed, the
/// fallback when empty), what is left in ASCII in the Base-14 mode.
fn user_label(text: &str, fallback: &str, mode: PdfTextMode) -> String {
    match mode {
        PdfTextMode::VectorHangulOutline if !text.trim().is_empty() => text.trim().to_string(),
        PdfTextMode::VectorHangulOutline => fallback.to_string(),
        PdfTextMode::Base14Ascii => format!("{}{}", ascii_part(text, fallback), dropped_mark(text)),
    }
}

/// 5B-2 (w6b review later-7): the mark after a name the ASCII mode could not write
/// whole (its Hangul left out), so that it is not taken for the name itself.
const DROPPED_MARK: &str = "(KR)";

fn dropped_mark(text: &str) -> &'static str {
    if text.trim().is_ascii() { "" } else { DROPPED_MARK }
}

/// One label waiting for a place: candidate baselines in order of preference.
struct Label {
    text: String,
    font: &'static str,
    size: f64,
    rgb: (f64, f64, f64),
    cands: Vec<(f64, f64)>,
}

/// Places labels so that no two overlap (5B-2 V10): a label goes at the first of its
/// candidate places whose box is clear of every label already placed and inside the
/// drawing area; a label with no clear place is left out and counted.
///
/// 5B-2 V9 fix: the lines already drawn (`learn_lines`) count as well. Of the clear
/// places, the first that crosses no line is taken; when every one crosses lines, the
/// one crossing fewest gets a white box behind it, unless that box would cover a whole
/// small thing (a cut pipe, a head, a BWO circle, a short run): then the next is tried,
/// and with none left the label goes on the lines without the box.
struct LabelPlacer {
    area: [f64; 4],
    boxes: Vec<[f64; 4]>,
    placed: usize,
    skipped: usize,
    /// Ducts and pipes a section did not label because nearer things hide them.
    hidden: usize,
    /// Labels that got a white box.
    backed: usize,
    lines: SegGrid,
    /// BWO numbers with no place near or far (5B-2 fix): (number, x mm, y mm), listed on
    /// the schedule sheet instead.
    lost: Vec<(usize, f64, f64)>,
    /// BWO numbers put farther off with a leader line.
    led: usize,
    /// The BWO marks of the sheet in cells of `MARK_CELL` points (5B-2 fix3): a number
    /// goes without a leader only where its own mark is the nearest.
    marks: std::collections::HashMap<(i64, i64), Vec<(f64, f64)>>,
    /// The leaders drawn so far (5B-2 fix4): no label (nor its white back) goes over one.
    leaders: Vec<[(f64, f64); 2]>,
}

/// Whether the segment a-b passes through the box `r` (Liang-Barsky).
fn seg_through_box(a: (f64, f64), b: (f64, f64), r: &[f64; 4]) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for (p, q) in [(-dx, a.0 - r[0]), (dx, r[2] - a.0), (-dy, a.1 - r[1]), (dy, r[3] - a.1)] {
        if p.abs() < 1e-12 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

/// Whether the segments a-b and c-d cross (touching ends do not count).
fn segs_cross(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let side = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    let (d1, d2, d3, d4) = (side(c, d, a), side(c, d, b), side(a, b, c), side(a, b, d));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

/// Cell of the BWO mark grid, points.
const MARK_CELL: f64 = 8.0;
/// A number without a leader is nearer its own mark than any other by this much, points.
const MARK_MARGIN: f64 = 0.5;
/// A leader shorter than this is not seen, points: the number then takes another place.
const LEADER_MIN: f64 = 1.5;
/// Radius of a BWO mark's circle, points; with its line, what labels keep off.
const MARK_R: f64 = 1.6;

/// Rings (points from the mark) a BWO number tries when no near place is clear, eight
/// directions each (5B-2 fix: no BWO number is left out).
const FAR_RINGS: [f64; 4] = [8.0, 14.0, 22.0, 32.0];

/// Space kept between two labels, points: boxes that only touch read as one text.
const LABEL_GAP: f64 = 1.2;
/// How far a label's white box reaches past its text, points.
const BACK_PAD: f64 = 0.6;

/// The segments and small closed paths drawn on a sheet, in cells of `SEG_CELL` points.
#[derive(Default)]
struct SegGrid {
    segs: Vec<[f64; 4]>,
    /// Boxes of closed paths no larger than `SMALL_PT` across: a white box over the whole
    /// of one would hide it.
    small: Vec<[f64; 4]>,
    cells: std::collections::HashMap<(i64, i64), Vec<u32>>,
    small_cells: std::collections::HashMap<(i64, i64), Vec<u32>>,
}

const SEG_CELL: f64 = 24.0;
const SMALL_PT: f64 = 14.0;

fn cell_range(b: &[f64; 4]) -> (std::ops::RangeInclusive<i64>, std::ops::RangeInclusive<i64>) {
    let c = |v: f64| (v / SEG_CELL).floor() as i64;
    (c(b[0])..=c(b[2]), c(b[1])..=c(b[3]))
}

/// Whether the segment [x0, y0, x1, y1] meets the box [l, b, r, t] (Liang-Barsky).
fn seg_hits_box(s: &[f64; 4], b: &[f64; 4]) -> bool {
    let (dx, dy) = (s[2] - s[0], s[3] - s[1]);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-dx, s[0] - b[0]), (dx, b[2] - s[0]), (-dy, s[1] - b[1]), (dy, b[3] - s[1])] {
        if p.abs() < 1e-12 {
            if q < 0.0 {
                return false;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

impl SegGrid {
    fn add_seg(&mut self, s: [f64; 4]) {
        let i = self.segs.len() as u32;
        let (xs, ys) = cell_range(&[s[0].min(s[2]), s[1].min(s[3]), s[0].max(s[2]), s[1].max(s[3])]);
        for cx in xs {
            for cy in ys.clone() {
                self.cells.entry((cx, cy)).or_default().push(i);
            }
        }
        self.segs.push(s);
    }

    fn add_path(&mut self, pts: &[(f64, f64)], closed: bool) {
        for w in pts.windows(2) {
            self.add_seg([w[0].0, w[0].1, w[1].0, w[1].1]);
        }
        if closed && pts.len() > 2 {
            let (a, b) = (pts[pts.len() - 1], pts[0]);
            self.add_seg([a.0, a.1, b.0, b.1]);
        }
        if pts.len() > 1 {
            let b = pts.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]);
            if b[2] - b[0] <= SMALL_PT && b[3] - b[1] <= SMALL_PT {
                let i = self.small.len() as u32;
                let (xs, ys) = cell_range(&b);
                for cx in xs {
                    for cy in ys.clone() {
                        self.small_cells.entry((cx, cy)).or_default().push(i);
                    }
                }
                self.small.push(b);
            }
        }
    }

    /// The segments that cross the box `b`.
    fn crossings(&self, b: &[f64; 4]) -> usize {
        let (xs, ys) = cell_range(b);
        let mut seen: Vec<u32> = Vec::new();
        for cx in xs {
            for cy in ys.clone() {
                if let Some(v) = self.cells.get(&(cx, cy)) {
                    for &i in v {
                        if !seen.contains(&i) && seg_hits_box(&self.segs[i as usize], b) {
                            seen.push(i);
                        }
                    }
                }
            }
        }
        seen.len()
    }

    /// Whether a white box `b` would cover one small thing whole.
    fn covers_small(&self, b: &[f64; 4]) -> bool {
        let (xs, ys) = cell_range(b);
        for cx in xs {
            for cy in ys.clone() {
                if let Some(v) = self.small_cells.get(&(cx, cy)) {
                    if v.iter().any(|&i| {
                        let o = &self.small[i as usize];
                        o[0] >= b[0] && o[1] >= b[1] && o[2] <= b[2] && o[3] <= b[3]
                    }) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// The painted paths of a piece of a page stream, as the writer puts them (one path and
/// its painting operator on a line: `m`/`l`/`c` ... `S`, `B`, `f`, and `re`). Glyph
/// outlines (paths whose `f` stands on a line of its own) are text, not lines.
fn stream_paths(buf: &str) -> Vec<(Vec<(f64, f64)>, bool)> {
    let mut out = Vec::new();
    for l in buf.lines() {
        let Some(op) = l.rsplit(' ').next() else { continue };
        if !matches!(op, "S" | "B" | "f" | "b") || l.len() < 4 {
            continue;
        }
        let toks: Vec<&str> = l.split(' ').collect();
        if toks.len() == 6 && toks[4] == "re" {
            let v: Vec<f64> = toks[..4].iter().filter_map(|t| t.parse().ok()).collect();
            if v.len() == 4 {
                let (x, y, w, h) = (v[0], v[1], v[2], v[3]);
                out.push((vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)], true));
            }
            continue;
        }
        let mut pts: Vec<(f64, f64)> = Vec::new();
        let mut nums: Vec<f64> = Vec::new();
        let mut closed = false;
        for t in &toks {
            match *t {
                "m" | "l" => {
                    if nums.len() >= 2 {
                        pts.push((nums[nums.len() - 2], nums[nums.len() - 1]));
                    }
                    nums.clear();
                }
                "c" => {
                    if nums.len() >= 6 {
                        pts.push((nums[0], nums[1]));
                        pts.push((nums[2], nums[3]));
                        pts.push((nums[4], nums[5]));
                    }
                    nums.clear();
                }
                "h" => closed = true,
                _ => {
                    if let Ok(v) = t.parse::<f64>() {
                        nums.push(v);
                    }
                }
            }
        }
        if pts.len() >= 2 {
            out.push((pts, closed || op != "S"));
        }
    }
    out
}

impl LabelPlacer {
    fn new(area: [f64; 4]) -> Self {
        Self { area, boxes: Vec::new(), placed: 0, skipped: 0, hidden: 0, backed: 0, lines: SegGrid::default(), lost: Vec::new(), led: 0, marks: Default::default(), leaders: Vec::new() }
    }

    /// The box of a text with its baseline at (x, y).
    fn text_box(x: f64, y: f64, w: f64, size: f64) -> [f64; 4] {
        [x, y - 0.22 * size, x + w, y + 0.78 * size]
    }

    fn clear(&self, b: &[f64; 4]) -> bool {
        let a = self.area;
        let g = LABEL_GAP;
        let back = [b[0] - BACK_PAD, b[1] - BACK_PAD, b[2] + BACK_PAD, b[3] + BACK_PAD];
        b[0] >= a[0] && b[1] >= a[1] && b[2] <= a[2] && b[3] <= a[3]
            && !self.boxes.iter().any(|o| b[0] < o[2] + g && o[0] < b[2] + g && b[1] < o[3] + g && o[1] < b[3] + g)
            && !self.leaders.iter().any(|l| seg_through_box(l[0], l[1], &back))
    }

    /// A BWO mark at `c` (5B-2 fix3): no label nor white back goes over its circle, and
    /// the numbers without a leader are judged against it.
    fn mark(&mut self, c: (f64, f64)) {
        let r = MARK_R + 0.3;
        self.boxes.push([c.0 - r, c.1 - r, c.0 + r, c.1 + r]);
        self.marks.entry(((c.0 / MARK_CELL).floor() as i64, (c.1 / MARK_CELL).floor() as i64)).or_default().push(c);
    }

    /// Whether the leader from the mark at `at` to the box `b` would pass over a box
    /// placed already (a number, another mark; not its own mark's) or cross a leader.
    fn leader_hits(&self, at: (f64, f64), b: &[f64; 4]) -> bool {
        let (nx, ny) = (at.0.clamp(b[0], b[2]), at.1.clamp(b[1], b[3]));
        let (dx, dy) = (nx - at.0, ny - at.1);
        let d = (dx * dx + dy * dy).sqrt().max(1e-9);
        let from = (at.0 + dx / d * MARK_R, at.1 + dy / d * MARK_R);
        let own = |o: &[f64; 4]| at.0 >= o[0] && at.0 <= o[2] && at.1 >= o[1] && at.1 <= o[3];
        self.boxes.iter().any(|o| !own(o) && seg_through_box(from, (nx, ny), o)) || self.leaders.iter().any(|l| segs_cross(from, (nx, ny), l[0], l[1]))
    }

    /// Whether a box is nearer the mark `own` than any other mark by `MARK_MARGIN`.
    fn own_nearest(&self, b: &[f64; 4], own: (f64, f64)) -> bool {
        let dist = |c: (f64, f64)| ((b[0] - c.0).max(0.0).max(c.0 - b[2])).hypot((b[1] - c.1).max(0.0).max(c.1 - b[3]));
        let d = dist(own);
        let reach = d + MARK_MARGIN;
        let (i0, i1) = (((b[0] - reach) / MARK_CELL).floor() as i64, ((b[2] + reach) / MARK_CELL).floor() as i64);
        let (j0, j1) = (((b[1] - reach) / MARK_CELL).floor() as i64, ((b[3] + reach) / MARK_CELL).floor() as i64);
        let mut own_seen = false;
        for i in i0..=i1 {
            for j in j0..=j1 {
                for &c in self.marks.get(&(i, j)).map_or(&[][..], |v| &v[..]) {
                    if !own_seen && (c.0 - own.0).abs() < 1e-9 && (c.1 - own.1).abs() < 1e-9 {
                        own_seen = true;
                        continue;
                    }
                    if dist(c) < reach {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Keep a text that is always drawn (a user's note) out of the others' way.
    fn reserve(&mut self, b: [f64; 4]) {
        self.boxes.push(b);
    }

    /// Learn the lines drawn so far in `buf` (the stream of this sheet from where its
    /// drawing began), before the labels go on.
    fn learn_lines(&mut self, buf: &str) {
        for (pts, closed) in stream_paths(buf) {
            self.lines.add_path(&pts, closed);
        }
    }

    /// Draw `l` at its best clear place; count it as left out when none is clear.
    fn put(&mut self, s: &mut PdfStream, l: &Label, mode: PdfTextMode) -> bool {
        let w = text_w(&l.text, l.size, l.font, mode);
        // (crossings, order, place, box) of the clear places
        let mut clear: Vec<(usize, usize, (f64, f64), [f64; 4])> = Vec::new();
        for (i, &(x, y)) in l.cands.iter().enumerate() {
            let b = Self::text_box(x, y, w, l.size);
            if self.clear(&b) {
                let n = self.lines.crossings(&b);
                if n == 0 {
                    clear = vec![(0, i, (x, y), b)];
                    break;
                }
                clear.push((n, i, (x, y), b));
            }
        }
        if clear.is_empty() {
            self.skipped += 1;
            return false;
        }
        clear.sort_by_key(|c| (c.0, c.1));
        let pad = |b: &[f64; 4]| [b[0] - BACK_PAD, b[1] - BACK_PAD, b[2] + BACK_PAD, b[3] + BACK_PAD];
        let pick = if clear[0].0 == 0 {
            (clear[0], false)
        } else {
            clear.iter().find(|c| !self.lines.covers_small(&pad(&c.3))).map_or((clear[0], false), |c| (*c, true))
        };
        let ((_, _, (x, y), b), back) = pick;
        if back {
            let p = pad(&b);
            s.fill_rgb(1.0, 1.0, 1.0);
            s.rect_fill(p[0], p[1], p[2] - p[0], p[3] - p[1]);
            self.backed += 1;
        }
        self.boxes.push(b);
        self.placed += 1;
        s.fill_rgb(l.rgb.0, l.rgb.1, l.rgb.2);
        put_text(s, x, y, l.size, l.font, &l.text, mode);
        true
    }

    /// A BWO number that found no near place (5B-2 fix): the clear place farther off on
    /// `FAR_RINGS` around the mark `at` with the fewest lines under it, tied to the mark
    /// by a thin leader line; with none, the number goes on the list (`lost`).
    fn put_far(&mut self, s: &mut PdfStream, l: &Label, at: (f64, f64), num: usize, mm: (f64, f64), mode: PdfTextMode) -> bool {
        let w = text_w(&l.text, l.size, l.font, mode);
        let mut best: Option<((bool, usize), (f64, f64), [f64; 4])> = None;
        // 5B-2 fix3: the near places first, where another mark is as near (so tied by a
        // leader), then the rings; a leader always long enough to be seen
        let rings: Vec<Vec<(f64, f64)>> = std::iter::once(l.cands.clone())
            .chain(FAR_RINGS.iter().map(|&r| {
                (0..8)
                    .map(|k| {
                        let a = k as f64 * std::f64::consts::FRAC_PI_4;
                        (at.0 + r * a.cos() - w * 0.5, at.1 + r * a.sin() - 0.28 * l.size)
                    })
                    .collect()
            }))
            .collect();
        'rings: for ring in rings {
            for (x, y) in ring {
                let b = Self::text_box(x, y, w, l.size);
                if !self.clear(&b) || leader_len(at, &b) < LEADER_MIN {
                    continue;
                }
                // 5B-2 fix4: a leader over another number, mark or leader only when no
                // other place is left
                let n = (self.leader_hits(at, &b), self.lines.crossings(&b));
                if best.as_ref().is_none_or(|o| n < o.0) {
                    best = Some((n, (x, y), b));
                }
                if n == (false, 0) {
                    break 'rings;
                }
            }
            if best.as_ref().is_some_and(|o| !o.0 .0) {
                break;
            }
        }
        let Some(((_, crossed), (x, y), b)) = best else {
            self.lost.push((num, mm.0, mm.1));
            return false;
        };
        // on a line: a white back, as a near label gets, unless it would hide a small thing
        let p = [b[0] - BACK_PAD, b[1] - BACK_PAD, b[2] + BACK_PAD, b[3] + BACK_PAD];
        if crossed > 0 && !self.lines.covers_small(&p) {
            s.fill_rgb(1.0, 1.0, 1.0);
            s.rect_fill(p[0], p[1], p[2] - p[0], p[3] - p[1]);
            self.backed += 1;
        }
        // the leader: from the mark's circle to the nearest point of the number's box
        let (nx, ny) = (at.0.clamp(b[0], b[2]), at.1.clamp(b[1], b[3]));
        let (dx, dy) = (nx - at.0, ny - at.1);
        let d = (dx * dx + dy * dy).sqrt().max(1e-9);
        s.stroke_rgb(l.rgb.0, l.rgb.1, l.rgb.2);
        s.line_width(0.3);
        let from = (at.0 + dx / d * MARK_R, at.1 + dy / d * MARK_R);
        s.line(from.0, from.1, nx, ny);
        // the labels after it keep off the leader as off any line
        self.lines.add_path(&[from, (nx, ny)], false);
        self.leaders.push([from, (nx, ny)]);
        self.boxes.push(b);
        self.placed += 1;
        self.led += 1;
        s.fill_rgb(l.rgb.0, l.rgb.1, l.rgb.2);
        put_text(s, x, y, l.size, l.font, &l.text, mode);
        true
    }

    /// `표기 n개 생략` at (x, y) when labels were left out, and under it how many hidden
    /// ducts and pipes a section did not label.
    fn note(&self, s: &mut PdfStream, x: f64, y: f64, mode: PdfTextMode) {
        s.fill_rgb(0.35, 0.20, 0.10);
        if self.skipped > 0 {
            let t = match mode {
                PdfTextMode::VectorHangulOutline => format!("표기 {}개 생략 (겹쳐서 그리지 않음)", self.skipped),
                PdfTextMode::Base14Ascii => format!("{} LABELS OMITTED (NO CLEAR PLACE)", self.skipped),
            };
            put_text(s, x, y, 6.0, "F1", &t, mode);
        }
        if self.hidden > 0 {
            let t = match mode {
                PdfTextMode::VectorHangulOutline => format!("가려진 덕트·배관 {}개는 표기하지 않음", self.hidden),
                PdfTextMode::Base14Ascii => format!("{} HIDDEN DUCTS AND PIPES NOT LABELLED", self.hidden),
            };
            put_text(s, x, y - 8.0, 6.0, "F1", &t, mode);
        }
        if !self.lost.is_empty() {
            let t = match mode {
                PdfTextMode::VectorHangulOutline => format!("자리가 없는 BWO 번호 {}개는 일람표에 층과 좌표를 적음", self.lost.len()),
                PdfTextMode::Base14Ascii => format!("{} BWO NUMBERS WITH NO PLACE: SEE THE SCHEDULE", self.lost.len()),
            };
            put_text(s, x, y - 16.0, 6.0, "F1", &t, mode);
        }
    }
}

/// The part of the segment `pa`-`pb` inside the box `c` [l, b, r, t] (Liang-Barsky), or
/// `None` when it misses it.
fn clip_seg(pa: (f64, f64), pb: (f64, f64), c: [f64; 4]) -> Option<((f64, f64), (f64, f64))> {
    let (dx, dy) = (pb.0 - pa.0, pb.1 - pa.1);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-dx, pa.0 - c[0]), (dx, c[2] - pa.0), (-dy, pa.1 - c[1]), (dy, c[3] - pa.1)] {
        if p.abs() < 1e-12 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
            if t0 > t1 {
                return None;
            }
        }
    }
    Some(((pa.0 + dx * t0, pa.1 + dy * t0), (pa.0 + dx * t1, pa.1 + dy * t1)))
}

/// Six places for the label of a run from `pa` to `pb` (points) `half` points wide:
/// above and below (left and right of a vertical run) its middle, first and third
/// quarter.
fn run_cands(pa: (f64, f64), pb: (f64, f64), half: f64, w: f64, size: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(6);
    let horizontal = (pb.0 - pa.0).abs() >= (pb.1 - pa.1).abs();
    for t in [0.5, 0.25, 0.75] {
        let m = (pa.0 + (pb.0 - pa.0) * t, pa.1 + (pb.1 - pa.1) * t);
        if horizontal {
            out.push((m.0 - w * 0.5, m.1 + half + 1.5 + 0.22 * size));
            out.push((m.0 - w * 0.5, m.1 - half - 1.5 - 0.78 * size));
        } else {
            out.push((m.0 + half + 1.5, m.1 - 0.28 * size));
            out.push((m.0 - half - 1.5 - w, m.1 - 0.28 * size));
        }
    }
    out
}

/// The length of a leader from the circle of the mark at `at` to the box `b`.
fn leader_len(at: (f64, f64), b: &[f64; 4]) -> f64 {
    ((b[0] - at.0).max(0.0).max(at.0 - b[2])).hypot((b[1] - at.1).max(0.0).max(at.1 - b[3])) - MARK_R
}

/// Six places for the label of a thing at `c` about `r` points across: on it, above,
/// below, right, left and above right.
fn point_cands(c: (f64, f64), r: f64, w: f64, size: f64) -> Vec<(f64, f64)> {
    vec![
        (c.0 - w * 0.5, c.1 - 0.28 * size),
        (c.0 - w * 0.5, c.1 + r + 1.5 + 0.22 * size),
        (c.0 - w * 0.5, c.1 - r - 1.5 - 0.78 * size),
        (c.0 + r + 1.5, c.1 - 0.28 * size),
        (c.0 - r - 1.5 - w, c.1 - 0.28 * size),
        (c.0 + r + 1.5, c.1 + r + 1.5),
    ]
}

/// Runs of one kind and size joined end to end (within 1 mm) get one label: for each
/// element id, whether it carries its chain's label (the longest piece does).
fn chain_heads(runs: &[(u64, String, P2, P2)]) -> std::collections::BTreeSet<u64> {
    let n = runs.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], i: usize) -> usize {
        let mut i = i;
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let mut by_end: BTreeMap<(String, i64, i64), Vec<usize>> = BTreeMap::new();
    for (i, (_, key, a, b)) in runs.iter().enumerate() {
        for q in [a, b] {
            by_end.entry((key.clone(), q.x.round() as i64, q.y.round() as i64)).or_default().push(i);
        }
    }
    for ids in by_end.values() {
        for w in ids.windows(2) {
            let (x, y) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
            parent[x] = y;
        }
    }
    let mut best: BTreeMap<usize, usize> = BTreeMap::new();
    for i in 0..n {
        let r = find(&mut parent, i);
        let len = |k: usize| runs[k].2.dist(runs[k].3);
        let e = best.entry(r).or_insert(i);
        if len(i) > len(*e) + 1e-3 {
            *e = i;
        }
    }
    best.values().map(|&i| runs[i].0).collect()
}
// ---------------------------------------------------------------------------
// Minimal pure-Rust PDF 1.4 writer
// ---------------------------------------------------------------------------

struct PdfPage {
    width_pt: f64,
    height_pt: f64,
    content: Vec<u8>,
}

struct PdfDoc {
    pages: Vec<PdfPage>,
}

impl PdfDoc {
    fn new() -> Self {
        Self { pages: Vec::new() }
    }

    fn add_page(&mut self, width_pt: f64, height_pt: f64, content: Vec<u8>) {
        self.pages.push(PdfPage { width_pt, height_pt, content });
    }

    fn build(self) -> Vec<u8> {
        // Object layout:
        // 1: Catalog
        // 2: Pages
        // 3: Font /F1 (Helvetica)
        // 4: Font /F2 (Courier)
        // For each page i:
        //   5 + i*2: Page dict
        //   6 + i*2: Content stream
        let mut objects: Vec<Vec<u8>> = Vec::with_capacity(4 + self.pages.len() * 2);

        let mut kids = String::new();
        for i in 0..self.pages.len() {
            let page_obj_id = 5 + i * 2;
            if i > 0 {
                kids.push(' ');
            }
            let _ = write!(kids, "{page_obj_id} 0 R");
        }

        objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
        objects.push(
            format!(
                "<< /Type /Pages /Kids [{kids}] /Count {} >>",
                self.pages.len()
            )
            .into_bytes(),
        );
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>".to_vec());

        for (i, page) in self.pages.iter().enumerate() {
            let content_obj_id = 6 + i * 2;
            let page_dict = format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.2} {:.2}] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {content_obj_id} 0 R >>",
                page.width_pt, page.height_pt
            );
            objects.push(page_dict.into_bytes());

            let mut stream_obj = Vec::with_capacity(page.content.len() + 64);
            let header = format!("<< /Length {} >>\nstream\n", page.content.len());
            stream_obj.extend_from_slice(header.as_bytes());
            stream_obj.extend_from_slice(&page.content);
            if !page.content.ends_with(b"\n") {
                stream_obj.push(b'\n');
            }
            stream_obj.extend_from_slice(b"endstream");
            objects.push(stream_obj);
        }

        let mut out: Vec<u8> = Vec::with_capacity(4096 + self.pages.len() * 8192);
        out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

        let mut offsets: Vec<usize> = Vec::with_capacity(objects.len() + 1);
        offsets.push(0);

        for (idx, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            let obj_num = idx + 1;
            let head = format!("{obj_num} 0 obj\n");
            out.extend_from_slice(head.as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }

        let xref_offset = out.len();
        let xref_head = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
        out.extend_from_slice(xref_head.as_bytes());
        for off in offsets.iter().skip(1) {
            let line = format!("{off:010} 00000 n \n");
            out.extend_from_slice(line.as_bytes());
        }

        let trailer = format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
            objects.len() + 1
        );
        out.extend_from_slice(trailer.as_bytes());
        out
    }
}

// ---------------------------------------------------------------------------
// Vector drawing stream builder
// ---------------------------------------------------------------------------

struct PdfStream {
    buf: String,
}

impl PdfStream {
    fn new() -> Self {
        Self { buf: String::with_capacity(4096) }
    }

    fn finish(self) -> Vec<u8> {
        self.buf.into_bytes()
    }

    fn save(&mut self) {
        self.buf.push_str("q\n");
    }

    fn restore(&mut self) {
        self.buf.push_str("Q\n");
    }

    /// `x y w h re W n`: later drawing (until the `Q` of the enclosing `q`) stays inside.
    fn clip_rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let _ = writeln!(self.buf, "{x:.2} {y:.2} {w:.2} {h:.2} re W n");
    }

    fn stroke_rgb(&mut self, r: f64, g: f64, b: f64) {
        let _ = writeln!(self.buf, "{r:.3} {g:.3} {b:.3} RG");
    }

    fn fill_rgb(&mut self, r: f64, g: f64, b: f64) {
        let _ = writeln!(self.buf, "{r:.3} {g:.3} {b:.3} rg");
    }

    fn line_width(&mut self, w: f64) {
        let _ = writeln!(self.buf, "{w:.2} w");
    }

    fn dash(&mut self, on: f64, off: f64) {
        let _ = writeln!(self.buf, "[{on:.1} {off:.1}] 0 d");
    }

    fn solid(&mut self) {
        self.buf.push_str("[] 0 d\n");
    }

    fn line(&mut self, x1: f64, y1: f64, x2: f64, y2: f64) {
        let _ = writeln!(self.buf, "{x1:.2} {y1:.2} m {x2:.2} {y2:.2} l S");
    }

    fn rect_stroke(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let _ = writeln!(self.buf, "{x:.2} {y:.2} {w:.2} {h:.2} re S");
    }

    fn rect_fill(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let _ = writeln!(self.buf, "{x:.2} {y:.2} {w:.2} {h:.2} re f");
    }

    fn rect_fill_stroke(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let _ = writeln!(self.buf, "{x:.2} {y:.2} {w:.2} {h:.2} re B");
    }

    /// A closed polygon: `f` filled, `S` stroked, `B` both.
    fn poly_paint(&mut self, pts: &[(f64, f64)], op: &str) {
        if pts.len() < 3 {
            return;
        }
        let _ = write!(self.buf, "{:.2} {:.2} m", pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            let _ = write!(self.buf, " {x:.2} {y:.2} l");
        }
        let _ = writeln!(self.buf, " h {op}");
    }

    fn poly_stroke(&mut self, pts: &[(f64, f64)], closed: bool) {
        if pts.len() < 2 {
            return;
        }
        let _ = write!(self.buf, "{:.2} {:.2} m", pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            let _ = write!(self.buf, " {x:.2} {y:.2} l");
        }
        if closed {
            self.buf.push_str(" h S\n");
        } else {
            self.buf.push_str(" S\n");
        }
    }

    fn circle_stroke(&mut self, cx: f64, cy: f64, r: f64) {
        let k = 0.552_284_7 * r;
        let _ = writeln!(
            self.buf,
            "{:.2} {:.2} m {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c S",
            cx + r, cy,
            cx + r, cy + k, cx + k, cy + r, cx, cy + r,
            cx - k, cy + r, cx - r, cy + k, cx - r, cy,
            cx - r, cy - k, cx - k, cy - r, cx, cy - r,
            cx + k, cy - r, cx + r, cy - k, cx + r, cy
        );
    }

    fn text(&mut self, x: f64, y: f64, size: f64, font: &str, s: &str) {
        let esc = pdf_escape(s);
        if esc.is_empty() {
            return;
        }
        let _ = writeln!(
            self.buf,
            "BT /{font} {size:.1} Tf {x:.2} {y:.2} Td ({esc}) Tj ET"
        );
    }
}

// ---------------------------------------------------------------------------
// Sheet frame & engineering title block
// ---------------------------------------------------------------------------

/// The drawable viewport (left, bottom, right, top) of a sheet `pw` x `ph` points.
fn frame_viewport(pw: f64, ph: f64) -> (f64, f64, f64, f64) {
    let margin = 10.0 * MM_TO_PT;
    let inner = 3.0 * MM_TO_PT;
    let tb_h = 34.0 * MM_TO_PT;
    (margin + inner + 8.0, margin + inner + tb_h + 10.0, pw - margin - inner - 8.0, ph - margin - inner - 10.0)
}

/// Where the north arrow stands (5B-2 V9): under the drawing, left of the title block.
fn north_arrow_at(pw: f64) -> (f64, f64) {
    let margin = 10.0 * MM_TO_PT;
    let inner = 3.0 * MM_TO_PT;
    let tb_w = 115.0 * MM_TO_PT;
    (pw - margin - inner - tb_w - 24.0, margin + inner + 24.0)
}

/// Draw the outer border, inner neatline, title block and (`north`: plans and details
/// only, 5B-2 V9) the north arrow, and return the drawable viewport.
#[allow(clippy::too_many_arguments)]
fn draw_sheet_frame(
    s: &mut PdfStream,
    cfg: &PdfPlotConfig,
    sheet_title: &str,
    scale_text: &str,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
    mode: PdfTextMode,
    north: bool,
) -> (f64, f64, f64, f64) {
    let margin = 10.0 * MM_TO_PT;
    let tb_w = 115.0 * MM_TO_PT;
    let tb_h = 34.0 * MM_TO_PT;

    // Outer border
    s.stroke_rgb(0.10, 0.12, 0.15);
    s.line_width(1.6);
    s.rect_stroke(margin, margin, pw - 2.0 * margin, ph - 2.0 * margin);

    // Inner neatline
    let inner = 3.0 * MM_TO_PT;
    s.line_width(0.6);
    s.rect_stroke(
        margin + inner,
        margin + inner,
        pw - 2.0 * (margin + inner),
        ph - 2.0 * (margin + inner),
    );

    // Title block at bottom-right
    let tb_x = pw - margin - inner - tb_w;
    let tb_y = margin + inner;
    s.fill_rgb(0.97, 0.98, 0.99);
    s.stroke_rgb(0.15, 0.18, 0.22);
    s.line_width(1.0);
    s.rect_fill_stroke(tb_x, tb_y, tb_w, tb_h);

    // Dividers inside title block
    s.line_width(0.5);
    s.line(tb_x, tb_y + tb_h * 0.56, tb_x + tb_w, tb_y + tb_h * 0.56);
    s.line(tb_x, tb_y + tb_h * 0.28, tb_x + tb_w, tb_y + tb_h * 0.28);
    s.line(tb_x + tb_w * 0.62, tb_y, tb_x + tb_w * 0.62, tb_y + tb_h * 0.56);

    s.fill_rgb(0.08, 0.10, 0.14);
    let proj_title = user_label(&cfg.project_title, "PlanBOM MEP Shop Drawings", mode);
    // a long name is set smaller (to 5 pt) and then cut with '...' so that it stays in
    // its cell (5B-2 fix: it ran off the paper)
    let (name, name_size) = fit_text(&proj_title, 10.5, tb_w - 12.0, mode);
    put_text(s, tb_x + 6.0, tb_y + tb_h - 14.0, name_size, "F1", &name, mode);
    s.text(tb_x + 6.0, tb_y + tb_h * 0.56 + 6.0, 8.0, "F1", "MEP SHOP DRAWING - VECTOR PLOT");
    let (title, title_size) = fit_text(sheet_title, 8.5, tb_w * 0.62 - 12.0, mode);
    put_text(s, tb_x + 6.0, tb_y + tb_h * 0.28 + 7.0, title_size, "F1", &title, mode);
    s.text(
        tb_x + 6.0,
        tb_y + 7.0,
        7.5,
        "F2",
        &format!("PAPER: {}  UNITS: mm", cfg.paper.code()),
    );
    s.text(
        tb_x + tb_w * 0.62 + 6.0,
        tb_y + tb_h * 0.28 + 7.0,
        8.0,
        "F2",
        &format!("SCALE: {scale_text}"),
    );
    s.text(
        tb_x + tb_w * 0.62 + 6.0,
        tb_y + 7.0,
        8.0,
        "F2",
        &format!("SHEET {sheet_no:02}/{total_sheets:02}"),
    );

    if !north {
        return frame_viewport(pw, ph);
    }
    // the north arrow, under the drawing: no label can be put there
    let (na_x, na_y) = north_arrow_at(pw);
    s.stroke_rgb(0.15, 0.18, 0.22);
    s.line_width(0.8);
    s.circle_stroke(na_x, na_y, 11.0);
    s.line(na_x, na_y - 9.0, na_x, na_y + 9.0);
    s.line(na_x, na_y + 9.0, na_x - 3.5, na_y + 3.0);
    s.line(na_x, na_y + 9.0, na_x + 3.5, na_y + 3.0);
    s.fill_rgb(0.10, 0.12, 0.15);
    s.text(na_x - 2.6, na_y + 13.0, 7.5, "F1", "N");

    frame_viewport(pw, ph)
}

// ---------------------------------------------------------------------------
// Colors by category / system
// ---------------------------------------------------------------------------

fn duct_rgb(sys: DuctSys) -> (f64, f64, f64) {
    match sys {
        DuctSys::Supply => (0.12, 0.28, 0.78),
        DuctSys::Return => (0.72, 0.12, 0.72),
        DuctSys::Exhaust => (0.12, 0.55, 0.24),
    }
}

fn duct_code(sys: DuctSys) -> &'static str {
    match sys {
        DuctSys::Supply => "SA",
        DuctSys::Return => "RA",
        DuctSys::Exhaust => "EA",
    }
}

fn pipe_rgb(sys: PipeSys) -> (f64, f64, f64) {
    match sys {
        PipeSys::HwSupply => (0.82, 0.14, 0.55),
        PipeSys::HwReturn => (0.11, 0.49, 0.84),
        PipeSys::ColdWater => (0.00, 0.61, 0.42),
        PipeSys::HotWater => (0.88, 0.42, 0.00),
        PipeSys::Sanitary => (0.52, 0.35, 0.16),
        PipeSys::Fire => (0.82, 0.06, 0.06),
    }
}

fn pipe_code(sys: PipeSys) -> &'static str {
    match sys {
        PipeSys::HwSupply => "HWS",
        PipeSys::HwReturn => "HWR",
        PipeSys::ColdWater => "CW",
        PipeSys::HotWater => "HW",
        PipeSys::Sanitary => "SAN",
        PipeSys::Fire => "FP",
    }
}

// ---------------------------------------------------------------------------
// Sheet 1..L: 2D Floor Plan
// ---------------------------------------------------------------------------

/// Draws each plan (storeys in `order`) off the record and collects the BWO numbers it
/// had no place for: (level, number, x mm, y mm). The sheet's number in its title block
/// does not reach into the drawing, so what is placed is as on the real sheets.
#[allow(clippy::too_many_arguments)]
fn lost_bwo(
    proj: &Project,
    cfg: &PdfPlotConfig,
    bwo: &BTreeMap<u64, usize>,
    view: &View2d,
    cuts: Option<[f32; 2]>,
    order: &[usize],
    pw: f64,
    ph: f64,
    mode: PdfTextMode,
) -> Vec<(usize, usize, f64, f64)> {
    let mut out = Vec::new();
    for &li in order {
        if !proj.elements.iter().any(|e| e.level == li && bwo.contains_key(&e.id)) {
            continue;
        }
        let name = proj.levels.get(li).map(|l| user_label(&l.name, &format!("LEVEL {}", li + 1), mode)).unwrap_or_else(|| format!("LEVEL {}", li + 1));
        let elev = proj.levels.get(li).map(|l| l.elev).unwrap_or(0.0);
        let mut s = PdfStream::new();
        let got = draw_plan_sheet(&mut s, proj, cfg, bwo, view, cuts, li, &name, elev, 1, 1, pw, ph, mode);
        out.extend(got.lost.into_iter().map(|(n, x, y)| (li, n, x, y)));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn draw_plan_sheet(
    s: &mut PdfStream,
    proj: &Project,
    cfg: &PdfPlotConfig,
    bwo: &BTreeMap<u64, usize>,
    view: &View2d,
    cuts: Option<[f32; 2]>,
    level_idx: usize,
    level_name: &str,
    level_elev: f32,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
    mode: PdfTextMode,
) -> PlanLabels {
    // 5B-2 V9: one view for every storey at a true scale; the title block says its scale
    let (_, vp_b, _, _) = draw_sheet_frame(
        s,
        cfg,
        &format!("PLAN: {level_name} ({})", fl_text(level_elev)),
        &format!("1:{}", view.denom),
        sheet_no,
        total_sheets,
        pw,
        ph,
        mode,
        true,
    );
    // the scale bar under the drawing: 50 mm on paper
    let sb_x = view.clip[0] + 6.0;
    let sb_y = vp_b - 18.0;
    let bar_pt = draw_scale_bar(s, sb_x, sb_y, view.denom);

    let [vp_l, vp_b, vp_r, vp_t] = view.clip;
    let mut placer = plan_placer(vp_l, vp_b, vp_r, vp_t, ph, mode);
    view.begin_clip(s);
    let start = s.buf.len();

    // the overall dimension: the building's outer faces (walls and columns) on this storey
    if let Some(b) = building_bounds(proj, level_idx) {
        let b_bl = view.map(b[0], b[1]);
        let b_tr = view.map(b[2], b[3]);
        s.save();
        s.stroke_rgb(0.35, 0.38, 0.44);
        s.line_width(0.45);
        let dim_y = b_bl.1 - 12.0;
        s.line(b_bl.0, dim_y, b_tr.0, dim_y);
        s.line(b_bl.0, dim_y - 3.0, b_bl.0, dim_y + 3.0);
        s.line(b_tr.0, dim_y - 3.0, b_tr.0, dim_y + 3.0);
        s.fill_rgb(0.25, 0.28, 0.34);
        let dim_text = format!("{:.0} mm", b[2] - b[0]);
        let tw = text_w(&dim_text, 6.0, "F2", mode);
        let dx = (b_bl.0 + b_tr.0 - tw) * 0.5;
        s.text(dx, dim_y + 2.5, 6.0, "F2", &dim_text);
        placer.reserve(LabelPlacer::text_box(dx, dim_y + 2.5, tw, 6.0));
        s.restore();
    }

    // 5B-2 V9: where the sections cut, across the building + 1,500 mm, with their letters
    // and a tick the way each looks (A-A to +y, B-B to -x)
    if let (Some([ay, bx]), Some(b)) = (cuts, building_bounds(proj, level_idx).or_else(|| drawn_bounds(proj, |l| l == level_idx))) {
        s.save();
        s.stroke_rgb(0.20, 0.22, 0.26);
        s.line_width(0.6);
        s.dash(9.0, 2.5);
        let (ay, bx) = (f64::from(ay), f64::from(bx));
        // the ends stay 12 pt inside the drawing, where their letters can be read
        let c = view.clip;
        let inside = |p: (f64, f64)| (p.0.clamp(c[0] + 12.0, c[2] - 12.0), p.1.clamp(c[1] + 12.0, c[3] - 12.0));
        let a0 = inside(view.map(b[0] - 1500.0, ay));
        let a1 = inside(view.map(b[2] + 1500.0, ay));
        let b0 = inside(view.map(bx, b[1] - 1500.0));
        let b1 = inside(view.map(bx, b[3] + 1500.0));
        s.line(a0.0, a0.1, a1.0, a1.1);
        s.line(b0.0, b0.1, b1.0, b1.1);
        s.solid();
        s.line_width(1.2);
        s.fill_rgb(0.12, 0.14, 0.18);
        for (p, tick, t) in [(a0, (0.0, 6.0), "A"), (a1, (0.0, 6.0), "A"), (b0, (-6.0, 0.0), "B"), (b1, (-6.0, 0.0), "B")] {
            s.line(p.0, p.1, p.0 + tick.0, p.1 + tick.1);
            let (tx, ty) = (p.0 - 2.5 - tick.0 * 0.8, p.1 - 3.0 - tick.1 * 0.8);
            s.text(tx, ty, 7.0, "F1", t);
            placer.reserve(LabelPlacer::text_box(tx, ty, text_w(t, 7.0, "F1", mode), 7.0));
        }
        s.restore();
    }

    draw_plan_body(s, proj, bwo, view, level_idx, &mut placer, mode, None, start);
    s.restore();
    placer.note(s, sb_x + bar_pt + 24.0, sb_y + 2.0, mode);
    PlanLabels { count: LabelCount { placed: placer.placed, skipped: placer.skipped }, lost: placer.lost }
}

/// What a plan shows of one storey (5B-2 V9 fix: the plan and the mechanical detail draw
/// the same): grid, rooms, walls, columns, doors, windows, ducts, pipes, trays, units,
/// panels, diffusers, heads, lights, dimensions, notes and BWO marks, then the labels
/// (sizes and heights of the runs as on the plan), placed clear of each other and of the
/// lines drawn since `start` in the stream. `only` (mm): a detail draws what reaches into
/// it, labels the chains among that (one starting outside gets its label inside), and
/// writes a unit's size.
#[allow(clippy::too_many_arguments)]
fn draw_plan_body(
    s: &mut PdfStream,
    proj: &Project,
    bwo: &BTreeMap<u64, usize>,
    view: &View2d,
    level_idx: usize,
    placer: &mut LabelPlacer,
    mode: PdfTextMode,
    only: Option<[f64; 4]>,
    start: usize,
) {
    let to_pt = |p: P2| view.pt(p);
    let pt_mm = view.k;
    let mut labels: [Vec<Label>; 8] = Default::default();
    // for each BWO label (group 4): its mark on the sheet, its number and its place, mm
    let mut bwo_at: Vec<((f64, f64), usize, (f64, f64))> = Vec::new();
    let reaches = |e: &Element| {
        let Some(a) = only else { return true };
        reaches_area(proj, e, a)
    };
    // a run's part inside the sheet's clip, for its label places
    let clip = view.clip;
    let inside_run = |pa: (f64, f64), pb: (f64, f64)| clip_seg(pa, pb, clip).unwrap_or((pa, pb));


    for e in &proj.elements {
        if (e.level != level_idx && e.cat() != Cat::Grid) || !reaches(e) {
            continue;
        }
        match &e.kind {
            Kind::Grid { a, b, label } => {
                let pa = to_pt(*a);
                let pb = to_pt(*b);
                s.save();
                s.stroke_rgb(0.65, 0.68, 0.72);
                s.line_width(0.35);
                s.dash(4.0, 3.0);
                s.line(pa.0, pa.1, pb.0, pb.1);
                s.solid();
                s.stroke_rgb(0.35, 0.38, 0.42);
                s.line_width(0.5);
                s.circle_stroke(pa.0, pa.1, 6.5);
                s.fill_rgb(0.20, 0.22, 0.25);
                let gl = user_label(label, "G", mode);
                put_text(s, pa.0 - 2.5, pa.1 - 2.5, 6.0, "F1", &gl, mode);
                placer.reserve([pa.0 - 6.5, pa.1 - 6.5, pa.0 + 6.5, pa.1 + 6.5]);
                s.restore();
            }
            Kind::Room { a, b, name, num } => {
                let pa = to_pt(*a);
                let pb = to_pt(*b);
                let x = pa.0.min(pb.0);
                let y = pa.1.min(pb.1);
                let w = (pa.0 - pb.0).abs();
                let h = (pa.1 - pb.1).abs();
                s.save();
                s.stroke_rgb(0.75, 0.78, 0.82);
                s.line_width(0.3);
                s.dash(2.0, 2.0);
                s.rect_stroke(x, y, w, h);
                s.solid();
                s.restore();
                // Room names are Korean ("사무실 S1"): outlines, not their ASCII part.
                let rl = user_label(name, "ROOM", mode);
                let text = if num.trim().is_empty() { rl } else { format!("{rl} {}", user_label(num, "", mode)).trim().to_string() };
                let tw = text_w(&text, 6.5, "F1", mode);
                labels[0].push(Label { cands: point_cands((x + w * 0.5, y + h * 0.5), 6.0, tw, 6.5), text, font: "F1", size: 6.5, rgb: (0.38, 0.42, 0.48) });
            }
            _ => {}
        }
    }

    // Architecture layer (walls, columns, doors, windows)
    for e in &proj.elements {
        if e.level != level_idx || !reaches(e) {
            continue;
        }
        match &e.kind {
            Kind::Wall { a, b, t, .. } => {
                let pts: Vec<(f64, f64)> = band(*a, *b, *t, 0.0, 0.0).iter().map(|p| to_pt(*p)).collect();
                s.stroke_rgb(0.22, 0.24, 0.28);
                s.line_width(0.9);
                s.poly_stroke(&pts, true);
            }
            Kind::Column { p, w, d, .. } => {
                let pts: Vec<(f64, f64)> = rect_corners(*p, *w, *d, 0.0).iter().map(|c| to_pt(*c)).collect();
                s.stroke_rgb(0.15, 0.17, 0.20);
                s.line_width(0.9);
                s.poly_stroke(&pts, true);
            }
            Kind::Door { host, d, w, .. } => {
                if let Some((c, dir, th, _)) = proj.host_frame(*host, *d) {
                    let a = c - dir * (*w * 0.5);
                    let b = c + dir * (*w * 0.5);
                    let pts: Vec<(f64, f64)> = band(a, b, th, 0.0, 0.0).iter().map(|p| to_pt(*p)).collect();
                    s.stroke_rgb(0.45, 0.30, 0.15);
                    s.line_width(0.5);
                    s.poly_stroke(&pts, true);
                }
            }
            Kind::Window { host, d, w, .. } => {
                if let Some((c, dir, th, _)) = proj.host_frame(*host, *d) {
                    let a = c - dir * (*w * 0.5);
                    let b = c + dir * (*w * 0.5);
                    let pts: Vec<(f64, f64)> = band(a, b, th * 0.5, 0.0, 0.0).iter().map(|p| to_pt(*p)).collect();
                    s.stroke_rgb(0.18, 0.55, 0.78);
                    s.line_width(0.5);
                    s.poly_stroke(&pts, true);
                }
            }
            _ => {}
        }
    }

    // one label for each run of one kind and size joined end to end
    let runs: Vec<(u64, String, P2, P2)> = proj
        .elements
        .iter()
        .filter(|e| e.level == level_idx && reaches(e))
        .filter_map(|e| match &e.kind {
            Kind::Duct { a, b, w, h, z, sys } => Some((e.id, format!("D{sys:?}{w}x{h}@{z}"), *a, *b)),
            Kind::Pipe { a, b, dia, z, sys } => Some((e.id, format!("P{sys:?}{dia}@{z}"), *a, *b)),
            Kind::Tray { a, b, w, h, z, sys } => Some((e.id, format!("T{sys:?}{w}x{h}@{z}"), *a, *b)),
            _ => None,
        })
        .collect();
    // the chains among what is drawn: a detail labels a run whose chain starts off it
    let heads = chain_heads(&runs);

    // MEP & annotation layer
    for e in &proj.elements {
        if e.level != level_idx || !reaches(e) {
            continue;
        }
        match &e.kind {
            Kind::Duct { a, b, w, h, z, sys } => {
                let (r, g, bl) = duct_rgb(*sys);
                let pts: Vec<(f64, f64)> = band(*a, *b, *w, 0.0, 0.0).iter().map(|p| to_pt(*p)).collect();
                s.stroke_rgb(r, g, bl);
                s.line_width(1.1);
                s.poly_stroke(&pts, true);
                // Centerline
                let pa = to_pt(*a);
                let pb = to_pt(*b);
                s.line_width(0.35);
                s.dash(3.0, 2.0);
                s.line(pa.0, pa.1, pb.0, pb.1);
                s.solid();
                if heads.contains(&e.id) {
                    // the bottom of the duct: z is its centre (5B-2 V9)
                    let text = format!("{} {:.0}x{:.0} BOP+{:.0}", duct_code(*sys), w, h, z - h * 0.5);
                    let tw = text_w(&text, 5.5, "F2", mode);
                    let (ca, cb) = inside_run(pa, pb);
                    labels[5].push(Label { cands: run_cands(ca, cb, f64::from(*w) * 0.5 * pt_mm, tw, 5.5), text, font: "F2", size: 5.5, rgb: (r, g, bl) });
                }
            }
            Kind::Pipe { a, b, dia, z, sys } => {
                let (r, g, bl) = pipe_rgb(*sys);
                let pa = to_pt(*a);
                let pb = to_pt(*b);
                s.stroke_rgb(r, g, bl);
                s.line_width(1.0);
                s.line(pa.0, pa.1, pb.0, pb.1);
                if heads.contains(&e.id) {
                    let text = format!("{} DN{:.0} FL+{:.0}", pipe_code(*sys), dia, z);
                    let tw = text_w(&text, 5.2, "F2", mode);
                    let (ca, cb) = inside_run(pa, pb);
                    labels[6].push(Label { cands: run_cands(ca, cb, 0.5, tw, 5.2), text, font: "F2", size: 5.2, rgb: (r, g, bl) });
                }
            }
            Kind::Tray { a, b, w, h, z, .. } => {
                let pts: Vec<(f64, f64)> = band(*a, *b, *w, 0.0, 0.0).iter().map(|p| to_pt(*p)).collect();
                s.stroke_rgb(0.45, 0.35, 0.12);
                s.line_width(0.8);
                s.poly_stroke(&pts, true);
                if heads.contains(&e.id) {
                    let (pa, pb) = (to_pt(*a), to_pt(*b));
                    let text = format!("CT {:.0}x{:.0} +{:.0}", w, h, z);
                    let tw = text_w(&text, 5.0, "F2", mode);
                    let (ca, cb) = inside_run(pa, pb);
                    labels[7].push(Label { cands: run_cands(ca, cb, f64::from(*w) * 0.5 * pt_mm, tw, 5.0), text, font: "F2", size: 5.0, rgb: (0.45, 0.35, 0.12) });
                }
            }
            Kind::Equip { p, w, d, rot, et, name, .. } => {
                let pts: Vec<(f64, f64)> = rect_corners(*p, *w, *d, *rot).iter().map(|c| to_pt(*c)).collect();
                s.stroke_rgb(0.18, 0.25, 0.45);
                s.line_width(1.1);
                s.poly_stroke(&pts, true);
                let own = user_label(name, et.prefix(), mode);
                let text = if only.is_some() { format!("{own} {w:.0}x{d:.0} mm") } else { own };
                let tw = text_w(&text, 5.8, "F1", mode);
                labels[1].push(Label { cands: point_cands(to_pt(*p), f64::from(w.min(*d)) * 0.5 * pt_mm, tw, 5.8), text, font: "F1", size: 5.8, rgb: (0.18, 0.25, 0.45) });
            }
            Kind::Panel { p, w, d, rot, name, .. } => {
                let pts: Vec<(f64, f64)> = rect_corners(*p, *w, *d, *rot).iter().map(|c| to_pt(*c)).collect();
                s.stroke_rgb(0.75, 0.45, 0.05);
                s.line_width(1.0);
                s.poly_stroke(&pts, true);
                let text = user_label(name, "PNL", mode);
                let tw = text_w(&text, 5.2, "F1", mode);
                labels[2].push(Label { cands: point_cands(to_pt(*p), f64::from(w.min(*d)) * 0.5 * pt_mm, tw, 5.2), text, font: "F1", size: 5.2, rgb: (0.75, 0.45, 0.05) });
            }
            Kind::Terminal { p, size, flow, sys, .. } => {
                let (r, g, bl) = duct_rgb(*sys);
                let pts: Vec<(f64, f64)> = rect_corners(*p, *size, *size, 0.0).iter().map(|c| to_pt(*c)).collect();
                s.stroke_rgb(r, g, bl);
                s.line_width(0.8);
                s.poly_stroke(&pts, true);
                let text = format!("{flow:.0}CMH");
                let tw = text_w(&text, 4.8, "F2", mode);
                let mut cands = point_cands(to_pt(*p), f64::from(*size) * 0.5 * pt_mm, tw, 4.8);
                cands.rotate_left(3); // beside the diffuser first, as before
                labels[3].push(Label { cands, text, font: "F2", size: 4.8, rgb: (r, g, bl) });
            }
            Kind::Sprinkler { p, .. } => {
                let c = to_pt(*p);
                s.stroke_rgb(0.80, 0.08, 0.08);
                s.line_width(0.7);
                s.circle_stroke(c.0, c.1, 3.2);
            }
            Kind::Light { p, w, d, rot, .. } => {
                let pts: Vec<(f64, f64)> = rect_corners(*p, *w, *d, *rot).iter().map(|c| to_pt(*c)).collect();
                s.stroke_rgb(0.78, 0.62, 0.08);
                s.line_width(0.6);
                s.poly_stroke(&pts, true);
            }
            Kind::Dim { a, b, .. } => {
                let pa = to_pt(*a);
                let pb = to_pt(*b);
                s.stroke_rgb(0.30, 0.30, 0.30);
                s.line_width(0.45);
                s.line(pa.0, pa.1, pb.0, pb.1);
                // its length, over its middle: a dimension the user drew is always written
                let text = format!("{:.0}", a.dist(*b));
                let tw = text_w(&text, 5.5, "F2", mode);
                let (mx, my) = ((pa.0 + pb.0 - tw) * 0.5, (pa.1 + pb.1) * 0.5 + 2.0);
                s.fill_rgb(0.30, 0.30, 0.30);
                s.text(mx, my, 5.5, "F2", &text);
                placer.reserve(LabelPlacer::text_box(mx, my, tw, 5.5));
            }
            Kind::Text { p, s: txt, .. } => {
                let c = to_pt(*p);
                if let Some(&n) = bwo.get(&e.id) {
                    // a detail of several storeys (5B-2 fix): the mark, its number on each plan
                    if n == 0 {
                        s.stroke_rgb(0.55, 0.10, 0.45);
                        s.line_width(0.5);
                        s.circle_stroke(c.0, c.1, MARK_R);
                        placer.mark(c);
                        continue;
                    }
                    // the number only; the list is on the quantity table sheet
                    let text = format!("B{n}");
                    let tw = text_w(&text, 5.5, "F1", mode);
                    labels[4].push(Label { cands: point_cands(c, 2.0, tw, 5.5), text, font: "F1", size: 5.5, rgb: (0.55, 0.10, 0.45) });
                    bwo_at.push((c, n, (p.x as f64, p.y as f64)));
                    s.stroke_rgb(0.55, 0.10, 0.45);
                    s.line_width(0.5);
                    s.circle_stroke(c.0, c.1, MARK_R);
                    placer.mark(c);
                    continue;
                }
                // a user's note is always drawn, where it was put
                let clean = user_label(txt, "", mode);
                if !clean.is_empty() {
                    s.fill_rgb(0.10, 0.10, 0.10);
                    put_text(s, c.0, c.1, 6.0, "F1", &clean, mode);
                    placer.reserve(LabelPlacer::text_box(c.0, c.1, text_w(&clean, 6.0, "F1", mode), 6.0));
                }
            }
            _ => {}
        }
    }

    // labels in order: rooms, equipment, panels, diffusers, BWO numbers, ducts, pipes, trays,
    // clear of the lines drawn so far
    placer.learn_lines(&s.buf[start..]);
    for (g, group) in labels.iter().enumerate() {
        for (i, l) in group.iter().enumerate() {
            if g != 4 {
                placer.put(s, l, mode);
                continue;
            }
            // 5B-2 fix3: a BWO number without a leader only where its own mark is nearest
            let at = bwo_at[i].0;
            let near = Label { cands: l.cands.iter().copied().filter(|&(x, y)| placer.own_nearest(&LabelPlacer::text_box(x, y, text_w(&l.text, l.size, l.font, mode), l.size), at)).collect(), text: l.text.clone(), font: l.font, size: l.size, rgb: l.rgb };
            if placer.put(s, &near, mode) {
                continue;
            }
            // 5B-2 fix: a BWO number is never left out: farther off with a leader line,
            // else on the schedule's list (not counted as left out: it is listed)
            placer.skipped -= 1;
            let (at, num, mm) = bwo_at[i];
            placer.put_far(s, l, at, num, mm, mode);
        }
    }
}

/// Labels drawn and left out on a sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct LabelCount {
    placed: usize,
    skipped: usize,
}

/// What a plan sheet put down (5B-2 fix): its label counts and the BWO numbers it had
/// no place for (number, x mm, y mm).
#[derive(Debug, Clone, Default, PartialEq)]
struct PlanLabels {
    count: LabelCount,
    lost: Vec<(usize, f64, f64)>,
}

/// A placer for a plan-like sheet: the viewport, less the sheet banner and the north
/// arrow.
fn plan_placer(vp_l: f64, vp_b: f64, vp_r: f64, vp_t: f64, ph: f64, mode: PdfTextMode) -> LabelPlacer {
    let mut placer = LabelPlacer::new([vp_l, vp_b, vp_r, vp_t]);
    let margin = 10.0 * MM_TO_PT;
    let inner = 3.0 * MM_TO_PT;
    if mode == PdfTextMode::VectorHangulOutline {
        let by = ph - margin - inner - 18.0;
        placer.reserve([margin + inner + 10.0, by - 3.0, margin + inner + 330.0, by + 10.0]);
    }
    placer
}

// ---------------------------------------------------------------------------
// Riser diagram sheet
// ---------------------------------------------------------------------------

/// The riser diagram (5B-2 V10): one column for each riser of the model ([`riser_columns`]),
/// joined only between storeys next to each other that both have it, with its size
/// written at each storey.
#[allow(clippy::too_many_arguments)]
fn draw_riser_sheet(
    s: &mut PdfStream,
    proj: &Project,
    cfg: &PdfPlotConfig,
    cols: &[RiserCol],
    title: &str,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
    mode: PdfTextMode,
) {
    let (vp_l, vp_b, vp_r, vp_t) = draw_sheet_frame(s, cfg, title, "NTS", sheet_no, total_sheets, pw, ph, mode, false);

    let level_count = proj.levels.len().max(1);
    let y_bot = vp_b + 36.0;
    let y_top = vp_t - 52.0;
    let step_y = if level_count > 1 { (y_top - y_bot) / (level_count - 1) as f64 } else { 0.0 };
    let by_height = proj.levels_by_height();
    let y_of_rank = |k: usize| if level_count > 1 { y_bot + k as f64 * step_y } else { (y_bot + y_top) * 0.5 };
    let rank_of = |l: usize| by_height.iter().position(|&x| x == l).unwrap_or(l);

    // Level datum lines, from the bottom up by floor height
    for k in 0..level_count {
        let i = by_height.get(k).copied().unwrap_or(k);
        let y = y_of_rank(k);
        let (lname, elev) = proj
            .levels
            .get(i)
            .map(|l| (user_label(&l.name, &format!("L{}", i + 1), mode), l.elev))
            .unwrap_or_else(|| (format!("L{}", i + 1), 0.0));
        s.save();
        s.stroke_rgb(0.65, 0.68, 0.74);
        s.line_width(0.5);
        s.dash(5.0, 3.0);
        s.line(vp_l + 80.0, y, vp_r - 170.0, y);
        s.solid();
        s.restore();
        s.fill_rgb(0.12, 0.14, 0.18);
        put_text(s, vp_l + 8.0, y + 3.0, 8.0, "F1", &lname, mode);
        s.text(vp_l + 8.0, y - 8.0, 6.8, "F2", &fl_text(elev));
    }

    for (ci, col) in cols.iter().enumerate() {
        let x = vp_l + 90.0 + (ci as f64 + 0.5) * RISER_COL_W;
        let (r, g, b) = class_rgb(col.class);
        let ranks: Vec<(usize, &String)> = col.sizes.iter().map(|(l, sz)| (rank_of(*l), sz)).collect();
        s.stroke_rgb(r, g, b);
        s.line_width(2.0);
        for w in ranks.windows(2) {
            if w[1].0 == w[0].0 + 1 {
                s.line(x, y_of_rank(w[0].0), x, y_of_rank(w[1].0));
            } else {
                // 5B-2 fix: a storey left out between two stubs: the riser runs half a
                // storey toward it from each side, so only the storeys without a stub
                // stand empty (not one more)
                let half = step_y * 0.5;
                s.line(x, y_of_rank(w[0].0), x, y_of_rank(w[0].0) + half);
                s.line(x, y_of_rank(w[1].0) - half, x, y_of_rank(w[1].0));
            }
        }
        s.fill_rgb(r, g, b);
        let head = class_code(col.class);
        s.text(x - text_w(&head, 6.5, "F1", mode) * 0.5, y_top + 30.0, 6.5, "F1", &head);
        let at = format!("{},{}", col.at.0, col.at.1);
        s.text(x - text_w(&at, 5.0, "F2", mode) * 0.5, y_top + 22.0, 5.0, "F2", &at);
        for (k, size) in &ranks {
            let y = y_of_rank(*k);
            s.stroke_rgb(r, g, b);
            s.line_width(0.9);
            s.line(x, y, x + 12.0, y);
            s.circle_stroke(x, y, 2.5);
            s.fill_rgb(r, g, b);
            s.text(x + 4.0, y + 4.0, 5.5, "F2", size);
        }
    }

    // Per-level equipment & terminal counts on the right
    for k in 0..level_count {
        let i = by_height.get(k).copied().unwrap_or(k);
        let y = y_of_rank(k);
        let n_duct = proj.elements.iter().filter(|e| e.level == i && e.cat() == Cat::Duct).count();
        let n_pipe = proj.elements.iter().filter(|e| e.level == i && e.cat() == Cat::Pipe).count();
        let n_term = proj.elements.iter().filter(|e| e.level == i && e.cat() == Cat::Terminal).count();
        let n_equip = proj.elements.iter().filter(|e| e.level == i && e.cat() == Cat::Equip).count();
        let n_tray = proj.elements.iter().filter(|e| e.level == i && e.cat() == Cat::Tray).count();
        // 5B-2 fix: the trays as well, set smaller when it would run past the frame
        let summary = format!("DUCT:{n_duct}  PIPE:{n_pipe}  TRAY:{n_tray}  TERM:{n_term}  EQ:{n_equip}");
        let size = (146.0 / (summary.chars().count() as f64 * 0.6)).min(6.8);
        s.fill_rgb(0.16, 0.18, 0.22);
        s.text(vp_r - 150.0, y + 4.0, size, "F2", &summary);
    }
}

// ---------------------------------------------------------------------------
// Schedule & legend sheet
// ---------------------------------------------------------------------------

/// One table through as many sheets as it needs (5B-2 V10): the header and the rows
/// `rows[page * room ..]` that fit above `y_min`; the title of a table that goes on
/// carries `(page/pages)`. Returns the rows drawn.
#[allow(clippy::too_many_arguments)]
fn draw_table_pages(
    s: &mut PdfStream,
    x: f64,
    y_top: f64,
    w: f64,
    y_min: f64,
    heads: &[(&str, f64)],
    rows: &[[String; 4]],
    page: usize,
    pages: usize,
    mode: PdfTextMode,
) -> usize {
    let row_h = TABLE_ROW_H;
    let room = (((y_top - row_h - y_min) / row_h).floor() as usize).max(1);
    let mut y = y_top;
    s.fill_rgb(0.16, 0.22, 0.30);
    s.stroke_rgb(0.16, 0.22, 0.30);
    s.line_width(0.8);
    s.rect_fill_stroke(x, y - row_h, w, row_h);
    s.fill_rgb(1.0, 1.0, 1.0);
    for (i, (h, frac)) in heads.iter().enumerate() {
        let t = if i == 0 && pages > 1 { format!("{h}{}", of_pages(page, pages)) } else { h.to_string() };
        s.text(x + if *frac == 0.0 { 6.0 } else { w * frac }, y - 11.5, 7.5, "F1", &t);
    }
    y -= row_h;
    let start = (page * room).min(rows.len());
    let end = (start + room).min(rows.len());
    for (idx, row) in rows[start..end].iter().enumerate() {
        if idx % 2 == 1 {
            s.fill_rgb(0.95, 0.96, 0.98);
            s.rect_fill(x, y - row_h, w, row_h);
        }
        s.stroke_rgb(0.75, 0.78, 0.82);
        s.line_width(0.4);
        s.rect_stroke(x, y - row_h, w, row_h);
        s.fill_rgb(0.12, 0.14, 0.18);
        for (i, (_, frac)) in heads.iter().enumerate() {
            let cx = x + if *frac == 0.0 { 6.0 } else { w * frac };
            let avail = heads.get(i + 1).map(|n| x + w * n.1 - cx - 4.0).unwrap_or(x + w - cx - 4.0);
            let cell = &row[i.min(3)];
            let tw = text_w(cell, 6.8, "F2", mode);
            let size = if tw > avail && tw > 0.0 { (6.8 * avail / tw).max(3.0) } else { 6.8 };
            put_text(s, cx, y - 11.5, size, "F2", cell, mode);
        }
        y -= row_h;
    }
    if end < rows.len() {
        s.fill_rgb(0.35, 0.20, 0.10);
        let t = match mode {
            PdfTextMode::VectorHangulOutline => format!("다음 장에 이어짐 ({}/{pages})", page + 2),
            PdfTextMode::Base14Ascii => format!("CONTINUED ON NEXT SHEET ({}/{pages})", page + 2),
        };
        put_text(s, x, y - 10.0, 6.5, "F1", &t, mode);
    }
    end - start
}

#[allow(clippy::too_many_arguments)]
fn draw_schedule_sheet(
    s: &mut PdfStream,
    proj: &Project,
    cfg: &PdfPlotConfig,
    rows: &[[String; 4]],
    page: usize,
    pages: usize,
    title: &str,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
    mode: PdfTextMode,
) {
    let (vp_l, vp_b, vp_r, vp_t) = draw_sheet_frame(s, cfg, title, "NTS", sheet_no, total_sheets, pw, ph, mode, false);
    let tbl_x = vp_l + 8.0;
    let tbl_w = (vp_r - vp_l) * 0.62;
    let row_h = TABLE_ROW_H;
    draw_table_pages(
        s,
        tbl_x,
        vp_t - 18.0,
        tbl_w,
        vp_b + 8.0,
        &[("CATEGORY", 0.0), ("SPEC / SIZE", 0.24), ("COUNT", 0.68), ("LEN (m)", 0.82)],
        rows,
        page,
        pages,
        mode,
    );
    if page > 0 {
        return;
    }

    // Legend box on the right
    let lg_x = tbl_x + tbl_w + 18.0;
    let lg_w = (vp_r - lg_x - 8.0).max(100.0);
    let mut ly = vp_t - 18.0;
    s.fill_rgb(0.16, 0.22, 0.30);
    s.rect_fill(lg_x, ly - row_h, lg_w, row_h);
    s.fill_rgb(1.0, 1.0, 1.0);
    s.text(lg_x + 6.0, ly - 11.5, 7.5, "F1", "LEGEND / SYMBOLS");
    ly -= row_h + 10.0;

    let legend_items: [(&str, (f64, f64, f64)); 8] = [
        ("Supply Air Duct (SA)", duct_rgb(DuctSys::Supply)),
        ("Return Air Duct (RA)", duct_rgb(DuctSys::Return)),
        ("Exhaust Air Duct (EA)", duct_rgb(DuctSys::Exhaust)),
        ("Hydronic Supply Pipe (HWS)", pipe_rgb(PipeSys::HwSupply)),
        ("Hydronic Return Pipe (HWR)", pipe_rgb(PipeSys::HwReturn)),
        ("Domestic Cold Water (CW)", pipe_rgb(PipeSys::ColdWater)),
        ("Fire Protection (FP)", pipe_rgb(PipeSys::Fire)),
        ("Cable Tray (CT)", (0.45, 0.35, 0.12)),
    ];

    for (label, (r, g, b)) in legend_items {
        if ly < vp_b + 12.0 {
            break;
        }
        s.stroke_rgb(r, g, b);
        s.line_width(2.0);
        s.line(lg_x + 6.0, ly, lg_x + 32.0, ly);
        s.fill_rgb(0.15, 0.18, 0.22);
        s.text(lg_x + 40.0, ly - 2.5, 6.8, "F1", label);
        ly -= 16.0;
    }

    // The table counts model elements. Show each inferred rise once in a
    // separate column so its length cannot be confused with a drawn stub.
    let mut rises = BTreeMap::new();
    for link in crate::mepnet::riser_links(proj) {
        use crate::mepnet::RunClass;
        let spec = match link.class {
            RunClass::Pipe(sys) => format!("{} DN{}", pipe_code(sys), link.w),
            RunClass::Duct(sys) => format!("{sys:?} {}x{}", link.w, link.h),
            RunClass::Tray(_) => format!("CT {}x{}", link.w, link.h),
        };
        *rises.entry(spec).or_insert(0.) += f64::from(link.len_mm) / 1000.;
    }
    if !rises.is_empty() {
        ly -= 12.;
        s.text(lg_x + 6., ly, 7.5, "F1", &format!("RISERS (ADDITIONAL TO DRAWN LENGTHS)  {:.3} m", rises.values().sum::<f64>()));
        for (spec, len) in rises {
            ly -= row_h;
            if ly < vp_b + row_h {
                s.text(lg_x + 6., ly, 7., "F1", "See full riser list in the verification report.");
                break;
            }
            s.text(lg_x + 6., ly, 7., "F2", &format!("{spec:<24} {len:>9.3} m"));
        }
    }
}

fn summarize_element(e: &Element) -> (&'static str, String, f64) {
    let len_m = e.length() as f64 / 1000.0;
    match &e.kind {
        Kind::Wall { wt, .. } => ("WALL", format!("{wt:?}"), len_m),
        Kind::Door { w, h, .. } => ("DOOR", format!("{w:.0}x{h:.0}"), 0.0),
        Kind::Window { w, h, .. } => ("WINDOW", format!("{w:.0}x{h:.0}"), 0.0),
        Kind::Column { w, d, .. } => ("COLUMN", format!("{w:.0}x{d:.0}"), 0.0),
        Kind::Duct { w, h, sys, .. } => ("DUCT", format!("{} {w:.0}x{h:.0}", duct_code(*sys)), len_m),
        Kind::Pipe { dia, sys, .. } => ("PIPE", format!("{} DN{dia:.0}", pipe_code(*sys)), len_m),
        // 4C W2: a communication tray is listed apart; power as before
        Kind::Tray { w, h, sys: crate::model::TraySys::Comm, .. } => ("TRAY", format!("COMM {w:.0}x{h:.0}"), len_m),
        Kind::Tray { w, h, .. } => ("TRAY", format!("{w:.0}x{h:.0}"), len_m),
        Kind::Terminal { size, sys, .. } => ("TERMINAL", format!("{} {size:.0}x{size:.0}", duct_code(*sys)), 0.0),
        Kind::Equip { et, .. } => ("EQUIP", et.prefix().to_string(), 0.0),
        Kind::Sprinkler { .. } => ("SPRINKLER", "K80".to_string(), 0.0),
        Kind::Light { w, d, .. } => ("LIGHT", format!("{w:.0}x{d:.0}"), 0.0),
        Kind::Panel { .. } => ("PANEL", "DB".to_string(), 0.0),
        Kind::Room { .. } => ("ROOM", "ZONE".to_string(), 0.0),
        Kind::Grid { .. } => ("GRID", "AXIS".to_string(), 0.0),
        Kind::Dim { .. } => ("DIM", "LINEAR".to_string(), 0.0),
        Kind::Text { .. } => ("TEXT", "NOTE".to_string(), 0.0),
    }
}

// ---------------------------------------------------------------------------
// Pure-Rust TrueType (NanumGothic) Hangul vector outline renderer
// ---------------------------------------------------------------------------

static NANUM_GOTHIC_TTF: &[u8] = include_bytes!("../assets/fonts/NanumGothic-Regular.ttf");

struct TtfFont<'a> {
    data: &'a [u8],
    units_per_em: u16,
    index_to_loc_format: i16,
    num_glyphs: u16,
    num_hmetrics: u16,
    cmap_off: usize,
    loca_off: usize,
    glyf_off: usize,
    hmtx_off: usize,
}

impl<'a> TtfFont<'a> {
    fn parse(data: &'a [u8]) -> Option<Self> {
        if data.len() < 12 {
            return None;
        }
        let num_tables = read_u16(data, 4)? as usize;
        let mut head_off = 0usize;
        let mut hhea_off = 0usize;
        let mut maxp_off = 0usize;
        let mut cmap_off = 0usize;
        let mut loca_off = 0usize;
        let mut glyf_off = 0usize;
        let mut hmtx_off = 0usize;

        for i in 0..num_tables {
            let rec = 12 + i * 16;
            if rec + 16 > data.len() {
                return None;
            }
            let tag = &data[rec..rec + 4];
            let off = read_u32(data, rec + 8)? as usize;
            match tag {
                b"head" => head_off = off,
                b"hhea" => hhea_off = off,
                b"maxp" => maxp_off = off,
                b"cmap" => cmap_off = off,
                b"loca" => loca_off = off,
                b"glyf" => glyf_off = off,
                b"hmtx" => hmtx_off = off,
                _ => {}
            }
        }
        if head_off == 0 || hhea_off == 0 || maxp_off == 0 || cmap_off == 0 || loca_off == 0 || glyf_off == 0 || hmtx_off == 0 {
            return None;
        }

        let units_per_em = read_u16(data, head_off + 18)?;
        if units_per_em == 0 {
            return None;
        }
        let index_to_loc_format = read_i16(data, head_off + 50)?;
        let num_hmetrics = read_u16(data, hhea_off + 34)?;
        let num_glyphs = read_u16(data, maxp_off + 4)?;

        Some(Self {
            data,
            units_per_em,
            index_to_loc_format,
            num_glyphs,
            num_hmetrics,
            cmap_off,
            loca_off,
            glyf_off,
            hmtx_off,
        })
    }

    fn glyph_id(&self, ch: char) -> Option<u16> {
        let cp = ch as u32;
        let num_tables = read_u16(self.data, self.cmap_off + 2)? as usize;
        let mut best_off: Option<(usize, u16)> = None;
        for i in 0..num_tables {
            let rec = self.cmap_off + 4 + i * 8;
            let plat = read_u16(self.data, rec)?;
            let enc = read_u16(self.data, rec + 2)?;
            let rel = read_u32(self.data, rec + 4)? as usize;
            let sub_off = self.cmap_off + rel;
            let fmt = read_u16(self.data, sub_off)?;
            if fmt == 12 && (plat == 3 || plat == 0) {
                best_off = Some((sub_off, 12));
                break;
            }
            if fmt == 4 && ((plat == 3 && enc == 1) || plat == 0) && best_off.is_none() {
                best_off = Some((sub_off, 4));
            }
        }
        let (sub_off, fmt) = best_off?;
        if fmt == 12 {
            let num_groups = read_u32(self.data, sub_off + 12)? as usize;
            for g in 0..num_groups {
                let rec = sub_off + 16 + g * 12;
                let start_c = read_u32(self.data, rec)?;
                let end_c = read_u32(self.data, rec + 4)?;
                if cp >= start_c && cp <= end_c {
                    let start_g = read_u32(self.data, rec + 8)?;
                    return Some((start_g + (cp - start_c)) as u16);
                }
            }
            None
        } else {
            if cp > 0xFFFF {
                return None;
            }
            let c = cp as u16;
            let seg_count_x2 = read_u16(self.data, sub_off + 6)? as usize;
            let seg_count = seg_count_x2 / 2;
            let end_base = sub_off + 14;
            let start_base = end_base + seg_count_x2 + 2;
            let delta_base = start_base + seg_count_x2;
            let range_base = delta_base + seg_count_x2;
            for i in 0..seg_count {
                let end_c = read_u16(self.data, end_base + i * 2)?;
                if c <= end_c {
                    let start_c = read_u16(self.data, start_base + i * 2)?;
                    if c < start_c {
                        return None;
                    }
                    let id_delta = read_i16(self.data, delta_base + i * 2)?;
                    let range_off = read_u16(self.data, range_base + i * 2)? as usize;
                    if range_off == 0 {
                        return Some((c as i32 + id_delta as i32) as u16);
                    }
                    let ptr = range_base + i * 2 + range_off + ((c - start_c) as usize) * 2;
                    let gid = read_u16(self.data, ptr)?;
                    if gid == 0 {
                        return None;
                    }
                    return Some((gid as i32 + id_delta as i32) as u16);
                }
            }
            None
        }
    }

    fn advance_width(&self, gid: u16) -> u16 {
        let idx = (gid as usize).min(self.num_hmetrics.saturating_sub(1) as usize);
        read_u16(self.data, self.hmtx_off + idx * 4).unwrap_or(self.units_per_em / 2)
    }

    fn glyph_range(&self, gid: u16) -> Option<(usize, usize)> {
        if gid >= self.num_glyphs {
            return None;
        }
        let (a, b) = if self.index_to_loc_format == 0 {
            let o1 = (read_u16(self.data, self.loca_off + (gid as usize) * 2)? as usize) * 2;
            let o2 = (read_u16(self.data, self.loca_off + (gid as usize + 1) * 2)? as usize) * 2;
            (o1, o2)
        } else {
            let o1 = read_u32(self.data, self.loca_off + (gid as usize) * 4)? as usize;
            let o2 = read_u32(self.data, self.loca_off + (gid as usize + 1) * 4)? as usize;
            (o1, o2)
        };
        if b <= a || self.glyf_off + b > self.data.len() {
            return None;
        }
        Some((self.glyf_off + a, self.glyf_off + b))
    }

    /// Emit PDF vector path commands (`m`, `l`, `c`, `h`) for a glyph with affine transform.
    fn emit_glyph_path(
        &self,
        s: &mut PdfStream,
        gid: u16,
        scale: f64,
        ox: f64,
        oy: f64,
        depth: u8,
    ) -> bool {
        if depth > 4 {
            return false;
        }
        let Some((g_start, g_end)) = self.glyph_range(gid) else {
            return false;
        };
        if g_end - g_start < 10 {
            return false;
        }
        let num_contours = read_i16(self.data, g_start).unwrap_or(0);
        if num_contours >= 0 {
            self.emit_simple_glyph(s, g_start, num_contours as usize, scale, ox, oy)
        } else {
            self.emit_compound_glyph(s, g_start + 10, scale, ox, oy, depth + 1)
        }
    }

    fn emit_simple_glyph(
        &self,
        s: &mut PdfStream,
        g_start: usize,
        num_contours: usize,
        scale: f64,
        ox: f64,
        oy: f64,
    ) -> bool {
        if num_contours == 0 {
            return false;
        }
        let mut end_pts = Vec::with_capacity(num_contours);
        let mut pos = g_start + 10;
        for _ in 0..num_contours {
            let Some(ep) = read_u16(self.data, pos) else {
                return false;
            };
            end_pts.push(ep as usize);
            pos += 2;
        }
        let num_pts = end_pts.last().copied().unwrap_or(0) + 1;
        let Some(instr_len) = read_u16(self.data, pos) else {
            return false;
        };
        pos += 2 + instr_len as usize;

        let mut flags = Vec::with_capacity(num_pts);
        while flags.len() < num_pts {
            let Some(&fl) = self.data.get(pos) else {
                return false;
            };
            pos += 1;
            flags.push(fl);
            if fl & 0x08 != 0 {
                let Some(&rep) = self.data.get(pos) else {
                    return false;
                };
                pos += 1;
                for _ in 0..rep {
                    if flags.len() < num_pts {
                        flags.push(fl);
                    }
                }
            }
        }

        let mut xs = Vec::with_capacity(num_pts);
        let mut cur_x = 0i32;
        for &fl in &flags {
            let dx = if fl & 0x02 != 0 {
                let Some(&b) = self.data.get(pos) else {
                    return false;
                };
                pos += 1;
                if fl & 0x10 != 0 { b as i32 } else { -(b as i32) }
            } else if fl & 0x10 != 0 {
                0
            } else {
                let Some(d) = read_i16(self.data, pos) else {
                    return false;
                };
                pos += 2;
                d as i32
            };
            cur_x += dx;
            xs.push(cur_x as f64);
        }

        let mut ys = Vec::with_capacity(num_pts);
        let mut cur_y = 0i32;
        for &fl in &flags {
            let dy = if fl & 0x04 != 0 {
                let Some(&b) = self.data.get(pos) else {
                    return false;
                };
                pos += 1;
                if fl & 0x20 != 0 { b as i32 } else { -(b as i32) }
            } else if fl & 0x20 != 0 {
                0
            } else {
                let Some(d) = read_i16(self.data, pos) else {
                    return false;
                };
                pos += 2;
                d as i32
            };
            cur_y += dy;
            ys.push(cur_y as f64);
        }

        let mut start = 0usize;
        let mut emitted = false;
        for &end in &end_pts {
            if end < start || end >= num_pts {
                break;
            }
            let count = end - start + 1;
            if count < 2 {
                start = end + 1;
                continue;
            }
            let pt = |i: usize| -> (f64, f64, bool) {
                let idx = start + (i % count);
                (ox + xs[idx] * scale, oy + ys[idx] * scale, flags[idx] & 0x01 != 0)
            };

            let p0 = pt(0);
            let p_last = pt(count - 1);
            let (mut cur, start_idx) = if p0.2 {
                ((p0.0, p0.1), 1usize)
            } else if p_last.2 {
                ((p_last.0, p_last.1), 0usize)
            } else {
                (((p0.0 + p_last.0) * 0.5, (p0.1 + p_last.1) * 0.5), 0usize)
            };
            let _ = writeln!(s.buf, "{:.2} {:.2} m", cur.0, cur.1);
            let first = cur;

            let mut i = start_idx;
            let mut visited = 0usize;
            while visited < count {
                let p = pt(i);
                if p.2 {
                    let _ = writeln!(s.buf, "{:.2} {:.2} l", p.0, p.1);
                    cur = (p.0, p.1);
                    i += 1;
                    visited += 1;
                } else {
                    let p_next = pt(i + 1);
                    let end_pt = if p_next.2 {
                        i += 2;
                        visited += 2;
                        (p_next.0, p_next.1)
                    } else {
                        i += 1;
                        visited += 1;
                        ((p.0 + p_next.0) * 0.5, (p.1 + p_next.1) * 0.5)
                    };
                    // Quadratic Bezier (cur, p, end_pt) -> Cubic Bezier for PDF `c`
                    let c1x = cur.0 + (2.0 / 3.0) * (p.0 - cur.0);
                    let c1y = cur.1 + (2.0 / 3.0) * (p.1 - cur.1);
                    let c2x = end_pt.0 + (2.0 / 3.0) * (p.0 - end_pt.0);
                    let c2y = end_pt.1 + (2.0 / 3.0) * (p.1 - end_pt.1);
                    let _ = writeln!(
                        s.buf,
                        "{c1x:.2} {c1y:.2} {c2x:.2} {c2y:.2} {:.2} {:.2} c",
                        end_pt.0, end_pt.1
                    );
                    cur = end_pt;
                }
            }
            let _ = (cur, first);
            s.buf.push_str("h\n");
            emitted = true;
            start = end + 1;
        }
        emitted
    }

    fn emit_compound_glyph(
        &self,
        s: &mut PdfStream,
        mut pos: usize,
        scale: f64,
        ox: f64,
        oy: f64,
        depth: u8,
    ) -> bool {
        let mut emitted = false;
        loop {
            let (Some(flags), Some(gid)) = (read_u16(self.data, pos), read_u16(self.data, pos + 2)) else {
                break;
            };
            pos += 4;
            let (dx, dy) = if flags & 0x0001 != 0 {
                let (Some(a1), Some(a2)) = (read_i16(self.data, pos), read_i16(self.data, pos + 2)) else {
                    break;
                };
                pos += 4;
                (a1 as f64, a2 as f64)
            } else {
                let (Some(&a1), Some(&a2)) = (self.data.get(pos), self.data.get(pos + 1)) else {
                    break;
                };
                pos += 2;
                (a1 as i8 as f64, a2 as i8 as f64)
            };
            if flags & 0x0008 != 0 {
                pos += 2;
            } else if flags & 0x0040 != 0 {
                pos += 4;
            } else if flags & 0x0080 != 0 {
                pos += 8;
            }
            if flags & 0x0002 != 0 {
                emitted |= self.emit_glyph_path(s, gid, scale, ox + dx * scale, oy + dy * scale, depth);
            } else {
                emitted |= self.emit_glyph_path(s, gid, scale, ox, oy, depth);
            }
            if flags & 0x0020 == 0 {
                break;
            }
        }
        emitted
    }
}

fn read_u16(d: &[u8], off: usize) -> Option<u16> {
    let b = d.get(off..off + 2)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

fn read_i16(d: &[u8], off: usize) -> Option<i16> {
    read_u16(d, off).map(|v| v as i16)
}

fn read_u32(d: &[u8], off: usize) -> Option<u32> {
    let b = d.get(off..off + 4)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// Draw text through [`put_text`] with Helvetica for its ASCII part.
/// `text` in Helvetica within `avail` points: at `size`, else smaller down to 5 pt, else
/// at 5 pt cut short with '...' (5B-2 fix).
fn fit_text(text: &str, size: f64, avail: f64, mode: PdfTextMode) -> (String, f64) {
    const MIN: f64 = 5.0;
    let w = text_w(text, size, "F1", mode);
    if w <= avail {
        return (text.to_string(), size);
    }
    let k = (size * avail / w).max(MIN);
    if text_w(text, k, "F1", mode) <= avail {
        return (text.to_string(), k);
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let t: String = chars[..mid].iter().collect::<String>() + "...";
        if text_w(&t, MIN, "F1", mode) <= avail { lo = mid } else { hi = mid - 1 }
    }
    (chars[..lo].iter().collect::<String>().trim_end().to_string() + "...", MIN)
}

fn draw_hangul_text(s: &mut PdfStream, x: f64, y: f64, size_pt: f64, text: &str, mode: PdfTextMode) {
    put_text(s, x, y, size_pt, "F1", text, mode);
}

/// Overlay a crisp vector Hangul project & sheet header banner at top-left of a sheet.
fn draw_hangul_sheet_banner(
    s: &mut PdfStream,
    project_name: &str,
    sheet_label: &str,
    pw: f64,
    ph: f64,
) {
    let margin = 10.0 * MM_TO_PT;
    let inner = 3.0 * MM_TO_PT;
    let bx = margin + inner + 10.0;
    let by = ph - margin - inner - 18.0;
    s.fill_rgb(0.08, 0.12, 0.20);
    // 5B-2 fix: a long project name is cut with '...' so that the banner stays inside the
    // frame, the sheet's own name whole
    let mode = PdfTextMode::VectorHangulOutline;
    let tail = format!(" - {sheet_label}");
    let avail = pw - 2.0 * bx - text_w(&tail, 10.0, "F1", mode);
    let name = if text_w(project_name, 10.0, "F1", mode) <= avail {
        project_name.to_string()
    } else {
        let chars: Vec<char> = project_name.chars().collect();
        let (mut lo, mut hi) = (0usize, chars.len());
        while lo < hi {
            let mid = (lo + hi + 1) / 2;
            let t: String = chars[..mid].iter().collect::<String>() + "...";
            if text_w(&t, 10.0, "F1", mode) <= avail { lo = mid } else { hi = mid - 1 }
        }
        chars[..lo].iter().collect::<String>().trim_end().to_string() + "..."
    };
    draw_hangul_text(s, bx, by, 10.0, &format!("{name}{tail}"), mode);
}

// ---------------------------------------------------------------------------
// Extended Sheet 1: Longitudinal / Transverse Section Sheet
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn draw_section_sheet(
    s: &mut PdfStream,
    proj: &Project,
    cfg: &PdfPlotConfig,
    opts: &PdfPlotExtOptions,
    axis: SectionAxis,
    view: &View2d,
    at: f32,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
) {
    let title = match axis {
        SectionAxis::LongitudinalX => "LONGITUDINAL SECTION (X-Z)",
        SectionAxis::TransverseY => "TRANSVERSE SECTION (Y-Z)",
    };
    let ko_title = match axis {
        SectionAxis::LongitudinalX => "종단면도 (X-Z)",
        SectionAxis::TransverseY => "횡단면도 (Y-Z)",
    };
    let mode = opts.text_mode;
    // 5B-2 V9: a true scale from the one view function, the title block says it
    let (_, frame_b, _, _) =
        draw_sheet_frame(s, cfg, title, &format!("1:{}", view.denom), sheet_no, total_sheets, pw, ph, mode, false);
    if opts.text_mode == PdfTextMode::VectorHangulOutline {
        draw_hangul_sheet_banner(s, &opts.project_name, ko_title, pw, ph);
    }
    let bar_pt = draw_scale_bar(s, view.clip[0] + 6.0, frame_b - 18.0, view.denom);
    let [vp_l, vp_b, vp_r, vp_t] = view.clip;
    let mut placer = plan_placer(vp_l, vp_b, vp_r, vp_t, ph, mode);
    let mut labels: Vec<Label> = Vec::new();
    // the level names stand left of the drawing, in their own strip
    let name_x = vp_l - 54.0;
    let map = |u: f64, z: f64| -> (f64, f64) { view.map(u, z) };
    let sc = view.k;
    for (li, lv) in proj.levels.iter().enumerate() {
        let y0 = map(0.0, f64::from(lv.elev)).1;
        if y0 < vp_b || y0 > vp_t {
            continue;
        }
        s.fill_rgb(0.12, 0.14, 0.18);
        let lbl = user_label(&lv.name, &format!("L{}", li + 1), mode);
        put_text(s, name_x, y0 + 2.0, 6.8, "F1", &lbl, mode);
        placer.reserve(LabelPlacer::text_box(name_x, y0 + 2.0, text_w(&lbl, 6.8, "F1", mode), 6.8));
        let fl = fl_text(lv.elev);
        s.text(name_x, y0 - 7.5, 6.0, "F2", &fl);
        placer.reserve(LabelPlacer::text_box(name_x, y0 - 7.5, text_w(&fl, 6.0, "F2", mode), 6.0));
    }
    view.begin_clip(s);
    let start = s.buf.len();

    // Level datum lines across the drawing, the slab only under the building
    let spans: Vec<Option<(f64, f64)>> = (0..proj.levels.len()).map(|li| slab_span(proj, li, axis)).collect();
    let any_span = spans.iter().flatten().copied().reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
    for (li, lv) in proj.levels.iter().enumerate() {
        let z = lv.elev as f64;
        let (x0, y0) = (vp_l, map(0.0, z).1);
        let x1 = vp_r;
        s.save();
        s.stroke_rgb(0.55, 0.58, 0.65);
        s.line_width(0.5);
        s.dash(5.0, 3.0);
        s.line(x0, y0, x1, y0);
        s.solid();
        s.restore();

        // Slab thickness bar
        s.fill_rgb(0.84, 0.86, 0.89);
        s.stroke_rgb(0.25, 0.28, 0.34);
        s.line_width(0.6);
        let slab_h = (200.0 * sc).max(2.5);
        let (sx0, sx1) = match spans[li].or(any_span) {
            Some((u0, u1)) => (map(u0, z).0.max(x0), map(u1, z).0.min(x1)),
            None => (x0, x1),
        };
        if sx1 > sx0 {
            s.rect_fill_stroke(sx0, y0 - slab_h, sx1 - sx0, slab_h);
        }
    }

    // 5B-2 V9: what the cut sees, from the solids cut by the section box: far faces first,
    // filled white so that nearer ones hide them, the cut faces grey
    let (faces, _) = section_faces(proj, axis, at);
    let by_id: std::collections::HashMap<u64, &Element> = proj.elements.iter().map(|e| (e.id, e)).collect();
    let uz = |p: &crate::view3d::V3| -> (f64, f64) {
        let u = if axis == SectionAxis::LongitudinalX { p.x } else { p.y };
        map(f64::from(u), f64::from(p.z))
    };
    let mut shown: std::collections::HashSet<u64> = std::collections::HashSet::new();
    for f in &faces {
        let pts: Vec<(f64, f64)> = f.pts.iter().map(&uz).collect();
        let (r, g, bl) = by_id.get(&f.id).map_or((0.55, 0.57, 0.6), |e| section_rgb(&e.kind));
        shown.insert(f.id);
        if f.cut {
            s.fill_rgb(0.62, 0.64, 0.67);
            s.poly_paint(&pts, "f");
            if let Some(lines) = &f.lines {
                s.stroke_rgb(0.15, 0.16, 0.19);
                s.line_width(0.7);
                for l in lines {
                    let (p, q) = (uz(&l[0]), uz(&l[1]));
                    s.line(p.0, p.1, q.0, q.1);
                }
            }
        } else if let Some(lines) = &f.lines {
            // a strip of an oblique face (5B-2 fix): its fill, then its part of the outline
            s.fill_rgb(1.0, 1.0, 1.0);
            s.poly_paint(&pts, "f");
            s.stroke_rgb(r, g, bl);
            s.line_width(0.45);
            for l in lines {
                let (p, q) = (uz(&l[0]), uz(&l[1]));
                s.line(p.0, p.1, q.0, q.1);
            }
        } else {
            s.fill_rgb(1.0, 1.0, 1.0);
            s.stroke_rgb(r, g, bl);
            s.line_width(0.45);
            s.poly_paint(&pts, "B");
        }
    }
    // the cut is told on the sheet: where it stands and how deep it looks
    let (name, across) = if axis == SectionAxis::LongitudinalX { ("A-A", "Y") } else { ("B-B", "X") };
    let cut_text = match mode {
        PdfTextMode::VectorHangulOutline => format!("단면 {name}: {across} = {at:.0} mm, 깊이 {SECTION_DEPTH:.0} mm"),
        PdfTextMode::Base14Ascii => format!("SECTION {name}: {across} = {at:.0} mm, DEPTH {SECTION_DEPTH:.0} mm"),
    };
    s.fill_rgb(0.12, 0.14, 0.18);
    put_text(s, vp_l + 4.0, vp_t - 9.0, 6.5, "F1", &cut_text, mode);
    placer.reserve(LabelPlacer::text_box(vp_l + 4.0, vp_t - 9.0, text_w(&cut_text, 6.5, "F1", mode), 6.5));

    // 5B-2 fix: labels only for the ducts and pipes that are cut or seen, the cut ones
    // first; those hidden behind nearer faces are counted in the note
    let seen = section_seen(&faces, axis, at, |id| by_id.get(&id).is_some_and(|e| matches!(e.kind, Kind::Duct { .. } | Kind::Pipe { .. })));
    placer.learn_lines(&s.buf[start..]);
    let mut order: Vec<&Element> =
        proj.elements.iter().filter(|e| shown.contains(&e.id) && matches!(e.kind, Kind::Duct { .. } | Kind::Pipe { .. })).collect();
    order.sort_by_key(|e| !seen.get(&e.id).is_some_and(|v| v.0));
    for e in order {
        let Some(&(_, bb)) = seen.get(&e.id) else {
            placer.hidden += 1;
            continue;
        };
        let lv_z = proj.levels.get(e.level).map(|l| l.elev as f64).unwrap_or(0.0);
        let (p0, p1) = (map(bb[0], bb[1]), map(bb[2], bb[3]));
        match &e.kind {
            Kind::Duct { sys, .. } => {
                let z0 = crate::solids::element_solids(proj, None, e).iter().map(|x| x.bbox().0[2] as f64).reduce(f64::min);
                let Some(z0) = z0 else { continue };
                // the bottom of the duct above its floor
                let text = format!("{} BOP+{:.0}", duct_code(*sys), z0 - lv_z);
                let tw = text_w(&text, 5.2, "F2", mode);
                labels.push(Label { cands: box_cands(p0, p1, tw, 5.2), text, font: "F2", size: 5.2, rgb: duct_rgb(*sys) });
            }
            Kind::Pipe { dia, z, sys, .. } => {
                // the centre above the floor, written as on the plans
                let text = format!("{} DN{:.0} FL+{:.0}", pipe_code(*sys), dia, z);
                let tw = text_w(&text, 5.0, "F2", mode);
                labels.push(Label { cands: box_cands(p0, p1, tw, 5.0), text, font: "F2", size: 5.0, rgb: pipe_rgb(*sys) });
            }
            _ => {}
        }
    }
    for l in &labels {
        placer.put(s, l, mode);
    }
    s.restore();
    placer.note(s, vp_l + 6.0 + bar_pt + 24.0, frame_b - 16.0, mode);
}

// ---------------------------------------------------------------------------
// Extended Sheet 2: Mechanical Room / Core Enlarged Detail Sheet
// ---------------------------------------------------------------------------

/// The tag table's text (Courier): the smallest text of the schedule sheets, never less
/// (5B-2 fix3: no shrinking to an unreadable size).
const TAG_SIZE: f64 = 6.5;
const TAG_ROW: f64 = 11.0;
/// Space a cell keeps round its text, points.
const TAG_PAD: f64 = 8.0;
/// Rows a block of the table keeps at least on a sheet (with its title and head), so a
/// sheet never carries one row alone.
const TAG_MIN_ROWS: usize = 3;

/// A room's tag keeps its name and number apart (`name` US `num`), so the table writes
/// them as the drawing does (5B-2 fix3).
const TAG_SEP: char = '\u{1f}';

/// A detail's tag as the sheet writes it: a room's name and number each as a label is
/// written (`1(KR) 101`), anything else as a user's label.
fn tag_text(t: &str, mode: PdfTextMode) -> String {
    match t.split_once(TAG_SEP) {
        Some((name, num)) => {
            let parts: Vec<String> = [user_label(name, "", mode), user_label(num, "", mode)].into_iter().filter(|p| !p.is_empty()).collect();
            if parts.is_empty() { "-".to_string() } else { parts.join(" ") }
        }
        None => user_label(t, "-", mode),
    }
}

/// Orders tags as people read them: runs of digits by their value (`FCU-1-2` before
/// `FCU-1-10`), the rest as text.
fn natural_key(s: &str) -> Vec<(bool, String, u128)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut digits = false;
    let push = |out: &mut Vec<(bool, String, u128)>, cur: &mut String, digits: bool| {
        if !cur.is_empty() {
            let n = if digits { cur.parse::<u128>().unwrap_or(u128::MAX) } else { 0 };
            out.push((digits, if digits { String::new() } else { cur.to_lowercase() }, n));
            cur.clear();
        }
    };
    for c in s.chars() {
        let d = c.is_ascii_digit();
        if d != digits {
            push(&mut out, &mut cur, digits);
            digits = d;
        }
        cur.push(c);
    }
    push(&mut out, &mut cur, digits);
    out
}

/// One piece of a tag table on a sheet: the columns of `group`, rows `from..from + n`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TagBlock {
    group: usize,
    from: usize,
    n: usize,
}

/// The tag table of a detail whose storeys differ only in their tags (5B-2 fix), laid out
/// (5B-2 fix3): the columns in `groups` that each fit the drawing's width with the storey
/// column repeated; `first` the strip beside the drawing holding `first_rows` rows (only
/// when the whole table is one group and fits it); the rest stacked block by block on
/// the sheets of `pages`. `cut` is the count of texts too long for the width, cut with
/// '...'.
struct TagTable {
    heads: Vec<String>,
    rows: Vec<Vec<String>>,
    widths: Vec<f64>,
    groups: Vec<Vec<usize>>,
    first: Option<[f64; 4]>,
    first_rows: usize,
    pages: Vec<Vec<TagBlock>>,
    cut: usize,
}

impl TagTable {
    fn more(&self) -> usize {
        self.pages.len()
    }
    fn width(&self, group: usize) -> f64 {
        self.widths[0] + self.groups[group].iter().map(|&c| self.widths[c]).sum::<f64>()
    }
}

/// `t` at `size` within `avail` points with its padding, measured as it is drawn (5B-2
/// fix4: Courier, or NanumGothic outlines for Hangul, not 0.6 em a character): as it is,
/// or cut in the middle ('start...end', so tags that differ only at their end stay
/// apart); and whether it was cut.
fn cut_cell(t: &str, size: f64, avail: f64, mode: PdfTextMode) -> (String, bool) {
    let w = |s: &str| text_w(s, size, "F2", mode) + TAG_PAD;
    if w(t) <= avail {
        return (t.to_string(), false);
    }
    let chars: Vec<char> = t.chars().collect();
    // `k` characters kept: the first half (the larger) and the last
    let cut = |k: usize| {
        let head = k.div_ceil(2);
        chars[..head].iter().chain(['.', '.', '.'].iter()).chain(chars[chars.len() - (k - head)..].iter()).collect::<String>()
    };
    // the most that fits (one more character only widens it), at least one
    let (mut lo, mut hi) = (1, chars.len().saturating_sub(1).max(1));
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if w(&cut(mid)) <= avail {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    (cut(lo), true)
}

fn tag_table(proj: &Project, d: &Detail, pw: f64, ph: f64, mode: PdfTextMode) -> Option<TagTable> {
    if d.tag_heads.is_empty() || d.tags.windows(2).all(|w| w[0] == w[1]) {
        return None;
    }
    // columns: kinds in their first order, within a kind by the first storey's tag as
    // people read it; storeys keep their pairing by place (the same column index)
    let kind = |h: &str| h.split(' ').next().unwrap_or("").to_string();
    let kinds: Vec<String> = d.tag_heads.iter().map(|h| kind(h)).fold(Vec::new(), |mut v, k| {
        if !v.contains(&k) {
            v.push(k);
        }
        v
    });
    let mut order: Vec<usize> = (0..d.tag_heads.len()).collect();
    order.sort_by(|&a, &b| {
        let ka = kinds.iter().position(|k| *k == kind(&d.tag_heads[a]));
        let kb = kinds.iter().position(|k| *k == kind(&d.tag_heads[b]));
        ka.cmp(&kb).then_with(|| natural_key(&d.tags[0][a]).cmp(&natural_key(&d.tags[0][b]))).then(a.cmp(&b))
    });
    let storey = if mode == PdfTextMode::VectorHangulOutline { "층" } else { "STOREY" };
    let mut heads = vec![storey.to_string()];
    for &i in &order {
        let k = kind(&d.tag_heads[i]);
        let n = order.iter().filter(|&&j| kind(&d.tag_heads[j]) == k).count();
        let seen = heads.iter().filter(|h| kind(h) == k).count();
        heads.push(if n > 1 { format!("{k} {}", seen + 1) } else { k });
    }
    let mut rows: Vec<Vec<String>> = d
        .levels
        .iter()
        .zip(&d.tags)
        .map(|(l, t)| {
            let mut r = vec![detail_levels(proj, &[*l], mode)];
            r.extend(order.iter().map(|&i| tag_text(&t[i], mode)));
            r
        })
        .collect();
    let da = drawing_area(pw, ph);
    let full = da[2] - da[0];
    let size = TAG_SIZE;
    let w_of = |t: &str| text_w(t, size, "F2", mode) + TAG_PAD;
    // the storey column (at most a third of the width), then the others within what is left
    let mut cut = 0;
    let mut fit = |t: &mut String, avail: f64| {
        let (c, was) = cut_cell(t, size, avail, mode);
        if was {
            cut += 1;
            *t = c;
        }
    };
    for r in rows.iter_mut().map(|r| &mut r[0]).chain(std::iter::once(&mut heads[0])) {
        fit(r, full / 3.0);
    }
    let ws = std::iter::once(&heads[0]).chain(rows.iter().map(|r| &r[0])).map(|t| w_of(t)).fold(0.0, f64::max);
    for c in 1..heads.len() {
        fit(&mut heads[c], full - ws);
        for r in rows.iter_mut() {
            fit(&mut r[c], full - ws);
        }
    }
    let widths: Vec<f64> = (0..heads.len()).map(|i| std::iter::once(&heads[i]).chain(rows.iter().map(|r| &r[i])).map(|t| w_of(t)).fold(0.0, f64::max)).collect();
    // columns in groups that fit the width with the storey column
    let mut groups: Vec<Vec<usize>> = vec![Vec::new()];
    let mut used = ws;
    for (c, w) in widths.iter().enumerate().skip(1) {
        if used + w > full && !groups.last().unwrap().is_empty() {
            groups.push(Vec::new());
            used = ws;
        }
        groups.last_mut().unwrap().push(c);
        used += w;
    }
    let total = ws + groups[0].iter().map(|&c| widths[c]).sum::<f64>();
    let c = d.view.clip;
    // the slots (rows of TAG_ROW) a region holds
    let slots = |r: &[f64; 4]| ((r[3] - r[1]) / TAG_ROW).floor() as usize;
    // the strip beside the drawing: the whole table in one group, under a title and head
    let hold = |r: &[f64; 4]| if groups.len() == 1 && r[2] - r[0] >= total { slots(r).saturating_sub(2) } else { 0 };
    let strips = [[c[2] + 12.0, da[1], da[2], da[3]], [da[0], da[1], c[0] - 12.0, da[3]]];
    let best = strips.iter().copied().max_by_key(|r| hold(r));
    // rows taken of `left` where `free` slots hold `free - 2`: all, or so many that at
    // least TAG_MIN_ROWS are left for the next (no sheet carries one row alone)
    let take = |left: usize, free: usize| {
        let n = left.min(free.saturating_sub(2));
        if n < left && left - n < TAG_MIN_ROWS { left.saturating_sub(TAG_MIN_ROWS) } else { n }
    };
    let (first, first_rows) = match best {
        Some(r) if take(rows.len(), hold(&r) + 2) >= rows.len().min(TAG_MIN_ROWS) => (Some(r), take(rows.len(), hold(&r) + 2)),
        _ => (None, 0),
    };
    // the rest, block by block, filling each sheet: a block is a title, a head and at
    // least TAG_MIN_ROWS rows (or all that are left), with a free slot after it
    let cap = slots(&da).max(3 + TAG_MIN_ROWS);
    let mut pages: Vec<Vec<TagBlock>> = Vec::new();
    let mut free = 0usize;
    for g in 0..groups.len() {
        let mut from = if g == 0 { first_rows } else { 0 };
        while from < rows.len() {
            let left = rows.len() - from;
            let mut n = take(left, free);
            if n == 0 || n < left.min(TAG_MIN_ROWS) {
                pages.push(Vec::new());
                free = cap;
                n = take(left, free);
            }
            pages.last_mut().unwrap().push(TagBlock { group: g, from, n });
            from += n;
            free = free.saturating_sub(2 + n + 1);
        }
    }
    Some(TagTable { heads, rows, widths, groups, first, first_rows, pages, cut })
}

/// Blocks of a tag table from the top of `region` down: each its title (with its part of
/// the columns when there are several), its head and its rows, the storey column first.
fn draw_tag_blocks(s: &mut PdfStream, t: &TagTable, region: [f64; 4], blocks: &[TagBlock], mode: PdfTextMode) {
    let x0 = region[0];
    let mut slot = 0usize;
    // the baseline of a slot: its box (from 2.5 pt under the baseline) inside the region
    let base = |k: usize| region[3] - TAG_ROW * (k + 1) as f64 + 2.5;
    let parts = t.groups.len();
    for b in blocks {
        let cols: Vec<usize> = std::iter::once(0).chain(t.groups[b.group].iter().copied()).collect();
        let total = t.width(b.group);
        let title = match (mode, parts) {
            (PdfTextMode::VectorHangulOutline, 1) => "층별 태그".to_string(),
            (PdfTextMode::VectorHangulOutline, _) => format!("층별 태그 (열 {}/{parts})", b.group + 1),
            (_, 1) => "TAGS BY STOREY".to_string(),
            _ => format!("TAGS BY STOREY (COLUMNS {}/{parts})", b.group + 1),
        };
        s.fill_rgb(0.12, 0.14, 0.18);
        put_text(s, x0, base(slot), 6.5, "F1", &title, mode);
        slot += 1;
        let rows = t.rows[b.from..b.from + b.n].iter();
        for (k, row) in std::iter::once(&t.heads).chain(rows).enumerate() {
            let y = base(slot);
            if k == 0 {
                s.fill_rgb(0.88, 0.90, 0.93);
                s.rect_fill(x0, y - 2.5, total, TAG_ROW);
            }
            s.stroke_rgb(0.70, 0.73, 0.78);
            s.line_width(0.4);
            s.rect_stroke(x0, y - 2.5, total, TAG_ROW);
            let mut x = x0;
            s.fill_rgb(0.12, 0.14, 0.18);
            for &c in &cols {
                put_text(s, x + TAG_PAD * 0.5, y, TAG_SIZE, "F2", &row[c], mode);
                x += t.widths[c];
            }
            slot += 1;
        }
        slot += 1;
    }
}

/// A sheet that carries on a detail's tag table (5B-2 fix).
#[allow(clippy::too_many_arguments)]
fn draw_mech_tags_sheet(
    s: &mut PdfStream,
    proj: &Project,
    cfg: &PdfPlotConfig,
    opts: &PdfPlotExtOptions,
    detail: &Detail,
    page: usize,
    pages: usize,
    title: &str,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
) {
    let mode = opts.text_mode;
    draw_sheet_frame(s, cfg, title, "NTS", sheet_no, total_sheets, pw, ph, mode, false);
    if mode == PdfTextMode::VectorHangulOutline {
        let what = detail.room.as_deref().map_or("장비".to_string(), |r| user_label(r, "실", mode));
        let label = format!("기계실 확대 상세도 - {what} {} 층별 태그{}", detail_levels(proj, &detail.levels, mode), of_pages(page, pages));
        draw_hangul_sheet_banner(s, &opts.project_name, &label, pw, ph);
    }
    if let Some(t) = tag_table(proj, detail, pw, ph, mode) {
        if let Some(blocks) = t.pages.get(page - 1) {
            draw_tag_blocks(s, &t, drawing_area(pw, ph), blocks, mode);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_mech_detail_sheet(
    s: &mut PdfStream,
    proj: &Project,
    cfg: &PdfPlotConfig,
    opts: &PdfPlotExtOptions,
    detail: &Detail,
    bwo: &BTreeMap<u64, usize>,
    title: &str,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
) {
    // 5B-2 V9: one room (or the units' outline + 1,000 mm) on its own storey, with its
    // walls, at a detail scale; storeys alike are this one sheet
    let mode = opts.text_mode;
    let view = &detail.view;
    let (_, frame_b, _, _) = draw_sheet_frame(s, cfg, title, &format!("1:{}", view.denom), sheet_no, total_sheets, pw, ph, mode, true);
    if mode == PdfTextMode::VectorHangulOutline {
        let what = detail.room.as_deref().map_or("장비".to_string(), |r| user_label(r, "실", mode));
        draw_hangul_sheet_banner(s, &opts.project_name, &format!("기계실 확대 상세도 - {what} {}", detail_levels(proj, &detail.levels, mode)), pw, ph);
    }
    // the bar and the notes at the left of the drawing area (the clip is only the room's)
    let da = drawing_area(pw, ph);
    let bar_pt = draw_scale_bar(s, da[0] + 6.0, frame_b - 18.0, view.denom);
    let [vp_l, vp_b, vp_r, vp_t] = view.clip;
    let mut placer = plan_placer(vp_l, vp_b, vp_r, vp_t, ph, mode);
    let level = detail.levels[0];
    let a = detail.area;
    view.begin_clip(s);
    let start = s.buf.len();
    // the area, dashed
    let b0 = view.map(a[0], a[1]);
    let b1 = view.map(a[2], a[3]);
    s.save();
    s.stroke_rgb(0.45, 0.48, 0.55);
    s.line_width(0.5);
    s.dash(4.0, 2.5);
    s.rect_stroke(b0.0, b0.1, b1.0 - b0.0, b1.1 - b0.1);
    s.solid();
    s.restore();
    // 5B-2 V9 fix: what the plan shows there, with its labels (sizes, heights, heads,
    // diffusers), and the units' sizes; on a sheet of several storeys the BWO marks
    // without their numbers, which differ by storey (each plan has them)
    let grouped: BTreeMap<u64, usize>;
    let bwo = if detail.levels.len() > 1 {
        grouped = bwo.keys().map(|k| (*k, 0)).collect();
        &grouped
    } else {
        bwo
    };
    draw_plan_body(s, proj, bwo, view, level, &mut placer, mode, Some(detail.shown), start);
    // the zone's size over its top left corner (in the 1,000 mm round it), else under it
    // or inside: clear of the walls, like every label
    let zone = format!("ZONE {:.0} x {:.0} mm", a[2] - a[0], a[3] - a[1]);
    let (y_top, y_bot) = (b0.1.max(b1.1), b0.1.min(b1.1));
    let x0 = b0.0.min(b1.0);
    let cands = vec![(x0, y_top + 3.0), (x0, y_bot - 3.0 - 0.78 * 6.2), (x0 + 3.0, y_top - 3.0 - 0.78 * 6.2), (x0 + 3.0, y_bot + 3.0)];
    placer.put(s, &Label { cands, text: zone, font: "F2", size: 6.2, rgb: (0.20, 0.24, 0.30) }, mode);
    s.restore();
    // a BWO number with no place on a detail is on its plan (or the plan's list)
    placer.skipped += placer.lost.len();
    placer.lost.clear();
    placer.note(s, da[0] + 6.0 + bar_pt + 24.0, frame_b - 16.0, mode);
    let levels = &detail.levels;
    let marks = levels.len() > 1
        && proj.elements.iter().any(|e| levels.contains(&e.level) && bwo.contains_key(&e.id) && reaches_area(proj, e, detail.shown));
    if marks {
        let t = match mode {
            PdfTextMode::VectorHangulOutline => "BWO 번호는 층마다 달라 각 층 평면도에 적었습니다",
            PdfTextMode::Base14Ascii => "BWO NUMBERS DIFFER BY STOREY: SEE EACH PLAN",
        };
        s.fill_rgb(0.35, 0.20, 0.10);
        put_text(s, da[0] + 6.0 + bar_pt + 24.0, frame_b - 32.0, 6.0, "F1", t, mode);
    }
    // 5B-2 fix: storeys alike but for their tags: a table of them, one row a storey
    if let Some(t) = tag_table(proj, detail, pw, ph, mode) {
        if let Some(region) = t.first {
            draw_tag_blocks(s, &t, region, &[TagBlock { group: 0, from: 0, n: t.first_rows }], mode);
        }
    }
}

// ---------------------------------------------------------------------------
// Extended Sheet 3: Spool Isometric Fabrication Sheet
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn draw_spool_iso_sheet(
    s: &mut PdfStream,
    cfg: &PdfPlotConfig,
    opts: &PdfPlotExtOptions,
    views: &[crate::fabspool::SpoolIsoView],
    spool_sheet_idx: usize,
    (drawn, total): (usize, usize),
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
) {
    let title = format!("SPOOL ISOMETRIC FABRICATION #{spool_sheet_idx:02}");
    let mode = opts.text_mode;
    let (vp_l, vp_b, vp_r, vp_t) =
        draw_sheet_frame(s, cfg, &title, "NTS", sheet_no, total_sheets, pw, ph, mode, false);
    if drawn < total {
        // the sheets were limited by `max_spool_sheets`
        s.fill_rgb(0.35, 0.20, 0.10);
        let t = match mode {
            PdfTextMode::VectorHangulOutline => format!("스풀 {total}개 중 {drawn}개 (크기와 계통이 다른 스풀 먼저, 200 mm 이하 입상 토막 제외)"),
            PdfTextMode::Base14Ascii => format!("{drawn} OF {total} SPOOLS (ONE OF EACH SYSTEM AND SIZE FIRST, RISER STUBS OF 200 MM OR LESS LEFT OUT)"),
        };
        put_text(s, vp_l + 6.0, vp_b - 18.0, 6.5, "F1", &t, mode);
    }
    if opts.text_mode == PdfTextMode::VectorHangulOutline {
        draw_hangul_sheet_banner(
            s,
            &opts.project_name,
            &format!("스풀 아이소 제작도 #{spool_sheet_idx:02}"),
            pw,
            ph,
        );
    }

    let bom_h = 92.0;
    let draw_b = vp_b + bom_h + 10.0;
    let draw_h = (vp_t - draw_b).max(120.0);
    let draw_w = (vp_r - vp_l).max(200.0);

    let cols = 2usize;
    let rows = 2usize;
    let cell_w = draw_w / cols as f64;
    let cell_h = draw_h / rows as f64;

    for (idx, view) in views.iter().take(4).enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let cx0 = vp_l + col as f64 * cell_w + 6.0;
        let cy0 = vp_t - (row + 1) as f64 * cell_h + 6.0;
        let cw = cell_w - 12.0;
        let ch = cell_h - 12.0;

        s.stroke_rgb(0.65, 0.70, 0.78);
        s.line_width(0.6);
        s.rect_stroke(cx0, cy0, cw, ch);

        s.fill_rgb(0.10, 0.14, 0.22);
        s.text(
            cx0 + 6.0,
            cy0 + ch - 12.0,
            7.2,
            "F1",
            &format!("{}  [{}]", view.spool_id, view.joint_type),
        );
        s.text(
            cx0 + 6.0,
            cy0 + ch - 22.0,
            6.0,
            "F2",
            &format!("L={:.0}mm  SEGS={}", view.total_length_mm, view.segments.len()),
        );

        // Compute 2D isometric bounds for this spool
        let mut pts2: Vec<([f32; 2], [f32; 2])> = Vec::with_capacity(view.segments.len());
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for seg in &view.segments {
            let p0 = crate::fabspool::project_iso_point(seg.start_mm);
            let p1 = crate::fabspool::project_iso_point(seg.end_mm);
            min_x = min_x.min(p0[0]).min(p1[0]);
            max_x = max_x.max(p0[0]).max(p1[0]);
            min_y = min_y.min(p0[1]).min(p1[1]);
            max_y = max_y.max(p0[1]).max(p1[1]);
            pts2.push((p0, p1));
        }
        let span_x = (max_x - min_x).max(100.0) as f64;
        let span_y = (max_y - min_y).max(100.0) as f64;
        let sc = ((cw - 48.0) / span_x).min((ch - 52.0) / span_y).max(0.001);
        let mid_x = (min_x + max_x) as f64 * 0.5;
        let mid_y = (min_y + max_y) as f64 * 0.5;
        let vcx = cx0 + cw * 0.5;
        let vcy = cy0 + (ch - 22.0) * 0.5;

        for (si, (p0, p1)) in pts2.iter().enumerate() {
            let x0 = vcx + (p0[0] as f64 - mid_x) * sc;
            let y0 = vcy + (p0[1] as f64 - mid_y) * sc;
            let x1 = vcx + (p1[0] as f64 - mid_x) * sc;
            let y1 = vcy + (p1[1] as f64 - mid_y) * sc;
            s.stroke_rgb(0.12, 0.34, 0.72);
            s.line_width(2.0);
            s.line(x0, y0, x1, y1);
            s.circle_stroke(x0, y0, 2.2);
            s.circle_stroke(x1, y1, 2.2);
            if let Some(seg) = view.segments.get(si) {
                s.fill_rgb(0.12, 0.22, 0.45);
                s.text(
                    (x0 + x1) * 0.5,
                    (y0 + y1) * 0.5 + 4.0,
                    5.2,
                    "F2",
                    &format!("{} {} {:.0}mm", seg.tag, seg.size_label, seg.length_mm),
                );
            }
        }
    }

    // Bottom Cut & Fitting BOM table
    let bx = vp_l + 6.0;
    let bw = draw_w - 12.0;
    let row_h = 14.0;
    let mut y = vp_b + bom_h;
    s.fill_rgb(0.16, 0.22, 0.30);
    s.rect_fill(bx, y - row_h, bw, row_h);
    s.fill_rgb(1.0, 1.0, 1.0);
    s.text(bx + 6.0, y - 10.0, 6.8, "F1", "SPOOL ID");
    s.text(bx + bw * 0.18, y - 10.0, 6.8, "F1", "TOTAL LEN (mm)");
    s.text(bx + bw * 0.36, y - 10.0, 6.8, "F1", "SEGS");
    s.text(bx + bw * 0.46, y - 10.0, 6.8, "F1", "JOINT");
    s.text(bx + bw * 0.62, y - 10.0, 6.8, "F1", "FITTINGS");
    y -= row_h;

    for view in views.iter().take(4) {
        s.stroke_rgb(0.75, 0.78, 0.84);
        s.line_width(0.4);
        s.rect_stroke(bx, y - row_h, bw, row_h);
        s.fill_rgb(0.12, 0.14, 0.18);
        s.text(bx + 6.0, y - 10.0, 6.2, "F2", &view.spool_id);
        s.text(bx + bw * 0.18, y - 10.0, 6.2, "F2", &format!("{:.0}", view.total_length_mm));
        s.text(bx + bw * 0.36, y - 10.0, 6.2, "F2", &view.segments.len().to_string());
        s.text(bx + bw * 0.46, y - 10.0, 6.2, "F2", &view.joint_type);
        let fit_cnt = format!("{} EA", view.fittings_summary.len());
        s.text(bx + bw * 0.62, y - 10.0, 6.2, "F2", &fit_cnt);
        y -= row_h;
    }
}

// ---------------------------------------------------------------------------
// Extended Sheet 4: Electrical Single-Line Diagram (SLD) Sheet
// ---------------------------------------------------------------------------

/// Marks a panel the model does not have (see the SLD footnote).
const SLD_VIRTUAL_MARK: &str = " [V]";

/// Branch rows in one column (rule E11 `max_rows`): 16 x 24 pt below the panel box.
const SLD_ROWS: usize = 16;
const SLD_ROW_PITCH: f64 = 24.0;
/// Added to the longest text of a column (4C W5, plan 1.3-3): 9 pt on each side.
const SLD_COL_MARGIN: f64 = 18.0;
/// (indent from the column's text edge, font size) of each text of a column. All
/// column text is Courier (F2): 0.6 em per character, exact.
const SLD_FEEDER_TXT: (f64, f64) = (6.0, 6.2);
const SLD_LABEL_TXT: (f64, f64) = (4.0, 7.0);
const SLD_BOX2_TXT: (f64, f64) = (4.0, 6.2);
const SLD_ROW1_TXT: (f64, f64) = (21.0, 5.4);
const SLD_ROW2_TXT: (f64, f64) = (21.0, 5.0);
const SLD_TABLE_ROW: f64 = 14.0;

/// One SLD column: `panel`'s branches `first_branch..first_branch + SLD_ROWS`. A column
/// after the panel's first is a continuation and its name ends in `(계속)`.
#[derive(Debug, Clone, PartialEq)]
struct SldCol {
    panel: usize,
    first_branch: usize,
}

/// One SLD sheet: its columns, all `col_w` wide (4C W5: the longest text of the
/// sheet + 18 pt), and its place among the SLD sheets (0 = the first, the only one
/// with the incomer).
#[derive(Debug, Clone, PartialEq)]
struct SldPage {
    index: usize,
    cols: Vec<SldCol>,
    col_w: f64,
}

/// Width of `s` at `size` as drawn: Courier 0.6 em per character of its ASCII form; in
/// the Hangul text mode a text that is not all ASCII is drawn in NanumGothic outlines
/// (every character, ASCII too) and measured with the font's own advance widths
/// (4C W6b: an upper-case W is 1.03 em there, not 0.6).
fn sld_text_w(s: &str, size: f64, mode: PdfTextMode) -> f64 {
    if mode == PdfTextMode::VectorHangulOutline && !s.is_ascii() {
        hangul_text_w(s, size)
    } else {
        pdf_ascii(s).chars().count() as f64 * 0.6 * size
    }
}

/// The parsed NanumGothic (once).
fn nanum() -> Option<&'static TtfFont<'static>> {
    static FONT: std::sync::OnceLock<Option<TtfFont<'static>>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| TtfFont::parse(NANUM_GOTHIC_TTF)).as_ref()
}

/// 4C W6b: the pen advance of [`draw_hangul_text`] for `text` at `size`: the glyph
/// advance widths, 0.35 em per space, 0.75 em per missing glyph.
fn hangul_text_w(text: &str, size: f64) -> f64 {
    let Some(font) = nanum() else { return pdf_ascii(text).chars().count() as f64 * 0.6 * size };
    let scale = size / font.units_per_em as f64;
    text.chars()
        .map(|ch| match ch {
            ' ' => size * 0.35,
            _ => font.glyph_id(ch).map_or(size * 0.75, |gid| font.advance_width(gid) as f64 * scale),
        })
        .sum()
}

/// 4C W6b: `*` after a value one of whose inputs is assumed; nothing after a value from
/// tags, the run record or a traced length.
fn star(assumed: bool) -> &'static str {
    if assumed { "*" } else { "" }
}

/// The branch load is assumed (not all from `KW` / `W` tags).
fn branch_load_assumed(b: &crate::kecpanel::KecBranchRow) -> bool {
    b.load_basis != crate::kecpanel::LOAD_FROM_TAG
}

/// The branch demand is assumed: its load, or its demand factor (not in the run record).
fn branch_demand_assumed(b: &crate::kecpanel::KecBranchRow) -> bool {
    branch_load_assumed(b) || !b.demand_factor_given
}

fn panel_connected_assumed(p: &crate::kecpanel::KecPanelSchedule) -> bool {
    p.branches.iter().any(branch_load_assumed)
}

fn panel_demand_assumed(p: &crate::kecpanel::KecPanelSchedule) -> bool {
    p.branches.iter().any(branch_demand_assumed)
}

/// The feeder length is assumed or estimated (only `MDB_TRACED` is measured).
fn feeder_length_assumed(p: &crate::kecpanel::KecPanelSchedule) -> bool {
    p.feeder_length_basis != crate::kecpanel::FEEDER_MDB_TRACED
}

/// 4C W6b: the level name of a panel as drawn (as it is in the Hangul mode).
fn sld_level_name(p: &crate::kecpanel::KecPanelSchedule, mode: PdfTextMode) -> String {
    match mode {
        PdfTextMode::VectorHangulOutline if !p.level_name.trim().is_empty() => p.level_name.trim().to_string(),
        _ => safe_label(&p.level_name, "FL"),
    }
}

/// 4C W6b: the name of panel `pi` on the SLD (box, continuation and table). The model
/// name as it is in the Hangul mode (drawn in outlines like the circuit names), its ASCII
/// form in the ASCII mode. A model panel without a name reads `이름 없음` / `NO NAME`
/// (never the virtual form `LP-1F`). A name that is empty without its Hangul, one
/// without a name, or one equal to another panel's on the same level gets ` #<id>` (the
/// panel's place in the report, `#V<n>`, for a virtual one).
fn sld_panel_name(report: &crate::kecpanel::KecProjectReport, pi: usize, mode: PdfTextMode) -> String {
    let own = |p: &crate::kecpanel::KecPanelSchedule| -> (String, bool) {
        if p.unnamed {
            let n = match mode {
                PdfTextMode::VectorHangulOutline => "이름 없음",
                PdfTextMode::Base14Ascii => "NO NAME",
            };
            return (n.to_string(), true);
        }
        let raw = p.panel_tag.trim();
        match mode {
            PdfTextMode::VectorHangulOutline if !raw.is_empty() => (raw.to_string(), false),
            _ => {
                // a virtual panel's made-up tag (from the level name) is not a name
                let mark = if p.virtual_panel { "" } else { dropped_mark(raw) };
                match safe_label(raw, "") {
                    a if a.is_empty() => (format!("PANEL{mark}"), true),
                    a => (format!("{a}{mark}"), false),
                }
            }
        }
    };
    let p = &report.panels[pi];
    let (name, number) = own(p);
    let level = sld_level_name(p, mode);
    let clash = report.panels.iter().enumerate().any(|(j, q)| j != pi && q.level == p.level && own(q).0 == name && sld_level_name(q, mode) == level);
    if number || clash {
        let id = p.panel_id.map_or_else(|| format!("V{}", pi + 1), |id| id.to_string());
        format!("{name} #{id}")
    } else {
        name
    }
}

/// Breaker text: `20AT/50AF`, or `OUT_OF_RANGE` when no table row carries the current.
fn sld_breaker_text(sel: &crate::kecpanel::BreakerSelection) -> String {
    if sel.out_of_range {
        crate::kecpanel::OUT_OF_RANGE.to_string()
    } else {
        format!("{}AT/{}AF", sel.at_text(), sel.af_text())
    }
}

/// The text of one column, used both to measure and to draw it.
struct SldColText {
    /// Feeder from the bus (first column of a panel only).
    feeder: Option<String>,
    label: String,
    box2: String,
    /// Per branch: breaker line, load line, circuit name.
    rows: Vec<[String; 3]>,
}

fn sld_col_text(report: &crate::kecpanel::KecProjectReport, col: &SldCol, mode: PdfTextMode) -> SldColText {
    let panel = &report.panels[col.panel];
    let mb = &panel.main_breaker;
    let cont = col.first_branch > 0;
    let base = format!(
        "{} ({}){}",
        sld_panel_name(report, col.panel, mode),
        sld_level_name(panel, mode),
        if panel.virtual_panel { SLD_VIRTUAL_MARK } else { "" }
    );
    let label = match (cont, mode) {
        (false, _) => base,
        (true, PdfTextMode::VectorHangulOutline) => format!("{base} (계속)"),
        (true, PdfTextMode::Base14Ascii) => format!("{base} (CONT.)"),
    };
    let end = (col.first_branch + SLD_ROWS).min(panel.branches.len());
    let box2 = if cont {
        format!("C{}-C{} OF {}", col.first_branch + 1, end, panel.branches.len())
    } else {
        format!("{} {} {:.2}kW{}", mb.breaker_kind, sld_breaker_text(mb), panel.total_demand_kw, star(panel_demand_assumed(panel)))
    };
    let feeder = (!cont).then(|| {
        let cable = mb.cable_text();
        let cable = if cable.is_empty() { "-".to_string() } else { format!("{cable}mm2") };
        format!("CV {cable} L={:.0}m{} {:.2}%", panel.feeder_length_m, star(feeder_length_assumed(panel)), panel.feeder_drop_pct)
    });
    let rows = panel.branches[col.first_branch.min(end)..end]
        .iter()
        .map(|br| {
            let sel = &br.selection;
            let elcb = sel.elcb_sensitivity_ma.map(|ma| format!(" {ma}mA")).unwrap_or_default();
            let phase = if sel.phase.is_empty() { "-" } else { sel.phase.as_str() };
            let status = if sel.kec_ok { "OK*" } else { "NG*" };
            let cable = sel.cable_text();
            let cable = if cable.is_empty() { "-".to_string() } else { cable };
            let name = match mode {
                PdfTextMode::VectorHangulOutline if !br.circuit_name.is_ascii() => br.circuit_name.trim().to_string(),
                _ => safe_label(&br.circuit_name, "CIRCUIT"),
            };
            [
                format!("C{} {phase} {}{elcb} {}", br.circuit_no, sel.breaker_kind, sld_breaker_text(sel)),
                format!("{:.2}kW{} CV{cable} {:.2}% {status}", br.connected_w / 1000.0, star(branch_load_assumed(br)), sel.voltage_drop_pct),
                name,
            ]
        })
        .collect();
    SldColText { feeder, label, box2, rows }
}

/// Column width: the right end of its longest text from the text edge + 18 pt, at most
/// the bus (a longer text is drawn smaller to fit).
fn sld_col_width(report: &crate::kecpanel::KecProjectReport, col: &SldCol, mode: PdfTextMode, bus_w: f64) -> f64 {
    let t = sld_col_text(report, col, mode);
    let w = |(indent, size): (f64, f64), s: &str| indent + sld_text_w(s, size, mode);
    let mut m = w(SLD_LABEL_TXT, &t.label).max(w(SLD_BOX2_TXT, &t.box2));
    if let Some(f) = &t.feeder {
        m = m.max(w(SLD_FEEDER_TXT, f));
    }
    for r in &t.rows {
        m = m.max(w(SLD_ROW1_TXT, &r[0])).max(w(SLD_ROW2_TXT, &r[1])).max(w(SLD_ROW2_TXT, &r[2]));
    }
    (m + SLD_COL_MARGIN).min(bus_w)
}

/// Columns a sheet holds: `floor(bus width / column width)`, at least one.
fn sld_cols_per_sheet(bus_w: f64, col_w: f64) -> usize {
    ((bus_w / col_w).floor() as usize).max(1)
}

/// Bus length on a sheet `pw` wide (the viewport less 24 pt at each end).
fn sld_bus_w(pw: f64) -> f64 {
    let edge = 10.0 * MM_TO_PT + 3.0 * MM_TO_PT + 8.0 + 24.0;
    pw - 2.0 * edge
}

/// SLD sheets (rule E11, plan 1.3-3): every panel in its columns of 16 branches, the
/// columns in order, a sheet taking columns while `floor(bus / widest column so far)`
/// still has room. Computed before drawing so the sheet total is known.
fn sld_pages(report: &crate::kecpanel::KecProjectReport, bus_w: f64, mode: PdfTextMode) -> Vec<SldPage> {
    let mut pages = Vec::new();
    let (mut cols, mut col_w) = (Vec::new(), 0.0_f64);
    for (pi, p) in report.panels.iter().enumerate() {
        for first_branch in (0..p.branches.len().max(1)).step_by(SLD_ROWS) {
            let col = SldCol { panel: pi, first_branch };
            let w = sld_col_width(report, &col, mode, bus_w);
            let wider = col_w.max(w);
            if !cols.is_empty() && sld_cols_per_sheet(bus_w, wider) < cols.len() + 1 {
                pages.push(SldPage { index: pages.len(), cols: std::mem::take(&mut cols), col_w });
                col_w = w;
            } else {
                col_w = wider;
            }
            cols.push(col);
        }
    }
    if !cols.is_empty() || pages.is_empty() {
        pages.push(SldPage { index: pages.len(), cols, col_w: if col_w > 0.0 { col_w } else { bus_w } });
    }
    pages
}

/// The three incomer lines of the SLD top box (4C W4): breaker (or `OUT_OF_RANGE`),
/// current and cable with the length (or `INCOMER_LENGTH_NOT_GIVEN`), and the fault level
/// (or `SC_NOT_CALCULATED`).
pub fn sld_incomer_lines(report: &crate::kecpanel::KecProjectReport) -> [String; 3] {
    use crate::kecpanel::{INCOMER_LENGTH_NOT_GIVEN, SC_NOT_CALCULATED};
    let Some(inc) = &report.incomer else {
        return ["MAIN -".to_string(), String::new(), String::new()];
    };
    let first = match (inc.at_a, inc.af_a) {
        (Some(at), Some(af)) => format!("MAIN MCCB {at}AT/{af}AF Icu {}kA*", inc.icu_ka.unwrap_or(0)),
        _ => format!("MAIN {}", crate::kecpanel::OUT_OF_RANGE),
    };
    let cable = if inc.cable_mm2.is_some() { format!(" CV {}mm2", inc.cable_text()) } else { String::new() };
    let len = match (inc.length_m, inc.drop_pct) {
        (Some(l), Some(d)) => format!(" {l:.1}m {d:.2}%"),
        (Some(l), None) => format!(" {l:.1}m"),
        _ => format!(" {INCOMER_LENGTH_NOT_GIVEN}"),
    };
    let second = format!("Ib {:.1}A{cable}{len}", inc.ib_a);
    let third = match inc.isc_ka {
        Some(k) => format!("Isc {k:.2}kA* {}", inc.sc_check),
        None => format!("Isc {SC_NOT_CALCULATED}"),
    };
    // ASCII codes of the items to confirm (the sheet text is not always Hangul-capable)
    let third = match (&inc.confirm, report.supply_mode) {
        (None, _) => third,
        (Some(_), crate::kecpanel::KecSupplyMode::LowVoltage) => format!("{third} / CONFIRM_SUPPLY_MODE"),
        (Some(_), _) => format!("{third} / CONFIRM_TR_SECONDARY_MAIN"),
    };
    [first, second, third]
}

/// The size `text` is drawn at to be at most `avail` wide: `size`, or smaller.
fn sld_fit_size(size: f64, avail: f64, text: &str, mode: PdfTextMode) -> f64 {
    let w = sld_text_w(text, size, mode);
    // the PDF writes sizes with one decimal: a shrunk size is rounded down so that the
    // written text still fits (0.74 pt would be written as 0.7, never as 0.8)
    if w > avail && w > 0.0 { (size * avail / w * 10.0).floor() / 10.0 } else { size }
}

/// Draws `text` at `size` or smaller so it is at most `avail` wide; Hangul outlines in
/// the Hangul mode, Courier otherwise.
fn sld_fit_text(s: &mut PdfStream, x: f64, y: f64, size: f64, avail: f64, text: &str, mode: PdfTextMode) {
    let size = sld_fit_size(size, avail, text, mode);
    if mode == PdfTextMode::VectorHangulOutline && !text.is_ascii() {
        draw_hangul_text(s, x, y, size, text, mode);
    } else {
        s.text(x, y, size, "F2", text);
    }
}

/// The SLD table of `listed` panels with `room` rows (header not counted) per block:
/// (blocks side by side, up to 3; panels shown; panels not shown, said in the last row
/// as `외 N면은 panel-schedule.csv 참조`; rows per block).
fn sld_table_layout(listed: usize, room: usize) -> (usize, usize, usize, usize) {
    let room = room.max(1);
    let blocks = listed.div_ceil(room).clamp(1, 3);
    let cap = room * blocks;
    let (shown, more) = if listed <= cap { (listed, 0) } else { (cap - 1, listed - (cap - 1)) };
    let items = shown + usize::from(more > 0);
    (blocks, shown, more, items.div_ceil(blocks).max(1))
}

/// 4C W6b: the footnotes of one SLD sheet, for the marks it shows only: what `*` stands
/// for on its kW and feeder lengths (and that the unmarked ones are from tags, the run
/// record or the trays), `OK*` / `NG*`, the incomer's `Icu kA*` and Isc line (first
/// sheet), `[V]` and `(계속)`.
fn sld_notes(report: &crate::kecpanel::KecProjectReport, page: &SldPage, mode: PdfTextMode) -> Vec<String> {
    let first: Vec<&crate::kecpanel::KecPanelSchedule> = page.cols.iter().filter(|c| c.first_branch == 0).map(|c| &report.panels[c.panel]).collect();
    let shown: Vec<&crate::kecpanel::KecBranchRow> = page
        .cols
        .iter()
        .flat_map(|c| {
            let b = &report.panels[c.panel].branches;
            &b[c.first_branch.min(b.len())..(c.first_branch + SLD_ROWS).min(b.len())]
        })
        .collect();
    // every kW on the sheet: branch loads, panel demand (box), connected and demand (table),
    // and the building totals on the first sheet
    let mut kw: Vec<bool> = shown.iter().map(|b| branch_load_assumed(b)).collect();
    for p in &first {
        kw.extend([panel_demand_assumed(p), panel_connected_assumed(p), panel_demand_assumed(p)]);
    }
    if page.index == 0 {
        kw.extend([report.panels.iter().any(panel_connected_assumed), report.panels.iter().any(panel_demand_assumed)]);
    }
    let feeders: Vec<bool> = first.iter().map(|p| feeder_length_assumed(p)).collect();
    let mut marks: Vec<&str> = Vec::new();
    if kw.iter().any(|a| *a) {
        marks.push("kW* = a load or demand factor assumed (40 W per light, the fixed outlet circuit, a fixed kW per equipment type, default demand factors)");
    }
    if kw.iter().any(|a| !*a) {
        marks.push("kW without * = from KW / W tags and run-record demand factors");
    }
    if feeders.iter().any(|a| *a) {
        marks.push("L=..m* = feeder length assumed (10 m plus the level) or |dx|+|dy| from the MDB");
    }
    if feeders.iter().any(|a| !*a) {
        marks.push("L=..m without * = feeder traced on the trays from the MDB");
    }
    let mut notes = Vec::new();
    if !marks.is_empty() {
        notes.push(format!("* ASSUMED, NOT FROM THE MODEL: {}.", marks.join("; ")));
    }
    let mut second: Vec<String> = Vec::new();
    if !shown.is_empty() {
        second.push("OK* / NG* = KEC check on assumed cable conditions (XLPE, method E, ambient, grouping) and the PF and voltage by type where not tagged.".to_string());
    }
    if first.iter().any(|p| p.virtual_panel) {
        second.push("[V] = VIRTUAL, no panel on that level in the model.".to_string());
    }
    // 5B-2 (w6b review later-4): what OUT_OF_RANGE on this sheet means
    let incomer_out = page.index == 0 && report.incomer.as_ref().is_some_and(|i| i.out_of_range());
    let out_of_range = incomer_out || first.iter().any(|p| p.main_breaker.out_of_range) || shown.iter().any(|b| b.selection.out_of_range);
    if out_of_range {
        second.push(format!("{} = the current is above 800AT, the largest breaker of the table: no breaker or cable is chosen; choose them and the supply arrangement by hand.", crate::kecpanel::OUT_OF_RANGE));
    }
    if !second.is_empty() {
        notes.push(second.join(" "));
    }
    if page.index == 0 && report.incomer.is_some() {
        let mut inc: Vec<String> = Vec::new();
        if report.incomer.as_ref().is_some_and(|i| i.at_a.is_some() && i.af_a.is_some()) {
            inc.push("Icu kA* = breaking capacity assumed by breaker frame size.".to_string());
        }
        inc.push(match report.incomer.as_ref().and_then(|i| i.isc_ka) {
            Some(_) => "Isc kA* = fault current calculated, not a breaking capacity: run-record transformer kVA and %Z, the transformer as a reactance, cables at 20 C, no voltage factor c.".to_string(),
            None => format!("Isc {} = no transformer kVA and %Z in the run record.", crate::kecpanel::SC_NOT_CALCULATED),
        });
        notes.push(inc.join(" "));
    }
    if page.cols.iter().any(|c| c.first_branch > 0) {
        notes.push(
            match mode {
                PdfTextMode::VectorHangulOutline => "(계속) = 앞 칸 분전반의 이어지는 회로. 분전반 합계는 첫 칸과 아래 표에만 적습니다.",
                PdfTextMode::Base14Ascii => "(CONT.) = more circuits of the panel in the column before; panel totals only in its first column and the table.",
            }
            .to_string(),
        );
    }
    notes
}

#[allow(clippy::too_many_arguments)]
fn draw_sld_sheet(
    s: &mut PdfStream,
    cfg: &PdfPlotConfig,
    opts: &PdfPlotExtOptions,
    report: &crate::kecpanel::KecProjectReport,
    page: &SldPage,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
) {
    let mode = opts.text_mode;
    let (vp_l, vp_b, vp_r, vp_t) =
        draw_sheet_frame(s, cfg, "ELECTRICAL SINGLE-LINE DIAGRAM (SLD)", "NTS", sheet_no, total_sheets, pw, ph, opts.text_mode, false);
    if mode == PdfTextMode::VectorHangulOutline {
        draw_hangul_sheet_banner(s, &opts.project_name, "전기 단선결선도 (SLD)", pw, ph);
    }

    let vp_w = (vp_r - vp_l).max(200.0);
    let mid_x = (vp_l + vp_r) * 0.5;
    let bus_y = vp_t - 68.0;
    let supply = report.supply_mode.key().to_uppercase();

    if page.index == 0 {
        // Top incoming / main breaker: the report's incomer (4C W4 rule E7), never a
        // value made up here; first SLD sheet only (rule E11)
        let lines = sld_incomer_lines(report);
        let total = format!(
            "TOTAL {:.2}kW{} (DEM {:.2}kW{})",
            report.total_connected_kw,
            star(report.panels.iter().any(panel_connected_assumed)),
            report.total_demand_kw,
            star(report.panels.iter().any(panel_demand_assumed))
        );
        let last = format!("SUPPLY {supply} {}", lines[2]);
        let texts = [(&lines[0], 7.0), (&total, 6.0), (&lines[1], 5.4), (&last, 5.4)];
        let inner = texts.iter().map(|(t, z)| sld_text_w(t, *z, mode)).fold(160.0_f64, f64::max);
        let box_w = (inner + 12.0).min(vp_w - 60.0);
        s.stroke_rgb(0.10, 0.14, 0.22);
        s.line_width(1.4);
        s.line(mid_x, vp_t - 10.0, mid_x, bus_y);
        s.fill_rgb(0.95, 0.96, 0.99);
        s.rect_fill_stroke(mid_x - box_w * 0.5, vp_t - 60.0, box_w, 44.0);
        s.fill_rgb(0.08, 0.12, 0.20);
        for (k, (t, z)) in texts.iter().enumerate() {
            sld_fit_text(s, mid_x - box_w * 0.5 + 6.0, vp_t - 26.0 - 9.0 * k as f64, *z, box_w - 12.0, t, mode);
        }
    } else {
        // Rule E11: the bus goes on from the sheet before
        let text = match mode {
            PdfTextMode::VectorHangulOutline => format!("모선 계속 (앞 장 {:02})", sheet_no - 1),
            PdfTextMode::Base14Ascii => format!("BUS CONTINUED FROM SHEET {:02}", sheet_no - 1),
        };
        s.fill_rgb(0.08, 0.12, 0.20);
        let w = sld_text_w(&text, 8.0, mode);
        sld_fit_text(s, mid_x - w * 0.5, vp_t - 40.0, 8.0, vp_w - 60.0, &text, mode);
    }

    // Main horizontal busbar
    let bus_l = vp_l + 24.0;
    let bus_r = vp_r - 24.0;
    let bus_w = bus_r - bus_l;
    s.stroke_rgb(0.75, 0.16, 0.16);
    s.line_width(2.6);
    s.line(bus_l, bus_y, bus_r, bus_y);
    s.fill_rgb(0.75, 0.16, 0.16);
    s.text(bus_l, bus_y + 5.0, 6.2, "F2", &format!("MAIN BUSBAR 3P4W 380/220V SUPPLY {supply}"));

    // Panelboard columns below the busbar, each `col_w` wide, centred in equal slots
    let panel_top_y = bus_y - 34.0;
    let branch_start_y = panel_top_y - 34.0;
    let col_w = page.col_w.min(bus_w);
    let text_w = col_w - SLD_COL_MARGIN;
    let slot = bus_w / page.cols.len().max(1) as f64;
    let mut lowest = panel_top_y - 24.0;

    if page.cols.is_empty() {
        s.fill_rgb(0.30, 0.34, 0.40);
        s.text(mid_x - 60.0, panel_top_y - 20.0, 8.0, "F1", "NO ELECTRICAL LOADS FOUND");
    }
    for (ci, col) in page.cols.iter().enumerate() {
        let t = sld_col_text(report, col, mode);
        let cx = bus_l + (ci as f64 + 0.5) * slot - col_w * 0.5 + SLD_COL_MARGIN * 0.5;

        // Feeder line from the busbar to the panel box (the panel's first column)
        if let Some(f) = &t.feeder {
            s.stroke_rgb(0.16, 0.22, 0.32);
            s.line_width(1.2);
            s.line(cx + 1.0, bus_y, cx + 1.0, panel_top_y);
            s.fill_rgb(0.16, 0.22, 0.32);
            sld_fit_text(s, cx + SLD_FEEDER_TXT.0, bus_y - 19.0, SLD_FEEDER_TXT.1, text_w - SLD_FEEDER_TXT.0, f, mode);
        }

        // Panel box
        s.fill_rgb(0.93, 0.96, 1.00);
        s.stroke_rgb(0.14, 0.26, 0.52);
        s.line_width(1.1);
        s.rect_fill_stroke(cx - 5.0, panel_top_y - 24.0, col_w - 8.0, 24.0);
        s.fill_rgb(0.08, 0.14, 0.28);
        sld_fit_text(s, cx + SLD_LABEL_TXT.0, panel_top_y - 10.0, SLD_LABEL_TXT.1, text_w - SLD_LABEL_TXT.0, &t.label, mode);
        sld_fit_text(s, cx + SLD_BOX2_TXT.0, panel_top_y - 20.0, SLD_BOX2_TXT.1, text_w - SLD_BOX2_TXT.0, &t.box2, mode);

        // Branch circuits
        let tx = cx + 4.0;
        if !t.rows.is_empty() {
            let trunk_bottom = branch_start_y - (t.rows.len() as f64 - 1.0) * SLD_ROW_PITCH;
            s.stroke_rgb(0.24, 0.28, 0.36);
            s.line_width(0.9);
            s.line(tx, panel_top_y - 24.0, tx, trunk_bottom);
        }
        let row_w = text_w - SLD_ROW1_TXT.0;
        for (bi, r) in t.rows.iter().enumerate() {
            let by = branch_start_y - bi as f64 * SLD_ROW_PITCH;
            s.stroke_rgb(0.24, 0.28, 0.36);
            s.line_width(0.7);
            s.line(tx, by, tx + 10.0, by);
            s.circle_stroke(tx + 12.0, by, 2.0);
            s.fill_rgb(0.12, 0.14, 0.18);
            sld_fit_text(s, cx + SLD_ROW1_TXT.0, by + 2.0, SLD_ROW1_TXT.1, row_w, &r[0], mode);
            sld_fit_text(s, cx + SLD_ROW2_TXT.0, by - 6.0, SLD_ROW2_TXT.1, row_w, &r[1], mode);
            s.fill_rgb(0.30, 0.34, 0.42);
            sld_fit_text(s, cx + SLD_ROW2_TXT.0, by - 13.0, SLD_ROW2_TXT.1, row_w, &r[2], mode);
            lowest = lowest.min(by - 15.0);
        }
    }

    // The table lists every panel whose first column is on this sheet (a continuation
    // never repeats a panel total), in up to three blocks side by side; rows that still
    // do not fit are counted, not dropped (rule E11).
    let listed: Vec<(usize, &crate::kecpanel::KecPanelSchedule)> =
        page.cols.iter().filter(|c| c.first_branch == 0).map(|c| (c.panel, &report.panels[c.panel])).collect();
    let notes = sld_notes(report, page, mode);
    let notes_h = 7.0 * notes.len() as f64 + 5.0;
    let room = (((lowest - 6.0 - notes_h - vp_b) / SLD_TABLE_ROW).floor() as usize).max(2) - 1;
    let (blocks, shown, more, per_block) = sld_table_layout(listed.len(), room);
    let items = shown + usize::from(more > 0);
    let table_h = SLD_TABLE_ROW * (per_block + 1) as f64;

    // 4C W6b: the footnotes explain only the marks on this sheet
    s.fill_rgb(0.55, 0.10, 0.10);
    for (k, line) in notes.iter().enumerate() {
        let y = vp_b + table_h + 3.0 + 7.0 * (notes.len() - 1 - k) as f64;
        sld_fit_text(s, vp_l + 6.0, y, 5.6, vp_w - 12.0, line, mode);
    }

    // Bottom panelboard load summary table
    let row_h = SLD_TABLE_ROW;
    let block_w = (vp_w - 12.0) / blocks as f64;
    let heads: [&str; 6] = if blocks == 1 {
        ["PANEL", "CONNECTED (kW)", "DEMAND (kW)", "MAIN BREAKER", "MAX DROP (%)", "STATUS"]
    } else {
        ["PANEL", "CONN kW", "DEM kW", "MAIN", "DROP %", "STATUS"]
    };
    let at = [0.0, 0.18, 0.34, 0.49, 0.68, 0.84];
    for b in 0..blocks {
        let bx = vp_l + 6.0 + b as f64 * block_w;
        let bw = block_w - if blocks > 1 { 6.0 } else { 0.0 };
        let mut y = vp_b + table_h;
        s.fill_rgb(0.16, 0.22, 0.30);
        s.rect_fill(bx, y - row_h, bw, row_h);
        s.fill_rgb(1.0, 1.0, 1.0);
        for (h, f) in heads.iter().zip(at) {
            s.text(bx + if f == 0.0 { 6.0 } else { bw * f }, y - 10.0, 6.4, "F1", h);
        }
        y -= row_h;
        for k in b * per_block..((b + 1) * per_block).min(items) {
            s.stroke_rgb(0.75, 0.78, 0.84);
            s.line_width(0.4);
            s.rect_stroke(bx, y - row_h, bw, row_h);
            if k >= shown {
                s.fill_rgb(0.55, 0.10, 0.10);
                let text = match mode {
                    PdfTextMode::VectorHangulOutline => format!("외 {more}면은 panel-schedule.csv 참조"),
                    PdfTextMode::Base14Ascii => format!("+{more} MORE PANELS: SEE panel-schedule.csv"),
                };
                sld_fit_text(s, bx + 6.0, y - 10.0, 6.0, bw - 12.0, &text, mode);
                y -= row_h;
                continue;
            }
            let (pi, panel) = listed[k];
            let mb = &panel.main_breaker;
            s.fill_rgb(0.12, 0.14, 0.18);
            let tag = sld_panel_name(report, pi, mode);
            // 5B-2 (w6b review later-3): a name a panel of another storey has too reads
            // with its storey, as in the box
            let twin = report.panels.iter().enumerate().any(|(j, q)| j != pi && q.level != panel.level && sld_panel_name(report, j, mode) == tag);
            let tag = if twin { format!("{tag}({})", sld_level_name(panel, mode)) } else { tag };
            let tag = if panel.virtual_panel { format!("{tag}{SLD_VIRTUAL_MARK}") } else { tag };
            sld_fit_text(s, bx + 6.0, y - 10.0, 6.0, 0.18 * bw - 12.0, &tag, mode);
            let cells = [
                format!("{:.2}{}", panel.total_connected_kw, star(panel_connected_assumed(panel))),
                format!("{:.2}{}", panel.total_demand_kw, star(panel_demand_assumed(panel))),
                format!("{} {}", mb.breaker_kind, sld_breaker_text(mb)),
                format!("{:.2}%", panel.max_total_drop_pct),
                match panel.kec_status {
                    crate::kecpanel::KecCheckStatus::OkOnAssumedValues => "KEC OK*".to_string(),
                    _ => "KEC NG*".to_string(),
                },
            ];
            for (i, c) in cells.iter().enumerate() {
                let avail = bw * (at.get(i + 2).copied().unwrap_or(1.0) - at[i + 1]) - 4.0;
                sld_fit_text(s, bx + bw * at[i + 1], y - 10.0, 6.0, avail, c, mode);
            }
            y -= row_h;
        }
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "tests4c/w5.rs"]
mod tests4c_w5;

#[cfg(test)]
#[path = "tests4c/w6b_sld.rs"]
mod tests4c_w6b_sld;

#[cfg(test)]
#[path = "tests5b/v10.rs"]
mod tests5b_v10;

#[cfg(test)]
#[path = "tests5b/fix3.rs"]
mod tests5b_fix3;

#[cfg(test)]
#[path = "tests5b/fix4.rs"]
mod tests5b_fix4;

#[cfg(test)]
#[path = "tests5b/v9.rs"]
mod tests5b_v9;
#[cfg(test)]
#[path = "tests5b/fix.rs"]
mod tests5b_fix;
#[cfg(test)]
#[path = "tests5b/fix2.rs"]
mod tests5b_fix2;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EquipType, WallType};

    /// 4C W2b (mutant 10): the PDF legend lists a communication tray apart; power as before.
    #[test]
    fn w2b_legend_lists_comm_trays_apart() {
        let mut p = Project::blank();
        let a = p.add(0, Kind::Tray { a: p2(0., 0.), b: p2(2000., 0.), w: 150., h: 100., z: 3650., sys: crate::model::TraySys::Power });
        let b = p.add(0, Kind::Tray { a: p2(0., 500.), b: p2(2000., 500.), w: 150., h: 100., z: 3650., sys: crate::model::TraySys::Comm });
        let row = |id| { let (k, spec, len) = summarize_element(p.get(id).unwrap()); (k, spec, (len * 1000.).round()) };
        assert_eq!(row(a), ("TRAY", "150x100".to_string(), 2000.));
        assert_eq!(row(b), ("TRAY", "COMM 150x100".to_string(), 2000.));
    }

    fn sample_project() -> Project {
        let mut p = Project::blank();
        p.add(0, Kind::Grid { a: p2(0.0, -1000.0), b: p2(0.0, 9000.0), label: "A".into() });
        p.add(0, Kind::Grid { a: p2(10_000.0, -1000.0), b: p2(10_000.0, 9000.0), label: "B".into() });
        p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), t: 300.0, h: 3600.0, wt: WallType::Ext300 });
        p.add(0, Kind::Duct { a: p2(1000.0, 3000.0), b: p2(9000.0, 3000.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
        p.add(0, Kind::Pipe { a: p2(1000.0, 5000.0), b: p2(9000.0, 5000.0), dia: 50.0, z: 2600.0, sys: PipeSys::HwSupply });
        p.add(0, Kind::Terminal { p: p2(5000.0, 3000.0), size: 600.0, flow: 450.0, z: 2700.0, sys: DuctSys::Supply });
        p.add(0, Kind::Equip { p: p2(1500.0, 1500.0), w: 1200.0, d: 600.0, h: 300.0, rot: 0.0, et: EquipType::Fcu, name: "FCU-1".into() });
        p.add(1, Kind::Duct { a: p2(1000.0, 3000.0), b: p2(8000.0, 3000.0), w: 350.0, h: 250.0, z: 2800.0, sys: DuctSys::Return });
        p
    }

    #[test]
    fn plan_room_names_keep_their_korean_text() {
        let fills = |names: [&str; 2]| {
            let mut p = sample_project();
            p.add(0, Kind::Room { a: p2(0.0, 0.0), b: p2(4000.0, 4000.0), name: names[0].into(), num: String::new() });
            p.add(0, Kind::Room { a: p2(5000.0, 0.0), b: p2(9000.0, 4000.0), name: names[1].into(), num: String::new() });
            let bytes = export_project_pdf(&p, &PdfPlotConfig::default());
            let text = String::from_utf8_lossy(&bytes).into_owned();
            (text.lines().filter(|l| *l == "f").count(), text)
        };
        let (base, _) = fills(["R", "Q"]);
        let (with_ko, text) = fills(["기계실", "사무실 S1"]);
        // "기계실" and "사무실S1" are 8 glyphs; each room label is drawn once per plan sheet.
        let extra = with_ko - base;
        assert!(extra >= 8 && extra % 8 == 0, "glyph fills added: {extra}");
        assert!(!text.contains("(S1) Tj"), "Korean part was dropped");
    }

    #[test]
    fn pdf_header_footer_and_xref_are_valid() {
        let proj = sample_project();
        let bytes = export_project_pdf(&proj, &PdfPlotConfig::default());
        let text = String::from_utf8_lossy(&bytes);

        assert!(text.starts_with("%PDF-1.4\n"), "missing PDF 1.4 header");
        assert!(text.trim_end().ends_with("%%EOF"), "missing %%EOF footer");
        assert!(text.contains("xref\n"), "missing xref table");
        assert!(text.contains("trailer\n"), "missing trailer");

        let startxref_pos = text.rfind("startxref\n").expect("missing startxref");
        let after = &text[startxref_pos + "startxref\n".len()..];
        let xref_off: usize = after.lines().next().unwrap().trim().parse().expect("invalid startxref offset");
        assert_eq!(&bytes[xref_off..xref_off + 4], b"xref", "startxref does not point to xref");
    }

    #[test]
    fn pdf_page_count_includes_plans_riser_and_schedule() {
        // 5B-2 V10: the riser diagram draws the model's risers, so a model without a
        // `RISER ` stub has no riser sheet (it had five made-up trunks before).
        let mut proj = sample_project();
        let cfg = PdfPlotConfig::default();
        let pages = count_pdf_pages(&export_project_pdf(&proj, &cfg));
        assert_eq!(pages, proj.levels.len() + 1, "plans and the quantity table");
        crate::mepeng::create_riser_stubs(&mut proj, &crate::mepeng::RiserSpec {
            kind: crate::mepeng::RiserKind::Pipe(PipeSys::Fire),
            x: 500.0,
            y: 500.0,
            z_by_level: vec![2800.0, 2800.0],
            size_by_level: vec![(100.0, 100.0), (100.0, 100.0)],
            dir: p2(1.0, 0.0),
            levels: vec![0, 1],
            tag: vec![],
        });
        let pages = count_pdf_pages(&export_project_pdf(&proj, &cfg));
        assert!(pages >= 3, "expected >= 3 pages, got {pages}");
        assert_eq!(pages, proj.levels.len() + 2);
    }

    #[test]
    fn pdf_contains_vector_operators_and_mep_annotations() {
        let proj = sample_project();
        let bytes = export_project_pdf(&proj, &PdfPlotConfig::default());
        let text = String::from_utf8_lossy(&bytes);

        assert!(text.contains(" m ") || text.contains(" m\n"));
        assert!(text.contains(" l ") || text.contains(" l\n"));
        assert!(text.contains(" S\n"));
        assert!(text.contains(" re "));
        // 5B-2 V9: BOP is the duct's bottom, z - h/2 = 2800 - 300/2 = 2650 (z is its
        // centre: element_solids draws the 400x300 duct from 2650 to 2950); this used to
        // ask for 2800, the centre
        assert!(text.contains("SA 400x300 BOP+2650"));
        assert!(text.contains("HWS DN50 FL+2600"));
    }

    #[test]
    fn paper_size_sets_mediabox_dimensions() {
        let proj = sample_project();
        let a3 = export_project_pdf(&proj, &PdfPlotConfig { paper: PaperSize::A3Landscape, ..Default::default() });
        let a1 = export_project_pdf(&proj, &PdfPlotConfig { paper: PaperSize::A1Landscape, ..Default::default() });
        let a3_txt = String::from_utf8_lossy(&a3);
        let a1_txt = String::from_utf8_lossy(&a1);
        assert!(a3_txt.contains("/MediaBox [0 0 1190.55 841.89]"));
        assert!(a1_txt.contains("/MediaBox [0 0 2383.94 1683.78]"));
    }

    #[test]
    fn ext_pdf_adds_sections_mech_detail_and_spool_iso_with_hangul_outlines() {
        let proj = sample_project();
        let base_pages = count_pdf_pages(&export_project_pdf(&proj, &PdfPlotConfig::default()));
        let opts = PdfPlotExtOptions {
            project_name: "테스트 기계설비 프로젝트".to_string(),
            include_sections: true,
            include_mech_detail: true,
            include_spool_iso: true,
            include_sld: true,
            max_spool_sheets: 4,
            text_mode: PdfTextMode::VectorHangulOutline,
            ..Default::default()
        };
        let bytes = export_project_pdf_ext(&proj, &opts);
        let text = String::from_utf8_lossy(&bytes);

        assert!(text.starts_with("%PDF-1.4\n"), "missing PDF 1.4 header");
        assert!(text.contains("xref\n"), "missing xref table");
        assert!(text.trim_end().ends_with("%%EOF"), "missing %%EOF footer");

        let ext_pages = count_pdf_pages(&bytes);
        assert!(ext_pages >= base_pages + 5, "expected >= {} pages, got {}", base_pages + 5, ext_pages);

        // Verify Hangul vector outlines emitted filled vector paths (m/l/h/f)
        assert!(text.contains("\nh\nf\n"), "expected vector Hangul outline fill operators");
        assert!(text.contains(r"LONGITUDINAL SECTION \(X-Z\)"));
        assert!(text.contains(r"TRANSVERSE SECTION \(Y-Z\)"));
        // 5B-2 V9: a detail for each room with equipment, named by it (the FCU of level 0)
        // no room: `EQUIPMENT`, on the first storey (`1층`, `1(KR)` in ASCII)
        assert!(text.contains(r"MECH DETAIL: EQUIPMENT 1\(KR\)"), "the detail by its title");
        assert!(text.contains("SPOOL ISOMETRIC FABRICATION #01"));
        assert!(text.contains("ELECTRICAL SINGLE-LINE DIAGRAM"));
    }

    #[test]
    fn ext_pdf_sld_sheet_preserves_pdf_integrity() {
        let mut proj = sample_project();
        proj.add(0, Kind::Light { p: p2(2000.0, 2000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
        let without_sld = PdfPlotExtOptions {
            include_sections: false,
            include_mech_detail: false,
            include_spool_iso: false,
            include_sld: false,
            ..Default::default()
        };
        let with_sld = PdfPlotExtOptions {
            include_sld: true,
            ..without_sld.clone()
        };
        let bytes_without = export_project_pdf_ext(&proj, &without_sld);
        let bytes_with = export_project_pdf_ext(&proj, &with_sld);
        assert_eq!(count_pdf_pages(&bytes_with), count_pdf_pages(&bytes_without) + 1);
        let text = String::from_utf8_lossy(&bytes_with);
        assert!(text.starts_with("%PDF-1.4\n"));
        assert!(text.contains("xref\n"));
        assert!(text.trim_end().ends_with("%%EOF"));
        assert!(text.contains("MAIN BUSBAR 3P4W 380/220V"));
        assert!(text.contains("* ASSUMED, NOT FROM THE MODEL"));
        let texts = sld_texts(&proj);
        let report = crate::kecpanel::evaluate_kec_panels(&proj, crate::kecpanel::KecSupplyMode::LowVoltage);
        let (vi, virt) = report.panels.iter().enumerate().find(|(_, p)| p.virtual_panel).expect("a level without a Panel");
        // The level has an FCU and a light but no Panel element: the panel box and the
        // table row are marked, not only the footnote. 4C W6b: in the Hangul mode the
        // name and level are drawn as they are (outlines, not text runs); the ASCII mode
        // keeps their ASCII letters.
        let hangul = sld_col_text(&report, &SldCol { panel: vi, first_branch: 0 }, PdfTextMode::VectorHangulOutline).label;
        assert_eq!(hangul, format!("{} ({}) [V]", virt.panel_tag, virt.level_name));
        let ascii = sld_texts_in(&proj, PdfTextMode::Base14Ascii);
        let tag = safe_label(&virt.panel_tag, "LP");
        let box_label = format!("{tag} ({}) [V]", safe_label(&virt.level_name, "FL"));
        assert!(ascii.iter().any(|t| t.3 == box_label), "panel box label {box_label} not marked: {ascii:?}");
        assert!(ascii.iter().any(|t| t.3 == format!("{tag} [V]")), "table row not marked");
        // Every kW on the sheet is an assumed load.
        let kw_unmarked: Vec<&String> = texts
            .iter()
            .map(|t| &t.3)
            .filter(|t| t.contains("kW") && !t.starts_with('*') && !t.ends_with("(kW)") && t.matches("kW").count() != t.matches("kW*").count())
            .collect();
        assert!(kw_unmarked.is_empty(), "kW without *: {kw_unmarked:?}");
        let conn = format!("{:.2}*", virt.total_connected_kw);
        let dem = format!("{:.2}*", virt.total_demand_kw);
        assert!(texts.iter().any(|t| t.3 == conn) && texts.iter().any(|t| t.3 == dem), "table kW cells not marked");
        assert!(texts.iter().any(|t| t.3.ends_with("kW*") && t.3.contains("AT/")), "panel box kW not marked");
        // Short-circuit kA is a frame default and feeder length an assumption.
        assert!(texts.iter().any(|t| t.3.starts_with("MAIN MCCB") && t.3.ends_with("kA*")), "main breaker kA not marked");
        let ka_unmarked: Vec<_> = texts.iter().map(|t| &t.3).filter(|t| t.contains("kA") && !t.contains("kA*") && !t.starts_with("kA is")).collect();
        assert!(ka_unmarked.is_empty(), "kA without *: {ka_unmarked:?}");
        let feeders: Vec<_> = texts.iter().map(|t| &t.3).filter(|t| t.starts_with("CV ") && t.contains(" L=")).collect();
        assert!(!feeders.is_empty(), "no feeder text");
        // 4C W6b: only an assumed or estimated feeder length is marked (a length traced
        // from the MDB is not, see tests4c/w6b_sld.rs); this model has no MDB, so every
        // feeder is the assumed 10 m plus the level elevation
        assert!(report.panels.iter().all(|p| p.feeder_length_basis == crate::kecpanel::FEEDER_ASSUMED_10M));
        assert!(feeders.iter().all(|t| t.contains("m* ")), "feeder length not marked: {feeders:?}");
        for t in &texts {
            assert!(t.3 != "KEC OK" && !t.3.ends_with(" OK") && !t.3.ends_with(" NG"), "unmarked status: {}", t.3);
        }
    }

    /// Text runs on the SLD sheet: (x, y, size, text). Courier and Helvetica are
    /// both measured as 0.6 em per character (Courier exact, Helvetica wider than real).
    fn sld_texts(proj: &Project) -> Vec<(f64, f64, f64, String)> {
        sld_texts_in(proj, PdfPlotExtOptions::default().text_mode)
    }

    fn sld_texts_in(proj: &Project, mode: PdfTextMode) -> Vec<(f64, f64, f64, String)> {
        let report = crate::kecpanel::evaluate_kec_panels(proj, crate::kecpanel::KecSupplyMode::LowVoltage);
        let cfg = PdfPlotConfig { paper: PaperSize::A3Landscape, ..Default::default() };
        let (pw, ph) = cfg.paper.size_pt();
        let opts = PdfPlotExtOptions { text_mode: mode, ..Default::default() };
        let pages = sld_pages(&report, sld_bus_w(pw), opts.text_mode);
        let count = pages.len();
        pages.into_iter().enumerate().flat_map(|(i, page)| {
            let mut st = PdfStream::new();
            draw_sld_sheet(&mut st, &cfg, &opts, &report, &page, i + 1, count, pw, ph);
            sld_page_texts(st, i as f64 * ph)
        }).collect()
    }

    fn sld_page_texts(st: PdfStream, offset: f64) -> Vec<(f64, f64, f64, String)> {
        let body = String::from_utf8(st.finish()).unwrap();
        let mut out = Vec::new();
        for line in body.lines() {
            let Some(rest) = line.strip_prefix("BT /") else { continue };
            let parts: Vec<&str> = rest.splitn(6, ' ').collect();
            if parts.len() < 6 {
                continue;
            }
            let size: f64 = parts[1].parse().unwrap();
            let x: f64 = parts[3].parse().unwrap();
            let y: f64 = parts[4].parse().unwrap();
            let lit = parts[5].trim_start_matches("Td (");
            let lit = lit.strip_suffix(") Tj ET").unwrap_or(lit);
            let mut txt = String::new();
            let mut esc = false;
            for c in lit.chars() {
                if esc || c != '\\' {
                    txt.push(c);
                    esc = false;
                } else {
                    esc = true;
                }
            }
            out.push((x, y + offset, size, txt));
        }
        out
    }

    /// Overlapping text pairs on the SLD and the worst horizontal overlap (pt).
    fn sld_overlaps(proj: &Project) -> (usize, f64) {
        let t = sld_texts(proj);
        let boxes: Vec<(f64, f64, f64, f64)> = t
            .iter()
            .map(|(x, y, sz, s)| (*x, *x + s.chars().count() as f64 * 0.6 * sz, *y - 0.2 * sz, *y + 0.8 * sz))
            .collect();
        let mut pairs = 0;
        let mut worst = 0.0_f64;
        for i in 0..boxes.len() {
            for j in i + 1..boxes.len() {
                let (a, b) = (boxes[i], boxes[j]);
                let ox = a.1.min(b.1) - a.0.max(b.0);
                let oy = a.3.min(b.3) - a.2.max(b.2);
                if ox > 0.0 && oy > 0.0 {
                    pairs += 1;
                    worst = worst.max(ox);
                }
            }
        }
        (pairs, worst)
    }

    /// One virtual panel per level, each with lights, a chiller and an FCU.
    fn sld_model(levels: usize) -> Project {
        let mut proj = Project::blank();
        proj.levels.clear();
        for i in 0..levels {
            proj.levels.push(crate::model::Level { name: format!("{}F", i + 1), elev: i as f32 * 4000.0, height: 4000.0 });
            proj.add(i, Kind::Light { p: p2(1000.0, 1000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
            proj.add(i, Kind::Equip { p: p2(2000.0, 2000.0), w: 3000.0, d: 1500.0, h: 2000.0, rot: 0.0, et: EquipType::Chiller, name: format!("CH-{}", i + 1) });
            proj.add(i, Kind::Equip { p: p2(4000.0, 2000.0), w: 1200.0, d: 600.0, h: 300.0, rot: 0.0, et: EquipType::Fcu, name: format!("FCU-{}", i + 1) });
        }
        proj
    }

    #[test]
    fn sld_text_does_not_overlap_up_to_13_panels() {
        // Before the assumption marks were added the text first overlapped at 14 panels;
        // the marked text must be no worse.
        let base = sld_overlaps(&sld_model(1)).0;
        for n in 1..=13 {
            let (pairs, worst) = sld_overlaps(&sld_model(n));
            assert_eq!(pairs, base, "{n} panels: {pairs} overlapping pairs, worst {worst:.1} pt");
        }
    }

    #[test]
    fn sld_paginates_all_rows_and_circuits_once() {
        for count in [6, 7, 14, 15, 16] {
            let mut p = sld_model(count);
            for i in 0..30 {
                p.add(0, Kind::Equip { p: p2(5000., i as f32 * 500.), w: 600., d: 400., h: 250., rot: 0., et: EquipType::Fcu, name: format!("EX-{i}") });
            }
            let texts = sld_texts(&p);
            for i in 1..=count {
                assert_eq!(texts.iter().filter(|t| t.3 == format!("LP-{i}F [V]")).count(), 1);
            }
            assert_eq!(texts.iter().filter(|t| t.3.starts_with("KEC ")).count(), count);
            assert_eq!(texts.iter().filter(|t| t.3.starts_with('C') && t.3.contains("AT/")).count(), count * 4 + 30);
            assert_eq!(sld_overlaps(&p).0, 0);
        }
    }

    #[test]
    #[ignore = "prints the SLD overlap table for the report"]
    fn sld_overlap_table() {
        for n in 8..=16 {
            let (pairs, worst) = sld_overlaps(&sld_model(n));
            eprintln!("SLD {n} panels: {pairs} overlapping pairs, worst {worst:.1} pt");
        }
    }

    /// The section draws the solids cut by the section box (5B-2 V9, was the 5A projection).
    /// Walls along x at y = 0 and y = 6,000 (200 thick, 3,000 high), a door 900 x 2,100 in
    /// the far one at 3,000, a 400 x 300 duct along x at y = 3,000, z = 2,700. The building
    /// is y -100..6,100, its middle y = 3,000 is in no wall, so A-A cuts there and looks to
    /// +y over 3,000..9,000: the duct is cut (a grey face 0..6,000 x 2,550..2,850), the far
    /// wall shows its face in three pieces (left of the door, over it 2,100..3,000, right of
    /// it) with the door in grey, and the near wall (y = 0) is behind the cut.
    #[test]
    fn v11_section_draws_the_solids_at_their_heights() {
        let mut proj = Project::blank();
        proj.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(6000.0, 0.0), t: 200.0, h: 3000.0, wt: crate::model::WallType::Int200 });
        let far = proj.add(0, Kind::Wall { a: p2(0.0, 6000.0), b: p2(6000.0, 6000.0), t: 200.0, h: 3000.0, wt: crate::model::WallType::Int200 });
        proj.add(0, Kind::Door { host: far, d: 3000.0, w: 900.0, h: 2100.0, flip: false });
        proj.add(0, Kind::Duct { a: p2(0.0, 3000.0), b: p2(6000.0, 3000.0), w: 400.0, h: 300.0, z: 2700.0, sys: DuctSys::Supply });
        let (cfg, opts) = (PdfPlotConfig::default(), PdfPlotExtOptions { text_mode: PdfTextMode::Base14Ascii, ..Default::default() });
        let plan = sheet_plan(&proj, &opts);
        assert_eq!(plan.sec_at[0], 3000.0);
        let view = plan.sec_views[0];
        let mut s = PdfStream::new();
        draw_section_sheet(&mut s, &proj, &cfg, &opts, SectionAxis::LongitudinalX, &view, plan.sec_at[0], 1, 1, 1190.0, 842.0);
        // closed polygons: (fill, stroke, op, bounds)
        let (mut fill, mut stroke) = (String::new(), String::new());
        let mut polys: Vec<(String, String, String, [f64; 4])> = vec![];
        for l in s.buf.lines() {
            if let Some(c) = l.strip_suffix(" rg") {
                fill = c.to_string();
            } else if let Some(c) = l.strip_suffix(" RG") {
                stroke = c.to_string();
            } else if let Some((path, op)) = l.rsplit_once(" h ") {
                let v: Vec<f64> = path.split(' ').filter_map(|x| x.parse().ok()).collect();
                let xs = v.iter().step_by(2);
                let ys = v.iter().skip(1).step_by(2);
                let b = [xs.clone().fold(f64::MAX, |a, b| a.min(*b)), ys.clone().fold(f64::MAX, |a, b| a.min(*b)), xs.fold(f64::MIN, |a, b| a.max(*b)), ys.fold(f64::MIN, |a, b| a.max(*b))];
                polys.push((fill.clone(), stroke.clone(), op.to_string(), b));
            }
        }
        let near = |a: (f64, f64), x: f64, y: f64| (a.0 - x).abs() < 0.03 && (a.1 - y).abs() < 0.03;
        let cut: Vec<[f64; 4]> = polys.iter().filter(|p| p.2 == "f" && p.0 == "0.620 0.640 0.670").map(|p| p.3).collect();
        assert_eq!(cut.len(), 1, "the duct's cut face: {polys:?}");
        assert!(near(view.map(0.0, 2550.0), cut[0][0], cut[0][1]) && near(view.map(6000.0, 2850.0), cut[0][2], cut[0][3]), "{cut:?}");
        let walls: Vec<[f64; 4]> = polys.iter().filter(|p| p.2 == "B" && p.1 == "0.250 0.270 0.320").map(|p| p.3).collect();
        assert_eq!(walls.len(), 3, "the far wall's face in three pieces, the near one behind the cut: {walls:?}");
        assert!(walls.iter().any(|w| near(view.map(2550.0, 2100.0), w[0], w[1]) && near(view.map(3450.0, 3000.0), w[2], w[3])), "over the door: {walls:?}");
        assert!(walls.iter().any(|w| near(view.map(0.0, 0.0), w[0], w[1]) && near(view.map(2550.0, 3000.0), w[2], w[3])), "left of the door: {walls:?}");
        let grey: Vec<[f64; 4]> = polys.iter().filter(|p| p.2 == "B" && p.1 == "0.550 0.570 0.600").map(|p| p.3).collect();
        // one door face, nothing else grey
        assert_eq!(grey.len(), 1, "the door alone: {grey:?}");
        assert!(near(view.map(2550.0, 0.0), grey[0][0], grey[0][1]) && near(view.map(3450.0, 2100.0), grey[0][2], grey[0][3]), "the door: {grey:?}");
        assert!(s.buf.contains("SA BOP+2550"), "the label gives the bottom");
        assert!(s.buf.contains("SECTION A-A: Y = 3000 mm, DEPTH 6000 mm"));
    }
}
