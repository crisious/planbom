//! A simple shaded 3D view (orthographic, painter's algorithm) with a view cube.

use crate::app::{App, Pane};
use crate::i18n::t;
use crate::icons::{self, Icon};
use crate::model::*;
use crate::nwview::Under;
use crate::theme::{self, mix};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Painter, PointerButton, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::ops::{Add, Mul, Sub};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct V3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn v3(x: f32, y: f32, z: f32) -> V3 {
    V3 { x, y, z }
}

impl V3 {
    pub fn dot(self, o: V3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn len(self) -> f32 {
        self.dot(self).sqrt()
    }
    pub fn norm(self) -> V3 {
        let l = self.len();
        if l > 1e-9 {
            self * (1.0 / l)
        } else {
            self
        }
    }
    fn min(self, o: V3) -> V3 {
        v3(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }
    fn max(self, o: V3) -> V3 {
        v3(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }
}
impl Add for V3 {
    type Output = V3;
    fn add(self, o: V3) -> V3 {
        v3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for V3 {
    type Output = V3;
    fn sub(self, o: V3) -> V3 {
        v3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f32> for V3 {
    type Output = V3;
    fn mul(self, k: f32) -> V3 {
        v3(self.x * k, self.y * k, self.z * k)
    }
}

fn at(p: P2, z: f32) -> V3 {
    v3(p.x, p.y, z)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VisualStyle {
    Wireframe,
    Hidden,
    Shaded,
    Consistent,
}

impl VisualStyle {
    pub fn name(self) -> &'static str {
        match self {
            VisualStyle::Wireframe => t("와이어프레임", "Wireframe"),
            VisualStyle::Hidden => t("은선", "Hidden Line"),
            VisualStyle::Shaded => t("음영처리", "Shaded"),
            VisualStyle::Consistent => t("색상 일치", "Consistent Colors"),
        }
    }
    pub fn next(self) -> Self {
        match self {
            VisualStyle::Wireframe => VisualStyle::Hidden,
            VisualStyle::Hidden => VisualStyle::Shaded,
            VisualStyle::Shaded => VisualStyle::Consistent,
            VisualStyle::Consistent => VisualStyle::Wireframe,
        }
    }
}

/// Engineering heatmap colorization mode for the 3D viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum HeatmapMode {
    #[default]
    None,
    DuctVelocity,
    PipeVelocity,
    DuctFriction,
    PipeFriction,
    VoltageDrop,
    Cost,
    EmbodiedCarbon,
}

impl HeatmapMode {
    /// 5B V8: each kind with one scale (a duct's m/s is not a pipe's)
    pub const ALL: [HeatmapMode; 8] = [
        HeatmapMode::None,
        HeatmapMode::DuctVelocity,
        HeatmapMode::PipeVelocity,
        HeatmapMode::DuctFriction,
        HeatmapMode::PipeFriction,
        HeatmapMode::VoltageDrop,
        HeatmapMode::Cost,
        HeatmapMode::EmbodiedCarbon,
    ];

    pub fn label(self) -> &'static str {
        match self {
            HeatmapMode::None => t("기본 색상", "Default"),
            HeatmapMode::DuctVelocity => t("덕트 풍속", "Duct velocity"),
            HeatmapMode::PipeVelocity => t("배관 유속", "Pipe velocity"),
            HeatmapMode::DuctFriction => t("덕트 마찰손실", "Duct friction"),
            HeatmapMode::PipeFriction => t("배관 마찰손실", "Pipe friction"),
            HeatmapMode::VoltageDrop => t("트레이 전압강하", "Tray voltage drop"),
            HeatmapMode::Cost => t("공사비", "Cost"),
            HeatmapMode::EmbodiedCarbon => t("탄소배출", "Carbon"),
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            HeatmapMode::None => "",
            HeatmapMode::DuctVelocity | HeatmapMode::PipeVelocity => "m/s",
            HeatmapMode::DuctFriction | HeatmapMode::PipeFriction => "Pa/m",
            HeatmapMode::VoltageDrop => "%",
            HeatmapMode::Cost => t("원", "KRW"),
            HeatmapMode::EmbodiedCarbon => "kgCO2e",
        }
    }
}

/// 5B-1 (review 3): the note when a viewpoint's target is outside the model.
pub(crate) const FAR_FROM_MODEL: (&str, &str) = ("시점의 목표점이 모델 밖이라 단면 상자를 넓히지 않음", "The viewpoint's target is outside the model: the section box was not opened");

/// Is p in lo..hi with 500 mm round it? Not a number: no.
pub(crate) fn in_range(p: [f32; 3], lo: [f32; 3], hi: [f32; 3]) -> bool {
    (0..3).all(|k| p[k] >= lo[k] - 500.0 && p[k] <= hi[k] + 500.0)
}

/// 5B-1 (review 3): does the camera show any of the box lo..hi in the view `r`? The eight
/// corners are put on the screen in f64 (a camera 300 km off would lose the metres in
/// f32), and the rectangle round them must overlap the view by more than an edge. A
/// result that is not a number or infinite: no.
pub(crate) fn sees_box(cam: &Cam3d, r: Rect, lo: [f32; 3], hi: [f32; 3]) -> bool {
    let (sy, cy) = (cam.yaw as f64).sin_cos();
    let (sp, cp) = (cam.pitch as f64).sin_cos();
    let right = [-sy, cy, 0.0];
    let up = [-sp * cy, -sp * sy, cp];
    let t = [cam.target.x as f64, cam.target.y as f64, cam.target.z as f64];
    let (s, c) = (cam.scale as f64, r.center());
    let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for i in 0..8 {
        let p = [0, 1, 2].map(|k| if i >> k & 1 == 0 { lo[k] as f64 } else { hi[k] as f64 } - t[k]);
        let x = c.x as f64 + s * (p[0] * right[0] + p[1] * right[1] + p[2] * right[2]);
        let y = c.y as f64 - s * (p[0] * up[0] + p[1] * up[1] + p[2] * up[2]);
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
    }
    x0 < r.max.x as f64 && x1 > r.min.x as f64 && y0 < r.max.y as f64 && y1 > r.min.y as f64
}

/// Axis-aligned 3D section box in millimetres for clipping viewport geometry.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct SectionBox {
    pub enabled: bool,
    pub min_mm: [f32; 3],
    pub max_mm: [f32; 3],
}

impl Default for SectionBox {
    fn default() -> Self {
        Self {
            enabled: false,
            min_mm: [0.0, 0.0, 0.0],
            max_mm: [50000.0, 50000.0, 10000.0],
        }
    }
}

impl SectionBox {
    /// Returns true if an axis-aligned bounding box `[bmin, bmax]` intersects this section box.
    pub fn intersects_aabb(&self, bmin: [f32; 3], bmax: [f32; 3]) -> bool {
        if !self.enabled {
            return true;
        }
        bmax[0] >= self.min_mm[0]
            && bmin[0] <= self.max_mm[0]
            && bmax[1] >= self.min_mm[1]
            && bmin[1] <= self.max_mm[1]
            && bmax[2] >= self.min_mm[2]
            && bmin[2] <= self.max_mm[2]
    }

    /// Returns true if a single face (by its vertices) intersects this section box.
    pub fn intersects_face(&self, pts: &[V3]) -> bool {
        if !self.enabled || pts.is_empty() {
            return true;
        }
        let mut bmin = [f32::MAX; 3];
        let mut bmax = [f32::MIN; 3];
        for p in pts {
            bmin[0] = bmin[0].min(p.x);
            bmin[1] = bmin[1].min(p.y);
            bmin[2] = bmin[2].min(p.z);
            bmax[0] = bmax[0].max(p.x);
            bmax[1] = bmax[1].max(p.y);
            bmax[2] = bmax[2].max(p.z);
        }
        self.intersects_aabb(bmin, bmax)
    }

    /// Move one side (axis 0 x, 1 y, 2 z; side 0 low, 1 high) to `mm`, rounded to whole mm,
    /// inside `bounds`, and never nearer than `MIN_GAP` to the other side.
    pub fn set(&mut self, axis: usize, side: usize, mm: f32, bounds: ([f32; 3], [f32; 3])) {
        let v = mm.round().clamp(bounds.0[axis], bounds.1[axis].max(bounds.0[axis]));
        if side == 0 {
            self.min_mm[axis] = v.min(self.max_mm[axis] - MIN_GAP);
        } else {
            self.max_mm[axis] = v.max(self.min_mm[axis] + MIN_GAP);
        }
    }

    /// Fit to a box around what is shown, 200 mm out on every side.
    pub fn fit_to(&mut self, lo: [f32; 3], hi: [f32; 3]) {
        self.min_mm = lo.map(|v| v - 200.0);
        self.max_mm = hi.map(|v| v + 200.0);
    }

    /// Does the box lo..hi meet this one (the sides included)?
    pub fn overlaps(&self, lo: [f32; 3], hi: [f32; 3]) -> bool {
        (0..3).all(|k| hi[k] >= self.min_mm[k] && lo[k] <= self.max_mm[k])
    }

    pub fn contains(&self, p: V3) -> bool {
        let q = [p.x, p.y, p.z];
        (0..3).all(|k| q[k] >= self.min_mm[k] && q[k] <= self.max_mm[k])
    }

    /// The nearest point inside the box.
    pub fn pull_in(&self, p: [f32; 3]) -> [f32; 3] {
        [0, 1, 2].map(|k| p[k].clamp(self.min_mm[k], self.max_mm[k]))
    }

    /// Grow, never shrink, so that lo..hi with 500 mm round it is inside. 5B-1 (review 2):
    /// a box that is not a number, infinite or inside out (lo above hi) leaves the box as it
    /// was, so the clash, NWD and BCF paths can never make it inf or NaN; false then.
    pub fn grow_to(&mut self, lo: [f32; 3], hi: [f32; 3]) -> bool {
        let ok = (0..3).all(|k| lo[k] <= hi[k] && (lo[k] - 500.0).is_finite() && (hi[k] + 500.0).is_finite());
        if !ok {
            return false;
        }
        for k in 0..3 {
            self.min_mm[k] = self.min_mm[k].min(lo[k] - 500.0);
            self.max_mm[k] = self.max_mm[k].max(hi[k] + 500.0);
        }
        true
    }

    /// The handles: the middle of each side, with its axis and side.
    pub fn handles(&self) -> [(usize, usize, V3); 6] {
        let c = [0, 1, 2].map(|k| (self.min_mm[k] + self.max_mm[k]) * 0.5);
        let at = |k: usize, v: f32| {
            let mut q = c;
            q[k] = v;
            v3(q[0], q[1], q[2])
        };
        [(0, 0, at(0, self.min_mm[0])), (0, 1, at(0, self.max_mm[0])), (1, 0, at(1, self.min_mm[1])), (1, 1, at(1, self.max_mm[1])), (2, 0, at(2, self.min_mm[2])), (2, 1, at(2, self.max_mm[2]))]
    }

    /// Fit this section box to the bounding box of all given faces with small padding.
    pub fn fit_to_faces(&mut self, faces: &[Face]) {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for f in faces {
            for p in &f.pts {
                lo[0] = lo[0].min(p.x);
                lo[1] = lo[1].min(p.y);
                lo[2] = lo[2].min(p.z);
                hi[0] = hi[0].max(p.x);
                hi[1] = hi[1].max(p.y);
                hi[2] = hi[2].max(p.z);
            }
        }
        if lo[0] <= hi[0] {
            self.min_mm = [lo[0] - 200.0, lo[1] - 200.0, lo[2] - 200.0];
            self.max_mm = [hi[0] + 200.0, hi[1] + 200.0, hi[2] + 200.0];
        }
    }
}

// ===========================================================================
// Cutting the view open with the section box (5B V2)
// ===========================================================================

/// What the last `shown_faces` found.
#[derive(Clone, Debug, Default)]
pub struct ShownInfo {
    pub clip: ClipReport,
    /// What of the heatmap the faces show
    pub heat: crate::heat::HeatShown,
    /// How many times the list was made (tests)
    pub made: usize,
}

/// What `clip_faces` did besides cutting.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipReport {
    /// Elements (ids) that had faces and lost all of them
    pub hidden: usize,
    /// Bands of lids that could not be closed (an odd number of edges: an open surface)
    pub open: usize,
    /// Solids that were cut, not only kept or left out
    pub cut: usize,
}

/// A polygon being cut, in f64.
struct Poly {
    pts: Vec<[f64; 3]>,
    /// Is the edge from this corner to the next one an edge of the element (drawn)?
    bits: Vec<bool>,
    n: V3,
    /// The face it came from (colours, id)
    from: usize,
    cut: bool,
    lines: Option<Vec<[[f64; 3]; 2]>>,
}

/// How far inside the box a point is, for one of its six sides: x low, x high, y low, ...
#[inline(always)]
fn side_d(p: &[f64; 3], side: usize, lim: f64) -> f64 {
    if side % 2 == 0 {
        p[side / 2] - lim
    } else {
        lim - p[side / 2]
    }
}

fn poly_area(pts: &[[f64; 3]]) -> f64 {
    let mut n = [0.0f64; 3];
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()
}

/// The six limits of a box, in the order of `side_d`.
fn box_limits(sb: &SectionBox) -> [f64; 6] {
    [sb.min_mm[0] as f64, sb.max_mm[0] as f64, sb.min_mm[1] as f64, sb.max_mm[1] as f64, sb.min_mm[2] as f64, sb.max_mm[2] as f64]
}

/// The faces left by the section box: solids wholly inside stay as they are, solids wholly
/// outside go, and solids across a side are cut there and closed with a lid (`cut`). A box
/// that is off gives the faces back unchanged.
pub fn clip_faces(faces: &[Face], sb: &SectionBox) -> Vec<Face> {
    clip_faces_report(faces, sb).0
}

/// `clip_faces`, and what it did.
pub fn clip_faces_report(faces: &[Face], sb: &SectionBox) -> (Vec<Face>, ClipReport) {
    let mut rep = ClipReport::default();
    if !sb.enabled {
        return (faces.to_vec(), rep);
    }
    let lims = box_limits(sb);
    // the faces of each solid, in the order the solids first come
    let mut groups: Vec<Vec<usize>> = vec![];
    let mut of: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    for (i, f) in faces.iter().enumerate() {
        if f.solid == 0 {
            groups.push(vec![i]);
            continue;
        }
        match of.get(&f.solid) {
            Some(&g) => groups[g].push(i),
            None => {
                of.insert(f.solid, groups.len());
                groups.push(vec![i]);
            }
        }
    }
    let mut out: Vec<Face> = Vec::with_capacity(faces.len());
    for g in &groups {
        clip_solid(faces, g, &lims, &mut out, &mut rep);
    }
    let had: std::collections::HashSet<u64> = faces.iter().map(|f| f.id).filter(|id| *id != 0).collect();
    let kept: std::collections::HashSet<u64> = out.iter().map(|f| f.id).filter(|id| *id != 0).collect();
    rep.hidden = had.len() - had.intersection(&kept).count();
    (out, rep)
}

/// Cut one solid (the faces `g`) by the box `lims` into `out`.
fn clip_solid(faces: &[Face], g: &[usize], lims: &[f64; 6], out: &mut Vec<Face>, rep: &mut ClipReport) {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    let mut big = 0.0f64;
    for &i in g {
        for p in &faces[i].pts {
            let q = [p.x as f64, p.y as f64, p.z as f64];
            for k in 0..3 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
                big = big.max(q[k].abs());
            }
        }
    }
    if lo[0] > hi[0] {
        return;
    }
    // f32 steps are 0.06 mm a kilometre out: the tolerance grows with the coordinates
    let eps = (big * 2.4e-7).max(0.05);
    let mut sides = vec![];
    for s in 0..6 {
        let (a, b) = (side_d(&lo, s, lims[s]), side_d(&hi, s, lims[s]));
        let (dmin, dmax) = (a.min(b), a.max(b));
        if dmax <= eps {
            return;
        }
        if dmin < -eps {
            sides.push(s);
        }
    }
    if sides.is_empty() {
        out.extend(g.iter().map(|&i| faces[i].clone()));
        return;
    }
    rep.cut += 1;
    let closed = faces[g[0]].solid != 0;
    let mut polys: Vec<Poly> = g
        .iter()
        .map(|&i| {
            let f = &faces[i];
            Poly {
                pts: f.pts.iter().map(|p| [p.x as f64, p.y as f64, p.z as f64]).collect(),
                bits: (0..f.pts.len()).map(|k| k < 16 && f.edges & (1 << k) != 0).collect(),
                n: f.n,
                from: i,
                cut: f.cut,
                lines: f.lines.as_ref().map(|ls| ls.iter().map(|l| [[l[0].x as f64, l[0].y as f64, l[0].z as f64], [l[1].x as f64, l[1].y as f64, l[1].z as f64]]).collect()),
            }
        })
        .collect();
    for s in sides {
        let lim = lims[s];
        let axis = s / 2;
        let mut next: Vec<Poly> = Vec::with_capacity(polys.len() + 4);
        let mut segs: Vec<[[f64; 3]; 2]> = vec![];
        let mut orphans: Vec<[[f64; 3]; 2]> = vec![];
        for p in polys {
            let lines = p.lines.as_ref().map(|ls| clip_lines(ls, s, lim, eps));
            let Some((pts, bits)) = clip_poly(&p.pts, &p.bits, s, lim, axis, eps) else {
                if let Some(ls) = lines {
                    orphans.extend(ls);
                }
                continue;
            };
            let d: Vec<f64> = pts.iter().map(|q| side_d(q, s, lim)).collect();
            if d.iter().all(|d| d.abs() <= eps) {
                // lies in the cut: the lid takes its place
                if let Some(ls) = lines {
                    orphans.extend(ls);
                }
                continue;
            }
            for i in 0..pts.len() {
                let j = (i + 1) % pts.len();
                if d[i].abs() <= eps && d[j].abs() <= eps {
                    segs.push([pts[i], pts[j]]);
                }
            }
            next.push(Poly { pts, bits, lines, ..p });
        }
        let first = next.len();
        if closed {
            let tmpl = next.first().map(|p| p.from).unwrap_or(g[0]);
            let segs = dedup_segs(&segs, eps);
            let lids = cap_bands(&segs, s, lim, eps, &mut rep.open);
            let sign = if s % 2 == 0 { -1.0 } else { 1.0 };
            let mut n = V3::default();
            match axis {
                0 => n.x = sign,
                1 => n.y = sign,
                _ => n.z = sign,
            }
            for (k, pts) in lids.into_iter().enumerate() {
                // the outline of the lid goes with its first piece
                let lines = Some(if k == 0 { segs.clone() } else { vec![] });
                next.push(Poly { bits: vec![false; pts.len()], pts, n, from: tmpl, cut: true, lines });
            }
        }
        if !orphans.is_empty() {
            let at = if next.len() > first { first } else { 0 };
            if let Some(p) = next.get_mut(at) {
                p.lines.get_or_insert_with(Vec::new).extend(orphans);
            }
        }
        polys = next;
    }
    let f32v = |q: &[f64; 3]| v3(q[0] as f32, q[1] as f32, q[2] as f32);
    for p in polys {
        let f = &faces[p.from];
        let mut edges = 0u16;
        for (k, b) in p.bits.iter().enumerate().take(16) {
            if *b {
                edges |= 1 << k;
            }
        }
        out.push(Face {
            pts: p.pts.iter().map(f32v).collect(),
            n: p.n,
            color: f.color,
            edge: f.edge,
            edges,
            id: f.id,
            alpha: f.alpha,
            lines: p.lines.map(|ls| ls.iter().map(|l| [f32v(&l[0]), f32v(&l[1])]).collect()),
            solid: f.solid,
            cut: p.cut,
        });
    }
}

/// One polygon cut by one side of the box (Sutherland-Hodgman). Points on the cut get the
/// limit itself on the cut axis, and are found from the inner point, so that neighbouring
/// faces get the same point. None when less than 1 mm2 is left.
fn clip_poly(pts: &[[f64; 3]], bits: &[bool], s: usize, lim: f64, axis: usize, eps: f64) -> Option<(Vec<[f64; 3]>, Vec<bool>)> {
    let n = pts.len();
    if n < 3 {
        return None;
    }
    let d: Vec<f64> = pts.iter().map(|q| side_d(q, s, lim)).collect();
    if d.iter().all(|d| *d >= -eps) {
        return (poly_area(pts) >= 1.0).then(|| (pts.to_vec(), bits.to_vec()));
    }
    let mut o = Vec::with_capacity(n + 2);
    let mut ob = Vec::with_capacity(n + 2);
    for i in 0..n {
        let j = (i + 1) % n;
        let (ini, inj) = (d[i] >= -eps, d[j] >= -eps);
        if ini {
            o.push(pts[i]);
            ob.push(bits[i]);
        }
        if ini != inj {
            let (a, b) = if ini { (i, j) } else { (j, i) };
            let t = (d[a] / (d[a] - d[b])).clamp(0.0, 1.0);
            let mut q = [0.0; 3];
            for k in 0..3 {
                q[k] = pts[a][k] + (pts[b][k] - pts[a][k]) * t;
            }
            q[axis] = lim;
            o.push(q);
            // leaving: the new edge runs along the cut; entering: the old edge goes on
            ob.push(if ini { false } else { bits[i] });
        }
    }
    (o.len() >= 3 && poly_area(&o) >= 1.0).then_some((o, ob))
}

/// Lines (of modelled parts, and lid outlines) cut by one side.
fn clip_lines(ls: &[[[f64; 3]; 2]], s: usize, lim: f64, eps: f64) -> Vec<[[f64; 3]; 2]> {
    let mut v = Vec::with_capacity(ls.len());
    for l in ls {
        let (da, db) = (side_d(&l[0], s, lim), side_d(&l[1], s, lim));
        match (da >= -eps, db >= -eps) {
            (true, true) => v.push(*l),
            (false, false) => {}
            (ia, _) => {
                let (a, b, d0, d1) = if ia { (l[0], l[1], da, db) } else { (l[1], l[0], db, da) };
                let t = (d0 / (d0 - d1)).clamp(0.0, 1.0);
                let mut q = [0.0; 3];
                for k in 0..3 {
                    q[k] = a[k] + (b[k] - a[k]) * t;
                }
                q[s / 2] = lim;
                v.push([a, q]);
            }
        }
    }
    v
}

/// Segments that come twice cancel (an edge that only touches the cut from inside); the rest
/// stay once.
fn dedup_segs(segs: &[[[f64; 3]; 2]], eps: f64) -> Vec<[[f64; 3]; 2]> {
    let key = |p: &[f64; 3]| [(p[0] / eps).round() as i64, (p[1] / eps).round() as i64, (p[2] / eps).round() as i64];
    let mut seen: std::collections::HashMap<([i64; 3], [i64; 3]), usize> = std::collections::HashMap::new();
    for (i, s) in segs.iter().enumerate() {
        let (a, b) = (key(&s[0]), key(&s[1]));
        if a == b {
            continue;
        }
        let k = if a < b { (a, b) } else { (b, a) };
        if seen.remove(&k).is_none() {
            seen.insert(k, i);
        }
    }
    let mut keep: Vec<usize> = seen.into_values().collect();
    keep.sort_unstable();
    keep.into_iter().map(|i| segs[i]).collect()
}

/// The lid over a cut, from the segments where the faces meet it. The two other axes are
/// (u, v); the ends of the segments split v into bands thicker than `eps`; in each band the
/// segments across it are sorted by u and paired (0,1), (2,3) into trapezoids, so holes and
/// hollows stay open. A band with an odd number of segments is left open and counted.
fn cap_bands(segs: &[[[f64; 3]; 2]], s: usize, lim: f64, eps: f64, open: &mut usize) -> Vec<Vec<[f64; 3]>> {
    let axis = s / 2;
    let (ua, va) = ((axis + 1) % 3, (axis + 2) % 3);
    if segs.is_empty() {
        return vec![];
    }
    let mut vs: Vec<f64> = segs.iter().flat_map(|g| [g[0][va], g[1][va]]).collect();
    vs.sort_by(|a, b| a.total_cmp(b));
    // values closer than eps are one
    let mut cuts: Vec<f64> = vec![];
    let mut last = f64::MIN;
    for v in vs {
        if cuts.is_empty() || v - last > eps {
            cuts.push(v);
        }
        last = v;
    }
    // the group of a value: the last cut at or below it (within eps)
    let group = |v: f64| -> usize {
        match cuts.binary_search_by(|c| c.total_cmp(&(v + eps))) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    };
    let spans: Vec<(usize, usize)> = segs
        .iter()
        .map(|g| {
            let (a, b) = (group(g[0][va]), group(g[1][va]));
            (a.min(b), a.max(b))
        })
        .collect();
    let u_at = |g: &[[f64; 3]; 2], v: f64| -> f64 {
        let (v0, v1) = (g[0][va], g[1][va]);
        if (v1 - v0).abs() < 1e-12 {
            return g[0][ua];
        }
        let t = ((v - v0) / (v1 - v0)).clamp(0.0, 1.0);
        g[0][ua] + (g[1][ua] - g[0][ua]) * t
    };
    let pt = |u: f64, v: f64| {
        let mut q = [0.0; 3];
        q[axis] = lim;
        q[ua] = u;
        q[va] = v;
        q
    };
    let mut lids = vec![];
    for b in 0..cuts.len().saturating_sub(1) {
        let (v0, v1) = (cuts[b], cuts[b + 1]);
        let mut across: Vec<(f64, f64, f64)> = segs
            .iter()
            .zip(&spans)
            .filter(|(_, sp)| sp.0 <= b && sp.1 > b)
            .map(|(g, _)| {
                let (a, c) = (u_at(g, v0), u_at(g, v1));
                (a + c, a, c)
            })
            .collect();
        if across.is_empty() {
            continue;
        }
        if across.len() % 2 == 1 {
            *open += 1;
            continue;
        }
        across.sort_by(|a, b| a.0.total_cmp(&b.0));
        for pair in across.chunks_exact(2) {
            let (l, r) = (pair[0], pair[1]);
            let mut q = vec![pt(l.1, v0)];
            if r.1 - l.1 > eps {
                q.push(pt(r.1, v0));
            }
            q.push(pt(r.2, v1));
            if r.2 - l.2 > eps {
                q.push(pt(l.2, v1));
            }
            if q.len() < 3 || poly_area(&q) < 1.0 {
                continue;
            }
            // counter-clockwise in (u, v) faces +axis; the low sides face the other way
            if s % 2 == 0 {
                q.reverse();
            }
            lids.push(q);
        }
    }
    lids
}

/// The two sides of the section box never come nearer than this (mm).
pub const MIN_GAP: f32 = 50.0;

/// A cut that took longer than this (ms) is made only when a handle or number is let go;
/// while it moves only the outline of the box follows (the same limit at which a picture of
/// a linked model turns coarse).
pub const SLOW_CLIP_MS: f64 = 30.0;

/// How far (mm) a handle moves along its axis when dragged `drag` pixels. `axis2d` is the
/// axis's unit vector as it shows on the screen, `scale` pixels per mm. None when the axis
/// points almost at the viewer (shorter than 0.15 on the screen): then only the numbers move it.
pub fn drag_mm(drag: Vec2, axis2d: Vec2, scale: f32) -> Option<f32> {
    let l = axis2d.length();
    if l < 0.15 || scale <= 0.0 {
        return None;
    }
    Some(drag.dot(axis2d) / (scale * l * l))
}

/// The section box's handle being dragged and a box waiting to be cut.
#[derive(Clone, Debug, Default)]
pub struct BoxUi {
    /// Axis, side, where the side was, and how far the pointer has gone (px)
    pub drag: Option<(usize, usize, f32, Vec2)>,
    /// The box while a slow cut waits for the handle or number to be let go
    pub pending: Option<SectionBox>,
    /// How long the last cut took (ms)
    pub clip_ms: f64,
}

/// Maps normalized `t` in `0.0..=1.0` to a blue -> green -> yellow -> red gradient.

pub fn heatmap_color(t: f32) -> Color32 {
    let u = t.clamp(0.0, 1.0);
    let lerp = |a: u8, b: u8, f: f32| -> u8 { (a as f32 + (b as f32 - a as f32) * f).round().clamp(0.0, 255.0) as u8 };
    let (c0, c1, f) = if u < 0.33 {
        ([0x25, 0x63, 0xEB], [0x10, 0xB9, 0x81], u / 0.33)
    } else if u < 0.66 {
        ([0x10, 0xB9, 0x81], [0xF5, 0x9E, 0x0B], (u - 0.33) / 0.33)
    } else {
        ([0xF5, 0x9E, 0x0B], [0xEF, 0x44, 0x44], (u - 0.66) / 0.34)
    };
    Color32::from_rgb(lerp(c0[0], c1[0], f), lerp(c0[1], c1[1], f), lerp(c0[2], c1[2], f))
}

/// The pitch range of a drag in the 3D view (5A-3: also for a BCF camera read).
pub const PITCH_MIN: f32 = -1.5;
pub const PITCH_MAX: f32 = 1.55;

#[derive(Clone, Copy, Debug)]
pub struct Cam3d {
    pub yaw: f32,
    pub pitch: f32,
    pub target: V3,
    pub scale: f32,
}

impl Cam3d {
    pub fn home() -> Self {
        Cam3d { yaw: -2.25, pitch: 0.62, target: v3(24000.0, 10000.0, 0.0), scale: 0.02 }
    }
    pub fn eye(&self) -> V3 {
        let (sp, cp) = self.pitch.sin_cos();
        let (sy, cy) = self.yaw.sin_cos();
        v3(cp * cy, cp * sy, sp)
    }
    pub fn right(&self) -> V3 {
        let (sy, cy) = self.yaw.sin_cos();
        v3(-sy, cy, 0.0)
    }
    pub fn up(&self) -> V3 {
        let (sp, cp) = self.pitch.sin_cos();
        let (sy, cy) = self.yaw.sin_cos();
        v3(-sp * cy, -sp * sy, cp)
    }
    pub fn project(&self, r: Rect, p: V3) -> Pos2 {
        let d = p - self.target;
        let c = r.center();
        pos2(c.x + self.scale * d.dot(self.right()), c.y - self.scale * d.dot(self.up()))
    }
}

#[derive(Clone, Debug)]
pub struct Face {
    pub pts: Vec<V3>,
    pub n: V3,
    pub color: Color32,
    pub edge: Color32,
    pub edges: u16,
    pub id: u64,
    pub alpha: u8,
    /// Edge lines of modelled parts (feature edges and silhouettes);
    /// such faces draw only these, never their polygon outline.
    pub lines: Option<Vec<[V3; 2]>>,
    /// The closed solid the face belongs to: one number for each box, block, prism, slab or
    /// placed part (the chunks of one box share it). 0: not part of a closed solid.
    pub solid: u32,
    /// A lid the section box put where it cuts a solid open
    pub cut: bool,
}

#[derive(Default)]
struct Mesh3 {
    faces: Vec<Face>,
    /// The number of the solid being made
    solid: u32,
}

const ALL_EDGES: u16 = 0xFFFF;

/// Faces the 3D view still draws one by one, as shapes; more are drawn as one picture.
pub(crate) const MANY_FACES: usize = 20_000;

impl Mesh3 {
    fn face(&mut self, pts: Vec<V3>, n: V3, color: Color32, edge: Color32, edges: u16, id: u64) {
        self.faces.push(Face { pts, n, color, edge, edges, id, alpha: 255, lines: None, solid: self.solid, cut: false });
    }

    /// Start a new closed solid; the faces made next belong to it.
    fn next_solid(&mut self) -> u32 {
        self.solid += 1;
        self.solid
    }

    /// Box along a segment, split into chunks for better depth sorting.
    #[allow(clippy::too_many_arguments)]
    fn box_seg(&mut self, a: P2, b: P2, w: f32, z0: f32, z1: f32, ea: f32, eb: f32, color: Color32, edge: Color32, id: u64, chunk: f32) {
        let len0 = a.dist(b);
        if len0 < 1.0 {
            return;
        }
        self.next_solid();
        let d2 = (b - a).norm();
        let len = len0 + ea + eb;
        let start = a - d2 * ea;
        let n2 = d2.perp() * (w * 0.5);
        let dir = v3(d2.x, d2.y, 0.0);
        let nv = v3(d2.perp().x, d2.perp().y, 0.0);
        let k = ((len / chunk).ceil() as usize).max(1);
        for i in 0..k {
            let s0 = len * i as f32 / k as f32;
            let s1 = len * (i + 1) as f32 / k as f32;
            let p0 = start + d2 * s0;
            let p1 = start + d2 * s1;
            let first = i == 0;
            let last = i == k - 1;
            let l0b = at(p0 + n2, z0);
            let l1b = at(p1 + n2, z0);
            let l1t = at(p1 + n2, z1);
            let l0t = at(p0 + n2, z1);
            let r0b = at(p0 - n2, z0);
            let r1b = at(p1 - n2, z0);
            let r1t = at(p1 - n2, z1);
            let r0t = at(p0 - n2, z1);
            let m = |e1: bool, e3: bool| -> u16 { 1 | 4 | if e1 { 2 } else { 0 } | if e3 { 8 } else { 0 } };
            self.face(vec![l0b, l1b, l1t, l0t], nv, color, edge, m(last, first), id);
            self.face(vec![r1b, r0b, r0t, r1t], nv * -1.0, color, edge, m(first, last), id);
            self.face(vec![l0t, l1t, r1t, r0t], v3(0.0, 0.0, 1.0), color, edge, m(last, first), id);
            self.face(vec![r0b, r1b, l1b, l0b], v3(0.0, 0.0, -1.0), color, edge, m(last, first), id);
            if first {
                self.face(vec![r0b, l0b, l0t, r0t], dir * -1.0, color, edge, ALL_EDGES, id);
            }
            if last {
                self.face(vec![l1b, r1b, r1t, l1t], dir, color, edge, ALL_EDGES, id);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn block(&mut self, c: P2, w: f32, d: f32, rot: f32, z0: f32, z1: f32, color: Color32, edge: Color32, id: u64) {
        self.next_solid();
        let q = rect_corners(c, w, d, rot);
        let b: Vec<V3> = q.iter().map(|p| at(*p, z0)).collect();
        let tp: Vec<V3> = q.iter().map(|p| at(*p, z1)).collect();
        self.face(tp.clone(), v3(0.0, 0.0, 1.0), color, edge, ALL_EDGES, id);
        self.face(vec![b[3], b[2], b[1], b[0]], v3(0.0, 0.0, -1.0), color, edge, ALL_EDGES, id);
        for i in 0..4 {
            let j = (i + 1) % 4;
            let e = q[j] - q[i];
            let n = p2(e.y, -e.x).norm();
            self.face(vec![b[i], b[j], tp[j], tp[i]], v3(n.x, n.y, 0.0), color, edge, ALL_EDGES, id);
        }
    }

    /// Floor slab split into tiles, so depth sorting keeps it underneath everything
    /// standing on it (one huge face would be painted over the far half of the floor).
    fn slab(&mut self, lo: P2, hi: P2, z0: f32, z1: f32, color: Color32, edge: Color32) {
        self.next_solid();
        let tile = 1500.0;
        let nx = (((hi.x - lo.x) / tile).ceil() as usize).max(1);
        let ny = (((hi.y - lo.y) / tile).ceil() as usize).max(1);
        let xs: Vec<f32> = (0..=nx).map(|i| lo.x + (hi.x - lo.x) * i as f32 / nx as f32).collect();
        let ys: Vec<f32> = (0..=ny).map(|j| lo.y + (hi.y - lo.y) * j as f32 / ny as f32).collect();
        for i in 0..nx {
            for j in 0..ny {
                let (x0, x1, y0, y1) = (xs[i], xs[i + 1], ys[j], ys[j + 1]);
                let mut et = 0u16;
                if j == 0 {
                    et |= 1;
                }
                if i == nx - 1 {
                    et |= 2;
                }
                if j == ny - 1 {
                    et |= 4;
                }
                if i == 0 {
                    et |= 8;
                }
                self.face(vec![v3(x0, y0, z1), v3(x1, y0, z1), v3(x1, y1, z1), v3(x0, y1, z1)], v3(0.0, 0.0, 1.0), color, edge, et, 0);
                let mut eb = 0u16;
                if i == 0 {
                    eb |= 1;
                }
                if j == ny - 1 {
                    eb |= 2;
                }
                if i == nx - 1 {
                    eb |= 4;
                }
                if j == 0 {
                    eb |= 8;
                }
                self.face(vec![v3(x0, y0, z0), v3(x0, y1, z0), v3(x1, y1, z0), v3(x1, y0, z0)], v3(0.0, 0.0, -1.0), color, edge, eb, 0);
            }
        }
        let sides = [(&xs, true, lo.y, -1.0f32), (&xs, true, hi.y, 1.0), (&ys, false, lo.x, -1.0), (&ys, false, hi.x, 1.0)];
        for (cuts, along_x, fixed, sgn) in sides {
            let n = if along_x { v3(0.0, sgn, 0.0) } else { v3(sgn, 0.0, 0.0) };
            let k = cuts.len() - 1;
            for s in 0..k {
                let (a, b) = (cuts[s], cuts[s + 1]);
                let pa = if along_x { p2(a, fixed) } else { p2(fixed, a) };
                let pb = if along_x { p2(b, fixed) } else { p2(fixed, b) };
                let mut e = 1 | 4;
                if s == k - 1 {
                    e |= 2;
                }
                if s == 0 {
                    e |= 8;
                }
                self.face(vec![at(pa, z0), at(pb, z0), at(pb, z1), at(pa, z1)], n, color, edge, e, 0);
            }
        }
    }

    /// Octagonal prism for pipes.
    #[allow(clippy::too_many_arguments)]
    fn prism(&mut self, a: P2, b: P2, zc: f32, dia: f32, ea: f32, eb: f32, color: Color32, edge: Color32, id: u64) {
        let len0 = a.dist(b);
        if len0 < 1.0 {
            return;
        }
        self.next_solid();
        let d2 = (b - a).norm();
        let len = len0 + ea + eb;
        let start = a - d2 * ea;
        let nv = v3(d2.perp().x, d2.perp().y, 0.0);
        let zv = v3(0.0, 0.0, 1.0);
        let r = dia * 0.5;
        let k = ((len / 3000.0).ceil() as usize).max(1);
        let ring = |p: P2| -> Vec<V3> {
            (0..8)
                .map(|j| {
                    let th = j as f32 * TAU / 8.0 + PI / 8.0;
                    at(p, zc) + nv * (th.cos() * r) + zv * (th.sin() * r)
                })
                .collect()
        };
        for i in 0..k {
            let p0 = start + d2 * (len * i as f32 / k as f32);
            let p1 = start + d2 * (len * (i + 1) as f32 / k as f32);
            let r0 = ring(p0);
            let r1 = ring(p1);
            for j in 0..8 {
                let jn = (j + 1) % 8;
                let th = (j as f32 + 0.5) * TAU / 8.0 + PI / 8.0;
                let n = nv * th.cos() + zv * th.sin();
                let mut edges = 0;
                if j == 1 || j == 5 {
                    edges |= 4;
                }
                if i == 0 {
                    edges |= 8;
                }
                if i == k - 1 {
                    edges |= 2;
                }
                self.face(vec![r0[j], r1[j], r1[jn], r0[jn]], n, color, edge, edges, id);
            }
            let dir = v3(d2.x, d2.y, 0.0);
            if i == 0 {
                let mut cap = r0.clone();
                cap.reverse();
                self.face(cap, dir * -1.0, color, edge, ALL_EDGES, id);
            }
            if i == k - 1 {
                self.face(r1.clone(), dir, color, edge, ALL_EDGES, id);
            }
        }
    }
}

fn shade(c: Color32, n: V3) -> Color32 {
    let l = v3(-0.38, -0.56, 0.74).norm();
    let d = n.dot(l).max(0.0);
    // Light building surfaces stay almost white (outlines carry the shape),
    // coloured systems get stronger shading so they read as solid.
    let luma = (c.r() as f32 * 0.3 + c.g() as f32 * 0.59 + c.b() as f32 * 0.11) / 255.0;
    let k = if luma > 0.85 { 0.90 + 0.10 * d } else { 0.60 + 0.40 * d };
    theme::scale(c, k)
}

pub(crate) fn dilate(pts: &mut [Pos2], amt: f32) {
    let n = pts.len();
    if n < 3 {
        return;
    }
    let mut c = Pos2::ZERO;
    for p in pts.iter() {
        c += p.to_vec2();
    }
    let c = pos2(c.x / n as f32, c.y / n as f32);
    let orig: Vec<Pos2> = pts.to_vec();
    let normal = |a: Pos2, b: Pos2| -> egui::Vec2 {
        let e = b - a;
        let l = e.length();
        if l < 1e-4 {
            return egui::Vec2::ZERO;
        }
        let mut nn = vec2(e.y, -e.x) / l;
        let mid = a + e * 0.5;
        if nn.dot(mid - c) < 0.0 {
            nn = -nn;
        }
        nn
    };
    for i in 0..n {
        let p0 = orig[(i + n - 1) % n];
        let p1 = orig[i];
        let p2_ = orig[(i + 1) % n];
        let n0 = normal(p0, p1);
        let n1 = normal(p1, p2_);
        let m = n0 + n1;
        let ml = m.length();
        if ml < 1e-3 {
            continue;
        }
        let md = m / ml;
        let cosh = md.dot(if n0 == egui::Vec2::ZERO { n1 } else { n0 }).max(0.35);
        pts[i] = p1 + md * (amt / cosh);
    }
}

fn point_in(p: Pos2, poly: &[Pos2]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
            if p.x < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

impl App {
    fn levels_3d(&self) -> Vec<usize> {
        if self.all_levels_3d {
            (0..self.proj.levels.len()).collect()
        } else {
            vec![self.level()]
        }
    }

    /// The faces of the 3D view, kept while nothing they are made from changes: for hundreds of
    /// thousands of elements making them takes a quarter of a second. The number stands for
    /// what they were made from (None: made for this frame; modelled parts turn to the eye).
    pub fn faces_3d(&mut self) -> (Option<u64>, std::sync::Arc<Vec<Face>>) {
        use std::hash::{Hash, Hasher};
        let parts = !self.proj.parts.is_empty() && self.proj.elements.iter().any(|e| matches!(e.kind, Kind::Equip { et: EquipType::Custom(_), .. }));
        if parts {
            self.faces3d = None;
            return (None, std::sync::Arc::new(self.build_faces()));
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.rev, self.levels_3d(), self.nw_has_floors(), self.proj.elements.len(), self.hidden_stamp()).hash(&mut h);

        for l in &self.proj.levels {
            l.elev.to_bits().hash(&mut h);
        }
        let key = h.finish();
        if let Some((k, f)) = &self.faces3d {
            if *k == key {
                return (Some(key), f.clone());
            }
        }
        let f = std::sync::Arc::new(self.build_faces());
        self.faces3d = Some((key, f.clone()));
        (Some(key), f)
    }

    /// What the heatmap's values are read from, besides the elements (`rev`): prices, levels.
    pub fn heat_stamp(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.rev, self.all_levels_3d, self.level(), self.proj.elements.len()).hash(&mut h);
        for (k, v) in &self.proj.prices {
            (k, v.to_bits()).hash(&mut h);
        }
        // the limits and settings of the calculations
        let l = self.air.lim;
        [l.v_max, l.v_min, l.r_max, l.r_aim].map(f64::to_bits).hash(&mut h);
        let (hc, tc) = (&self.mepeng.hydro_cfg, &self.mepeng.tray_cfg);
        [hc.max_velocity_ms, hc.max_friction_pa_m, hc.override_flow_lpm, tc.cable_area_mm2, tc.cable_weight_kg_m, tc.target_fill_pct].map(f32::to_bits).hash(&mut h);
        format!("{:?}", hc.material).hash(&mut h);
        h.finish()
    }

    /// The faces the 3D view shows: `faces_3d`, coloured by the heatmap, cut by the section
    /// box. The number stands for all of that (None when the faces stand for this frame only);
    /// with the heatmap and the box off they are `faces_3d` itself. Moving the camera makes
    /// nothing again; a new colour alone makes one new list.
    pub fn shown_faces(&mut self) -> (Option<u64>, std::sync::Arc<Vec<Face>>) {
        use std::hash::{Hash, Hasher};
        let (made_of, base) = self.faces_3d();
        let heat = self.heatmap_mode != HeatmapMode::None;
        let sb = self.section_box;
        if !heat && !sb.enabled {
            self.heat = None;
            self.shown3d = None;

            self.shown3d_info = Default::default();
            return (made_of, base);
        }
        let key = made_of.map(|k| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (k, self.heatmap_mode as u8, sb.enabled).hash(&mut h);
            if heat {
                self.heat_stamp().hash(&mut h);
            }
            for v in sb.min_mm.iter().chain(&sb.max_mm) {
                v.to_bits().hash(&mut h);
            }
            h.finish()
        });
        if let (Some(k), Some((had, f))) = (key, &self.shown3d) {
            if k == *had {
                return (key, f.clone());
            }
        }
        // the old copy goes first: a big model's faces take hundreds of MB
        self.shown3d = None;
        let start = crate::platform::millis();
        let (mut v, report) = if sb.enabled { clip_faces_report(&base, &sb) } else { (base.as_ref().clone(), ClipReport::default()) };
        if sb.enabled {
            self.box_ui.clip_ms = crate::platform::millis() - start;
        }
        drop(base);
        // 5B V8: the colours of the calculations, scaled by what is shown (after the cut)
        let shown = self.heat_map().map(|m| m.paint(&mut v)).unwrap_or_default();
        self.shown3d_info = ShownInfo { clip: report, heat: shown, made: self.shown3d_info.made + 1 };
        let f = std::sync::Arc::new(v);
        if let Some(k) = key {
            self.shown3d = Some((k, f.clone()));
        }
        (key, f)
    }

    pub fn build_faces(&self) -> Vec<Face> {
        let mut m = Mesh3::default();
        let levels = self.levels_3d();
        for &lvl in &levels {
            let elev = self.proj.levels.get(lvl).map(|l| l.elev).unwrap_or(0.0);
            // floor slab under the walls of this level
            let mut lo = p2(f32::MAX, f32::MAX);
            let mut hi = p2(f32::MIN, f32::MIN);
            let mut any = false;
            for e in self.proj.elements.iter().filter(|e| e.level == lvl && e.cat() == Cat::Wall) {
                // 5B-1 (review 3): a wall end that is infinite (a broken file) would ask
                // the slab for more tiles than there are numbers: it is left out
                if let Some((a, b)) = e.ends().filter(|(a, b)| [a.x, a.y, b.x, b.y].iter().all(|v| v.is_finite())) {
                    let h = e.width() * 0.5;
                    lo = p2(lo.x.min(a.x.min(b.x) - h), lo.y.min(a.y.min(b.y) - h));
                    hi = p2(hi.x.max(a.x.max(b.x) + h), hi.y.max(a.y.max(b.y) + h));
                    any = true;
                }
            }
            // (a linked model has floors of its own)
            if any && !self.nw_has_floors() {
                m.slab(lo, hi, elev - 200.0, elev, Color32::from_rgb(0xE4, 0xE5, 0xE8), Color32::from_rgb(0x9A, 0x9E, 0xA6));
            }
        }
        for e in &self.proj.elements {
            if !levels.contains(&e.level) || self.temp_hidden.contains(&e.id) {
                continue;
            }
            self.element_faces(&self.proj, e, &mut m);
        }
        m.faces
    }

    /// The faces of one element of a preview of the project, as the 3D view would show it.
    pub(crate) fn preview_faces(&self, proj: &Project, e: &crate::model::Element) -> Vec<Face> {
        let mut m = Mesh3::default();
        self.element_faces(proj, e, &mut m);
        m.faces
    }

    /// The faces of one element of `proj` (the project itself, or a preview of it).
    fn element_faces(&self, proj: &Project, e: &crate::model::Element, m: &mut Mesh3) {

        let chunk = 1800.0;
        let elev = proj.levels.get(e.level).map(|l| l.elev).unwrap_or(0.0);
        let (ea, eb) = self.joins.ext.get(&e.id).copied().unwrap_or((0.0, 0.0));
        match &e.kind {
            Kind::Wall { a, b, t, h, .. } => {
                let len = a.dist(*b);
                let dir = (*b - *a).norm();
                let mut opens: Vec<(f32, f32, f32, f32)> = vec![];
                for o in &proj.elements {
                    match &o.kind {
                        Kind::Door { host, d, w, h: dh, .. } if *host == e.id => opens.push((d - w * 0.5, d + w * 0.5, 0.0, *dh)),
                        Kind::Window { host, d, w, h: wh, sill } if *host == e.id => opens.push((d - w * 0.5, d + w * 0.5, *sill, sill + wh)),
                        _ => {}
                    }
                }
                opens.sort_by(|x, y| x.0.total_cmp(&y.0));
                let wc = Color32::from_rgb(0xF4, 0xF4, 0xF2);
                let we = Color32::from_rgb(0x8C, 0x8C, 0x8C);
                let mut s = -ea;
                let pt = |s: f32| *a + dir * s;
                for (o0, o1, zb, zt) in &opens {
                    let o0 = o0.max(s);
                    if o0 > s + 1.0 {
                        m.box_seg(pt(s), pt(o0), *t, elev, elev + h, 0.0, 0.0, wc, we, e.id, chunk);
                    }
                    if *zb > 1.0 {
                        m.box_seg(pt(o0), pt(*o1), *t, elev, elev + zb, 0.0, 0.0, wc, we, e.id, chunk);
                    }
                    if *zt < h - 1.0 {
                        m.box_seg(pt(o0), pt(*o1), *t, elev + zt, elev + h, 0.0, 0.0, wc, we, e.id, chunk);
                    }
                    s = o1.max(s);
                }
                if len + eb > s + 1.0 {
                    m.box_seg(pt(s), pt(len + eb), *t, elev, elev + h, 0.0, 0.0, wc, we, e.id, chunk);
                }
            }
            Kind::Door { host, d, w, h, .. } => {
                if let Some((c, dir, _, _)) = proj.host_frame(*host, *d) {
                    let n = door_leaves(*w);
                    let leaf = w / n as f32;
                    for i in 0..n {
                        let a = c - dir * (w * 0.5 - leaf * i as f32);
                        m.box_seg(a, a + dir * leaf, 45.0, elev, elev + h, 0.0, 0.0, Color32::from_rgb(0xB8, 0x8A, 0x58), Color32::from_rgb(0x6A, 0x48, 0x22), e.id, chunk);
                    }
                }
            }
            Kind::Window { host, d, w, h, sill } => {
                if let Some((c, dir, _, _)) = proj.host_frame(*host, *d) {
                    let start = m.faces.len();
                    m.box_seg(c - dir * (w * 0.5), c + dir * (w * 0.5), 30.0, elev + sill, elev + sill + h, 0.0, 0.0, Color32::from_rgb(0x9C, 0xC8, 0xF0), Color32::from_rgb(0x50, 0x78, 0xA8), e.id, chunk);
                    for f in &mut m.faces[start..] {
                        f.alpha = 120;
                    }
                }
            }
            Kind::Column { p, w, d, h } => {
                m.block(*p, *w, *d, 0.0, elev, elev + h, Color32::from_rgb(0xC8, 0xC8, 0xCA), Color32::from_rgb(0x70, 0x70, 0x74), e.id);
            }
            Kind::Duct { a, b, w, h, z, sys } => {
                m.box_seg(*a, *b, *w, elev + z - h * 0.5, elev + z + h * 0.5, ea, eb, sys.solid(), mix(sys.line(), Color32::BLACK, 0.35), e.id, chunk);
            }
            Kind::Pipe { a, b, dia, z, sys } => {
                m.prism(*a, *b, elev + z, dia.max(25.0), ea.min(dia * 0.5), eb.min(dia * 0.5), sys.color(), mix(sys.color(), Color32::BLACK, 0.45), e.id);
            }
            Kind::Tray { a, b, w, h, z, .. } => {
                m.box_seg(*a, *b, *w, elev + z - h * 0.5, elev + z + h * 0.5, ea, eb, Color32::from_rgb(0xE8, 0xB0, 0x6C), Color32::from_rgb(0x8A, 0x52, 0x10), e.id, chunk);
            }
            Kind::Terminal { p, size, z, sys, .. } => {
                m.block(*p, *size, *size, 0.0, elev + z, elev + z + 60.0, Color32::from_rgb(0xF0, 0xF0, 0xF6), sys.line(), e.id);
                m.block(*p, size * 0.4, size * 0.4, 0.0, elev + z + 60.0, elev + z + 260.0, sys.solid(), mix(sys.line(), Color32::BLACK, 0.3), e.id);
            }
            Kind::Equip { p, rot, et: EquipType::Custom(pid), w, d, h, .. } => {
                match (crate::parts::cached(*pid), crate::parts::info(*pid)) {
                    (Some(mesh), Some(info)) if !mesh.empty => {
                        let solid = m.next_solid();
                        mesh.place_faces(*p, *rot, elev, e.id, info.color, self.cam3d.eye(), solid, &mut m.faces)
                    }
                    _ => m.block(*p, *w, *d, *rot, elev, elev + h, Color32::from_rgb(0xB0, 0xB4, 0xBC), Color32::from_rgb(0x50, 0x54, 0x5C), e.id),
                }
            }
            Kind::Equip { p, w, d, h, rot, et, .. } => {
                let base = et.base();
                let (c, ec) = match et {
                    EquipType::Ahu => (Color32::from_rgb(0x74, 0x76, 0x84), Color32::from_rgb(0x50, 0x30, 0x90)),
                    EquipType::Fcu => (Color32::from_rgb(0xB4, 0xBA, 0xAE), Color32::from_rgb(0x40, 0x50, 0x40)),
                    EquipType::Fan => (Color32::from_rgb(0x8C, 0x96, 0xAA), Color32::from_rgb(0x30, 0x38, 0x50)),
                    EquipType::Pump => (Color32::from_rgb(0x5A, 0x7A, 0xB4), Color32::from_rgb(0x20, 0x30, 0x60)),
                    EquipType::Chiller => (Color32::from_rgb(0x9C, 0xAC, 0xC0), Color32::from_rgb(0x30, 0x40, 0x58)),
                    EquipType::Custom(_) => (Color32::from_rgb(0xB0, 0xB4, 0xBC), Color32::from_rgb(0x50, 0x54, 0x5C)),
                };
                m.block(*p, *w, *d, *rot, elev + base, elev + base + h, c, ec, e.id);
            }
            Kind::Sprinkler { p, z } => {
                m.block(*p, 90.0, 90.0, 0.0, elev + z, elev + z + 120.0, Color32::from_rgb(0xE0, 0x30, 0x30), Color32::from_rgb(0x80, 0x10, 0x10), e.id);
            }
            Kind::Light { p, w, d, z, rot } => {
                m.block(*p, *w, *d, *rot, elev + z - 70.0, elev + z, Color32::from_rgb(0xFF, 0xF2, 0xB8), Color32::from_rgb(0xB0, 0x88, 0x00), e.id);
            }
            Kind::Panel { p, w, d, h, rot, .. } => {
                m.block(*p, *w, *d, *rot, elev + 200.0, elev + 200.0 + h, Color32::from_rgb(0xDA, 0xDA, 0xDE), Color32::from_rgb(0x90, 0x20, 0x20), e.id);
            }
            _ => {}
        }
    }

    fn fit3d(&mut self, faces: &[Face], rect: Rect) {
        let mut lo = v3(f32::MAX, f32::MAX, f32::MAX);
        let mut hi = v3(f32::MIN, f32::MIN, f32::MIN);
        for f in faces {
            for p in &f.pts {
                lo = lo.min(*p);
                hi = hi.max(*p);
            }
        }
        // linked Navisworks models as well
        if let Some((a, b)) = self.nw_bounds_3d() {
            lo = lo.min(a);
            hi = hi.max(b);
        }
        if lo.x > hi.x {
            return;
        }
        // what the section box leaves of it
        let sb = self.section_box;
        if sb.enabled {
            let (bl, bh) = (v3(sb.min_mm[0], sb.min_mm[1], sb.min_mm[2]), v3(sb.max_mm[0], sb.max_mm[1], sb.max_mm[2]));
            let (l2, h2) = (lo.max(bl), hi.min(bh));
            (lo, hi) = if l2.x <= h2.x && l2.y <= h2.y && l2.z <= h2.z { (l2, h2) } else { (bl, bh) };
        }

        let center = (lo + hi) * 0.5;
        let cam = self.cam3d;
        let (r, u) = (cam.right(), cam.up());
        let (mut x0, mut x1, mut y0, mut y1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for i in 0..8 {
            let c = v3(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z });
            let d = c - center;
            let (x, y) = (d.dot(r), d.dot(u));
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
        }
        let s = ((rect.width() - 30.0) / (x1 - x0).max(1.0)).min((rect.height() - 30.0) / (y1 - y0).max(1.0));
        self.cam3d.scale = s.clamp(0.0002, 5.0);
        self.cam3d.target = center + r * ((x0 + x1) * 0.5) + u * ((y0 + y1) * 0.5);
    }

    pub fn set_view_dir(&mut self, yaw: f32, pitch: f32) {
        self.cam3d.yaw = yaw;
        self.cam3d.pitch = pitch;
        self.cam3d_init = false;
    }

    pub fn view3d(&mut self, ui: &mut egui::Ui, rect: Rect) {
        self.marks.insert("view3d", rect);
        let resp = ui.interact(rect, egui::Id::new("view3d"), Sense::click_and_drag());
        if resp.is_pointer_button_down_on() {
            self.active_pane = Pane::ThreeD;
        }
        crate::drawcheck::lap("before 3D");
        let (made_of, faces_arc) = self.shown_faces();
        let heat_shown = self.shown3d_info.heat;
        let faces: &[Face] = faces_arc.as_slice();
        crate::drawcheck::lap("3D faces");
        if !self.cam3d_init {
            self.fit3d(&faces, rect);
            if self.first_fit[1] {
                self.first_fit[1] = false;
                self.cam3d.scale *= 1.9;
                // Start framed toward the largest piece of equipment (the air handler),
                // like a working view of the mechanical layout.
                let lvl = self.level();
                let elev = self.proj.levels.get(lvl).map(|l| l.elev).unwrap_or(0.0);
                let big = self
                    .proj
                    .elements
                    .iter()
                    .filter(|e| e.level == lvl)
                    .filter_map(|e| match &e.kind {
                        Kind::Equip { p, w, d, h, .. } => Some((*p, w * d, *h)),
                        _ => None,
                    })
                    .max_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((p, _, h)) = big {
                    let goal = v3(p.x, p.y, elev + h * 0.5);
                    let tgt = self.cam3d.target;
                    self.cam3d.target = tgt + (goal - tgt) * 0.55;
                }
            }
            self.cam3d_init = true;
        }
        let mods = ui.input(|i| i.modifiers);
        // a handle of the section box takes the drag first
        let handle = self.box_handle_input(&resp, rect, ui);
        // orbit / pan / zoom
        let orbit = !handle && resp.dragged_by(PointerButton::Primary) && !mods.shift;
        let pan = !handle && (resp.dragged_by(PointerButton::Middle) || resp.dragged_by(PointerButton::Secondary) || (resp.dragged_by(PointerButton::Primary) && mods.shift));
        if orbit {
            let d = resp.drag_delta();
            self.cam3d.yaw -= d.x * 0.008;
            self.cam3d.pitch = (self.cam3d.pitch + d.y * 0.008).clamp(PITCH_MIN, PITCH_MAX);
        } else if pan {
            let d = resp.drag_delta();
            let cam = self.cam3d;
            self.cam3d.target = cam.target - cam.right() * (d.x / cam.scale) + cam.up() * (d.y / cam.scale);
        }
        if let Some(hp) = resp.hover_pos() {
            let (scroll, zoom) = ui.input(|i| (i.raw_scroll_delta.y, i.zoom_delta()));
            let mut factor = zoom;
            if scroll != 0.0 {
                factor *= (scroll * 0.0018).exp();
            }
            if (factor - 1.0).abs() > 1e-4 {
                let cam = self.cam3d;
                let off = hp - rect.center();
                let world = cam.target + cam.right() * (off.x / cam.scale) - cam.up() * (off.y / cam.scale);
                let ns = (cam.scale * factor).clamp(0.0002, 5.0);
                self.cam3d.scale = ns;
                self.cam3d.target = world - cam.right() * (off.x / ns) + cam.up() * (off.y / ns);
            }
        }
        if resp.double_clicked_by(PointerButton::Middle) {
            self.cam3d_init = false;
        }

        // paint
        let painter = ui.painter_at(rect);
        // soft background like the reference: white with a faint gradient
        painter.rect_filled(rect, 0.0, Color32::WHITE);
        // many faces become one picture, as with a linked model: drawn one by one they would be
        // millions of points (elements built from a large model)
        // a lid can be large: painted back to front it would come out in front of what is
        // before it, so a box is always drawn with depth
        let linked = self.nw_in_3d() || faces.len() > MANY_FACES || self.section_box.enabled;
        let screen_polys = if linked {
            self.nw_paint_3d(&painter, rect, &faces, made_of);
            vec![]
        } else {
            self.paint_faces(&painter, rect, &faces)
        };
        self.paint_clashes_3d(&painter, rect);
        if self.section_box.enabled {
            self.paint_box(&painter, rect);
        }
        if let Some(hm) = self.heat.as_ref().map(|h| h.1.clone()).filter(|_| self.heatmap_mode != HeatmapMode::None) {
            crate::heat::paint_legend(&painter, rect, &hm, heat_shown, self.nw_in_3d());
        }
        crate::drawcheck::lap("3D paint");

        // picking
        self.hover3d = None;
        self.nwv.hover[0] = None;
        if let Some(hp) = resp.hover_pos().filter(|_| !resp.dragged()) {
            if linked {
                match self.nw_under(hp) {
                    Under::Own(i) => self.hover3d = faces.get(i).map(|f| f.id).filter(|id| *id != 0),
                    Under::Model(p) => self.nwv.hover[0] = Some(p),
                    Under::Nothing => {}
                }
            } else {
                self.hover3d = screen_polys.iter().rev().find(|(_, poly)| poly.len() >= 3 && point_in(hp, poly)).map(|x| x.0);
            }
        }
        if resp.clicked_by(PointerButton::Primary) {
            match (self.hover3d, self.nwv.hover[0]) {
                (Some(id), _) => {
                    if mods.shift {
                        self.sel.remove(&id);
                    } else if mods.ctrl {
                        if !self.sel.insert(id) {
                            self.sel.remove(&id);
                        }
                    } else {
                        self.sel.clear();
                        self.sel.insert(id);
                        self.nwv.sel.clear();
                    }
                }
                (None, Some(p)) => self.nw_click(Some(p), mods),
                (None, None) => {
                    if !mods.ctrl && !mods.shift {
                        self.sel.clear();
                        self.nwv.sel.clear();
                    }
                }
            }
        }
        if resp.secondary_clicked() {
            // the menu is about what was clicked
            if let Some(p) = self.nwv.hover[0].filter(|p| !self.nwv.sel.contains(p)) {
                self.nw_click(Some(p), Default::default());
            }
        }
        let tip = self.hover3d.and_then(|id| self.heat.as_ref().and_then(|h| h.1.tip(id)));
        let txt = match (self.hover3d, self.nwv.hover[0]) {
            (Some(id), _) => self.proj.get(id).map(|e| e.describe()).map(|d| match &tip {
                Some(w) => format!("{d}\n{w}"),
                None => d,
            }),
            (None, Some(p)) => Some(self.nw_describe(p)),
            _ => None,
        };
        if let Some(txt) = txt {
            resp.clone().on_hover_text_at_pointer(txt);
        }
        resp.context_menu(|ui| {
            ui.set_min_width(170.0);
            self.nwd_menu(ui);
            if ui.button(t("홈 뷰", "Home view")).clicked() {
                self.set_view_dir(-2.25, 0.62);
                ui.close_menu();
            }
            if ui.button(t("창에 맞게 줌", "Zoom to fit")).clicked() {
                self.cam3d_init = false;
                ui.close_menu();
            }
            ui.separator();
            for s in [VisualStyle::Wireframe, VisualStyle::Hidden, VisualStyle::Shaded, VisualStyle::Consistent] {
                if ui.radio(self.style3d == s, s.name()).clicked() {
                    self.style3d = s;
                    ui.close_menu();
                }
            }
            ui.separator();
            if ui.checkbox(&mut self.all_levels_3d, t("모든 레벨 표시", "Show all levels")).clicked() {
                self.cam3d_init = false;
                ui.close_menu();
            }
            ui.separator();
            if ui.checkbox(&mut self.section_box.enabled, t("단면 박스", "Section box")).clicked() {
                if self.section_box.enabled {
                    // with nothing to fit to it stays off and says so
                    self.section_box.enabled = false;
                    self.fit_section_box();
                } else {
                    self.box_ui = Default::default();
                }
                ui.close_menu();
            }
            if ui.button(t("단면 박스 맞춤", "Fit section box")).clicked() {
                self.fit_section_box();
                ui.close_menu();
            }
            ui.separator();
            ui.menu_button(t("히트맵", "Heatmap"), |ui| {
                for m in HeatmapMode::ALL {
                    if ui.radio(self.heatmap_mode == m, m.label()).clicked() {
                        self.heatmap_mode = m;
                        ui.close_menu();
                    }
                }
            });
        });

        self.paint_copilot_ghost_3d(&painter, rect);
        self.view_cube(ui, rect);
        self.box_panel(ui.ctx(), rect);
        self.box_notes(&ui.ctx().clone(), &painter, rect, faces.len());
        // level label
        let lv = if self.all_levels_3d { t("모든 레벨", "All levels").to_string() } else { format!("{}: {}", t("레벨", "Level"), self.proj.level_name(self.level())) };
        let galley = painter.layout_no_wrap(lv, theme::font(11.0), Color32::from_rgb(0x58, 0x60, 0x70));
        let lr = Rect::from_min_size(pos2(rect.left() + 6.0, rect.bottom() - 8.0 - galley.size().y), galley.size()).expand2(vec2(3.0, 1.0));
        painter.rect_filled(lr, 2.0, Color32::from_rgba_unmultiplied(255, 255, 255, 225));
        painter.galley(lr.min + vec2(3.0, 1.0), galley, Color32::from_rgb(0x58, 0x60, 0x70));
    }

    /// Paint the program's own elements from back to front. Returns what can be clicked, in
    /// the same order.
    fn paint_faces(&self, painter: &Painter, rect: Rect, faces: &[Face]) -> Vec<(u64, Vec<Pos2>)> {
        let cam = self.cam3d;
        let eye = cam.eye();
        let style = self.style3d_drawn();
        let wire = style == VisualStyle::Wireframe;
        let mut order: Vec<(f32, usize)> = faces
            .iter()
            .enumerate()
            .filter(|(_, f)| wire || f.n.dot(eye) > 1e-4)
            .map(|(i, f)| {
                let mut c = V3::default();
                for p in &f.pts {
                    c = c + *p;
                }
                let c = c * (1.0 / f.pts.len() as f32);
                ((c - cam.target).dot(eye), i)
            })
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut screen_polys: Vec<(u64, Vec<Pos2>)> = Vec::with_capacity(order.len());
        let clip = rect.expand(50.0);
        for (_, i) in &order {
            let f = &faces[*i];
            let mut pts: Vec<Pos2> = f.pts.iter().map(|p| cam.project(rect, *p)).collect();
            let mut bb = Rect::NOTHING;
            for p in &pts {
                bb.extend_with(*p);
            }
            if !bb.intersects(clip) {
                continue;
            }
            let sel = f.id != 0 && self.sel.contains(&f.id);
            let hov = f.id != 0 && (self.hover3d == Some(f.id) || self.hover == Some(f.id));
            let base = f.color;
            let mut fill = match style {
                VisualStyle::Shaded => shade(base, f.n),
                VisualStyle::Consistent => base,
                VisualStyle::Hidden => Color32::WHITE,
                VisualStyle::Wireframe => Color32::TRANSPARENT,
            };
            let mut edge = if style == VisualStyle::Hidden && f.edge == Color32::from_rgb(0x8C, 0x8C, 0x8C) { Color32::from_rgb(0x40, 0x40, 0x40) } else { f.edge };
            if sel {
                fill = mix(fill, theme::SEL, 0.5);
                edge = theme::SEL;
            } else if hov {
                fill = mix(fill, theme::HOVER, 0.25);
                edge = theme::HOVER;
            }
            if f.alpha < 255 && fill != Color32::TRANSPARENT {
                fill = Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), f.alpha);
            }
            let orig = pts.clone();
            if !wire {
                if bb.width() < 0.3 || bb.height() < 0.3 {
                    continue;
                }
                dilate(&mut pts, 0.45);
                painter.add(Shape::convex_polygon(pts, fill, Stroke::NONE));
            }
            let n = orig.len();
            let lw = if sel || hov { 1.6 } else { 1.0 };
            for k in 0..n {
                if (wire && f.lines.is_none()) || (k < 16 && f.edges & (1 << k) != 0) {
                    painter.line_segment([orig[k], orig[(k + 1) % n]], Stroke::new(lw, edge));
                }
            }
            if let Some(ls) = &f.lines {
                for l in ls {
                    painter.line_segment([cam.project(rect, l[0]), cam.project(rect, l[1])], Stroke::new(lw, edge));
                }
            }
            if f.id != 0 {
                screen_polys.push((f.id, orig));
            }
        }
        screen_polys
    }

    fn view_cube(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let size = 26.0;
        let c = pos2(rect.right() - 72.0, rect.top() + 70.0);
        let area = Rect::from_center_size(c, vec2(size * 4.2, size * 4.2));
        let painter = ui.painter_at(rect);
        let cam = self.cam3d;
        let (r, u, e) = (cam.right(), cam.up(), cam.eye());
        let proj = |p: V3| pos2(c.x + p.dot(r) * size, c.y - p.dot(u) * size);
        // compass ring
        let ring: Vec<Pos2> = (0..=48).map(|i| {
            let a = i as f32 / 48.0 * TAU;
            proj(v3(a.cos() * 1.75, a.sin() * 1.75, -1.0))
        }).collect();
        painter.add(Shape::line(ring.clone(), Stroke::new(5.0, Color32::from_rgba_unmultiplied(200, 205, 212, 200))));
        painter.add(Shape::line(ring, Stroke::new(1.0, Color32::from_rgb(0xA8, 0xAE, 0xB8))));
        for (label, ang) in [(t("북", "N"), FRAC_PI_2), (t("동", "E"), 0.0), (t("남", "S"), -FRAC_PI_2), (t("서", "W"), PI)] {
            let p = proj(v3(ang.cos() * 1.75, ang.sin() * 1.75, -1.0));
            painter.circle_filled(p, 6.0, Color32::from_rgb(0xF4, 0xF5, 0xF7));
            painter.text(p, Align2::CENTER_CENTER, label, theme::font(9.5), Color32::from_rgb(0x50, 0x58, 0x66));
        }
        // faces
        let faces: [(V3, &str, f32, f32); 6] = [
            (v3(0.0, 0.0, 1.0), t("위", "TOP"), -FRAC_PI_2, 1.553),
            (v3(0.0, 0.0, -1.0), t("아래", "BOTTOM"), -FRAC_PI_2, -1.553),
            (v3(0.0, -1.0, 0.0), t("앞", "FRONT"), -FRAC_PI_2, 0.0),
            (v3(0.0, 1.0, 0.0), t("뒤", "BACK"), FRAC_PI_2, 0.0),
            (v3(1.0, 0.0, 0.0), t("오른쪽", "RIGHT"), 0.0, 0.0),
            (v3(-1.0, 0.0, 0.0), t("왼쪽", "LEFT"), PI, 0.0),
        ];
        let resp = ui.interact(area, egui::Id::new("viewcube"), Sense::click_and_drag());
        let hp = resp.hover_pos();
        let mut vis: Vec<(f32, usize, Vec<Pos2>)> = vec![];
        for (i, (n, _, _, _)) in faces.iter().enumerate() {
            let d = n.dot(e);
            if d <= 0.01 {
                continue;
            }
            // two axes spanning the face
            let a1 = if n.z.abs() > 0.5 { v3(1.0, 0.0, 0.0) } else { v3(0.0, 0.0, 1.0) };
            let a2 = v3(n.y * a1.z - n.z * a1.y, n.z * a1.x - n.x * a1.z, n.x * a1.y - n.y * a1.x);
            let pts: Vec<Pos2> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].iter().map(|(s1, s2)| proj(*n + a1 * *s1 + a2 * *s2)).collect();
            vis.push((d, i, pts));
        }
        vis.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut hovered_face = None;
        if let Some(hp) = hp {
            for (_, i, pts) in vis.iter().rev() {
                if point_in(hp, pts) {
                    hovered_face = Some(*i);
                    break;
                }
            }
        }
        for (d, i, pts) in &vis {
            let base = if hovered_face == Some(*i) { Color32::from_rgb(0xBF, 0xDB, 0xF8) } else { Color32::from_rgb(0xEC, 0xEE, 0xF1) };
            let fill = theme::scale(base, 0.86 + 0.14 * d);
            painter.add(Shape::convex_polygon(pts.clone(), fill, Stroke::new(1.0, Color32::from_rgb(0x8A, 0x90, 0x9A))));
            if *d > 0.35 {
                let mut cc = Pos2::ZERO;
                for p in pts {
                    cc += p.to_vec2();
                }
                let cc = pos2(cc.x / 4.0, cc.y / 4.0);
                painter.text(cc, Align2::CENTER_CENTER, faces[*i].1, theme::font(9.0 + 2.0 * d), Color32::from_rgb(0x48, 0x50, 0x5C));
            }
        }
        // home button
        let hr = Rect::from_center_size(pos2(area.left() + 8.0, area.top() + 10.0), vec2(16.0, 16.0));
        let hresp = ui.interact(hr, egui::Id::new("vc_home"), Sense::click());
        if hresp.hovered() {
            painter.rect_filled(hr.expand(2.0), 2.0, theme::BTN_HOVER);
        }
        icons::draw(&painter, hr, Icon::Home, true);
        if hresp.on_hover_text(t("홈 뷰", "Home view")).clicked() {
            self.set_view_dir(-2.25, 0.62);
        }
        if resp.dragged_by(PointerButton::Primary) {
            let d = resp.drag_delta();
            self.cam3d.yaw -= d.x * 0.012;
            self.cam3d.pitch = (self.cam3d.pitch + d.y * 0.012).clamp(PITCH_MIN, PITCH_MAX);
        } else if resp.clicked() {
            if let Some(i) = hovered_face {
                let (_, _, yaw, pitch) = faces[i];
                self.set_view_dir(yaw, pitch);
            }
        }
        if hovered_face.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let _ = painter_unused(&painter);
    }
}

fn painter_unused(_p: &Painter) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_box_intersects_and_clips() {
        let mut sb = SectionBox {
            enabled: false,
            min_mm: [0.0, 0.0, 0.0],
            max_mm: [1000.0, 1000.0, 3000.0],
        };
        // Disabled passes everything
        assert!(sb.intersects_face(&[v3(5000.0, 5000.0, 0.0)]));
        sb.enabled = true;
        // Inside passes
        assert!(sb.intersects_face(&[v3(200.0, 300.0, 500.0), v3(400.0, 300.0, 500.0)]));
        // Outside is clipped
        assert!(!sb.intersects_face(&[v3(2000.0, 2000.0, 500.0), v3(2500.0, 2000.0, 500.0)]));
    }

