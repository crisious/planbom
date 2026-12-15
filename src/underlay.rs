//! CAD drawings (DWG/DXF) linked under the plan views: placement, drawing,
//! snapping and the import / manage dialogs.

use crate::app::App;
use crate::cad::{self, CadDrawing};
use crate::i18n::{is_english, t};
use crate::model::{p2, seg_closest, seg_intersect, P2};
use crate::plan::PlanCam;
use crate::theme;
use eframe::egui::{self, pos2, vec2, Color32, FontId, Painter, Pos2, Rect, RichText, Shape, Stroke};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

/// A linked drawing as stored in the project file.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Underlay {
    pub path: String,
    pub name: String,
    pub level: usize,
    /// millimetres per drawing unit
    pub unit_mm: f64,
    /// model position (mm) of the drawing's origin
    pub offset: [f64; 2],
    #[serde(default)]
    pub rot_deg: f64,
    #[serde(default = "yes")]
    pub visible: bool,
    #[serde(default = "yes")]
    pub halftone: bool,
    #[serde(default = "yes")]
    pub snap: bool,
    #[serde(default)]
    pub hidden_layers: Vec<String>,
}

fn yes() -> bool {
    true
}

impl Underlay {
    fn key(&self) -> String {
        format!("{}|{}|{}|{}|{}", self.path, self.unit_mm, self.offset[0], self.offset[1], self.rot_deg)
    }
    fn to_world(&self, q: [f64; 2]) -> P2 {
        let (s, c) = self.rot_deg.to_radians().sin_cos();
        let (x, y) = (q[0] * self.unit_mm, q[1] * self.unit_mm);
        p2((self.offset[0] + x * c - y * s) as f32, (self.offset[1] + x * s + y * c) as f32)
    }
}

const CAD_FILTER: crate::platform::Filter = ("AutoCAD DWG, DXF", &["dwg", "dxf", "DWG", "DXF"]);

/// Cache key of a drawing: its path on the desktop, "web:<name>" for a browser upload.
fn cad_key(name: &str, path: Option<&Path>) -> String {
    match path {
        Some(p) => p.to_string_lossy().to_string(),
        None => format!("web:{name}"),
    }
}

/// Unit choices offered when linking: (mm per unit, label). 0 = from the file / guessed.
const UNITS: [(f64, &str, &str); 6] = [
    (0.0, "자동", "Auto"),
    (1.0, "mm", "mm"),
    (10.0, "cm", "cm"),
    (1000.0, "m", "m"),
    (25.4, "인치", "inch"),
    (304.8, "피트", "feet"),
];

fn unit_label(mm: f64) -> String {
    for (v, ko, en) in UNITS.iter().skip(1) {
        if (v - mm).abs() < 1e-9 {
            return if is_english() { en.to_string() } else { ko.to_string() };
        }
    }
    format!("{mm} mm")
}

fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Colours made for a black CAD screen, adjusted to read on white paper.
fn on_white(c: [u8; 3]) -> Color32 {
    let l = 0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32;
    if l > 150.0 {
        let k = 150.0 / l;
        Color32::from_rgb((c[0] as f32 * k) as u8, (c[1] as f32 * k) as u8, (c[2] as f32 * k) as u8)
    } else {
        Color32::from_rgb(c[0], c[1], c[2])
    }
}

const HALFTONE: Color32 = Color32::from_rgb(0x9E, 0xA5, 0xAE);

// ---------------------------------------------------------------------------
// placed geometry (world millimetres) with a spatial index
// ---------------------------------------------------------------------------

struct PPrim {
    start: u32,
    len: u32,
    closed: bool,
    layer: u16,
    color: Color32,
    lo: P2,
    hi: P2,
    /// (start, len) into `corners`; None = every point is a corner
    corners: Option<(u32, u32)>,
    center: Option<P2>,
}

struct PText {
    p: P2,
    h: f32,
    rot: f32,
    s: String,
    ha: u8,
    va: u8,
    layer: u16,
    color: Color32,
}

struct Grid {
    lo: P2,
    cell: f32,
    nx: usize,
    ny: usize,
    cells: Vec<Vec<u32>>,
    big: Vec<u32>,
}

