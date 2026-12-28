//! A simple shaded 3D view (orthographic, painter's algorithm) with a view cube.

use crate::app::{App, Pane};
use crate::i18n::t;
use crate::icons::{self, Icon};
use crate::model::*;
use crate::nwview::Under;
use crate::theme::{self, mix};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Painter, PointerButton, Pos2, Rect, Sense, Shape, Stroke};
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
    Velocity,
    PressureLoss,
    VoltageDrop,
    Cost,
    EmbodiedCarbon,
}

impl HeatmapMode {
    pub const ALL: [HeatmapMode; 6] = [
        HeatmapMode::None,
        HeatmapMode::Velocity,
        HeatmapMode::PressureLoss,
        HeatmapMode::VoltageDrop,
        HeatmapMode::Cost,
        HeatmapMode::EmbodiedCarbon,
    ];

    pub fn label(self) -> &'static str {
        match self {
            HeatmapMode::None => t("기본 색상", "Default"),
            HeatmapMode::Velocity => t("유속", "Velocity"),
            HeatmapMode::PressureLoss => t("압력손실", "Pressure loss"),
            HeatmapMode::VoltageDrop => t("전압강하", "Voltage drop"),
            HeatmapMode::Cost => t("공사비", "Cost"),
            HeatmapMode::EmbodiedCarbon => t("탄소배출", "Carbon"),
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            HeatmapMode::None => "",
            HeatmapMode::Velocity => "m/s",
            HeatmapMode::PressureLoss => "Pa/m",
            HeatmapMode::VoltageDrop => "%",
            HeatmapMode::Cost => "KRW",
            HeatmapMode::EmbodiedCarbon => "kgCO2e",
        }
    }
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

/// Compute normalized `0.0..=1.0` heatmap values per element ID for the active `HeatmapMode`.
pub fn compute_heatmap_metrics(proj: &Project, mode: HeatmapMode) -> (std::collections::HashMap<u64, f32>, f32) {
    use std::collections::HashMap;
    let mut raw: HashMap<u64, f32> = HashMap::new();
    if mode == HeatmapMode::None {
        return (raw, 0.0);
    }
    match mode {
        HeatmapMode::EmbodiedCarbon => {
            raw = crate::hvacload::element_embodied_carbon_map(proj);
        }
        HeatmapMode::Velocity => {
            for e in &proj.elements {
                let v = match &e.kind {
                    Kind::Duct { w, h, .. } => {
                        let area = ((*w * *h) / 1_000_000.0).max(0.02);
                        (0.35 / area).min(12.0)
                    }
                    Kind::Pipe { dia, .. } => {
                        let r = (*dia * 0.5) / 1000.0;
                        let area = (std::f32::consts::PI * r * r).max(0.0005);
                        (0.003 / area).min(3.5)
                    }
                    _ => continue,
                };
                raw.insert(e.id, v);
            }
        }
        HeatmapMode::PressureLoss => {
            for e in &proj.elements {
                let loss = match &e.kind {
                    Kind::Duct { w, h, .. } => {
                        let dh = (2.0 * *w * *h / (*w + *h).max(1.0)).max(50.0);
                        (250.0 / dh).min(4.0)
                    }
                    Kind::Pipe { dia, .. } => (8000.0_f32 / (*dia).max(15.0)).min(600.0),
                    _ => continue,
                };
                raw.insert(e.id, loss);
            }
        }
        HeatmapMode::VoltageDrop => {
            for e in &proj.elements {
                if let Kind::Tray { a, b, w, .. } = &e.kind {
                    let len_m = a.dist(*b) / 1000.0;
                    let drop = (len_m * 0.12 * (300.0 / (*w).max(50.0))).min(5.0);
                    raw.insert(e.id, drop);
                }
            }
        }
        HeatmapMode::Cost => {
            for e in &proj.elements {
                let c = match &e.kind {
                    Kind::Duct { a, b, w, h, .. } => (a.dist(*b) / 1000.0) * (2.0 * (*w + *h) / 1000.0) * 45000.0,
                    Kind::Pipe { a, b, dia, .. } => (a.dist(*b) / 1000.0) * (*dia * 350.0),
                    Kind::Tray { a, b, w, .. } => (a.dist(*b) / 1000.0) * (*w * 120.0),
                    Kind::Equip { w, d, h, .. } => (*w * *d * *h / 1_000_000_000.0).max(0.1) * 1_500_000.0,
                    Kind::Wall { a, b, h, .. } => (a.dist(*b) / 1000.0) * (*h / 1000.0) * 120000.0,
                    _ => 0.0,
                };
                if c > 0.0 {
                    raw.insert(e.id, c);
                }
            }
        }
        HeatmapMode::None => {}
    }
    let max_val = raw.values().copied().fold(0.0_f32, f32::max);
    if max_val > 1e-6 {
        for v in raw.values_mut() {
            *v = (*v / max_val).clamp(0.0, 1.0);
        }
    }
    (raw, max_val)
}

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
}

