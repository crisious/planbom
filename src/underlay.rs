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

/// The bytes validated when resolving a design brief. Reloading a shared
/// desktop path later must not overwrite a placement's original identity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawingReferences(Vec<(Underlay, u64)>);

impl DrawingReferences {
    pub fn push(&mut self, drawing: Underlay, bytes: &[u8]) {
        self.0.push((drawing, drawing_hash(bytes)));
    }

    pub fn iter(&self) -> impl Iterator<Item = &Underlay> {
        self.0.iter().map(|(drawing, _)| drawing)
    }

    pub fn link_to(&self, proj: &mut crate::model::Project) {
        for (drawing, hash) in &self.0 {
            proj.bind_old_quantities(&drawing.name, drawing.level);
            proj.underlays.push(drawing.clone());
            let link = proj.underlays.last_mut().unwrap();
            link.run_file = Some((link.origin.clone(), *hash));
        }
    }
}

/// The same drawing may be linked several times. A project clone (including an
/// undo snapshot) shares the link token. Import and deserialization create new
/// tokens. Only the persistent fields participate in model equality.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DrawingLink {
    #[serde(flatten)]
    pub drawing: Underlay,
    /// Persistent identity for checked quantities. The request token below
    /// still expires on reload and on file replacement.
    #[serde(default, deserialize_with = "load_link_id", skip_serializing_if = "Option::is_none")]
    pub qty_source_id: Option<u64>,
    #[serde(skip)]
    token: Arc<()>,
    // A file picker request expires on reselect. This placement survives it.
    #[serde(skip)]
    pub(crate) placement: Arc<()>,
    // Which file occupies this placement for run undo. A real replacement
    // has a new origin. Undo restores the origin, never a picker token.
    #[serde(skip)]
    pub(crate) origin: Arc<()>,
    #[serde(skip)]
    run_file: Option<(Arc<()>, u64)>,
}

impl PartialEq for DrawingLink {
    fn eq(&self, other: &Self) -> bool {
        self.drawing == other.drawing && self.qty_source_id == other.qty_source_id
    }
}

impl std::ops::Deref for DrawingLink {
    type Target = Underlay;
    fn deref(&self) -> &Underlay { &self.drawing }
}

impl std::ops::DerefMut for DrawingLink {
    fn deref_mut(&mut self) -> &mut Underlay { &mut self.drawing }
}

// A link on a deleted floor can still be in the undo stack. Reserve
// identifiers on read, and do not recycle them while the app is running.
static LINK_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn load_link_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let id = Option::<u64>::deserialize(d)?;
    if let Some(n) = id.filter(|n| *n < (1 << 53)) {
        LINK_SERIAL.fetch_max(n, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(id)
}

impl DrawingLink {
    pub(crate) fn next_id() -> u64 {
        LINK_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
    }

    // File picker tokens never come back from history. Responses to the
    // previous file cannot be delivered to the replacement.
    pub(crate) fn restore_file(&mut self, key: &str, origin: &Arc<()>) {
        self.origin = origin.clone();
        self.path = key.to_owned();
        self.token = Arc::new(());
    }

    pub(crate) fn same_run_link(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.placement, &other.placement) && Arc::ptr_eq(&self.origin, &other.origin)
    }

    pub(crate) fn same_link(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.token, &other.token)
    }
}

/// Push a drawing to create a link. Move existing links intact on history replay.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(transparent)]
pub struct Underlays(Vec<DrawingLink>);

impl Underlays {
    pub fn push(&mut self, drawing: Underlay) {
        self.0.push(DrawingLink {
            drawing, qty_source_id: None, token: Arc::new(()),
            placement: Arc::new(()), origin: Arc::new(()), run_file: None,
        });
    }

    fn find_token(&self, token: &Arc<()>) -> Option<usize> {
        self.iter().position(|link| Arc::ptr_eq(&link.token, token))
    }
}

impl std::ops::Deref for Underlays {
    type Target = Vec<DrawingLink>;
    fn deref(&self) -> &Self::Target { &self.0 }
}

impl std::ops::DerefMut for Underlays {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
}

impl IntoIterator for Underlays {
    type Item = DrawingLink;
    type IntoIter = std::vec::IntoIter<DrawingLink>;
    fn into_iter(self) -> Self::IntoIter { self.0.into_iter() }
}

impl<const N: usize> PartialEq<[DrawingLink; N]> for Underlays {
    fn eq(&self, other: &[DrawingLink; N]) -> bool { self.0 == *other }
}

fn yes() -> bool {
    true
}

impl Underlay {
    /// The original name is kept for quantity attribution and file display.
    pub(crate) fn label(&self) -> String {
        if let Some((id, _)) = self.path.strip_prefix("web:cad/").and_then(|s| s.split_once('/')) {
            return format!("{} [{}]", self.name, id.chars().take(6).collect::<String>());
        }
        self.name.clone()
    }

    fn key(&self) -> String {
        format!("{}|{}|{}|{}|{}", self.path, self.unit_mm, self.offset[0], self.offset[1], self.rot_deg)
    }
    pub fn to_world(&self, q: [f64; 2]) -> P2 {
        let (s, c) = self.rot_deg.to_radians().sin_cos();
        let (x, y) = (q[0] * self.unit_mm, q[1] * self.unit_mm);
        p2((self.offset[0] + x * c - y * s) as f32, (self.offset[1] + x * s + y * c) as f32)
    }
    /// Make the drawing `k` times larger; the model point `keep` stays where it is.
    pub fn rescale(&mut self, keep: P2, k: f64) {
        self.unit_mm *= k;
        let a = [keep.x as f64, keep.y as f64];
        for i in 0..2 {
            self.offset[i] = a[i] - (a[i] - self.offset[i]) * k;
        }
    }
}

const CAD_FILTER: crate::platform::Filter = ("AutoCAD DWG, DXF", &["dwg", "dxf", "DWG", "DXF"]);