impl Grid {
    fn build(prims: &[PPrim], lo: P2, hi: P2) -> Grid {
        let n = 96.0;
        let w = (hi.x - lo.x).max(1.0);
        let h = (hi.y - lo.y).max(1.0);
        let cell = w.max(h) / n;
        let nx = ((w / cell).ceil() as usize).clamp(1, 96);
        let ny = ((h / cell).ceil() as usize).clamp(1, 96);
        let mut g = Grid { lo, cell, nx, ny, cells: vec![Vec::new(); nx * ny], big: vec![] };
        for (i, p) in prims.iter().enumerate() {
            let (x0, y0) = g.idx(p.lo);
            let (x1, y1) = g.idx(p.hi);
            if (x1 - x0 + 1) * (y1 - y0 + 1) > 48 {
                g.big.push(i as u32);
                continue;
            }
            for y in y0..=y1 {
                for x in x0..=x1 {
                    g.cells[y * nx + x].push(i as u32);
                }
            }
        }
        g
    }
    fn idx(&self, p: P2) -> (usize, usize) {
        let x = ((p.x - self.lo.x) / self.cell).floor();
        let y = ((p.y - self.lo.y) / self.cell).floor();
        (x.clamp(0.0, (self.nx - 1) as f32) as usize, y.clamp(0.0, (self.ny - 1) as f32) as usize)
    }
    fn query(&self, lo: P2, hi: P2, out: &mut Vec<u32>) {
        out.clear();
        out.extend_from_slice(&self.big);
        let (x0, y0) = self.idx(lo);
        let (x1, y1) = self.idx(hi);
        for y in y0..=y1 {
            for x in x0..=x1 {
                out.extend_from_slice(&self.cells[y * self.nx + x]);
            }
        }
        out.sort_unstable();
        out.dedup();
    }
}

pub struct Placed {
    pts: Vec<P2>,
    prims: Vec<PPrim>,
    corners: Vec<u32>,
    texts: Vec<PText>,
    layers: Vec<cad::CadLayer>,
    pub lo: P2,
    pub hi: P2,
    grid: Grid,
}

impl Placed {
    fn build(d: &CadDrawing, u: &Underlay) -> Placed {
        let mut pts = Vec::with_capacity(d.segment_count() + d.prims.len());
        let mut prims = Vec::with_capacity(d.prims.len());
        let mut corners = vec![];
        let rot = u.rot_deg.to_radians() as f32;
        for p in &d.prims {
            let start = pts.len() as u32;
            let (mut lo, mut hi) = (p2(f32::MAX, f32::MAX), p2(f32::MIN, f32::MIN));
            for q in &p.pts {
                let w = u.to_world(*q);
                lo = p2(lo.x.min(w.x), lo.y.min(w.y));
                hi = p2(hi.x.max(w.x), hi.y.max(w.y));
                pts.push(w);
            }
            let cs = p.corners.as_ref().map(|c| {
                let s = corners.len() as u32;
                corners.extend_from_slice(c);
                (s, c.len() as u32)
            });
            prims.push(PPrim {
                start,
                len: p.pts.len() as u32,
                closed: p.closed,
                layer: p.layer.min(u16::MAX as u32) as u16,
                color: on_white(p.color),
                lo,
                hi,
                corners: cs,
                center: p.center.map(|c| u.to_world(c)),
            });
        }
        let texts = d
            .texts
            .iter()
            .map(|t| PText {
                p: u.to_world(t.p),
                h: (t.h * u.unit_mm) as f32,
                rot: t.rot as f32 + rot,
                s: t.s.clone(),
                ha: t.ha,
                va: t.va,
                layer: t.layer.min(u16::MAX as u32) as u16,
                color: on_white(t.color),
            })
            .collect();
        // extents: the drawing's core box, turned with the placement
        let c = [u.to_world(d.lo), u.to_world([d.hi[0], d.lo[1]]), u.to_world(d.hi), u.to_world([d.lo[0], d.hi[1]])];
        let lo = p2(c.iter().map(|q| q.x).fold(f32::MAX, f32::min), c.iter().map(|q| q.y).fold(f32::MAX, f32::min));
        let hi = p2(c.iter().map(|q| q.x).fold(f32::MIN, f32::max), c.iter().map(|q| q.y).fold(f32::MIN, f32::max));
        let grid = Grid::build(&prims, lo, hi);
        Placed { pts, prims, corners, texts, layers: d.layers.clone(), lo, hi, grid }
    }

    fn hidden(&self, u: &Underlay) -> Vec<bool> {
        self.layers.iter().map(|l| !l.on || u.hidden_layers.iter().any(|h| h == &l.name)).collect()
    }