#[derive(Default)]
struct Mesh3 {
    faces: Vec<Face>,
}

const ALL_EDGES: u16 = 0xFFFF;

/// Faces the 3D view still draws one by one, as shapes; more are drawn as one picture.
pub(crate) const MANY_FACES: usize = 20_000;

impl Mesh3 {
    fn face(&mut self, pts: Vec<V3>, n: V3, color: Color32, edge: Color32, edges: u16, id: u64) {
        self.faces.push(Face { pts, n, color, edge, edges, id, alpha: 255, lines: None });
    }

    /// Box along a segment, split into chunks for better depth sorting.
    #[allow(clippy::too_many_arguments)]
    fn box_seg(&mut self, a: P2, b: P2, w: f32, z0: f32, z1: f32, ea: f32, eb: f32, color: Color32, edge: Color32, id: u64, chunk: f32) {
        let len0 = a.dist(b);
        if len0 < 1.0 {
            return;
        }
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
        (self.rev, self.levels_3d(), self.nw_has_floors(), self.proj.elements.len(), self.temp_hidden.len()).hash(&mut h);
        for id in &self.temp_hidden {
            id.hash(&mut h);
        }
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

    pub fn build_faces(&self) -> Vec<Face> {
        let mut m = Mesh3::default();
        let levels = self.levels_3d();
        let chunk = 1800.0;
        for &lvl in &levels {
            let elev = self.proj.levels.get(lvl).map(|l| l.elev).unwrap_or(0.0);
            // floor slab under the walls of this level
            let mut lo = p2(f32::MAX, f32::MAX);
            let mut hi = p2(f32::MIN, f32::MIN);
            let mut any = false;
            for e in self.proj.elements.iter().filter(|e| e.level == lvl && e.cat() == Cat::Wall) {
                if let Some((a, b)) = e.ends() {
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
            let elev = self.proj.levels.get(e.level).map(|l| l.elev).unwrap_or(0.0);
            let (ea, eb) = self.joins.ext.get(&e.id).copied().unwrap_or((0.0, 0.0));
            match &e.kind {
                Kind::Wall { a, b, t, h, .. } => {
                    let len = a.dist(*b);
                    let dir = (*b - *a).norm();
                    let mut opens: Vec<(f32, f32, f32, f32)> = vec![];
                    for o in &self.proj.elements {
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
                    if let Some((c, dir, _, _)) = self.proj.host_frame(*host, *d) {
                        let n = door_leaves(*w);
                        let leaf = w / n as f32;
                        for i in 0..n {
                            let a = c - dir * (w * 0.5 - leaf * i as f32);
                            m.box_seg(a, a + dir * leaf, 45.0, elev, elev + h, 0.0, 0.0, Color32::from_rgb(0xB8, 0x8A, 0x58), Color32::from_rgb(0x6A, 0x48, 0x22), e.id, chunk);
                        }
                    }
                }
                Kind::Window { host, d, w, h, sill } => {
                    if let Some((c, dir, _, _)) = self.proj.host_frame(*host, *d) {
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
                Kind::Tray { a, b, w, h, z } => {
                    m.box_seg(*a, *b, *w, elev + z - h * 0.5, elev + z + h * 0.5, ea, eb, Color32::from_rgb(0xE8, 0xB0, 0x6C), Color32::from_rgb(0x8A, 0x52, 0x10), e.id, chunk);
                }
                Kind::Terminal { p, size, z, sys, .. } => {
                    m.block(*p, *size, *size, 0.0, elev + z, elev + z + 60.0, Color32::from_rgb(0xF0, 0xF0, 0xF6), sys.line(), e.id);
                    m.block(*p, size * 0.4, size * 0.4, 0.0, elev + z + 60.0, elev + z + 260.0, sys.solid(), mix(sys.line(), Color32::BLACK, 0.3), e.id);
                }
                Kind::Equip { p, rot, et: EquipType::Custom(pid), w, d, h, .. } => {
                    match (crate::parts::cached(*pid), crate::parts::info(*pid)) {
                        (Some(mesh), Some(info)) if !mesh.empty => mesh.place_faces(*p, *rot, elev, e.id, info.color, self.cam3d.eye(), &mut m.faces),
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
        m.faces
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
        let (made_of, faces_arc) = self.faces_3d();
        let (faces_owned, heatmap_max) = if self.heatmap_mode != HeatmapMode::None || self.section_box.enabled {
            let mut v: Vec<Face> = faces_arc.iter().cloned().collect();
            let mx = if self.heatmap_mode != HeatmapMode::None {
                let (hm, mx) = compute_heatmap_metrics(&self.proj, self.heatmap_mode);
                for f in &mut v {
                    if f.id != 0 {
                        if let Some(&t_val) = hm.get(&f.id) {
                            f.color = heatmap_color(t_val);
                        }
                    }
                }
                mx
            } else {
                0.0
            };
            if self.section_box.enabled {
                let sb = self.section_box;
                v.retain(|f| sb.intersects_face(&f.pts));
            }
            (Some(v), mx)
        } else {
            (None, 0.0)
        };
        let faces: &[Face] = faces_owned.as_deref().unwrap_or(faces_arc.as_slice());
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
        // orbit / pan / zoom
        let orbit = resp.dragged_by(PointerButton::Primary) && !mods.shift;
        let pan = resp.dragged_by(PointerButton::Middle) || resp.dragged_by(PointerButton::Secondary) || (resp.dragged_by(PointerButton::Primary) && mods.shift);
        if orbit {
            let d = resp.drag_delta();
            self.cam3d.yaw -= d.x * 0.008;
            self.cam3d.pitch = (self.cam3d.pitch + d.y * 0.008).clamp(-1.5, 1.55);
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
        let linked = self.nw_in_3d() || faces.len() > MANY_FACES;
        let screen_polys = if linked {
            self.nw_paint_3d(&painter, rect, &faces, made_of);
            vec![]
        } else {
            self.paint_faces(&painter, rect, &faces)
        };
        self.paint_clashes_3d(&painter, rect);
        if self.section_box.enabled {
            let sb = self.section_box;
            let [x0, y0, z0] = sb.min_mm;
            let [x1, y1, z1] = sb.max_mm;
            let corners = [
                v3(x0, y0, z0), v3(x1, y0, z0), v3(x1, y1, z0), v3(x0, y1, z0),
                v3(x0, y0, z1), v3(x1, y0, z1), v3(x1, y1, z1), v3(x0, y1, z1),
            ];
            let edges = [(0,1),(1,2),(2,3),(3,0),(4,5),(5,6),(6,7),(7,4),(0,4),(1,5),(2,6),(3,7)];
            let stroke = Stroke::new(1.2, Color32::from_rgba_unmultiplied(0x25, 0x63, 0xEB, 180));
            for (i, j) in edges {
                painter.line_segment([self.cam3d.project(rect, corners[i]), self.cam3d.project(rect, corners[j])], stroke);
            }
        }
        if self.heatmap_mode != HeatmapMode::None {
            let badge_w = 138.0;
            let badge_h = 40.0;
            let br = Rect::from_min_size(pos2(rect.left() + 8.0, rect.top() + 8.0), vec2(badge_w, badge_h));
            painter.rect_filled(br, 4.0, Color32::from_rgba_unmultiplied(255, 255, 255, 235));
            painter.rect_stroke(br, 4.0, Stroke::new(1.0, Color32::from_rgb(0xCB, 0xD5, 0xE1)), egui::StrokeKind::Inside);
            let title = format!("{} ({})", self.heatmap_mode.label(), self.heatmap_mode.unit());
            painter.text(pos2(br.left() + 6.0, br.top() + 5.0), Align2::LEFT_TOP, title, theme::font(10.5), Color32::from_rgb(0x1E, 0x29, 0x3B));
            let bar = Rect::from_min_size(pos2(br.left() + 6.0, br.top() + 21.0), vec2(badge_w - 12.0, 8.0));
            let steps = 16;
            for i in 0..steps {
                let u0 = i as f32 / steps as f32;
                let u1 = (i + 1) as f32 / steps as f32;
                let seg = Rect::from_min_max(pos2(bar.left() + bar.width() * u0, bar.top()), pos2(bar.left() + bar.width() * u1, bar.bottom()));
                painter.rect_filled(seg, 0.0, heatmap_color((u0 + u1) * 0.5));
            }
            painter.text(pos2(bar.left(), bar.bottom() + 1.0), Align2::LEFT_TOP, "0", theme::font(8.5), Color32::from_rgb(0x47, 0x55, 0x69));
            painter.text(pos2(bar.right(), bar.bottom() + 1.0), Align2::RIGHT_TOP, format!("{heatmap_max:.1}"), theme::font(8.5), Color32::from_rgb(0x47, 0x55, 0x69));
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
        let txt = match (self.hover3d, self.nwv.hover[0]) {
            (Some(id), _) => self.proj.get(id).map(|e| e.describe()),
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
                    let (_, all_f) = self.faces_3d();
                    self.section_box.fit_to_faces(&all_f);
                }
                ui.close_menu();
            }
            if ui.button(t("단면 박스 맞춤", "Fit section box")).clicked() {
                let (_, all_f) = self.faces_3d();
                self.section_box.fit_to_faces(&all_f);
                self.section_box.enabled = true;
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
        // level label
        let lv = if self.all_levels_3d { t("모든 레벨", "All levels").to_string() } else { format!("{}: {}", t("단면 상자", "Section box"), self.proj.level_name(self.level())) };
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
        let style = self.style3d;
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
            self.cam3d.pitch = (self.cam3d.pitch + d.y * 0.012).clamp(-1.5, 1.55);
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