/// Cache key of a drawing: its path on the desktop, "web:<name>" for a browser upload.
pub(crate) fn cad_key(name: &str, path: Option<&Path>) -> String {
    match path {
        Some(p) => p.to_string_lossy().to_string(),
        None => format!("web:{name}"),
    }
}

fn drawing_hash(bytes: &[u8]) -> u64 {
    use std::hash::Hasher;
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    hash.write(bytes);
    hash.finish()
}

/// Browsers expose no path. Key both parsed and placed geometry by the
/// uploaded contents as well as the name. Old web:name entries remain readable.
fn drawing_key(name: &str, path: Option<&Path>, bytes: &[u8]) -> String {
    if path.is_some() {
        return cad_key(name, path);
    }
    format!("web:cad/{:016x}/{name}", drawing_hash(bytes))
}

/// Unit choices offered when linking: (mm per unit, label). 0 = from the file / guessed.
pub(crate) const UNITS: [(f64, &str, &str); 6] = [
    (0.0, "자동", "Auto"),
    (1.0, "mm", "mm"),
    (10.0, "cm", "cm"),
    (1000.0, "m", "m"),
    (25.4, "인치", "inch"),
    (304.8, "피트", "feet"),
];

pub(crate) fn unit_label(mm: f64) -> String {
    for (v, ko, en) in UNITS.iter().skip(1) {
        if (v - mm).abs() < 1e-9 {
            return if is_english() { en.to_string() } else { ko.to_string() };
        }
    }
    format!("{mm} mm")
}

/// A typed length in millimetres: "3600", "3,600 mm", "3.6m", "360 cm", "12'-6\"".
pub fn parse_len(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', "").replace(['′', '’'], "'").replace(['″', '”'], "\"").to_lowercase();
    let num = |q: &str| q.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0);
    if let Some((ft, rest)) = s.split_once('\'') {
        let inch = rest.trim_matches(|c: char| c == '"' || c == '-' || c == ' ');
        return Some(num(ft)? * 304.8 + if inch.is_empty() { 0.0 } else { num(inch)? * 25.4 });
    }
    for (unit, k) in [("mm", 1.0), ("cm", 10.0), ("m", 1000.0), ("\"", 25.4)] {
        if let Some(q) = s.strip_suffix(unit) {
            return num(q).map(|v| v * k);
        }
    }
    num(&s)
}

/// The factor nearest to `k` among those that a wrong unit or a printed scale leave behind,
/// if it is not further off than `part` (0.01 = 1%), and what it means.
fn factor_near(k: f64, part: f64) -> Option<(f64, String)> {
    let named = [
        (1.0, t("이미 실제 크기인 도면", "already at its real size")),
        (25.4, t("인치로 그린 도면", "drawn in inches")),
        (304.8, t("피트로 그린 도면", "drawn in feet")),
        (1000.0, t("m로 그린 도면", "drawn in metres")),
        (10.0, t("cm로 그린 도면", "drawn in centimetres")),
        (0.1, t("cm가 아니라 mm로 그린 도면", "drawn in millimetres, not centimetres")),
        (0.001, t("m가 아니라 mm로 그린 도면", "drawn in millimetres, not metres")),
        (1.0 / 25.4, t("인치가 아니라 mm로 그린 도면", "drawn in millimetres, not inches")),
        (1.0 / 304.8, t("피트가 아니라 mm로 그린 도면", "drawn in millimetres, not feet")),
    ];
    let off = |v: f64| (k / v - 1.0).abs();
    let scales = [20.0, 30.0, 40.0, 50.0, 60.0, 100.0, 150.0, 200.0, 250.0, 300.0, 500.0, 600.0];
    let all = named.iter().map(|(v, n)| (*v, n.to_string())).chain(scales.iter().map(|v| (*v, format!("1:{v} {}", t("축척으로 줄여 그린 도면", "scale drawing")))));
    all.filter(|f| off(f.0) < part).min_by(|a, b| off(a.0).total_cmp(&off(b.0)))
}

/// The factor that was surely meant by two points picked with care.
fn known_factor(k: f64) -> Option<(f64, String)> {
    factor_near(k, 0.012)
}

/// "× 25.4", "÷ 304.8"
fn factor_text(k: f64) -> String {
    if k >= 1.0 {
        format!("× {}", (k * 10_000.0).round() / 10_000.0)
    } else {
        format!("÷ {}", (10_000.0 / k).round() / 10_000.0)
    }
}

/// The usual factor close to `k` (inches, 1:50, ...), else `k` itself.
pub fn usual_factor(k: f64) -> f64 {
    known_factor(k).map_or(k, |f| f.0)
}

/// "48.00 × 20.00 m"
fn size_label(size: [f64; 2], mm: f64) -> String {
    let f = |v: f64| {
        let m = v * mm / 1000.0;
        if m >= 1000.0 { format!("{m:.0}") } else if m >= 1.0 { format!("{m:.2}") } else { format!("{m:.3}") }
    };
    format!("{} × {} m", f(size[0]), f(size[1]))
}