    fn draw(&self, painter: &Painter, rect: Rect, cam: &PlanCam, u: &Underlay) {
        let a = cam.s2w(rect, rect.left_bottom());
        let b = cam.s2w(rect, rect.right_top());
        let (wlo, whi) = (p2(a.x.min(b.x), a.y.min(b.y)), p2(a.x.max(b.x), a.y.max(b.y)));
        let mut cand = Vec::new();
        self.grid.query(wlo, whi, &mut cand);
        let hidden = self.hidden(u);
        let px = 1.0 / cam.scale;
        let mut sp: Vec<Pos2> = Vec::new();
        for &i in &cand {
            let p = &self.prims[i as usize];
            if hidden.get(p.layer as usize).copied().unwrap_or(false) {
                continue;
            }
            if p.hi.x < wlo.x || p.lo.x > whi.x || p.hi.y < wlo.y || p.lo.y > whi.y {
                continue;
            }
            if (p.hi.x - p.lo.x).max(p.hi.y - p.lo.y) < px * 0.8 {
                continue;
            }
            let col = if u.halftone { HALFTONE } else { p.color };
            let pts = &self.pts[p.start as usize..(p.start + p.len) as usize];
            sp.clear();
            let mut last = pos2(f32::NAN, f32::NAN);
            for (k, q) in pts.iter().enumerate() {
                let s = cam.w2s(rect, *q);
                if k == 0 || k + 1 == pts.len() || (s.x - last.x).abs() + (s.y - last.y).abs() >= 1.5 {
                    sp.push(s);
                    last = s;
                }
            }
            if sp.len() < 2 {
                continue;
            }
            let stroke = Stroke::new(1.0, col);
            if p.closed && sp.len() > 2 {
                painter.add(Shape::closed_line(sp.clone(), stroke));
            } else if sp.len() == 2 {
                painter.line_segment([sp[0], sp[1]], stroke);
            } else {
                painter.add(Shape::line(sp.clone(), stroke));
            }
        }
        // text
        let mut drawn = 0;
        for tx in &self.texts {
            if hidden.get(tx.layer as usize).copied().unwrap_or(false) {
                continue;
            }
            let hpx = tx.h * cam.scale;
            if !(4.0..=400.0).contains(&hpx) {
                continue;
            }
            let reach = tx.h * (tx.s.chars().count() as f32 + 2.0);
            if tx.p.x + reach < wlo.x || tx.p.x - reach > whi.x || tx.p.y + reach < wlo.y || tx.p.y - reach > whi.y {
                continue;
            }
            drawn += 1;
            if drawn > 3000 {
                break;
            }
            let col = if u.halftone { HALFTONE } else { tx.color };
            let galley = painter.layout_no_wrap(tx.s.clone(), FontId::proportional(hpx * 1.2), col);
            let size = galley.size();
            let (sn, cs) = tx.rot.sin_cos();
            let ux = vec2(cs, -sn);
            let dy = vec2(sn, cs);
            let ax = size.x * [0.0, 0.5, 1.0][tx.ha.min(2) as usize];
            let ay = match tx.va {
                3 => 0.0,
                2 => size.y * 0.5,
                1 => size.y,
                _ => size.y * 0.8,
            };
            let pos = cam.w2s(rect, tx.p) - ux * ax - dy * ay;
            painter.add(egui::epaint::TextShape::new(pos, galley, col).with_angle(-tx.rot));
        }
    }