    #[test]
    fn heatmap_color_gradient_endpoints() {
        let lo = heatmap_color(0.0);
        let hi = heatmap_color(1.0);
        assert!(lo.b() > lo.r(), "low value should be bluish");
        assert!(hi.r() > hi.b(), "high value should be reddish");
    }
}

#[cfg(test)]
#[path = "view3d_clip_tests.rs"]
mod clip_tests;

#[cfg(test)]
#[path = "view3d_box_tests.rs"]
mod box_tests;

#[cfg(test)]
#[path = "view3d_fix_tests.rs"]
mod fix_tests;

// ===========================================================================
// The section box on the screen (5B V3, V5, V6, V7)
// ===========================================================================

impl App {
    /// Around the program's own elements and the linked models in the 3D view (mm).
    pub fn view_bounds_3d(&mut self) -> Option<([f32; 3], [f32; 3])> {
        let (_, faces) = self.faces_3d();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        // 5B-1 (review 3): a point that is not a number or infinite (a broken element) is left out
        for p in faces.iter().flat_map(|f| &f.pts).filter(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
                lo[k] = lo[k].min(v);
                hi[k] = hi[k].max(v);
            }
        }
        if let Some((a, b)) = self.nw_bounds_3d() {
            for (k, (a, b)) in [(a.x, b.x), (a.y, b.y), (a.z, b.z)].into_iter().enumerate() {
                lo[k] = lo[k].min(a);
                hi[k] = hi[k].max(b);
            }
        }
        (lo[0] <= hi[0]).then_some((lo, hi))
    }

    /// 5B-1 (review 3): around the whole model: what is shown, the elements of every level
    /// (shown or not) and the linked models at all heights. Points that are not numbers or
    /// infinite are left out. None: there is no model.
    pub fn model_bounds_all(&mut self) -> Option<([f32; 3], [f32; 3])> {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        let mut put = |a: [f32; 3], b: [f32; 3]| {
            if a.iter().chain(&b).all(|v| v.is_finite()) {
                for k in 0..3 {
                    lo[k] = lo[k].min(a[k]);
                    hi[k] = hi[k].max(b[k]);
                }
            }
        };
        if let Some((a, b)) = self.view_bounds_3d() {
            put(a, b);
        }
        for e in &self.proj.elements {
            for s in crate::solids::element_solids(&self.proj, None, e) {
                let (a, b) = s.bbox();
                put(a, b);
            }
        }
        if let Some((a, b)) = self.nw_bounds_all() {
            put(a, b);
        }
        (lo[0] <= hi[0]).then_some((lo, hi))
    }

    /// 5B-1 (review 2, 3): is the point in the model, that is in the elements of every level
    /// and the linked models with 500 mm round them? Not a number, infinite, or no model: no.
    pub fn in_model_range(&mut self, p: [f32; 3]) -> bool {
        self.model_bounds_all().is_some_and(|(lo, hi)| in_range(p, lo, hi))
    }

    /// How far the numbers of the section box go: what is shown and 200 mm round it (and
    /// the box itself).
    pub fn section_range(&mut self) -> ([f32; 3], [f32; 3]) {
        let sb = self.section_box;
        let (mut lo, mut hi) = (sb.min_mm, sb.max_mm);
        if let Some((a, b)) = self.view_bounds_3d() {
            for k in 0..3 {
                lo[k] = lo[k].min(a[k] - 200.0);
                hi[k] = hi[k].max(b[k] + 200.0);
            }
        }
        (lo, hi)
    }

    /// Fit the section box to what is shown and switch it on. With nothing to fit it stays
    /// as it is and says so.
    pub fn fit_section_box(&mut self) -> bool {
        match self.view_bounds_3d() {
            Some((lo, hi)) => {
                self.section_box.fit_to(lo, hi);
                self.section_box.enabled = true;
                self.box_ui = Default::default();
                true
            }
            None => {
                self.status = t("맞출 요소가 없습니다.", "There is nothing to fit the box to.").into();
                false
            }
        }
    }

    /// The box round the selection, 500 mm out.
    pub fn section_to_selection(&mut self) {
        let (_, faces) = self.faces_3d();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        let mut grow = |v: [f32; 3], w: [f32; 3]| {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(w[k]);
            }
        };
        for p in faces.iter().filter(|f| f.id != 0 && self.sel.contains(&f.id)).flat_map(|f| &f.pts) {
            grow([p.x, p.y, p.z], [p.x, p.y, p.z]);
        }
        for p in self.nwv.sel.clone() {
            if let Some((s, i)) = self.nw_item(p) {
                let (a, b) = s.boxes[i];
                grow(a, b);
            }
        }
        if lo[0] > hi[0] {
            self.status = t("선택한 요소가 없습니다.", "Nothing is selected.").into();
            return;
        }
        self.section_box.min_mm = lo.map(|v| v - 500.0);
        self.section_box.max_mm = hi.map(|v| v + 500.0);
        self.section_box.enabled = true;
        self.box_ui = Default::default();
    }

    /// Z from this level's floor to the next level's (or this level's height).
    pub fn section_to_level(&mut self) {
        let lvl = self.level();
        let Some(l) = self.proj.levels.get(lvl) else { return };
        let z0 = l.elev;
        let z1 = self.proj.levels.iter().map(|o| o.elev).filter(|e| *e > z0 + 1.0).fold(f32::MAX, f32::min);
        let z1 = if z1 == f32::MAX { z0 + l.height.max(MIN_GAP) } else { z1 };
        if !self.section_box.enabled && !self.fit_section_box() {
            return;
        }
        self.section_box.min_mm[2] = z0;
        self.section_box.max_mm[2] = z1.max(z0 + MIN_GAP);
        self.box_ui = Default::default();
    }

    /// 5B V8: with a heatmap on, the colours are drawn as they are (the Consistent style).
    pub fn style3d_drawn(&self) -> VisualStyle {
        if self.heatmap_mode == HeatmapMode::None { self.style3d } else { VisualStyle::Consistent }
    }

    /// Is a point of `level` (None: of no level) in the 3D view: on a shown level, and in the
    /// section box when it is on?

    pub fn in_view_3d(&self, p: V3, level: Option<usize>) -> bool {
        let lv = self.all_levels_3d || level.is_none_or(|l| l == self.level());
        lv && (!self.section_box.enabled || self.section_box.contains(p))
    }

    /// The box the 3D view draws: the one waiting to be cut while a slow cut waits.
    pub fn box_drawn(&self) -> SectionBox {
        self.box_ui.pending.unwrap_or(self.section_box)
    }

    /// Set the section box from a handle or a number: at once, or, when cutting is slow,
    /// once it is let go (`moving`).
    fn box_to(&mut self, b: SectionBox, moving: bool) {
        if moving && self.box_ui.clip_ms > SLOW_CLIP_MS {
            self.box_ui.pending = Some(b);
        } else {
            self.section_box = b;
            self.box_ui.pending = None;
        }
    }

    /// Where the handles of the box are on the screen, and their axes there. Handles whose
    /// axis points almost at the viewer are left out.
    fn box_handles(&self, rect: Rect) -> Vec<(usize, usize, Pos2, Vec2)> {
        let cam = self.cam3d;
        let (r, u) = (cam.right(), cam.up());
        self.box_drawn()
            .handles()
            .into_iter()
            .filter_map(|(ax, side, p)| {
                let a2 = [vec2(r.x, -u.x), vec2(r.y, -u.y), vec2(r.z, -u.z)][ax];
                drag_mm(Vec2::ZERO, a2, 1.0)?;
                Some((ax, side, cam.project(rect, p), a2))
            })
            .collect()
    }

    /// The handle (axis, side) a drag from `from` takes: the nearest within 10 px, but none
    /// under the view cube, which turns the view.
    pub(crate) fn handle_at(&self, rect: Rect, from: Pos2) -> Option<(usize, usize)> {
        let cube = Rect::from_center_size(pos2(rect.right() - 72.0, rect.top() + 70.0), vec2(26.0 * 4.2, 26.0 * 4.2));
        if cube.contains(from) {
            return None;
        }
        let near = self.box_handles(rect).into_iter().filter(|h| h.2.distance(from) <= 10.0).min_by(|a, b| a.2.distance(from).total_cmp(&b.2.distance(from)));
        near.map(|(ax, side, _, _)| (ax, side))
    }

    /// Handles take a drag before the view turns: true while one is dragged.
    fn box_handle_input(&mut self, resp: &egui::Response, rect: Rect, ui: &egui::Ui) -> bool {
        if !self.section_box.enabled {
            self.box_ui.drag = None;
            return false;
        }
        if resp.drag_started_by(PointerButton::Primary) {
            let from = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
            if let Some((ax, side)) = from.and_then(|p| self.handle_at(rect, p)) {
                let b = self.box_drawn();
                let v = if side == 0 { b.min_mm[ax] } else { b.max_mm[ax] };
                self.box_ui.drag = Some((ax, side, v, Vec2::ZERO));
            }
        }
        let Some((ax, side, start, moved)) = self.box_ui.drag else { return false };
        if resp.dragged_by(PointerButton::Primary) {
            let moved = moved + resp.drag_delta();
            self.box_ui.drag = Some((ax, side, start, moved));
            let a2 = self.box_handles(rect).into_iter().find(|h| h.0 == ax && h.1 == side).map(|h| h.3);
            if let Some(mm) = a2.and_then(|a2| drag_mm(moved, a2, self.cam3d.scale)) {
                let range = self.section_range();
                let mut b = self.box_drawn();
                b.set(ax, side, start + mm, range);
                self.box_to(b, true);
            }
            return true;
        }
        // let go
        self.box_ui.drag = None;
        if let Some(b) = self.box_ui.pending.take() {
            self.section_box = b;
        }
        false
    }

    /// The outline of the box and its handles, over the picture.
    fn paint_box(&self, painter: &Painter, rect: Rect) {
        let sb = self.box_drawn();
        let [x0, y0, z0] = sb.min_mm;
        let [x1, y1, z1] = sb.max_mm;
        let corners = [v3(x0, y0, z0), v3(x1, y0, z0), v3(x1, y1, z0), v3(x0, y1, z0), v3(x0, y0, z1), v3(x1, y0, z1), v3(x1, y1, z1), v3(x0, y1, z1)];
        let edges = [(0, 1), (1, 2), (2, 3), (3, 0), (4, 5), (5, 6), (6, 7), (7, 4), (0, 4), (1, 5), (2, 6), (3, 7)];
        let stroke = Stroke::new(1.2, Color32::from_rgba_unmultiplied(0x25, 0x63, 0xEB, 180));
        for (i, j) in edges {
            painter.line_segment([self.cam3d.project(rect, corners[i]), self.cam3d.project(rect, corners[j])], stroke);
        }
        let active = self.box_ui.drag.map(|d| (d.0, d.1));
        for (ax, side, p, _) in self.box_handles(rect) {
            let on = active == Some((ax, side));
            painter.circle(p, if on { 6.5 } else { 5.0 }, if on { Color32::from_rgb(0x25, 0x63, 0xEB) } else { Color32::WHITE }, Stroke::new(1.5, Color32::from_rgb(0x25, 0x63, 0xEB)));
        }
    }

    /// The small board of the box at the top right, under the view cube.
    fn box_panel(&mut self, ctx: &egui::Context, rect: Rect) {
        if !self.section_box.enabled {
            return;
        }
        let (rlo, rhi) = self.section_range();
        let pos = pos2(rect.right() - 8.0, rect.top() + 132.0);
        egui::Area::new(egui::Id::new("section_box_panel")).fixed_pos(pos).pivot(Align2::RIGHT_TOP).order(egui::Order::Foreground).constrain_to(rect).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).inner_margin(6).show(ui, |ui| {
                ui.label(egui::RichText::new(t("단면 상자 (mm)", "Section box (mm)")).strong());
                let mut b = self.box_drawn();
                let (mut changed, mut moving) = (false, false);
                egui::Grid::new("section_box_grid").num_columns(3).spacing([4.0, 3.0]).show(ui, |ui| {
                    for (ax, name) in ["X", "Y", "Z"].into_iter().enumerate() {
                        ui.label(name);
                        for side in 0..2 {
                            let mut v = if side == 0 { b.min_mm[ax] } else { b.max_mm[ax] };
                            let r = ui.add(egui::DragValue::new(&mut v).speed(10.0).fixed_decimals(0).range(rlo[ax]..=rhi[ax]));
                            if r.changed() {
                                b.set(ax, side, v, (rlo, rhi));
                                changed = true;
                            }
                            moving |= r.dragged();
                        }
                        ui.end_row();
                    }
                });
                if changed {
                    self.box_to(b, moving);
                } else if !moving && self.box_ui.drag.is_none() {
                    if let Some(p) = self.box_ui.pending.take() {
                        self.section_box = p;
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button(t("맞춤", "Fit")).clicked() {
                        self.fit_section_box();
                    }
                    let any = !self.sel.is_empty() || !self.nwv.sel.is_empty();
                    if ui.add_enabled(any, egui::Button::new(t("선택 둘레", "Selection"))).clicked() {
                        self.section_to_selection();
                    }
                    if ui.button(t("현재 레벨", "This level")).clicked() {
                        self.section_to_level();
                    }
                    if ui.button(t("끄기", "Off")).clicked() {
                        self.section_box.enabled = false;
                        self.box_ui = Default::default();
                    }
                });
            });
        });
    }

    /// What the box hides, said at the bottom of the view; and an empty box, in the middle.
    fn box_notes(&mut self, ctx: &egui::Context, painter: &Painter, rect: Rect, own_faces: usize) {
        if !self.section_box.enabled {
            return;
        }
        let sb = self.section_box;
        let linked = self.nw_bounds_3d().is_some_and(|(a, b)| sb.overlaps([a.x, a.y, a.z], [b.x, b.y, b.z]));
        if own_faces == 0 && !linked {
            painter.text(rect.center(), Align2::CENTER_CENTER, t("상자 안에 요소가 없습니다", "Nothing is inside the box"), theme::font(13.0), Color32::from_rgb(0x58, 0x60, 0x70));
        }
        let hidden = self.shown3d_info.clip.hidden;
        if hidden == 0 {
            return;
        }
        egui::Area::new(egui::Id::new("section_box_hidden")).fixed_pos(pos2(rect.center().x, rect.bottom() - 30.0)).pivot(Align2::CENTER_BOTTOM).order(egui::Order::Foreground).constrain_to(rect).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("{}: {hidden}{}", t("단면 상자", "Section box"), t("개 가림", " hidden")));
                    if ui.button(t("맞춤", "Fit")).clicked() {
                        self.fit_section_box();
                    }
                    if ui.button(t("끄기", "Off")).clicked() {
                        self.section_box.enabled = false;
                        self.box_ui = Default::default();
                    }
                });
            });
        });
    }
}