pub(crate) fn thousands(n: usize) -> String {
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

    /// Boxes around the writing that is shown at `px` pixels per millimetre.
    fn words(&self, u: &Underlay, px: f32, out: &mut Vec<(P2, P2)>) {
        let hidden = self.hidden(u);
        // a little below the size from which it is drawn: `px` goes in steps
        for tx in self.texts.iter().filter(|x| x.h * px >= 3.2 && !hidden.get(x.layer as usize).copied().unwrap_or(false)).take(20_000) {
            let size = p2(crate::tags::letters(&tx.s) * tx.h * 1.2, tx.h * 1.3);
            let x0 = -size.x * [0.0, 0.5, 1.0][tx.ha.min(2) as usize];
            let y0 = -size.y * [0.2, 0.0, 0.5, 1.0][tx.va.min(3) as usize];
            let q = [p2(x0, y0), p2(x0 + size.x, y0), p2(x0 + size.x, y0 + size.y), p2(x0, y0 + size.y)];
            out.push(crate::tags::around(&q.map(|c| tx.p + c.rotate_about(p2(0.0, 0.0), tx.rot))));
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

/// Marks a drawing that comes with the program (`examples::builtin`).
pub const BUILTIN: &str = "builtin:";

/// File name shown for a link key ("web:" marks a drawing uploaded in a browser).
pub fn display_name(key: &str) -> String {
    let k = key.strip_prefix("web:").or_else(|| key.strip_prefix(BUILTIN)).unwrap_or(key);
    k.rsplit(['/', '\\']).next().unwrap_or(k).to_string()
}

impl CadCache {
    pub fn drawing(&mut self, path: &str) -> Result<Arc<CadDrawing>, String> {
        self.files
            .entry(path.to_string())
            .or_insert_with(|| {
                if let Some(name) = path.strip_prefix(BUILTIN) {
                    // an example drawing: always at hand, in the browser too
                    let data = crate::examples::builtin(name).ok_or_else(|| t("이 버전에는 없는 예제 도면입니다.", "This example drawing is not in this version.").to_string())?;
                    cad::load_bytes(&data).map(Arc::new).map_err(|e| e.text(!is_english()))
                } else if crate::platform::WEB || path.starts_with("web:") {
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
    /// index into `SCALES`
    scale: usize,
    origin: bool,
    pub(crate) level: usize,
    halftone: bool,
}

/// Drawing scales offered when linking (1:n); 1 = drawn in real size.
const SCALES: [u32; 9] = [1, 10, 20, 30, 50, 60, 100, 200, 500];

impl ImportDlg {
    /// The picked file could be read.
    pub fn is_ok(&self) -> bool {
        self.result.is_ok()
    }
    /// Millimetres of the building per drawing unit, as chosen.
    fn unit_mm(&self, d: &CadDrawing) -> f64 {
        let u = if self.unit == 0 { d.unit.mm } else { UNITS[self.unit].0 };
        u * SCALES[self.scale] as f64
    }
}

/// Each open document owns its pending reads. These never enter snapshots.
/// A newer chooser supersedes only the request for that same link, even if
/// the newer chooser is cancelled. An abandoned chooser costs at most one slot.
#[derive(Default)]
pub(crate) struct FileRequests {
    pub open: Option<usize>,
    pub import: Option<usize>,
    relinks: HashMap<usize, Arc<()>>,
}

impl FileRequests {
    fn next() -> usize {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    pub fn start_open(&mut self) -> usize {
        let id = Self::next();
        self.open = Some(id);
        id
    }
}

impl App {
    /// Browser uploads cannot be read back from disk. Keep a drawing that
    /// another link, an open dialog, or either history stack can still reach.
    pub(crate) fn prune_uploads(&mut self) {
        use crate::model::UndoEntry;
        // Most edits have no orphan candidates. Do not walk 200 snapshots to
        // rediscover files already in the current project or its import dialog.
        let mut pending: HashSet<&str> = self.cad.files.keys().map(String::as_str)
            .filter(|key| key.starts_with("web:")).collect();
        if pending.is_empty() {
            return;
        }
        if let Some(d) = &self.cad_import {
            pending.remove(d.path.as_str());
        }
        for u in self.proj.underlays.iter() {
            pending.remove(u.path.as_str());
        }
        for step in self.undo_stack.iter().rev().chain(self.redo_stack.iter().rev()) {
            if pending.is_empty() {
                return;
            }
            let links = match step {
                UndoEntry::Elements(..) => continue,
                UndoEntry::Quantity(edit) => {
                    if let Some((a, b)) = edit.upload_paths() {
                        pending.remove(a);
                        pending.remove(b);
                    }
                    continue;
                }
                UndoEntry::Whole(p, ..) => &p.underlays,
                UndoEntry::Model(m) => {
                    for (_, u) in &m.own.underlays {
                        pending.remove(u.path.as_str());
                    }
                    &m.underlays
                }
            };
            for u in links.iter() {
                pending.remove(u.path.as_str());
            }
        }
        let gone: Vec<_> = pending.into_iter().map(str::to_owned).collect();
        for key in gone {
            self.cad.forget(&key);
        }
    }

    pub(crate) fn start_cad_relink(&mut self, i: usize) -> Option<usize> {
        let link = self.proj.underlays.get(i)?;
        let id = FileRequests::next();
        self.file_requests.relinks.retain(|_, token| !Arc::ptr_eq(token, &link.token));
        self.file_requests.relinks.insert(id, link.token.clone());
        Some(id)
    }

    pub(crate) fn finish_cad_relink(&mut self, id: usize, name: &str, path: Option<&Path>, bytes: &[u8]) {
        let Some(token) = self.file_requests.relinks.remove(&id) else { return };
        let Some(i) = self.proj.underlays.find_token(&token) else { return };
        self.relink_cad(i, name, path, bytes);
    }
}

/// Keep the two windows on their own links across list edits. The scale
/// rollback carries its own token, independent of either window's selection.
pub(crate) struct DrawingPicks([Option<Arc<()>>; 2]);

impl App {
    pub(crate) fn drawing_picks(&self) -> DrawingPicks {
        let at = |i| self.proj.underlays.get(i).map(|link: &DrawingLink| link.token.clone());
        DrawingPicks([at(self.cadqty.which), at(self.cad_scale.which)])
    }

    pub(crate) fn follow_drawings(&mut self, old: DrawingPicks) {
        let links = &self.proj.underlays;
        // Once removed, a link cannot receive the old response even after undo.
        self.file_requests.relinks.retain(|_, token| links.find_token(token).is_some());
        let [qty, scale] = old.0.map(|pick| links.find_token(&pick?));
        let back = self.cad_scale.back.take().filter(|(token, ..)| links.find_token(token).is_some());
        if let Some(i) = qty {
            self.cadqty.which = i;
        } else {
            self.cadqty = Default::default();
        }
        if let Some(i) = scale {
            self.cad_scale.which = i;
        } else {
            self.cad_scale = Default::default();
        }
        self.cad_scale.back = back;
    }

    pub(crate) fn unlink_cad(&mut self, i: usize) {
        let picks = self.drawing_picks();
        let u = &self.proj.underlays[i];
        self.proj.bind_old_quantities(&u.name.clone(), u.level);
        // A duplicate ID must not become evidence for the last link left.
        if let Some(id) = self.proj.underlays[i].qty_source_id {
            self.proj.separate_collision(id);
        }
        self.proj.underlays.remove(i);
        self.last_edit = None;
        self.follow_drawings(picks);
        self.prune_uploads();
        self.dirty = true;
    }
}

/// "Set scale": one known length gives a linked drawing its real size.
#[derive(Default)]
pub struct CadScaleUi {
    pub open: bool,
    /// linked drawing (index into `Project::underlays`)
    pub which: usize,
    /// real distance between the two points, as typed
    pub real: String,
    /// keep the measured factor even when it is close to a usual one
    pub as_measured: bool,
    /// unit and place before the last change
    back: Option<(Arc<()>, f64, [f64; 2])>,
    pub msg: String,
}

// ---------------------------------------------------------------------------
// App integration
// ---------------------------------------------------------------------------

impl App {
    /// Open "set scale" for the drawing of this level and start picking two points.
    pub fn open_cad_scale(&mut self) {
        let lvl = self.level();
        if let Some(i) = self.proj.underlays.iter().position(|u| u.level == lvl && u.visible) {
            self.cad_scale.which = i;
        } else if let Some(u) = self.proj.underlays.first() {
            // the drawing is on another level: go there
            let l = u.level;
            self.cad_scale.which = 0;
            self.proj.underlays[0].visible = true;
            if let Some(v) = self.proj.views.iter().position(|v| v.level == l && !v.ceiling) {
                self.cur_view = v;
                self.plan_cam_init = false;
            }
        }
        self.cad_scale.open = true;
        self.cad_scale.msg.clear();
        if !self.proj.underlays.is_empty() {
            self.set_tool(crate::app::Tool::Measure);
        }
    }

    /// How much larger the drawing has to become, from the two points and the typed length.
    /// A usual factor (inches, 1:50, ...) close to it is taken exactly.
    pub fn cad_scale_factor(&self) -> Option<(f64, Option<String>)> {
        let (a, b) = self.measure?;
        let drawn = (b.x as f64 - a.x as f64).hypot(b.y as f64 - a.y as f64);
        let real = parse_len(&self.cad_scale.real).filter(|v| *v > 0.0)?;
        if drawn < 1e-3 {
            return None;
        }
        let k = real / drawn;
        match known_factor(k).filter(|_| !self.cad_scale.as_measured) {
            Some((v, name)) => Some((v, Some(name))),
            None => Some((k, None)),
        }
    }

    /// A usual factor that is only roughly what was picked: worth asking about.
    pub fn cad_scale_hint(&self) -> Option<(f64, String)> {
        match self.cad_scale_factor() {
            Some((k, None)) => factor_near(k, 0.07),
            _ => None,
        }
    }

    pub fn apply_cad_scale(&mut self) {
        if let Some((k, _)) = self.cad_scale_factor() {
            self.scale_cad_by(k);
        }
    }

    pub fn scale_cad_by(&mut self, k: f64) {
        let Some((a, b)) = self.measure else { return };
        let i = self.cad_scale.which;
        let Some(u) = self.proj.underlays.get_mut(i) else { return };
        self.cad_scale.back = Some((u.token.clone(), u.unit_mm, u.offset));
        u.rescale(a, k);
        let path = u.path.clone();
        let mm = u.unit_mm;
        self.measure = Some((a, a + (b - a) * k as f32));
        self.dirty = true;
        self.cad_prepare();
        self.zoom_fit_underlay(i);
        let size = self.cad.drawing(&path).map(|d| size_label(d.size(), mm)).unwrap_or_default();
        self.cad_scale.msg = format!("{} {}", t("축척을 맞췄습니다. 도면 크기:", "Scale set. Drawing size:"), size);
        self.status = self.cad_scale.msg.clone();
    }

    /// Put the drawing back to the size it had before "set scale".
    pub fn undo_cad_scale(&mut self) {
        let Some((token, mm, offset)) = self.cad_scale.back.take() else { return };
        let Some(i) = self.proj.underlays.find_token(&token) else { return };
        let Some(u) = self.proj.underlays.get_mut(i) else { return };
        let k = (mm / u.unit_mm) as f32;
        (u.unit_mm, u.offset) = (mm, offset);
        self.measure = self.measure.map(|(a, b)| (a, a + (b - a) * k));
        self.dirty = true;
        self.cad_prepare();
        self.zoom_fit_underlay(i);
        self.cad_scale.msg = t("처음 크기로 되돌렸습니다.", "Back to the size it had.").into();
        self.status = self.cad_scale.msg.clone();
    }

    fn cad_scale_window(&mut self, ctx: &egui::Context) {
        if !self.cad_scale.open {
            return;
        }
        enum Act {
            Link,
            Pick,
            Apply,
            By(f64),
            Back,
            Which(usize),
        }
        let mut act: Option<Act> = None;
        let mut open = true;
        let names: Vec<String> = self.proj.underlays.iter().map(|u| format!("{} · {}", u.label(), self.proj.level_name(u.level))).collect();
        self.cad_scale.which = self.cad_scale.which.min(names.len().saturating_sub(1));
        let now = self.proj.underlays.get(self.cad_scale.which).map(|u| (u.path.clone(), u.unit_mm));
        let size = now.as_ref().and_then(|(p, _)| self.cad.drawing(p).ok()).map(|d| d.size());
        let factor = self.cad_scale_factor();
        let hint = self.cad_scale_hint();
        let drawn = self.measure.map(|(a, b)| a.dist(b));
        let picking = self.tool == crate::app::Tool::Measure;
        let picked = self.pts.len();
        let mut marks: Vec<(&'static str, Rect)> = vec![];
        let at = self.beside_plan(424.0);
        let st = &mut self.cad_scale;
        egui::Window::new(t("도면 축척 맞추기", "Set the drawing's scale")).id(egui::Id::new("cad_scale")).open(&mut open).collapsible(false).resizable(false).default_pos(at).default_width(380.0).show(ctx, |ui| {
            ui.set_max_width(400.0);
            let Some((_, mm)) = &now else {
                ui.label(t("먼저 DWG/DXF 도면을 링크해 주세요.", "Link a DWG/DXF drawing first."));
                if crate::aibom::icon_button(ui, crate::icons::Icon::LinkCad, true, t("CAD 도면 링크...", "Link CAD drawing..."), true, vec2(0.0, 28.0)).clicked() {
                    act = Some(Act::Link);
                }
                return;
            };
            ui.horizontal(|ui| {
                ui.label(t("도면", "Drawing"));
                egui::ComboBox::from_id_salt("cadscale_pick").selected_text(names.get(st.which).cloned().unwrap_or_default()).width(290.0).show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        if ui.selectable_label(i == st.which, n).clicked() {
                            act = Some(Act::Which(i));
                        }
                    }
                });
            });
            if let Some(z) = size {
                ui.label(RichText::new(format!("{} {}", t("지금 크기:", "Size now:"), size_label(z, *mm))).color(theme::TEXT_DIM));
            }
            ui.separator();
            let step = |ui: &mut egui::Ui, n: &str, s: &str| {
                ui.horizontal(|ui| {
                    theme::step_mark(ui, n);
                    ui.label(RichText::new(s).strong());
                });
            };
            step(ui, "1", t("평면에서 실제 길이를 아는 두 점을 찍으세요", "Pick two points whose real distance you know"));
            ui.horizontal(|ui| {
                ui.add_space(20.0);
                let s = match drawn {
                    Some(d) => format!("{} {} mm", t("도면에서 잰 길이:", "Measured in the drawing:"), if d >= 100.0 { crate::model::fmt_len(d) } else { format!("{d:.2}") }),
                    None if !picking => t("측정 도구가 꺼져 있습니다.", "The measure tool is off.").into(),
                    None if picked == 1 => t("두 번째 점을 찍으세요. 선 끝에 붙습니다.", "Now the second point. It snaps to line ends.").into(),
                    None => t("벽 끝, 기둥 중심선, 치수선의 양 끝이 좋습니다.", "Wall ends, grid lines or a dimension's ends work well.").into(),
                };
                ui.label(RichText::new(s).color(if drawn.is_some() { theme::TEXT } else { theme::TEXT_DIM }));
                if (drawn.is_some() || !picking) && ui.small_button(t("다시 찍기", "Pick again")).clicked() {
                    act = Some(Act::Pick);
                }
            });
            ui.add_space(4.0);
            step(ui, "2", t("그 두 점의 실제 길이를 입력하세요", "Type the real distance"));
            ui.horizontal(|ui| {
                ui.add_space(20.0);
                let r = ui.add(egui::TextEdit::singleline(&mut st.real).desired_width(120.0).hint_text("6000, 6m"));
                marks.push(("cadscale_real", r.rect));
                let v = parse_len(&st.real);
                ui.label(
                    RichText::new(match v {
                        Some(v) => format!("= {} mm", crate::model::fmt_len(v as f32)),
                        None if st.real.trim().is_empty() => t("mm 또는 6m, 600cm처럼", "mm, or like 6m, 600cm").into(),
                        None => t("숫자로 입력해 주세요", "Please type a number").into(),
                    })
                    .color(theme::TEXT_DIM),
                );
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && factor.is_some() {
                    act = Some(Act::Apply);
                }
            });
            ui.add_space(4.0);
            match &factor {
                Some((k, _)) if (k - 1.0).abs() < 0.0005 => {
                    ui.label(RichText::new(t("✔ 도면 크기가 실제와 맞습니다.", "✔ The drawing already has its real size.")).color(Color32::from_rgb(0x1E, 0x7A, 0x3A)));
                }
                Some((k, name)) => {
                    let z = size.map(|z| size_label(z, mm * k)).unwrap_or_default();
                    ui.label(RichText::new(format!("{}  →  {} {z}", factor_text(*k), t("도면 크기", "drawing size"))).strong());
                    if let Some(n) = name {
                        ui.label(RichText::new(format!("{} {}", n, t("비율로 정확히 맞춥니다.", "- the exact factor is used."))).color(theme::TEXT_DIM));
                    }
                    if let (Some((v, n)), false) = (&hint, st.as_measured) {
                        // the points were a little off: ask instead of scaling to an odd number
                        egui::Frame::new().fill(Color32::from_rgb(0xFF, 0xF6, 0xDC)).stroke(Stroke::new(1.0, Color32::from_rgb(0xE6, 0xC8, 0x78))).corner_radius(3.0).inner_margin(6.0).show(ui, |ui| {
                            ui.label(format!("{} {} ({})", t("비슷한 비율:", "Close to:"), n, factor_text(*v)));
                            let z = size.map(|z| size_label(z, mm * v)).unwrap_or_default();
                            let r = ui.button(if (v - 1.0).abs() < 1e-9 { t("지금 크기 그대로 두기", "Leave the size as it is").to_string() } else { format!("{}  →  {z}", t("이 비율로 맞추기", "Use this factor")) });
                            marks.push(("cadscale_near", r.rect));
                            if r.clicked() {
                                act = Some(Act::By(*v));
                            }
                        });
                    }
                }
                None => {}
            }
            if factor.is_some() || st.as_measured {
                ui.checkbox(&mut st.as_measured, t("찍은 길이 그대로 쓰기 (비율을 반올림하지 않음)", "Use exactly what I picked (do not round the factor)"));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let can = factor.as_ref().is_some_and(|(k, _)| (k - 1.0).abs() >= 0.0005);
                let r = crate::aibom::icon_button(ui, crate::icons::Icon::CadScale, can, t("축척 맞추기", "Set the scale"), true, vec2(130.0, 28.0));
                marks.push(("cadscale_apply", r.rect));
                if r.clicked() {
                    act = Some(Act::Apply);
                }
                let r = ui.add_enabled(st.back.is_some(), egui::Button::new(t("되돌리기", "Undo")).min_size(vec2(80.0, 28.0)));
                marks.push(("cadscale_back", r.rect));
                if r.clicked() {
                    act = Some(Act::Back);
                }
            });
            if !st.msg.is_empty() {
                ui.label(RichText::new(&st.msg).color(Color32::from_rgb(0x1E, 0x7A, 0x3A)));
            }
            ui.label(RichText::new(t("이미 모델로 만든 벽·덕트의 크기는 바뀌지 않으니, 모델로 만들기 전에 맞추세요.", "Walls and ducts already built keep their size, so set the scale before building the model.")).small().color(theme::TEXT_DIM));
        });
        for (k, r) in marks {
            self.marks.insert(k, r);
        }
        if !open {
            self.cad_scale.open = false;
            if self.tool == crate::app::Tool::Measure {
                self.set_tool(crate::app::Tool::Select);
            }
        }
        match act {
            None => {}
            Some(Act::Link) => self.link_cad(),
            Some(Act::Pick) => {
                self.set_tool(crate::app::Tool::Measure);
                self.cad_scale.msg.clear();
            }
            Some(Act::Apply) => self.apply_cad_scale(),
            Some(Act::By(k)) if (k - 1.0).abs() < 1e-9 => self.cad_scale.msg = t("도면 크기를 그대로 두었습니다.", "The drawing keeps its size.").into(),
            Some(Act::By(k)) => self.scale_cad_by(k),
            Some(Act::Back) => self.undo_cad_scale(),
            Some(Act::Which(i)) => {
                self.cad_scale.which = i;
                self.cad_scale.msg.clear();
                self.show_underlay(i);
                self.set_tool(crate::app::Tool::Measure);
            }
        }
    }

    /// Where a window about the plan opens: left of the plan, over the 3D view, so that what
    /// it marks in the plan stays in sight.
    pub fn beside_plan(&self, width: f32) -> Pos2 {
        let r = self.plan_rect;
        if r.is_positive() {
            pos2((r.left() - width - 16.0).max(12.0), r.top() + 30.0)
        } else {
            pos2(330.0, 190.0)
        }
    }

    /// Go to the plan of a linked drawing and frame it.
    pub fn show_underlay(&mut self, i: usize) {
        let Some(u) = self.proj.underlays.get_mut(i) else { return };
        u.visible = true;
        let lvl = u.level;
        if self.level() != lvl {
            if let Some(vi) = self.proj.views.iter().position(|v| v.level == lvl && !v.ceiling) {
                self.cur_view = vi;
            }
        }
        self.cad_prepare();
        self.zoom_fit_underlay(i);
    }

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
        self.proj.underlays.iter().filter(move |u| u.visible && u.level == lvl).filter_map(|u| self.cad.placed(u).map(|p| (&u.drawing, p)))
    }

    pub fn draw_underlays(&self, painter: &Painter, rect: Rect) {
        for (u, p) in self.level_underlays() {
            p.draw(painter, rect, &self.plan_cam, u);
        }
    }

    /// What is linked and shown on this level, for noticing changes.
    pub fn underlay_stamp(&self) -> String {
        self.level_underlays().map(|(u, _)| format!("{}{:?};", u.key(), u.hidden_layers)).collect()
    }

    /// Boxes around the writing in the drawings of this level.
    pub fn underlay_words(&self, px: f32) -> Vec<(P2, P2)> {
        let mut out = vec![];
        for (u, p) in self.level_underlays() {
            p.words(u, px, &mut out);
        }
        out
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
        let id = FileRequests::next();
        self.file_requests.import = Some(id);
        if let Some(r) = crate::platform::pick(crate::platform::Purpose::ImportCad(id), t("CAD 도면 링크", "Link CAD drawing"), CAD_FILTER) {
            self.file_opened(r);
        }
    }

    /// Pick the file of linked drawing `i` again (moved file, or a new browser session).
    pub fn pick_cad_again(&mut self, i: usize) {
        let Some(id) = self.start_cad_relink(i) else { return };
        if let Some(r) = crate::platform::pick(crate::platform::Purpose::CadRelink(id), t("CAD 도면 다시 선택", "Pick the CAD drawing again"), CAD_FILTER) {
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
        let ps = drawing_key(name, path, bytes);
        self.cad.forget(&ps);
        let result = cad::load_bytes(bytes).map(Arc::new).map_err(|e| e.text(!is_english()));
        self.cad.files.insert(ps.clone(), result.clone());
        let origin = match &result {
            Ok(d) => {
                let u = d.unit.mm;
                let c =[(d.lo[0] + d.hi[0]) * 0.5 * u, (d.lo[1] + d.hi[1]) * 0.5 * u];
                c[0].abs().max(c[1].abs()) < 1.0e6
            }
            Err(_) => true,
        };
        self.cad_import = Some(ImportDlg { path: ps, result, unit: 0, scale: 0, origin, level: self.level(), halftone: true });
        self.prune_uploads();
    }

    /// The file of linked drawing `i` was picked again.
    pub fn relink_cad(&mut self, i: usize, name: &str, path: Option<&Path>, bytes: &[u8]) {
        if i >= self.proj.underlays.len() {
            return;
        }
        let key = drawing_key(name, path, bytes);
        match cad::load_bytes(bytes) {
            Ok(d) => {
                // Another link or an undo step may still use the old cached drawing.
                self.cad.forget(&key);
                self.cad.files.insert(key.clone(), Ok(Arc::new(d)));
                let picks = self.drawing_picks();
                let label = display_name(name);
                let link = &mut self.proj.underlays[i];
                let level = link.level;
                // Only an explicit, successfully parsed replacement claims the
                // run's link. A refresh and a repick on a peer share the cache
                // but neither is a decision about this placement. The old
                // bytes at this same path cannot be restored by a path edit.
                if path.is_some() && link.path == key && link.name == label
                    && link.run_file.as_ref().is_some_and(|(origin, hash)|
                        Arc::ptr_eq(origin, &link.origin) && *hash != drawing_hash(bytes))
                {
                    link.origin = Arc::new(());
                    self.redo_stack.clear();
                }
                self.edit_cad_source(i, label, level, Some(key));
                let u = &mut self.proj.underlays[i];
                self.last_edit = None;
                u.token = Arc::new(());
                self.follow_drawings(picks);
                self.prune_uploads();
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
        let unit_mm = dlg.unit_mm(&d);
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
        self.proj.bind_old_quantities(&u.name, u.level);
        self.proj.underlays.push(u);
        self.last_edit = None;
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
        self.cad_scale_window(ctx);
    }

    fn cad_import_window(&mut self, ctx: &egui::Context) {
        let Some(dlg) = self.cad_import.as_mut() else { return };
        let mut open = true;
        let mut ok = false;
        let mut build = false;
        let mut cancel = false;
        let mut build_rect = Rect::NOTHING;
        let levels: Vec<String> = self.proj.levels.iter().map(|l| l.name.clone()).collect();
        let result = dlg.result.clone();
        egui::Window::new(t("CAD 도면 링크", "Link CAD drawing"))
            .id(egui::Id::new("cad_import"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos([520.0, 220.0])
            .show(ctx, |ui| {
                ui.label(RichText::new(display_name(&dlg.path)).strong());
                ui.add_space(4.0);
                match &result {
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
                                if d.unit.from_file { t("파일", "file") } else { t("추정", "guess") },
                                unit_label(d.unit.mm)
                            );
                            let label = |i: usize| if i == 0 { auto.clone() } else { (if is_english() { UNITS[i].2 } else { UNITS[i].1 }).to_string() };
                            egui::ComboBox::from_id_salt("cad_unit").selected_text(label(dlg.unit)).width(190.0).show_ui(ui, |ui| {
                                for i in 0..UNITS.len() {
                                    ui.selectable_value(&mut dlg.unit, i, label(i));
                                }
                            });
                            ui.end_row();
                            ui.label(t("축척", "Scale"));
                            let sc = |i: usize| if SCALES[i] == 1 { t("1:1 (실제 크기로 그린 도면)", "1:1 (drawn in real size)").to_string() } else { format!("1:{}", SCALES[i]) };
                            egui::ComboBox::from_id_salt("cad_scale_pick").selected_text(sc(dlg.scale)).width(190.0).show_ui(ui, |ui| {
                                for i in 0..SCALES.len() {
                                    ui.selectable_value(&mut dlg.scale, i, sc(i));
                                }
                            });
                            ui.end_row();
                            ui.label(t("실제 크기", "Real size"));
                            ui.label(RichText::new(size_label(d.size(), dlg.unit_mm(d))).strong()).on_hover_text(t("건물 크기와 다르면 단위나 축척을 바꾸세요. 링크한 뒤 '축척 맞추기'로 재서 맞출 수도 있습니다.", "If this is not the size of the building, change the units or the scale. 'Set Scale' can also measure it after linking."));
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
                        ui.scope(|ui| {
                            ui.set_max_width(400.0);
                            if let (Some(says), 0) = (d.unit.file_says, dlg.unit) {
                                let s = if is_english() {
                                    format!("The file says {}, but its lettering only fits {}. Check the real size above.", unit_label(says), unit_label(d.unit.mm))
                                } else {
                                    format!("파일에는 '{}'로 적혀 있지만 글자 크기가 맞지 않아 '{}'로 읽었습니다. 위의 실제 크기를 확인하세요.", unit_label(says), unit_label(d.unit.mm))
                                };
                                ui.label(RichText::new(s).color(Color32::from_rgb(0x9A, 0x5A, 0x00)));
                            }
                            if let (Some(p), 0) = (d.paper, dlg.scale) {
                                let s = if is_english() {
                                    format!("Drawn on an {p} sheet. A schematic can stay as it is; for a floor plan pick the scale written on it.")
                                } else {
                                    format!("{p} 용지 크기로 그린 도면입니다. 계통도면 그대로 두고, 평면도면 도면에 적힌 축척을 고르세요.")
                                };
                                ui.label(RichText::new(s).color(Color32::from_rgb(0x9A, 0x5A, 0x00)));
                            }
                        });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.add(egui::Button::new(RichText::new(t("확인", "OK")).strong()).min_size(vec2(84.0, 24.0))).clicked() {
                                ok = true;
                            }
                            let r = ui.add(egui::Button::new(t("링크하고 모델 만들기", "Link and build model")).min_size(vec2(130.0, 24.0))).on_hover_text(t("도면을 깔고, 벽·문·창·덕트를 찾아 모델로 만드는 창을 바로 엽니다", "Link the drawing and go straight to building walls, doors, windows and ducts from it"));
                            build_rect = r.rect;
                            if r.clicked() {
                                ok = true;
                                build = true;
                            }
                            if ui.add(egui::Button::new(t("취소", "Cancel")).min_size(vec2(84.0, 24.0))).clicked() {
                                cancel = true;
                            }
                        });
                    }
                }
            });
        self.marks.insert("cad_import_build", build_rect);
        if ok {
            self.confirm_cad_import();
            if build {
                self.open_cad_qty(0);
                self.cadqty.which = self.proj.underlays.len() - 1;
                self.cad_qty_refresh();
            }
        } else if cancel || !open {
            self.cad_import = None;
            self.prune_uploads();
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
        let mut scale: Option<usize> = None;
        let mut build: Option<usize> = None;
        let mut add = false;
        let mut changed = false;
        let mut move_link = None;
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
                                ui.label(RichText::new(u.label()).strong());
                                match &infos[i] {
                                    Ok(d) => ui.label(RichText::new(format!("{} · {} {}", d.version, t("선", "lines"), thousands(d.segment_count()))).color(theme::TEXT_DIM)),
                                    Err(e) => ui.label(RichText::new(e).color(Color32::from_rgb(0xB0, 0x20, 0x20))),
                                };
                            });
                            egui::Grid::new(("cad_m", i)).num_columns(4).spacing([10.0, 4.0]).show(ui, |ui| {
                                ui.label(t("레벨", "Level"));
                                egui::ComboBox::from_id_salt(("cad_m_lvl", i)).selected_text(levels.get(u.level).cloned().unwrap_or_default()).width(110.0).show_ui(ui, |ui| {
                                    for (k, n) in levels.iter().enumerate() {
                                        if ui.selectable_label(u.level == k, n).clicked() && k != u.level {
                                            move_link = Some((i, k));
                                        }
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
                                if ui.button(t("축척 맞추기", "Set scale")).on_hover_text(t("도면에서 두 점을 찍고 실제 길이를 입력해 크기를 맞춥니다", "Pick two points in the drawing and type their real distance")).clicked() {
                                    scale = Some(i);
                                }
                                if ui.button(t("모델로 만들기", "Build model")).on_hover_text(t("도면의 벽·문·창·덕트를 찾아 모델로 만듭니다", "Finds walls, doors, windows and ducts in the drawing and builds them")).clicked() {
                                    build = Some(i);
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
        if let Some((i, level)) = move_link {
            self.move_cad_level(i, level);
            changed = true;
        }
        if changed {
            self.dirty = true;
        }
        if let Some(i) = reload {
            let path = self.proj.underlays[i].path.clone();
            self.cad.forget(&path);
        }
        if let Some(i) = remove {
            self.unlink_cad(i);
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
        if let Some(i) = scale {
            self.show_underlay(i);
            self.open_cad_scale();
            self.cad_scale.which = i;
            self.cad_manage = false;
        }
        if let Some(i) = build {
            self.show_underlay(i);
            self.open_cad_qty(0);
            self.cadqty.which = i;
            self.cad_qty_refresh();
            self.cad_manage = false;
        }
        if add {
            self.link_cad();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_are_read_the_way_people_write_them() {
        for (s, want) in [
            ("6000", Some(6000.0)),
            (" 6,000 mm", Some(6000.0)),
            ("6m", Some(6000.0)),
            ("6.25 M", Some(6250.0)),
            ("600cm", Some(6000.0)),
            ("10'", Some(3048.0)),
            ("10' 6\"", Some(3200.4)),
            ("10′-6″", Some(3200.4)),
            ("24\"", Some(609.6)),
            ("", None),
            ("긴 벽", None),
            ("-5", None),
        ] {
            let got = parse_len(s);
            assert!(match (got, want) { (Some(a), Some(b)) => (a - b as f64).abs() < 1e-6, (None, None) => true, _ => false }, "{s}: {got:?}");
        }
    }

    #[test]
    fn a_factor_picked_by_hand_becomes_the_usual_one() {
        for (k, want) in [(25.38, 25.4), (304.5, 304.8), (99.6, 100.0), (1003.0, 1000.0), (0.0394, 1.0 / 25.4), (50.3, 50.0)] {
            assert!((usual_factor(k) - want).abs() < 1e-9, "{k} -> {}", usual_factor(k));
        }
        // nothing usual is near: exactly what was picked
        assert_eq!(usual_factor(1.37), 1.37);
        // a drawing that is right already is not stretched by half a percent
        assert_eq!(usual_factor(1.005), 1.0);
        // feet and 1:300 lie close together: the nearer one
        assert_eq!((usual_factor(300.4), usual_factor(304.4)), (300.0, 304.8));
        // a careless pick is only a hint
        assert_eq!(known_factor(1.0 / 24.13).map(|f| f.0), None);
        assert_eq!(factor_near(1.0 / 24.13, 0.07).map(|f| f.0), Some(1.0 / 25.4));
        assert_eq!((factor_text(25.4), factor_text(1.0 / 304.8)), ("× 25.4".into(), "÷ 304.8".into()));
    }

    #[test]
    fn a_drawing_grows_around_the_picked_point() {
        let mut u = Underlay { path: "a".into(), name: "a".into(), level: 0, unit_mm: 1.0, offset: [500.0, -200.0], rot_deg: 30.0, visible: true, halftone: true, snap: true, hidden_layers: vec![] };
        let (a, b) = ([10.0, 20.0], [250.0, 80.0]);
        let (keep, was) = (u.to_world(a), u.to_world(a).dist(u.to_world(b)));
        u.rescale(keep, 25.4);
        assert!(u.to_world(a).dist(keep) < 0.01, "{:?} {:?}", u.to_world(a), keep);
        assert!((u.to_world(a).dist(u.to_world(b)) / was - 25.4).abs() < 0.001);
    }
}