    /// Snap candidates near `w`: (point, kind, segment it lies on).
    fn snaps(&self, u: &Underlay, w: P2, tol: f32, out: &mut Vec<(P2, CadSnap, Option<(P2, P2)>)>) {
        let mut cand = Vec::new();
        self.grid.query(p2(w.x - tol, w.y - tol), p2(w.x + tol, w.y + tol), &mut cand);
        let hidden = self.hidden(u);
        let mut segs: Vec<(P2, P2, u32)> = vec![];
        for &i in &cand {
            let p = &self.prims[i as usize];
            if hidden.get(p.layer as usize).copied().unwrap_or(false) {
                continue;
            }
            if p.hi.x + tol < w.x || p.lo.x - tol > w.x || p.hi.y + tol < w.y || p.lo.y - tol > w.y {
                continue;
            }
            let pts = &self.pts[p.start as usize..(p.start + p.len) as usize];
            let n = pts.len();
            if n == 0 {
                continue;
            }
            match p.corners {
                None => {
                    for q in pts {
                        if q.dist(w) <= tol {
                            out.push((*q, CadSnap::End, None));
                        }
                    }
                }
                Some((s, l)) => {
                    for &k in &self.corners[s as usize..(s + l) as usize] {
                        if let Some(q) = pts.get(k as usize) {
                            if q.dist(w) <= tol {
                                out.push((*q, CadSnap::End, None));
                            }
                        }
                    }
                }
            }
            if let Some(c) = p.center {
                if c.dist(w) <= tol {
                    out.push((c, CadSnap::Center, None));
                }
            }
            let nseg = if p.closed { n } else { n - 1 };
            for j in 0..nseg {
                let (a, b) = (pts[j], pts[(j + 1) % n]);
                if a.x.max(b.x) + tol < w.x || a.x.min(b.x) - tol > w.x || a.y.max(b.y) + tol < w.y || a.y.min(b.y) - tol > w.y {
                    continue;
                }
                let (q, _) = seg_closest(w, a, b);
                if q.dist(w) <= tol {
                    out.push((q, CadSnap::Near, Some((a, b))));
                    if p.corners.is_none() {
                        let m = a.lerp(b, 0.5);
                        if m.dist(w) <= tol {
                            out.push((m, CadSnap::Mid, Some((a, b))));
                        }
                    }
                    if segs.len() < 48 {
                        segs.push((a, b, i));
                    }
                }
            }
        }
        for x in 0..segs.len() {
            for y in x + 1..segs.len() {
                if segs[x].2 == segs[y].2 {
                    continue;
                }
                if let Some(q) = seg_intersect(segs[x].0, segs[x].1, segs[y].0, segs[y].1) {
                    if q.dist(w) <= tol {
                        out.push((q, CadSnap::Cross, None));
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CadSnap {
    End,
    Mid,
    Near,
    Center,
    Cross,
}

/// Loaded drawings (by path) and their placed geometry (by placement).
#[derive(Default)]
pub struct CadCache {
    pub files: HashMap<String, Result<Arc<CadDrawing>, String>>,
    pub placed: HashMap<String, Placed>,
}

/// File name shown for a link key ("web:" marks a drawing uploaded in a browser).
pub fn display_name(key: &str) -> String {
    let k = key.strip_prefix("web:").unwrap_or(key);
    k.rsplit(['/', '\\']).next().unwrap_or(k).to_string()
}

impl CadCache {
    pub fn drawing(&mut self, path: &str) -> Result<Arc<CadDrawing>, String> {
        self.files
            .entry(path.to_string())
            .or_insert_with(|| {
                if crate::platform::WEB || path.starts_with("web:") {
                    Err(t(
                        "이 도면 파일을 다시 선택해 주세요 ('링크 관리' → '파일 다시 선택').",
                        "Pick this drawing file again (Manage Links → Pick file again).",
                    )
                    .to_string())
                } else {
                    cad::load(Path::new(path)).map(Arc::new).map_err(|e| e.text(!is_english()))
                }
            })
            .clone()
    }
    fn forget(&mut self, path: &str) {
        self.files.remove(path);
        self.placed.retain(|k, _| !k.starts_with(&format!("{path}|")));
    }
    fn placed(&self, u: &Underlay) -> Option<&Placed> {
        self.placed.get(&u.key())
    }
}

/// State of the "link CAD" dialog after a file was picked.
pub struct ImportDlg {
    path: String,
    result: Result<Arc<CadDrawing>, String>,
    unit: usize,
    origin: bool,
    level: usize,
    halftone: bool,
}

impl ImportDlg {
    /// The picked file could be read.
    pub fn is_ok(&self) -> bool {
        self.result.is_ok()
    }
}

// ---------------------------------------------------------------------------
// App integration
// ---------------------------------------------------------------------------

impl App {
    /// Load and place the drawings shown on the current level (call once per frame).
    pub fn cad_prepare(&mut self) {
        let lvl = self.level();
        let mut used: HashSet<String> = HashSet::new();
        for u in self.proj.underlays.clone() {
            if !u.visible || u.level != lvl {
                continue;
            }
            let key = u.key();
            used.insert(key.clone());
            if self.cad.placed.contains_key(&key) {
                continue;
            }
            if let Ok(d) = self.cad.drawing(&u.path) {
                let p = Placed::build(&d, &u);
                self.cad.placed.insert(key, p);
            }
        }
        if self.cad.placed.len() > used.len() + 4 {
            self.cad.placed.retain(|k, _| used.contains(k));
        }
    }

    fn level_underlays(&self) -> impl Iterator<Item = (&Underlay, &Placed)> {
        let lvl = self.level();
        self.proj.underlays.iter().filter(move |u| u.visible && u.level == lvl).filter_map(|u| self.cad.placed(u).map(|p| (u, p)))
    }

    pub fn draw_underlays(&self, painter: &Painter, rect: Rect) {
        for (u, p) in self.level_underlays() {
            p.draw(painter, rect, &self.plan_cam, u);
        }
    }

    pub fn cad_snaps(&self, w: P2, tol: f32) -> Vec<(P2, CadSnap, Option<(P2, P2)>)> {
        let mut out = vec![];
        for (u, p) in self.level_underlays() {
            if u.snap {
                p.snaps(u, w, tol, &mut out);
            }
        }
        out
    }

    /// The drawing corner closest to the middle of the plan view.
    pub fn cad_corner_near_center(&self) -> Option<P2> {
        let c = self.plan_cam.center;
        let mut best: Option<(f32, P2)> = None;
        for (_, p) in self.level_underlays() {
            for pr in &p.prims {
                let pts = &p.pts[pr.start as usize..(pr.start + pr.len) as usize];
                let mut consider = |q: P2| {
                    let d = q.dist(c);
                    if best.map_or(true, |b| d < b.0) {
                        best = Some((d, q));
                    }
                };
                match pr.corners {
                    None => pts.iter().for_each(|q| consider(*q)),
                    Some((s, l)) => p.corners[s as usize..(s + l) as usize].iter().filter_map(|&k| pts.get(k as usize)).for_each(|q| consider(*q)),
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Extents of the linked drawings on a level.
    pub fn underlay_bounds(&self, level: usize) -> Option<(P2, P2)> {
        let mut r: Option<(P2, P2)> = None;
        for u in self.proj.underlays.iter().filter(|u| u.visible && u.level == level) {
            if let Some(p) = self.cad.placed(u) {
                r = Some(match r {
                    None => (p.lo, p.hi),
                    Some((a, b)) => (p2(a.x.min(p.lo.x), a.y.min(p.lo.y)), p2(b.x.max(p.hi.x), b.y.max(p.hi.y))),
                });
            }
        }
        r
    }

    /// File > Link CAD: pick a DWG/DXF and open the placement dialog.
    pub fn link_cad(&mut self) {
        if let Some(r) = crate::platform::pick(crate::platform::Purpose::Cad, t("CAD 도면 링크", "Link CAD drawing"), CAD_FILTER) {
            self.file_opened(r);
        }
    }

    /// Pick the file of linked drawing `i` again (moved file, or a new browser session).
    pub fn pick_cad_again(&mut self, i: usize) {
        if let Some(r) = crate::platform::pick(crate::platform::Purpose::CadRelink(i), t("CAD 도면 다시 선택", "Pick the CAD drawing again"), CAD_FILTER) {
            self.file_opened(r);
        }
    }

    pub fn import_cad_path(&mut self, path: &Path) {
        match std::fs::read(path) {
            Ok(b) => {
                let name = display_name(&path.to_string_lossy());
                self.import_cad_bytes(&name, Some(path), &b);
            }
            Err(e) => self.status = format!("{} {}", t("파일을 열 수 없습니다:", "Could not open the file:"), e),
        }
    }

    /// Read a picked drawing and open the placement dialog.
    pub fn import_cad_bytes(&mut self, name: &str, path: Option<&Path>, bytes: &[u8]) {
        let ps = cad_key(name, path);
        self.cad.forget(&ps);
        let result = cad::load_bytes(bytes).map(Arc::new).map_err(|e| e.text(!is_english()));
        self.cad.files.insert(ps.clone(), result.clone());
        let origin = match &result {
            Ok(d) => {
                let u = d.guess_unit_mm();
                let c = [(d.lo[0] + d.hi[0]) * 0.5 * u, (d.lo[1] + d.hi[1]) * 0.5 * u];
                c[0].abs().max(c[1].abs()) < 1.0e6
            }
            Err(_) => true,
        };
        self.cad_import = Some(ImportDlg { path: ps, result, unit: 0, origin, level: self.level(), halftone: true });
    }

    /// The file of linked drawing `i` was picked again.
    pub fn relink_cad(&mut self, i: usize, name: &str, path: Option<&Path>, bytes: &[u8]) {
        if i >= self.proj.underlays.len() {
            return;
        }
        let key = cad_key(name, path);
        match cad::load_bytes(bytes) {
            Ok(d) => {
                let old = self.proj.underlays[i].path.clone();
                self.cad.forget(&old);
                self.cad.forget(&key);
                self.cad.files.insert(key.clone(), Ok(Arc::new(d)));
                let u = &mut self.proj.underlays[i];
                u.path = key;
                u.name = display_name(name);
                self.dirty = true;
                self.status = format!("{} {}", t("도면을 다시 불러왔습니다:", "Reloaded the drawing:"), name);
            }
            Err(e) => self.status = e.text(!is_english()),
        }
    }

    /// Add the drawing from the open dialog to the project.
    pub fn confirm_cad_import(&mut self) {
        let Some(dlg) = self.cad_import.take() else { return };
        let Ok(d) = dlg.result.clone() else { return };
        let unit_mm = if dlg.unit == 0 { d.guess_unit_mm() } else { UNITS[dlg.unit].0 };
        let offset = if dlg.origin {
            [0.0, 0.0]
        } else {
            let c = self.plan_cam.center;
            [c.x as f64 - (d.lo[0] + d.hi[0]) * 0.5 * unit_mm, c.y as f64 - (d.lo[1] + d.hi[1]) * 0.5 * unit_mm]
        };
        let name = display_name(&dlg.path);
        let u = Underlay {
            path: dlg.path.clone(),
            name: name.clone(),
            level: dlg.level,
            unit_mm,
            offset,
            rot_deg: 0.0,
            visible: true,
            halftone: dlg.halftone,
            snap: true,
            hidden_layers: vec![],
        };
        self.proj.underlays.push(u);
        self.dirty = true;
        // show it: a plan of that level, zoomed to the drawing
        if self.level() != dlg.level {
            if let Some(vi) = self.proj.views.iter().position(|v| v.level == dlg.level && !v.ceiling) {
                self.cur_view = vi;
            }
        }
        self.cad_prepare();
        self.zoom_fit_underlay(self.proj.underlays.len() - 1);
        self.status = format!(
            "{} {} ({}, {} {}, {} {}). {}",
            t("CAD 도면을 링크했습니다:", "Linked CAD drawing:"),
            name,
            d.version,
            t("선", "lines"),
            thousands(d.segment_count()),
            t("문자", "texts"),
            thousands(d.texts.len()),
            t("덕트 도구(DT)로 도면 위에 그리면 선의 끝점·교차점에 스냅됩니다.", "Draw on it with the Duct tool (DT); it snaps to the drawing's ends and crossings.")
        );
    }

    pub fn zoom_fit_underlay(&mut self, i: usize) {
        let Some(u) = self.proj.underlays.get(i) else { return };
        let Some(p) = self.cad.placed(u) else { return };
        let rect = if self.plan_rect.is_positive() { self.plan_rect } else { Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)) };
        let w = (p.hi.x - p.lo.x).max(1000.0);
        let h = (p.hi.y - p.lo.y).max(1000.0);
        let s = ((rect.width() - 40.0) / w).min((rect.height() - 40.0) / h);
        self.plan_cam = PlanCam { center: p2((p.lo.x + p.hi.x) * 0.5, (p.lo.y + p.hi.y) * 0.5), scale: s.clamp(0.0005, 5.0) };
        self.plan_cam_init = true;
    }

    pub fn cad_windows(&mut self, ctx: &egui::Context) {
        self.cad_import_window(ctx);
        self.cad_manage_window(ctx);
    }

    fn cad_import_window(&mut self, ctx: &egui::Context) {
        let Some(dlg) = self.cad_import.as_mut() else { return };
        let mut open = true;
        let mut ok = false;
        let mut cancel = false;
        let levels: Vec<String> = self.proj.levels.iter().map(|l| l.name.clone()).collect();
        egui::Window::new(t("CAD 도면 링크", "Link CAD drawing"))
            .id(egui::Id::new("cad_import"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos([520.0, 220.0])
            .show(ctx, |ui| {
                ui.label(RichText::new(display_name(&dlg.path)).strong());
                ui.add_space(4.0);
                match &dlg.result {
                    Err(e) => {
                        ui.label(RichText::new(e).color(Color32::from_rgb(0xB0, 0x20, 0x20)));
                        ui.add_space(6.0);
                        if ui.button(t("닫기", "Close")).clicked() {
                            cancel = true;
                        }
                    }
                    Ok(d) => {
                        ui.label(
                            RichText::new(format!(
                                "{} · {} {} · {} {} · {} {}",
                                d.version,
                                t("레이어", "layers"),
                                d.layers.len(),
                                t("선", "lines"),
                                thousands(d.segment_count()),
                                t("문자", "texts"),
                                thousands(d.texts.len())
                            ))
                            .color(theme::TEXT_DIM),
                        );
                        if d.truncated {
                            ui.label(RichText::new(t("도면이 매우 커서 일부만 표시합니다.", "The drawing is very large; only part of it is shown.")).color(theme::TEXT_DIM));
                        }
                        ui.add_space(6.0);
                        egui::Grid::new("cad_import_grid").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                            ui.label(t("도면 단위", "Drawing units"));
                            let auto = format!(
                                "{} ({}: {})",
                                t("자동", "Auto"),
                                if d.unit_mm().is_some() { t("파일", "file") } else { t("추정", "guess") },
                                unit_label(d.guess_unit_mm())
                            );
                            let label = |i: usize| if i == 0 { auto.clone() } else { (if is_english() { UNITS[i].2 } else { UNITS[i].1 }).to_string() };
                            egui::ComboBox::from_id_salt("cad_unit").selected_text(label(dlg.unit)).width(190.0).show_ui(ui, |ui| {
                                for i in 0..UNITS.len() {
                                    ui.selectable_value(&mut dlg.unit, i, label(i));
                                }
                            });
                            ui.end_row();
                            ui.label(t("배치", "Placement"));
                            ui.vertical(|ui| {
                                ui.radio_value(&mut dlg.origin, true, t("CAD 원점 = 프로젝트 원점", "CAD origin at project origin"));
                                ui.radio_value(&mut dlg.origin, false, t("현재 화면 가운데", "Centre of the current view"));
                            });
                            ui.end_row();
                            ui.label(t("레벨", "Level"));
                            egui::ComboBox::from_id_salt("cad_level").selected_text(levels.get(dlg.level).cloned().unwrap_or_default()).width(190.0).show_ui(ui, |ui| {
                                for (i, n) in levels.iter().enumerate() {
                                    ui.selectable_value(&mut dlg.level, i, n);
                                }
                            });
                            ui.end_row();
                            ui.label(t("표시", "Display"));
                            ui.checkbox(&mut dlg.halftone, t("회색으로 흐리게 (하프톤)", "Grey halftone"));
                            ui.end_row();
                        });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.add(egui::Button::new(RichText::new(t("확인", "OK")).strong()).min_size(vec2(84.0, 24.0))).clicked() {
                                ok = true;
                            }
                            if ui.add(egui::Button::new(t("취소", "Cancel")).min_size(vec2(84.0, 24.0))).clicked() {
                                cancel = true;
                            }
                        });
                    }
                }
            });
        if ok {
            self.confirm_cad_import();
        } else if cancel || !open {
            self.cad_import = None;
        }
    }

    fn cad_manage_window(&mut self, ctx: &egui::Context) {
        if !self.cad_manage {
            return;
        }
        let mut open = true;
        let levels: Vec<String> = self.proj.levels.iter().map(|l| l.name.clone()).collect();
        let mut remove: Option<usize> = None;
        let mut reload: Option<usize> = None;
        let mut repick: Option<usize> = None;
        let mut fit: Option<usize> = None;
        let mut add = false;
        let mut changed = false;
        let infos: Vec<Result<Arc<CadDrawing>, String>> = self.proj.underlays.clone().iter().map(|u| self.cad.drawing(&u.path)).collect();
        let underlays = &mut self.proj.underlays;
        egui::Window::new(t("CAD 링크 관리", "Manage CAD links"))
            .id(egui::Id::new("cad_manage"))
            .open(&mut open)
            .resizable(true)
            .default_width(520.0)
            .default_pos([460.0, 160.0])
            .show(ctx, |ui| {
                if underlays.is_empty() {
                    ui.label(RichText::new(t("링크된 CAD 도면이 없습니다.", "No CAD drawings are linked.")).color(theme::TEXT_DIM));
                }
                egui::ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
                    for (i, u) in underlays.iter_mut().enumerate() {
                        let before = u.clone();
                        ui.group(|ui| {
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut u.visible, "");
                                ui.label(RichText::new(&u.name).strong());
                                match &infos[i] {
                                    Ok(d) => ui.label(RichText::new(format!("{} · {} {}", d.version, t("선", "lines"), thousands(d.segment_count()))).color(theme::TEXT_DIM)),
                                    Err(e) => ui.label(RichText::new(e).color(Color32::from_rgb(0xB0, 0x20, 0x20))),
                                };
                            });
                            egui::Grid::new(("cad_m", i)).num_columns(4).spacing([10.0, 4.0]).show(ui, |ui| {
                                ui.label(t("레벨", "Level"));
                                egui::ComboBox::from_id_salt(("cad_m_lvl", i)).selected_text(levels.get(u.level).cloned().unwrap_or_default()).width(110.0).show_ui(ui, |ui| {
                                    for (k, n) in levels.iter().enumerate() {
                                        ui.selectable_value(&mut u.level, k, n);
                                    }
                                });
                                ui.label(t("단위", "Units"));
                                egui::ComboBox::from_id_salt(("cad_m_unit", i)).selected_text(unit_label(u.unit_mm)).width(90.0).show_ui(ui, |ui| {
                                    for (v, ko, en) in UNITS.iter().skip(1) {
                                        ui.selectable_value(&mut u.unit_mm, *v, if is_english() { *en } else { *ko });
                                    }
                                });
                                ui.end_row();
                                ui.label(t("위치 X", "Position X"));
                                ui.add(egui::DragValue::new(&mut u.offset[0]).speed(10.0).suffix(" mm"));
                                ui.label("Y");
                                ui.add(egui::DragValue::new(&mut u.offset[1]).speed(10.0).suffix(" mm"));
                                ui.end_row();
                                ui.label(t("회전", "Rotation"));
                                ui.add(egui::DragValue::new(&mut u.rot_deg).speed(0.5).range(-360.0..=360.0).suffix("°"));
                                ui.checkbox(&mut u.halftone, t("하프톤", "Halftone"));
                                ui.checkbox(&mut u.snap, t("스냅", "Snap"));
                                ui.end_row();
                            });
                            ui.horizontal(|ui| {
                                if ui.button(t("줌 맞춤", "Zoom to drawing")).clicked() {
                                    fit = Some(i);
                                }
                                if !crate::platform::WEB && ui.button(t("다시 불러오기", "Reload")).clicked() {
                                    reload = Some(i);
                                }
                                if ui.button(t("파일 다시 선택", "Pick file again")).clicked() {
                                    repick = Some(i);
                                }
                                if ui.button(t("링크 제거", "Remove link")).clicked() {
                                    remove = Some(i);
                                }
                            });
                            if let Ok(d) = &infos[i] {
                                egui::CollapsingHeader::new(format!("{} ({})", t("레이어", "Layers"), d.layers.len())).id_salt(("cad_m_layers", i)).show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        if ui.small_button(t("모두 켜기", "All on")).clicked() {
                                            u.hidden_layers.clear();
                                        }
                                        if ui.small_button(t("모두 끄기", "All off")).clicked() {
                                            u.hidden_layers = d.layers.iter().map(|l| l.name.clone()).collect();
                                        }
                                    });
                                    egui::ScrollArea::vertical().id_salt(("cad_m_ls", i)).max_height(220.0).show(ui, |ui| {
                                        for l in &d.layers {
                                            let mut on = !u.hidden_layers.contains(&l.name);
                                            ui.horizontal(|ui| {
                                                let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
                                                ui.painter().rect_filled(r, 1.0, on_white(l.color));
                                                let label = if l.on { l.name.clone() } else { format!("{} ({})", l.name, t("CAD에서 꺼짐", "off in CAD")) };
                                                if ui.checkbox(&mut on, label).changed() {
                                                    if on {
                                                        u.hidden_layers.retain(|h| h != &l.name);
                                                    } else {
                                                        u.hidden_layers.push(l.name.clone());
                                                    }
                                                }
                                            });
                                        }
                                    });
                                });
                            }
                        });
                        if *u != before {
                            changed = true;
                        }
                    }
                });
                ui.add_space(4.0);
                if ui.button(t("CAD 도면 링크...", "Link CAD drawing...")).clicked() {
                    add = true;
                }
            });
        if changed {
            self.dirty = true;
        }
        if let Some(i) = reload {
            let path = self.proj.underlays[i].path.clone();
            self.cad.forget(&path);
        }
        if let Some(i) = remove {
            self.proj.underlays.remove(i);
            self.dirty = true;
        }
        if let Some(i) = fit {
            let lvl = self.proj.underlays[i].level;
            if self.level() != lvl {
                if let Some(vi) = self.proj.views.iter().position(|v| v.level == lvl && !v.ceiling) {
                    self.cur_view = vi;
                }
            }
            self.cad_prepare();
            self.zoom_fit_underlay(i);
        }
        if !open {
            self.cad_manage = false;
        }
        if let Some(i) = repick {
            self.pick_cad_again(i);
        }
        if add {
            self.link_cad();
        }
    }
}
