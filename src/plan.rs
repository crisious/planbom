//! The floor plan view: drawing, picking, snapping and editing tools.

use crate::app::{App, Pane, Tool};
use crate::i18n::t;
use crate::icons::{self, Icon};
use crate::model::*;
use crate::theme::{self, halftone, mix};
use crate::underlay::CadSnap;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Painter, PointerButton, Pos2, Rect, Sense, Shape, Stroke};
use std::collections::BTreeSet;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

#[derive(Clone, Copy, Debug)]
pub struct PlanCam {
    pub center: P2,
    /// pixels per millimetre
    pub scale: f32,
}

impl Default for PlanCam {
    fn default() -> Self {
        PlanCam { center: p2(24000.0, 10000.0), scale: 0.02 }
    }
}

impl PlanCam {
    pub fn w2s(&self, r: Rect, p: P2) -> Pos2 {
        let c = r.center();
        pos2(c.x + (p.x - self.center.x) * self.scale, c.y - (p.y - self.center.y) * self.scale)
    }
    pub fn s2w(&self, r: Rect, s: Pos2) -> P2 {
        let c = r.center();
        p2(self.center.x + (s.x - c.x) / self.scale, self.center.y - (s.y - c.y) / self.scale)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SnapKind {
    End,
    Mid,
    Nearest,
    Center,
    Intersection,
    Ortho,
    Free,
}

#[derive(Clone, Copy, Debug)]
pub struct SnapHit {
    pub p: P2,
    pub kind: SnapKind,
    pub id: Option<u64>,
    pub anchor: Option<P2>,
    /// "CAD" or "NWD" when the point lies on something linked
    pub from: &'static str,
}

pub enum DragOp {
    Box { start: Pos2 },
    Move { start: P2, orig: Vec<Element>, next_id: u64, moved: bool },
    Grip { id: u64, end: u8, orig: Vec<Element>, next_id: u64 },
}

fn nice_inc(scale: f32) -> f32 {
    let target = 4.0 / scale;
    for s in [1.0, 5.0, 10.0, 25.0, 50.0, 100.0, 250.0, 500.0, 1000.0] {
        if s >= target {
            return s;
        }
    }
    1000.0
}

/// Screen angle (y down) for a world direction, kept readable (-90°..90°].
fn read_angle(d: P2) -> f32 {
    let mut a = (-d.y).atan2(d.x);
    if a > FRAC_PI_2 + 0.01 {
        a -= PI;
    } else if a <= -FRAC_PI_2 + 0.01 {
        a += PI;
    }
    a
}

/// Draw text centred at `c`, rotated by `angle` (screen radians).
pub fn text_rot(p: &Painter, c: Pos2, angle: f32, text: &str, size: f32, color: Color32) {
    let galley = p.layout_no_wrap(text.to_string(), theme::font(size), color);
    let sz = galley.size();
    let (s, co) = angle.sin_cos();
    let off = vec2(sz.x * 0.5 * co - sz.y * 0.5 * s, sz.x * 0.5 * s + sz.y * 0.5 * co);
    let pos = c - off;
    p.add(egui::epaint::TextShape::new(pos, galley, color).with_angle(angle));
}

/// Annotation keeps a readable minimum size on screen; it is hidden only when
/// zoomed so far out that it would turn into clutter.
fn readable(px: f32, min: f32) -> Option<f32> {
    if px < min * 0.36 {
        None
    } else {
        Some(px.max(min))
    }
}

/// Tag text in a small white box, rotated along `angle` (like a duct size tag).
fn tag_box(p: &Painter, c: Pos2, angle: f32, text: &str, size: f32, color: Color32, border: Color32) {
    let galley = p.layout_no_wrap(text.to_string(), theme::font(size), color);
    let sz = galley.size();
    let (s, co) = angle.sin_cos();
    let ux = vec2(co, s);
    let uy = vec2(-s, co);
    let (hw, hh) = (sz.x * 0.5 + 2.5, sz.y * 0.5 + 0.5);
    let pts = vec![c - ux * hw - uy * hh, c + ux * hw - uy * hh, c + ux * hw + uy * hh, c - ux * hw + uy * hh];
    p.add(Shape::convex_polygon(pts, Color32::WHITE, Stroke::new(0.8, border)));
    let off = vec2(sz.x * 0.5 * co - sz.y * 0.5 * s, sz.x * 0.5 * s + sz.y * 0.5 * co);
    p.add(egui::epaint::TextShape::new(c - off, galley, color).with_angle(angle));
}

struct Pen<'a> {
    p: &'a Painter,
    r: Rect,
    cam: PlanCam,
}

impl<'a> Pen<'a> {
    fn s(&self, w: P2) -> Pos2 {
        self.cam.w2s(self.r, w)
    }
    fn px(&self, mm: f32) -> f32 {
        mm * self.cam.scale
    }
    fn mm(&self, px: f32) -> f32 {
        px / self.cam.scale
    }
    fn poly(&self, pts: &[P2], fill: Color32, stroke: Stroke) {
        let v: Vec<Pos2> = pts.iter().map(|p| self.s(*p)).collect();
        self.p.add(Shape::convex_polygon(v, fill, stroke));
    }
    fn outline(&self, pts: &[P2], stroke: Stroke) {
        let v: Vec<Pos2> = pts.iter().map(|p| self.s(*p)).collect();
        self.p.add(Shape::closed_line(v, stroke));
    }
    fn line(&self, a: P2, b: P2, stroke: Stroke) {
        self.p.line_segment([self.s(a), self.s(b)], stroke);
    }
    fn dashed(&self, a: P2, b: P2, stroke: Stroke, dash: f32, gap: f32) {
        self.p.extend(Shape::dashed_line(&[self.s(a), self.s(b)], stroke, dash, gap));
    }
    fn circle(&self, c: P2, r_mm: f32, fill: Color32, stroke: Stroke) {
        self.p.circle(self.s(c), self.px(r_mm), fill, stroke);
    }
    fn text(&self, c: P2, txt: &str, size_px: f32, color: Color32) {
        if size_px >= 5.0 {
            self.p.text(self.s(c), Align2::CENTER_CENTER, txt, theme::font(size_px), color);
        }
    }
    fn visible(&self, pts: &[P2]) -> bool {
        self.on_screen(pts).is_some()
    }
    /// The box of some points on the screen, when they are in or near the view.
    fn on_screen(&self, pts: &[P2]) -> Option<Rect> {
        let mut lo = pos2(f32::MAX, f32::MAX);
        let mut hi = pos2(f32::MIN, f32::MIN);
        for p in pts {
            let s = self.s(*p);
            lo = lo.min(s);
            hi = hi.max(s);
        }
        let b = Rect::from_min_max(lo, hi);
        b.expand(40.0).intersects(self.r).then_some(b)
    }
}

/// From this many elements on, picking and snapping look them up in a `PlanIndex`.
const INDEX_FROM: usize = 5000;

/// Where the elements lie in the plan, by squares of the ground, so that picking and snapping
/// look only at those near the pointer: a large model built into elements has hundreds of
/// thousands of them. Made again whenever the project changes.
#[derive(Default)]
pub struct PlanIndex {
    rev: u64,
    n: usize,
    min: P2,
    cell: f32,
    w: usize,
    h: usize,
    /// elements of square k: `items[starts[k]..starts[k + 1]]`
    starts: Vec<u32>,
    items: Vec<u32>,
    /// elements looked at every time: large ones, and those picked by more than their outline
    always: Vec<u32>,
}

impl PlanIndex {
    fn build(p: &Project, rev: u64) -> PlanIndex {
        let mut boxes: Vec<Option<(P2, P2)>> = Vec::with_capacity(p.elements.len());
        let (mut lo, mut hi) = (p2(f32::MAX, f32::MAX), p2(f32::MIN, f32::MIN));
        for e in &p.elements {
            // doors are picked near their swing, rooms by their tag, grids by their bubbles
            let extra = match &e.kind {
                Kind::Pipe { dia, .. } => dia * 0.5 + 1.0,
                Kind::Sprinkler { .. } => 25.0,
                Kind::Wall { .. } | Kind::Column { .. } | Kind::Duct { .. } | Kind::Tray { .. } | Kind::Terminal { .. } | Kind::Equip { .. } | Kind::Panel { .. } | Kind::Light { .. } => 1.0,
                _ => {
                    boxes.push(None);
                    continue;
                }
            };
            let pts = p.elem_points(e);
            let mut b = (p2(f32::MAX, f32::MAX), p2(f32::MIN, f32::MIN));
            for q in &pts {
                b = (p2(b.0.x.min(q.x), b.0.y.min(q.y)), p2(b.1.x.max(q.x), b.1.y.max(q.y)));
            }
            if pts.is_empty() || !(b.0.x.is_finite() && b.0.y.is_finite() && b.1.x.is_finite() && b.1.y.is_finite()) {
                boxes.push(None);
                continue;
            }
            let b = (b.0 - p2(extra, extra), b.1 + p2(extra, extra));
            lo = p2(lo.x.min(b.0.x), lo.y.min(b.0.y));
            hi = p2(hi.x.max(b.1.x), hi.y.max(b.1.y));
            boxes.push(Some(b));
        }
        let size = (hi.x - lo.x).max(hi.y - lo.y).max(1.0);
        let cell = (size / 1024.0).max(500.0);
        let (w, h) = if lo.x <= hi.x { (((hi.x - lo.x) / cell) as usize + 1, ((hi.y - lo.y) / cell) as usize + 1) } else { (1, 1) };
        let at = |b: &(P2, P2)| (((b.0.x - lo.x) / cell) as usize, ((b.0.y - lo.y) / cell) as usize, (((b.1.x - lo.x) / cell) as usize).min(w - 1), (((b.1.y - lo.y) / cell) as usize).min(h - 1));
        let mut always = vec![];
        let mut count = vec![0u32; w * h + 1];
        for (i, b) in boxes.iter().enumerate() {
            match b {
                Some(b) => {
                    let (x0, y0, x1, y1) = at(b);
                    if (x1 - x0 + 1) * (y1 - y0 + 1) > 64 {
                        always.push(i as u32);
                        continue;
                    }
                    for y in y0..=y1 {
                        for x in x0..=x1 {
                            count[y * w + x] += 1;
                        }
                    }
                }
                None => always.push(i as u32),
            }
        }
        let mut starts = Vec::with_capacity(w * h + 1);
        let mut sum = 0u32;
        for c in &count {
            starts.push(sum);
            sum += c;
        }
        let mut fill = starts.clone();
        let mut items = vec![0u32; sum as usize];
        let big: std::collections::HashSet<u32> = always.iter().copied().collect();
        for (i, b) in boxes.iter().enumerate() {
            let Some(b) = b else { continue };
            if big.contains(&(i as u32)) {
                continue;
            }
            let (x0, y0, x1, y1) = at(b);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let k = y * w + x;
                    items[fill[k] as usize] = i as u32;
                    fill[k] += 1;
                }
            }
        }
        PlanIndex { rev, n: p.elements.len(), min: lo, cell, w, h, starts, items, always }
    }

    /// Elements that may come within `lo..hi`, in the order of the project; None: look at all.
    fn near(&self, lo: P2, hi: P2) -> Option<Vec<u32>> {
        let cx = |x: f32| ((x - self.min.x) / self.cell).floor().clamp(0.0, (self.w as f32 - 1.0).max(0.0)) as usize;
        let cy = |y: f32| ((y - self.min.y) / self.cell).floor().clamp(0.0, (self.h as f32 - 1.0).max(0.0)) as usize;
        let (x0, x1, y0, y1) = (cx(lo.x), cx(hi.x), cy(lo.y), cy(hi.y));
        // zoomed far out the pointer covers much of the plan
        if (x1 - x0 + 1) * (y1 - y0 + 1) * 8 > self.w * self.h {
            return None;
        }
        let mut v = self.always.clone();
        for y in y0..=y1 {
            for x in x0..=x1 {
                let k = y * self.w + x;
                v.extend_from_slice(&self.items[self.starts[k] as usize..self.starts[k + 1] as usize]);
            }
        }
        v.sort_unstable();
        v.dedup();
        Some(v)
    }
}

/// Smaller than this on the screen (pixels), an element is drawn as a dot.
const TINY: f32 = 2.5;
/// Smaller than this, a box is drawn without its cross and its name.
const SMALL: f32 = 8.0;
/// Size of a dot (pixels).
const DOT: f32 = 2.0;

fn tiny(b: Rect) -> bool {
    b.width() < TINY && b.height() < TINY
}

/// Elements too small on the screen to be told apart: one dot for each spot of the screen they
/// lie on, all of them one shape. A large model built into elements has hundreds of thousands
/// of them, and drawn one by one they would be millions of points to draw.
struct Dots {
    min: Pos2,
    w: usize,
    h: usize,
    cells: Vec<Color32>,
    n: usize,
}

impl Dots {
    fn new(r: Rect) -> Dots {
        let (w, h) = ((r.width() / DOT).ceil().max(1.0) as usize, (r.height() / DOT).ceil().max(1.0) as usize);
        Dots { min: r.min, w, h, cells: vec![], n: 0 }
    }

    fn put(&mut self, p: Pos2, c: Color32) {
        let (x, y) = ((p.x - self.min.x) / DOT, (p.y - self.min.y) / DOT);
        if !(x >= 0.0 && y >= 0.0 && (x as usize) < self.w && (y as usize) < self.h) {
            return;
        }
        if self.cells.is_empty() {
            self.cells = vec![Color32::TRANSPARENT; self.w * self.h];
        }
        let k = y as usize * self.w + x as usize;
        self.n += (self.cells[k] == Color32::TRANSPARENT) as usize;
        self.cells[k] = c;
    }

    fn paint(&self, painter: &Painter) {
        if self.n == 0 {
            return;
        }
        let mut m = egui::Mesh::default();
        m.reserve_vertices(self.n * 4);
        m.reserve_triangles(self.n * 2);
        for (k, c) in self.cells.iter().enumerate().filter(|(_, c)| **c != Color32::TRANSPARENT) {
            let p = self.min + vec2((k % self.w) as f32 * DOT, (k / self.w) as f32 * DOT);
            m.add_colored_rect(Rect::from_min_size(p, vec2(DOT, DOT)), *c);
        }
        painter.add(Shape::mesh(m));
    }
}

impl App {
    fn anno(&self, paper_mm: f32) -> f32 {
        paper_mm * self.view().scale as f32
    }

    pub fn zoom_fit_plan(&mut self, rect: Rect) {
        let lvl = self.level();
        self.cad_prepare();
        let bounds = [self.proj.bounds(Some(lvl)), self.underlay_bounds(lvl), self.nw_bounds_plan()]
            .into_iter()
            .flatten()
            .reduce(|(a, b), (c, d)| (p2(a.x.min(c.x), a.y.min(c.y)), p2(b.x.max(d.x), b.y.max(d.y))));
        if let Some((lo, hi)) = bounds {
            let w = (hi.x - lo.x).max(2000.0);
            let h = (hi.y - lo.y).max(2000.0);
            let s = ((rect.width() - 50.0) / w).min((rect.height() - 50.0) / h);
            self.plan_cam = PlanCam { center: p2((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5), scale: s.clamp(0.0005, 5.0) };
        } else {
            self.plan_cam = PlanCam { center: p2(10000.0, 8000.0), scale: (rect.width() / 30000.0).max(0.001) };
        }
    }

    fn elem_color(&self, e: &Element, base: Color32) -> Color32 {
        if self.sel.contains(&e.id) {
            theme::SEL
        } else if self.hover == Some(e.id) || self.hover3d == Some(e.id) {
            theme::HOVER
        } else if self.view().is_halftone(e.cat()) {
            halftone(base)
        } else {
            base
        }
    }

    fn is_hl(&self, e: &Element) -> bool {
        self.sel.contains(&e.id) || self.hover == Some(e.id) || self.hover3d == Some(e.id)
    }

    // ------------------------------------------------------------------
    // picking and snapping
    // ------------------------------------------------------------------

    /// Distance from a point to an element (0 when inside) and a picking priority.
    fn hit(&self, e: &Element, w: P2) -> Option<(f32, i32)> {
        let r = match &e.kind {
            Kind::Wall { a, b, t, .. } => {
                let q = band(*a, *b, *t, 0.0, 0.0);
                if point_in_poly(w, &q) {
                    (0.0, 3)
                } else {
                    ((seg_dist(w, *a, *b) - t * 0.5).max(0.0), 3)
                }
            }
            Kind::Door { host, d, w: dw, .. } | Kind::Window { host, d, w: dw, .. } => {
                let (c, dir, th, _) = self.proj.host_frame(*host, *d)?;
                let q = band(c - dir * (dw * 0.5), c + dir * (dw * 0.5), th + 200.0, 0.0, 0.0);
                if point_in_poly(w, &q) {
                    (0.0, 7)
                } else if matches!(e.kind, Kind::Door { .. }) && w.dist(c) < *dw {
                    (w.dist(c) * 0.5, 6)
                } else {
                    return None;
                }
            }
            Kind::Column { p, w: cw, d, .. } => {
                let q = rect_corners(*p, *cw, *d, 0.0);
                if point_in_poly(w, &q) {
                    (0.0, 4)
                } else {
                    ((w.dist(*p) - cw.max(*d) * 0.5).max(0.0), 4)
                }
            }
            Kind::Room { a, b, .. } => {
                let c = self.room_tag_at(e.id, *a, *b);
                let tw = self.anno(14.0);
                let th = self.anno(7.0);
                if (w.x - c.x).abs() < tw && (w.y - c.y).abs() < th {
                    (0.0, 1)
                } else {
                    return None;
                }
            }
            Kind::Grid { a, b, .. } => {
                let r = self.anno(4.5);
                let d = (*b - *a).norm();
                let ca = *a - d * r;
                let cb = *b + d * r;
                let db = (w.dist(ca) - r).min(w.dist(cb) - r).max(0.0);
                (seg_dist(w, *a, *b).min(db), 2)
            }
            Kind::Duct { a, b, w: dw, .. } | Kind::Tray { a, b, w: dw, .. } => {
                let q = band(*a, *b, *dw, 0.0, 0.0);
                let pr = if e.cat() == Cat::Duct { 5 } else { 5 };
                if point_in_poly(w, &q) {
                    (0.0, pr)
                } else {
                    ((seg_dist(w, *a, *b) - dw * 0.5).max(0.0), pr)
                }
            }
            Kind::Pipe { a, b, dia, .. } => ((seg_dist(w, *a, *b) - dia * 0.5).max(0.0), 6),
            Kind::Terminal { p, size, .. } => {
                let q = rect_corners(*p, *size, *size, 0.0);
                if point_in_poly(w, &q) {
                    (0.0, 8)
                } else {
                    return None;
                }
            }
            Kind::Equip { p, w: ew, d, rot, .. } | Kind::Panel { p, w: ew, d, rot, .. } | Kind::Light { p, w: ew, d, rot, .. } => {
                let q = rect_corners(*p, *ew, *d, *rot);
                if point_in_poly(w, &q) {
                    (0.0, 7)
                } else {
                    return None;
                }
            }
            Kind::Sprinkler { p, .. } => ((w.dist(*p) - 120.0).max(0.0), 8),
            Kind::Dim { a, b, off } => {
                let n = (*b - *a).norm().perp();
                let da = *a + n * *off;
                let db = *b + n * *off;
                (seg_dist(w, da, db), 8)
            }
            Kind::Text { p, s, size } => {
                let h = self.anno(*size);
                let wdt = s.chars().count() as f32 * h * 0.8;
                if (w.x - p.x).abs() < wdt * 0.5 + h * 0.3 && (w.y - p.y).abs() < h * 0.8 {
                    (0.0, 9)
                } else {
                    return None;
                }
            }
        };
        Some(r)
    }

    /// Keep the index of where elements lie up to date (large projects only).
    pub fn ensure_plan_index(&mut self) {
        let n = self.proj.elements.len();
        if n < INDEX_FROM {
            if self.plan_index.n != 0 {
                self.plan_index = PlanIndex::default();
            }
        } else if self.plan_index.rev != self.rev || self.plan_index.n != n {
            self.plan_index = PlanIndex::build(&self.proj, self.rev);
        }
    }

    /// The elements that may lie within `lo..hi` of the plan, in the project's order.
    fn near_in_plan(&self, lo: P2, hi: P2) -> Vec<&Element> {
        let ix = &self.plan_index;
        let fresh = ix.n == self.proj.elements.len() && ix.rev == self.rev && ix.n >= INDEX_FROM;
        match fresh.then(|| ix.near(lo, hi)).flatten() {
            Some(v) => v.iter().filter_map(|i| self.proj.elements.get(*i as usize)).collect(),
            None => self.proj.elements.iter().collect(),
        }
    }

    pub fn pick(&self, w: P2) -> Option<u64> {
        let scale = self.plan_cam.scale;
        let tol = 6.0 / scale;
        // Closest element wins; the category priority (doors over walls, diffusers
        // over ducts...) only breaks near-ties of a few pixels.
        let mut best: Option<(f32, u64)> = None;
        for e in self.near_in_plan(w - p2(tol, tol), w + p2(tol, tol)).into_iter().filter(|e| self.visible_in_plan(e)) {
            if let Some((d, pr)) = self.hit(e, w) {
                if d <= tol {
                    let score = d * scale - pr as f32 * 0.6;
                    if best.map_or(true, |(bs, _)| score < bs) {
                        best = Some((score, e.id));
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Find a snap point near the cursor.
    pub fn snap(&self, w: P2, anchor: Option<P2>, exclude: &BTreeSet<u64>) -> SnapHit {
        let scale = self.plan_cam.scale;
        let tol = 10.0 / scale;
        // (score, hit, CAD segment the point lies on)
        let mut best: Option<(f32, SnapHit, Option<(P2, P2)>)> = None;
        let mut consider_on = |p: P2, kind: SnapKind, prio: f32, id: Option<u64>, seg: Option<(P2, P2)>, from: &'static str| {
            let d = p.dist(w);
            if d <= tol {
                let score = d / tol + prio;
                if best.as_ref().map_or(true, |(s, _, _)| score < *s) {
                    best = Some((score, SnapHit { p, kind, id, anchor, from }, seg));
                }
            }
        };
        // linked CAD drawings and Navisworks models: the project's own elements win ties
        let linked = self.cad_snaps(w, tol).into_iter().map(|s| (s, "CAD")).chain(self.nw_snaps(w, tol).into_iter().map(|s| (s, "NWD")));
        for ((p, k, seg), from) in linked {
            let (kind, prio) = match k {
                CadSnap::End => (SnapKind::End, 0.15),
                CadSnap::Mid => (SnapKind::Mid, 0.4),
                CadSnap::Near => (SnapKind::Nearest, 0.9),
                CadSnap::Center => (SnapKind::Center, 0.2),
                CadSnap::Cross => (SnapKind::Intersection, 0.1),
            };
            consider_on(p, kind, prio, None, seg, from);
        }
        let mut consider = |p: P2, kind: SnapKind, prio: f32, id: Option<u64>| consider_on(p, kind, prio, id, None, "");
        let lvl = self.level();
        let mut grids: Vec<(P2, P2)> = vec![];
        // the elements near the pointer, and all grids (they cross one another): the index
        // always gives those
        for e in self.near_in_plan(w - p2(tol, tol), w + p2(tol, tol)) {
            if exclude.contains(&e.id) || !self.visible_in_plan(e) {
                continue;
            }
            match &e.kind {
                Kind::Grid { a, b, .. } => {
                    grids.push((*a, *b));
                    let (q, _) = seg_closest(w, *a, *b);
                    consider(q, SnapKind::Nearest, 1.0, None);
                }
                Kind::Dim { .. } | Kind::Text { .. } => {}
                Kind::Room { .. } => {}
                _ => {
                    if e.level != lvl {
                        continue;
                    }
                    if let Some((a, b)) = e.ends() {
                        consider(a, SnapKind::End, 0.0, Some(e.id));
                        consider(b, SnapKind::End, 0.0, Some(e.id));
                        consider(a.lerp(b, 0.5), SnapKind::Mid, 0.3, Some(e.id));
                        let (q, _) = seg_closest(w, a, b);
                        consider(q, SnapKind::Nearest, 0.8, Some(e.id));
                    }
                    if let Some(p) = e.point() {
                        consider(p, SnapKind::Center, 0.1, Some(e.id));
                    }
                }
            }
        }
        for i in 0..grids.len() {
            for j in i + 1..grids.len() {
                if let Some(x) = seg_intersect(grids[i].0, grids[i].1, grids[j].0, grids[j].1) {
                    consider(x, SnapKind::Intersection, 0.05, None);
                }
            }
        }
        if let Some((_, h, seg)) = best {
            if h.kind != SnapKind::Nearest || anchor.is_none() {
                return h;
            }
            // prefer an orthogonal hit along the nearest element / CAD line
            if let Some(a) = anchor {
                let d = h.p - a;
                let ang = d.y.atan2(d.x);
                let sa = (ang / FRAC_PI_4).round() * FRAC_PI_4;
                if (ang - sa).abs() < 0.035 {
                    let line = match h.id {
                        Some(id) => self.proj.get(id).and_then(|e| e.ends()),
                        None => seg,
                    };
                    if let Some((ea, eb)) = line {
                        // intersect the ortho ray with the element centre line
                        let far = a + p2(sa.cos(), sa.sin()) * 1.0e6;
                        if let Some(x) = seg_intersect(a, far, ea, eb) {
                            return SnapHit { p: x, kind: SnapKind::Nearest, id: h.id, anchor, from: h.from };
                        }
                    }
                }
            }
            return h;
        }
        let inc = nice_inc(scale);
        if let Some(a) = anchor {
            let d = w - a;
            let len = d.len();
            if len > 1e-3 {
                let ang = d.y.atan2(d.x);
                let sa = (ang / FRAC_PI_4).round() * FRAC_PI_4;
                let l = snap_to(len, inc);
                if (ang - sa).abs() < 0.05 {
                    return SnapHit { p: a + p2(sa.cos(), sa.sin()) * l, kind: SnapKind::Ortho, id: None, anchor, from: "" };
                }
                return SnapHit { p: a + d.norm() * l, kind: SnapKind::Free, id: None, anchor, from: "" };
            }
        }
        SnapHit { p: p2(snap_to(w.x, inc), snap_to(w.y, inc)), kind: SnapKind::Free, id: None, anchor, from: "" }
    }

    fn wall_under(&self, w: P2) -> Option<(u64, f32, bool, f32)> {
        let lvl = self.level();
        let tol = 8.0 / self.plan_cam.scale;
        let mut best: Option<(f32, u64, f32, bool, f32)> = None;
        for e in self.proj.elements.iter().filter(|e| e.level == lvl && self.visible_in_plan(e)) {
            if let Kind::Wall { a, b, t, .. } = &e.kind {
                let (q, k) = seg_closest(w, *a, *b);
                let d = w.dist(q);
                if d <= t * 0.5 + tol && best.map_or(true, |b| d < b.0) {
                    let dir = (*b - *a).norm();
                    let flip = (w - q).dot(dir.perp()) < 0.0;
                    best = Some((d, e.id, k * a.dist(*b), flip, a.dist(*b)));
                }
            }
        }
        best.map(|b| (b.1, b.2, b.3, b.4))
    }

    /// Rectangle enclosed by walls around a point (orthogonal walls only).
    fn detect_room(&self, p: P2) -> Option<(P2, P2)> {
        crate::convert::room_at(&self.proj, self.level(), p)
    }

    fn next_room_number(&self) -> String {
        let lvl = self.level();
        let mut maxn = (lvl as i64 + 1) * 100;
        for e in self.proj.elements.iter().filter(|e| e.level == lvl) {
            if let Kind::Room { num, .. } = &e.kind {
                if let Ok(n) = num.parse::<i64>() {
                    maxn = maxn.max(n);
                }
            }
        }
        (maxn + 1).to_string()
    }

    fn next_grid_label(&self, vertical: bool) -> String {
        let mut used: Vec<String> = vec![];
        for e in &self.proj.elements {
            if let Kind::Grid { label, .. } = &e.kind {
                used.push(label.clone());
            }
        }
        if vertical {
            for c in b'A'..=b'Z' {
                let s = (c as char).to_string();
                if !used.contains(&s) {
                    return s;
                }
            }
            "A1".into()
        } else {
            for n in 1..200 {
                let s = n.to_string();
                if !used.contains(&s) {
                    return s;
                }
            }
            "1".into()
        }
    }

    // ------------------------------------------------------------------
    // tool actions
    // ------------------------------------------------------------------

    fn create(&mut self, kind: Kind) -> u64 {
        self.snapshot();
        let lvl = self.level();
        let line = crate::planscript::format_element_kind(&kind, "");
        let id = self.proj.add(lvl, kind);
        self.echo(crate::planscript::EchoSource::Gui, line);
        self.changed();
        id
    }

    /// A click with the active tool at a snapped point.
    fn tool_click(&mut self, hit: SnapHit) {
        let p = hit.p;
        let d = self.defaults.clone();
        match self.tool {
            Tool::Select => {}
            Tool::Wall | Tool::Duct | Tool::Pipe | Tool::Tray => {
                if self.pts.is_empty() {
                    // inherit size from the element we start on
                    if let Some(id) = hit.id {
                        if let Some(e) = self.proj.get(id) {
                            match (&e.kind, self.tool) {
                                (Kind::Duct { w, h, z, sys, .. }, Tool::Duct) => {
                                    self.defaults.duct_w = *w;
                                    self.defaults.duct_h = *h;
                                    self.defaults.duct_z = *z;
                                    self.defaults.duct_sys = *sys;
                                }
                                (Kind::Pipe { dia, z, sys, .. }, Tool::Pipe) => {
                                    self.defaults.pipe_dia = *dia;
                                    self.defaults.pipe_z = *z;
                                    self.defaults.pipe_sys = *sys;
                                }
                                _ => {}
                            }
                        }
                    }
                    self.pts.push(p);
                    return;
                }
                let a = *self.pts.last().unwrap();
                if a.dist(p) < 1.0 {
                    return;
                }
                let kind = match self.tool {
                    Tool::Wall => Kind::Wall { a, b: p, t: d.wall_type.thickness(), h: d.wall_h, wt: d.wall_type },
                    Tool::Duct => Kind::Duct { a, b: p, w: d.duct_w, h: d.duct_h, z: d.duct_z, sys: d.duct_sys },
                    Tool::Pipe => Kind::Pipe { a, b: p, dia: d.pipe_dia, z: d.pipe_z, sys: d.pipe_sys },
                    _ => Kind::Tray { a, b: p, w: d.tray_w, h: d.tray_h, z: d.tray_z, sys: d.tray_sys },
                };
                self.create(kind);
                self.pts = vec![p];
                self.typed.clear();
                // finishing on an existing element ends the chain
                if hit.id.is_some() && matches!(hit.kind, SnapKind::End | SnapKind::Nearest | SnapKind::Mid) {
                    self.pts.clear();
                }
            }
            Tool::Grid => {
                if self.pts.is_empty() {
                    self.pts.push(p);
                } else {
                    let a = self.pts[0];
                    if a.dist(p) > 100.0 {
                        let vertical = (p.x - a.x).abs() < (p.y - a.y).abs();
                        let label = self.next_grid_label(vertical);
                        let lvl_save = self.cur_view;
                        self.snapshot();
                        self.proj.add(0, Kind::Grid { a, b: p, label });
                        self.cur_view = lvl_save;
                        self.changed();
                    }
                    self.pts.clear();
                }
            }
            Tool::Dim => {
                if self.pts.len() < 2 {
                    if self.pts.len() == 1 && self.pts[0].dist(p) < 1.0 {
                        return;
                    }
                    self.pts.push(p);
                } else {
                    let (a, b) = (self.pts[0], self.pts[1]);
                    let n = (b - a).norm().perp();
                    let off = (p - a).dot(n);
                    self.create(Kind::Dim { a, b, off });
                    self.pts.clear();
                }
            }
            Tool::Measure => {
                if self.pts.is_empty() {
                    self.pts.push(p);
                    self.measure = None;
                } else {
                    let a = self.pts[0];
                    self.measure = Some((a, p));
                    self.status = format!(
                        "{} {} mm   (ΔX {} , ΔY {})",
                        t("측정 거리:", "Distance:"),
                        fmt_len(a.dist(p)),
                        fmt_len((p.x - a.x).abs()),
                        fmt_len((p.y - a.y).abs())
                    );
                    self.pts.clear();
                }
            }
            Tool::Move | Tool::Copy => {
                if self.pts.is_empty() {
                    self.pts.push(p);
                } else {
                    let dv = p - self.pts[0];
                    self.snapshot();
                    if self.tool == Tool::Move {
                        let sel = self.sel.clone();
                        for e in self.proj.elements.iter_mut().filter(|e| sel.contains(&e.id)) {
                            e.translate(dv);
                        }
                        self.status = t("선택 항목을 이동했습니다.", "Moved the selection.").into();
                    } else {
                        self.copy_selection(dv);
                        self.status = t("선택 항목을 복사했습니다.", "Copied the selection.").into();
                    }
                    self.changed();
                    self.pts.clear();
                    self.tool = Tool::Select;
                }
            }
            Tool::Door | Tool::Window => {
                let Some(w) = self.cursor_world else { return };
                if let Some((host, dist, flip, len)) = self.wall_under(w) {
                    let ow = if self.tool == Tool::Door { d.door_w } else { d.win_w };
                    if len < ow + 100.0 {
                        self.status = t("벽이 너무 짧습니다.", "The wall is too short.").into();
                        return;
                    }
                    let dd = crate::model::clamp_mid(snap_to(dist, 50.0), ow * 0.5 + 50.0, len - ow * 0.5 - 50.0);
                    if self.tool == Tool::Door {
                        self.create(Kind::Door { host, d: dd, w: ow, h: d.door_h, flip });
                    } else {
                        self.create(Kind::Window { host, d: dd, w: ow, h: d.win_h, sill: d.win_sill });
                    }
                } else {
                    self.status = t("문과 창은 벽 위에만 배치할 수 있습니다.", "Doors and windows must be placed on a wall.").into();
                }
            }
            Tool::Room => {
                let Some(w) = self.cursor_world else { return };
                if let Some((a, b)) = self.detect_room(w) {
                    let num = self.next_room_number();
                    self.create(Kind::Room { a, b, name: t("룸", "Room").into(), num });
                    self.status = format!("{} {:.1} m²", t("룸을 배치했습니다. 면적:", "Room placed. Area:"), (b.x - a.x) * (b.y - a.y) / 1.0e6);
                } else {
                    self.status = t("닫힌 영역을 찾지 못했습니다. 벽으로 둘러싸인 곳을 클릭하십시오.", "No enclosed area found. Click inside walls.").into();
                }
            }
            Tool::Column => {
                self.create(Kind::Column { p, w: d.col_w, d: d.col_d, h: d.wall_h });
            }
            Tool::Terminal => {
                self.create(Kind::Terminal { p, size: d.term_size, flow: d.term_flow, z: 2700.0, sys: d.term_sys });
            }
            Tool::Equip => {
                let (w, dd, h) = d.equip_type.size();
                let lvl = self.level();
                // modelled parts share one numbering (PT-101, PT-102, ...)
                let same = |et: &EquipType| if d.equip_type.is_custom() { et.is_custom() } else { *et == d.equip_type };
                let n = self.proj.elements.iter().filter(|e| e.level == lvl && matches!(&e.kind, Kind::Equip { et, .. } if same(et))).count();
                let name = format!("{}-{}{:02}", d.equip_type.prefix(), lvl + 1, n + 1);
                self.create(Kind::Equip { p, w, d: dd, h, rot: d.rot, et: d.equip_type, name });
            }
            Tool::Sprinkler => {
                self.create(Kind::Sprinkler { p, z: 2700.0 });
            }
            Tool::Light => {
                self.create(Kind::Light { p, w: d.light_w, d: d.light_d, z: 2700.0, rot: d.rot });
            }
            Tool::Panel => {
                let lvl = self.level();
                let n = self.proj.elements.iter().filter(|e| e.level == lvl && e.cat() == Cat::Panel).count();
                self.create(Kind::Panel { p, w: 800.0, d: 250.0, h: 1800.0, rot: d.rot, name: format!("EP-{}{}", lvl + 1, (b'A' + n as u8) as char) });
            }
            Tool::Text => {
                self.text_input = Some((p, String::new(), true));
            }
        }
    }

    pub(crate) fn copy_selection(&mut self, dv: P2) {
        let sel = self.sel.clone();
        let mut map = std::collections::HashMap::new();
        let originals: Vec<Element> = self.proj.elements.iter().filter(|e| sel.contains(&e.id)).cloned().collect();
        let mut new_sel = BTreeSet::new();
        // non-hosted first so hosts get new ids
        for e in originals.iter().filter(|e| !matches!(e.kind, Kind::Door { .. } | Kind::Window { .. })) {
            let mut ne = e.clone();
            ne.id = self.proj.new_id();
            ne.translate(dv);
            map.insert(e.id, ne.id);
            new_sel.insert(ne.id);
            self.proj.elements.push(ne);
        }
        for e in originals.iter().filter(|e| matches!(e.kind, Kind::Door { .. } | Kind::Window { .. })) {
            let mut ne = e.clone();
            if let Kind::Door { host, .. } | Kind::Window { host, .. } = &mut ne.kind {
                match map.get(host) {
                    Some(nh) => *host = *nh,
                    None => continue,
                }
            }
            ne.id = self.proj.new_id();
            new_sel.insert(ne.id);
            self.proj.elements.push(ne);
        }
        self.sel = new_sel;
    }

    pub fn commit_typed_length(&mut self) {
        let Ok(len) = self.typed.trim().parse::<f32>() else {
            self.typed.clear();
            return;
        };
        self.typed.clear();
        if len <= 0.0 || self.pts.is_empty() {
            return;
        }
        let a = *self.pts.last().unwrap();
        let dir = match (self.snap_info, self.cursor_world) {
            (Some(h), _) if h.p.dist(a) > 1.0 => (h.p - a).norm(),
            (_, Some(w)) if w.dist(a) > 1.0 => (w - a).norm(),
            _ => p2(1.0, 0.0),
        };
        let p = a + dir * len;
        self.tool_click(SnapHit { p, kind: SnapKind::Free, id: None, anchor: Some(a), from: "" });
    }

    pub(crate) fn push_undo_state(&mut self, orig: Vec<Element>, next_id: u64) {
        self.push_entry(crate::model::UndoEntry::Elements(orig, next_id));
    }

    fn apply_move(&mut self, orig: &[Element], dv: P2) {
        self.proj.elements = orig.to_vec();
        let sel = self.sel.clone();
        let mut moved: Vec<(usize, Cat, P2)> = vec![];
        for e in orig.iter().filter(|e| sel.contains(&e.id)) {
            if let Some((a, b)) = e.ends() {
                moved.push((e.level, e.cat(), a));
                moved.push((e.level, e.cat(), b));
            }
        }
        for e in self.proj.elements.iter_mut() {
            if sel.contains(&e.id) {
                e.translate(dv);
                continue;
            }
            if !matches!(e.cat(), Cat::Wall | Cat::Duct | Cat::Pipe | Cat::Tray) {
                continue;
            }
            if let Some((a, b)) = e.ends() {
                let mut na = a;
                let mut nb = b;
                for (l, c, p) in &moved {
                    if *l == e.level && *c == e.cat() {
                        if a.dist(*p) < 2.0 {
                            na = a + dv;
                        }
                        if b.dist(*p) < 2.0 {
                            nb = b + dv;
                        }
                    }
                }
                if na != a || nb != b {
                    e.set_ends(na, nb);
                }
            }
        }
    }

    fn apply_grip(&mut self, orig: &[Element], id: u64, end: u8, p: P2) {
        self.proj.elements = orig.to_vec();
        let Some(e) = orig.iter().find(|e| e.id == id) else { return };
        let Some((a, b)) = e.ends() else { return };
        let old = if end == 0 { a } else { b };
        let (cat, lvl) = (e.cat(), e.level);
        for el in self.proj.elements.iter_mut() {
            if el.id == id {
                if end == 0 {
                    el.set_ends(p, b);
                } else {
                    el.set_ends(a, p);
                }
                continue;
            }
            if el.level == lvl && el.cat() == cat && matches!(cat, Cat::Wall | Cat::Duct | Cat::Pipe | Cat::Tray) {
                if let Some((ea, eb)) = el.ends() {
                    if ea.dist(old) < 2.0 {
                        el.set_ends(p, eb);
                    } else if eb.dist(old) < 2.0 {
                        el.set_ends(ea, p);
                    }
                }
            }
        }
    }

    fn grip_at(&self, rect: Rect, s: Pos2) -> Option<(u64, u8)> {
        for e in self.proj.elements.iter().filter(|e| self.sel.contains(&e.id)) {
            if !matches!(e.cat(), Cat::Wall | Cat::Duct | Cat::Pipe | Cat::Tray | Cat::Grid) {
                continue;
            }
            if let Some((a, b)) = e.ends() {
                if self.plan_cam.w2s(rect, a).distance(s) < 7.0 {
                    return Some((e.id, 0));
                }
                if self.plan_cam.w2s(rect, b).distance(s) < 7.0 {
                    return Some((e.id, 1));
                }
            }
        }
        None
    }

    fn box_select(&mut self, rect: Rect, a: Pos2, b: Pos2, add: bool, remove: bool) {
        let r = Rect::from_two_pos(a, b);
        let window = b.x >= a.x;
        let mut hits = vec![];
        for e in self.proj.elements.iter().filter(|e| self.visible_in_plan(e)) {
            let pts: Vec<Pos2> = self.proj.elem_points(e).iter().map(|p| self.plan_cam.w2s(rect, *p)).collect();
            if pts.is_empty() {
                continue;
            }
            let inside = if window {
                pts.iter().all(|p| r.contains(*p))
            } else {
                let mut lo = pts[0];
                let mut hi = pts[0];
                for p in &pts {
                    lo = lo.min(*p);
                    hi = hi.max(*p);
                }
                Rect::from_min_max(lo, hi).intersects(r)
            };
            if inside {
                hits.push(e.id);
            }
        }
        if !add && !remove {
            self.sel.clear();
        }
        for h in hits {
            if remove {
                self.sel.remove(&h);
            } else {
                self.sel.insert(h);
            }
        }
        // linked models: a box drawn to the left also takes what it only touches
        let (c, d) = (self.plan_cam.s2w(rect, r.left_bottom()), self.plan_cam.s2w(rect, r.right_top()));
        self.nw_box_select(c, d, !window, add, remove);
    }

    /// What a click would take: an own element or one of a linked model. A room lets through
    /// what stands in it.
    fn pick_any(&self, w: P2, s: Pos2) -> (Option<u64>, Option<crate::nwview::Pick>) {
        let own = self.pick(w);
        let open = own.is_none_or(|i| self.proj.get(i).is_some_and(|e| e.cat() == Cat::Room));
        match if open { self.nw_pick_plan(s) } else { None } {
            Some(p) => (None, Some(p)),
            None => (own, None),
        }
    }

    // ------------------------------------------------------------------
    // the view
    // ------------------------------------------------------------------

    pub fn plan_view(&mut self, ui: &mut egui::Ui, rect: Rect) {
        self.plan_rect = rect;
        self.cad_prepare();
        if !self.plan_cam_init {
            self.zoom_fit_plan(rect);
            if self.first_fit[0] {
                // Open on the west wing, zoomed in so sizes and tags read clearly.
                self.first_fit[0] = false;
                let c = self.plan_cam;
                let left = c.center.x - (rect.width() * 0.5 - 25.0) / c.scale;
                let s = c.scale * 1.75;
                self.plan_cam.scale = s;
                // the grid bubbles stick out by their size
                self.plan_cam.center.x = left - self.anno(9.0) + (rect.width() * 0.5 - 12.0) / s;
            }
            self.plan_cam_init = true;
        }
        let resp = ui.interact(rect, egui::Id::new("plan_view"), Sense::click_and_drag());
        self.plan_input(ui, rect, &resp);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::WHITE);
        crate::drawcheck::lap("before plan");
        // linked models and CAD drawings sit under the project's own elements
        self.nw_paint_plan(&painter, rect);
        self.draw_underlays(&painter, rect);
        crate::drawcheck::lap("plan model");
        self.draw_plan(&painter, rect);
        crate::drawcheck::lap("plan elements");
        self.draw_cad_qty(&painter, rect);
        self.draw_overlay(&painter, rect);
        self.paint_clashes_plan(&painter, rect);
        self.paint_airflow_plan(&painter, rect);
        self.paint_array_preview(&painter, rect);
        self.paint_copilot_ghost_plan(&painter, rect);
        self.nav_bar(ui, rect);
        self.text_popup(ui, rect);

        // hover tooltip and context menu
        if self.tool == Tool::Select && self.drag.is_none() {
            let txt = match (self.hover, self.nwv.hover[1]) {
                (Some(h), _) => self.proj.get(h).map(|e| e.describe()),
                (None, Some(p)) => Some(self.nw_describe(p)),
                _ => None,
            };
            if let Some(txt) = txt {
                resp.clone().on_hover_text_at_pointer(txt);
            }
        }
        if self.pts.is_empty() {
            resp.context_menu(|ui| {
                ui.set_min_width(190.0);
                if self.tool != Tool::Select && ui.button(t("취소", "Cancel")).clicked() {
                    self.set_tool(Tool::Select);
                    ui.close_menu();
                }
                self.nwd_menu(ui);
                if ui.button(t("줌 맞춤 (ZF)", "Zoom to fit (ZF)")).clicked() {
                    self.zoom_fit_plan(rect);
                    ui.close_menu();
                }
                ui.separator();
                let has = !self.sel.is_empty();
                if ui.add_enabled(has, egui::Button::new(t("같은 유형 모두 선택 (SA)", "Select all of same type (SA)"))).clicked() {
                    self.select_same_type();
                    ui.close_menu();
                }
                if ui.add_enabled(has, egui::Button::new(t("회전 90° (RO)", "Rotate 90° (RO)"))).clicked() {
                    self.rotate_selected();
                    ui.close_menu();
                }
                if ui.add_enabled(has, egui::Button::new(t("중간에서 분할 (SL)", "Split at midpoint (SL)"))).clicked() {
                    self.split_selected();
                    ui.close_menu();
                }
                if ui.add_enabled(has, egui::Button::new(t("뷰에서 숨기기 (HH)", "Hide in view (HH)"))).clicked() {
                    self.hide_selected();
                    ui.close_menu();
                }
                if ui.add_enabled(has, egui::Button::new(t("삭제 (Delete)", "Delete (Delete)"))).clicked() {
                    self.delete_selected();
                    ui.close_menu();
                }
                ui.separator();
                if ui.button(t("선택 해제", "Deselect all")).clicked() {
                    self.sel.clear();
                    self.nwv.sel.clear();
                    ui.close_menu();
                }
                if ui.button(t("가시성/그래픽... (VV)", "Visibility/Graphics... (VV)")).clicked() {
                    self.vv_open = true;
                    ui.close_menu();
                }
            });
        }
    }

    fn plan_input(&mut self, ui: &egui::Ui, rect: Rect, resp: &egui::Response) {
        let hover_pos = resp.hover_pos();
        if resp.is_pointer_button_down_on() {
            self.active_pane = Pane::Plan;
        }
        // zoom
        if let Some(hp) = hover_pos {
            let (scroll, zoom) = ui.input(|i| (i.raw_scroll_delta.y, i.zoom_delta()));
            let mut factor = zoom;
            if scroll != 0.0 {
                factor *= (scroll * 0.0018).exp();
            }
            if (factor - 1.0).abs() > 1e-4 {
                let before = self.plan_cam.s2w(rect, hp);
                self.plan_cam.scale = (self.plan_cam.scale * factor).clamp(0.0005, 5.0);
                let after = self.plan_cam.s2w(rect, hp);
                self.plan_cam.center = self.plan_cam.center + (before - after);
            }
        }
        // pan
        if resp.dragged_by(PointerButton::Middle) || resp.dragged_by(PointerButton::Secondary) {
            let d = resp.drag_delta();
            let s = self.plan_cam.scale;
            self.plan_cam.center = self.plan_cam.center + p2(-d.x / s, d.y / s);
        }
        if resp.double_clicked_by(PointerButton::Middle) {
            self.zoom_fit_plan(rect);
        }

        let world = hover_pos.map(|p| self.plan_cam.s2w(rect, p));
        self.cursor_world = world;
        let mods = ui.input(|i| i.modifiers);

        // right click ends a chain
        if resp.secondary_clicked() && !self.pts.is_empty() {
            self.pts.clear();
            self.typed.clear();
        }

        if self.tool == Tool::Select {
            self.snap_info = None;
            self.select_input(ui, rect, resp, world, mods);
            return;
        }
        self.hover = None;
        self.nwv.hover[1] = None;
        // snapping for drawing tools
        let anchor = match self.tool {
            Tool::Dim if self.pts.len() == 2 => None,
            _ => self.pts.last().copied(),
        };
        let exclude = if matches!(self.tool, Tool::Move | Tool::Copy) { self.sel.clone() } else { BTreeSet::new() };
        let hit = world.map(|w| self.snap(w, anchor, &exclude));
        self.snap_info = hit;
        if resp.clicked_by(PointerButton::Primary) {
            if let Some(h) = hit {
                let h = if matches!(self.tool, Tool::Door | Tool::Window | Tool::Room) { SnapHit { p: world.unwrap(), ..h } } else { h };
                self.tool_click(h);
            }
        }
    }

    fn select_input(&mut self, ui: &egui::Ui, rect: Rect, resp: &egui::Response, world: Option<P2>, mods: egui::Modifiers) {
        if self.drag.is_none() {
            (self.hover, self.nwv.hover[1]) = match (world, resp.hover_pos()) {
                (Some(w), Some(s)) => self.pick_any(w, s),
                _ => (None, None),
            };
        } else {
            self.nwv.hover[1] = None;
        }
        if resp.drag_started_by(PointerButton::Primary) {
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(rect.center());
            let w0 = self.plan_cam.s2w(rect, origin);
            if let Some((id, end)) = self.grip_at(rect, origin) {
                self.drag = Some(DragOp::Grip { id, end, orig: self.proj.elements.clone(), next_id: self.proj.next_id });
            } else if let Some(h) = self.pick_any(w0, origin).0 {
                if !self.sel.contains(&h) {
                    if !mods.ctrl {
                        self.sel.clear();
                        self.nwv.sel.clear();
                    }
                    self.sel.insert(h);
                }
                let start = self.snap(w0, None, &BTreeSet::new()).p;
                self.drag = Some(DragOp::Move { start, orig: self.proj.elements.clone(), next_id: self.proj.next_id, moved: false });
            } else {
                self.drag = Some(DragOp::Box { start: origin });
            }
        }
        if resp.dragged_by(PointerButton::Primary) {
            if let Some(w) = world {
                match self.drag.take() {
                    Some(DragOp::Move { start, orig, next_id, .. }) => {
                        let sel = self.sel.clone();
                        let hit = self.snap(w, None, &sel);
                        // snap the grabbed point; keep the offset of the grab
                        let dv = hit.p - start;
                        self.snap_info = Some(hit);
                        self.apply_move(&orig, dv);
                        self.changed();
                        self.drag = Some(DragOp::Move { start, orig, next_id, moved: dv.len() > 0.5 });
                    }
                    Some(DragOp::Grip { id, end, orig, next_id }) => {
                        let other = orig.iter().find(|e| e.id == id).and_then(|e| e.ends()).map(|(a, b)| if end == 0 { b } else { a });
                        let mut ex = BTreeSet::new();
                        ex.insert(id);
                        let hit = self.snap(w, other, &ex);
                        self.snap_info = Some(hit);
                        self.apply_grip(&orig, id, end, hit.p);
                        self.changed();
                        self.drag = Some(DragOp::Grip { id, end, orig, next_id });
                    }
                    other => self.drag = other,
                }
            }
        }
        if resp.drag_stopped() {
            match self.drag.take() {
                Some(DragOp::Move { orig, next_id, moved, .. }) => {
                    if moved {
                        self.push_undo_state(orig, next_id);
                        self.status = t("이동했습니다. Ctrl+Z로 되돌립니다.", "Moved. Ctrl+Z undoes.").into();
                    } else {
                        self.proj.elements = orig;
                    }
                    self.changed();
                }
                Some(DragOp::Grip { orig, next_id, .. }) => {
                    self.push_undo_state(orig, next_id);
                    self.changed();
                }
                Some(DragOp::Box { start }) => {
                    if let Some(end) = resp.interact_pointer_pos().or(resp.hover_pos()) {
                        self.box_select(rect, start, end, mods.ctrl, mods.shift);
                    }
                }
                None => {}
            }
            self.snap_info = None;
        }
        if resp.clicked_by(PointerButton::Primary) {
            match (self.hover, self.nwv.hover[1]) {
                (Some(h), _) => {
                    if mods.shift {
                        self.sel.remove(&h);
                    } else if mods.ctrl {
                        if !self.sel.insert(h) {
                            self.sel.remove(&h);
                        }
                    } else {
                        self.sel.clear();
                        self.sel.insert(h);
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
            if let Some(p) = self.nwv.hover[1].filter(|p| !self.nwv.sel.contains(p)) {
                self.nw_click(Some(p), Default::default());
            }
        }
    }

    fn text_popup(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let Some((p, mut txt, first)) = self.text_input.take() else { return };
        let sp = self.plan_cam.w2s(rect, p);
        let mut done = false;
        let mut cancel = false;
        egui::Area::new(egui::Id::new("text_popup")).fixed_pos(sp + vec2(4.0, -10.0)).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.label(t("텍스트 입력 후 Enter (Esc: 취소)", "Type text, Enter to place (Esc cancels)"));
                let r = ui.add(egui::TextEdit::singleline(&mut txt).desired_width(220.0));
                if first {
                    r.request_focus();
                }
                if r.lost_focus() {
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        done = true;
                    } else {
                        cancel = true;
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
            });
        });
        if done {
            if !txt.trim().is_empty() {
                let size = self.defaults.text_size;
                self.create(Kind::Text { p, s: txt, size });
            }
        } else if !cancel {
            self.text_input = Some((p, txt, false));
        }
    }

    fn nav_bar(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let w = 26.0;
        let bar = Rect::from_min_size(pos2(rect.right() - w - 6.0, rect.top() + 8.0), vec2(w, 3.0 * 26.0 + 8.0));
        let painter = ui.painter_at(rect);
        painter.rect(bar, 3.0, Color32::from_rgba_unmultiplied(248, 250, 252, 230), Stroke::new(1.0, Color32::from_rgb(0xB8, 0xC4, 0xD4)), egui::StrokeKind::Inside);
        let items = [
            (Icon::ZoomFit, t("창에 맞게 줌 (ZF)", "Zoom to fit (ZF)")),
            (Icon::ZoomIn, t("확대", "Zoom in")),
            (Icon::ZoomOut, t("축소", "Zoom out")),
        ];
        for (i, (icon, tip)) in items.iter().enumerate() {
            let r = Rect::from_min_size(pos2(bar.left() + 2.0, bar.top() + 4.0 + i as f32 * 26.0), vec2(w - 4.0, 24.0));
            let resp = ui.interact(r, egui::Id::new(("nav", i)), Sense::click());
            if resp.hovered() {
                painter.rect(r, 2.0, theme::BTN_HOVER, Stroke::new(1.0, theme::BTN_HOVER_STROKE), egui::StrokeKind::Inside);
            }
            icons::draw(&painter, r.shrink(3.0), *icon, true);
            if resp.on_hover_text(*tip).clicked() {
                match i {
                    0 => self.zoom_fit_plan(rect),
                    1 => self.plan_cam.scale *= 1.4,
                    _ => self.plan_cam.scale /= 1.4,
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // drawing
    // ------------------------------------------------------------------

    fn draw_plan(&self, painter: &Painter, rect: Rect) {
        let v = self.view();
        let pen = Pen { p: painter, r: rect, cam: self.plan_cam };
        let els: Vec<&Element> = self.proj.elements.iter().filter(|e| self.visible_in_plan(e)).collect();
        let detail = v.detail;
        let black = Color32::from_rgb(0x10, 0x10, 0x10);
        let mut dots = Dots::new(rect);

        // room colour fill when selected/hovered
        for e in els.iter().filter(|e| e.cat() == Cat::Room) {
            if let Kind::Room { a, b, .. } = &e.kind {
                if self.is_hl(e) {
                    let q = [*a, p2(b.x, a.y), *b, p2(a.x, b.y)];
                    pen.poly(&q, Color32::from_rgba_unmultiplied(0, 120, 240, 24), Stroke::NONE);
                    let c = self.elem_color(e, black);
                    pen.outline(&q, Stroke::new(1.5, c));
                    pen.line(*a, *b, Stroke::new(0.8, c));
                    pen.line(p2(a.x, b.y), p2(b.x, a.y), Stroke::new(0.8, c));
                }
            }
        }

        // crop region
        if v.crop_visible {
            if let Some((lo, hi)) = self.proj.bounds(Some(v.level)) {
                let m = 900.0;
                let q = [p2(lo.x - m, lo.y - m), p2(hi.x + m, lo.y - m), p2(hi.x + m, hi.y + m), p2(lo.x - m, hi.y + m)];
                for i in 0..4 {
                    pen.dashed(q[i], q[(i + 1) % 4], Stroke::new(1.0, Color32::from_rgb(0x60, 0x70, 0xE0)), 5.0, 3.0);
                }
            }
        }

        // grids
        for e in els.iter().filter(|e| e.cat() == Cat::Grid) {
            if let Kind::Grid { a, b, label } = &e.kind {
                let c = self.elem_color(e, Color32::from_rgb(0x40, 0x40, 0x40));
                let c = if self.is_hl(e) { c } else { mix(c, Color32::WHITE, 0.15) };
                let sa = pen.s(*a);
                let sb = pen.s(*b);
                painter.extend(Shape::dashed_line_with_offset(&[sa, sb], Stroke::new(1.0, c), &[14.0, 2.0], &[3.0, 3.0], 0.0));
                let r = self.anno(4.5);
                let d = (*b - *a).norm();
                for (pt, sgn) in [(*a, -1.0), (*b, 1.0)] {
                    let cc = pt + d * (r * sgn);
                    pen.circle(cc, r, Color32::WHITE, Stroke::new(1.0, c));
                    pen.text(cc, label, pen.px(self.anno(4.0)), c);
                }
            }
        }

        // walls: outline pass, fill pass
        let walls: Vec<&&Element> = els.iter().filter(|e| e.cat() == Cat::Wall).collect();
        let wall_lw = if v.is_halftone(Cat::Wall) { 1.3 } else { 2.0 };
        let wall_fill = |e: &Element| -> Color32 {
            let base = match detail {
                Detail::Coarse => Color32::from_rgb(0x70, 0x70, 0x70),
                _ => match &e.kind {
                    Kind::Wall { wt: WallType::Ext300, .. } => Color32::from_rgb(0xC4, 0xC4, 0xC4),
                    Kind::Wall { wt: WallType::Part100, .. } => Color32::from_rgb(0xEC, 0xEC, 0xEC),
                    _ => Color32::from_rgb(0xD8, 0xD8, 0xD8),
                },
            };
            if self.sel.contains(&e.id) {
                mix(base, theme::SEL, 0.35)
            } else if v.is_halftone(Cat::Wall) {
                mix(base, Color32::WHITE, 0.7)
            } else {
                base
            }
        };
        for e in &walls {
            if let Kind::Wall { a, b, t, .. } = &e.kind {
                let (ea, eb) = self.joins.ext.get(&e.id).copied().unwrap_or((0.0, 0.0));
                let o = pen.mm(wall_lw);
                let q = band(*a, *b, t + 2.0 * o, ea + o, eb + o);
                if pen.visible(&q) {
                    pen.poly(&q, self.elem_color(e, black), Stroke::NONE);
                }
            }
        }
        for e in &walls {
            if let Kind::Wall { a, b, t, .. } = &e.kind {
                let (ea, eb) = self.joins.ext.get(&e.id).copied().unwrap_or((0.0, 0.0));
                let q = band(*a, *b, *t, ea, eb);
                if pen.visible(&q) {
                    pen.poly(&q, wall_fill(e), Stroke::NONE);
                }
            }
        }

        // doors and windows
        for e in els.iter().filter(|e| matches!(e.cat(), Cat::Door | Cat::Window)) {
            let (host, d, w) = match &e.kind {
                Kind::Door { host, d, w, .. } | Kind::Window { host, d, w, .. } => (*host, *d, *w),
                _ => continue,
            };
            let Some(hw) = self.proj.get(host) else { continue };
            if !self.visible_in_plan(hw) {
                continue;
            }
            let Some((c, dir, th, _)) = self.proj.host_frame(host, d) else { continue };
            let n = dir.perp();
            let o = pen.mm(wall_lw + 0.5);
            let p0 = c - dir * (w * 0.5);
            let p1 = c + dir * (w * 0.5);
            pen.poly(&band(p0, p1, th + 2.0 * o, 0.0, 0.0), Color32::WHITE, Stroke::NONE);
            let wall_c = self.elem_color(hw, black);
            let col = self.elem_color(e, Color32::from_rgb(0x20, 0x20, 0x20));
            let lw = if self.is_hl(e) { 2.0 } else { 1.0 };
            for pe in [p0, p1] {
                pen.line(pe - n * (th * 0.5), pe + n * (th * 0.5), Stroke::new(wall_lw, wall_c));
            }
            match &e.kind {
                Kind::Door { flip, .. } => {
                    let sn = if *flip { -n } else { n };
                    let leaves = door_leaves(w);
                    let lw_leaf = w / leaves as f32;
                    for (jamb, shut) in [(p0, dir), (p1, -dir)].into_iter().take(leaves) {
                        let hinge = jamb + sn * (th * 0.5);
                        pen.line(hinge, hinge + sn * lw_leaf, Stroke::new(lw + 0.8, col));
                        // swing arc
                        let mut pts = vec![];
                        for i in 0..=16 {
                            let ang = i as f32 / 16.0 * FRAC_PI_2;
                            pts.push(pen.s(hinge + (sn * ang.cos() + shut * ang.sin()) * lw_leaf));
                        }
                        painter.add(Shape::line(pts, Stroke::new(lw * 0.8, if self.is_hl(e) { col } else { mix(col, Color32::WHITE, 0.3) })));
                    }
                    pen.line(p0 + n * (th * 0.5), p1 + n * (th * 0.5), Stroke::new(0.6, mix(col, Color32::WHITE, 0.5)));
                }
                Kind::Window { .. } => {
                    for k in [-0.5f32, 0.5] {
                        pen.line(p0 + n * (th * k), p1 + n * (th * k), Stroke::new(lw, col));
                    }
                    for k in [-0.1f32, 0.1] {
                        pen.line(p0 + n * (th * k), p1 + n * (th * k), Stroke::new(lw, mix(col, Color32::from_rgb(0x30, 0x80, 0xD0), 0.5)));
                    }
                }
                _ => {}
            }
        }

        // columns
        for e in els.iter().filter(|e| e.cat() == Cat::Column) {
            if let Kind::Column { p, w, d, .. } = &e.kind {
                let q = rect_corners(*p, *w, *d, 0.0);
                let Some(b) = pen.on_screen(&q) else { continue };
                let c = self.elem_color(e, Color32::from_rgb(0x30, 0x30, 0x30));
                if tiny(b) {
                    dots.put(b.center(), c);
                    continue;
                }
                let fill = if self.sel.contains(&e.id) { mix(Color32::from_rgb(0x90, 0x90, 0x90), theme::SEL, 0.4) } else if v.is_halftone(Cat::Column) { Color32::from_rgb(0xD0, 0xD0, 0xD0) } else { Color32::from_rgb(0x8A, 0x8A, 0x8A) };
                pen.poly(&q, fill, Stroke::new(1.2, c));
                if b.width().max(b.height()) >= SMALL {
                    pen.line(q[0], q[2], Stroke::new(0.8, c));
                    pen.line(q[1], q[3], Stroke::new(0.8, c));
                }
            }
        }

        // cable trays
        for e in els.iter().filter(|e| e.cat() == Cat::Tray) {
            if let Kind::Tray { a, b, w, .. } = &e.kind {
                let (ea, eb) = self.joins.ext.get(&e.id).copied().unwrap_or((0.0, 0.0));
                let q = band(*a, *b, *w, ea, eb);
                let Some(bx) = pen.on_screen(&q) else { continue };
                let c = self.elem_color(e, Color32::from_rgb(0xB0, 0x60, 0x10));
                if tiny(bx) {
                    dots.put(bx.center(), c);
                    continue;
                }
                if detail == Detail::Coarse {
                    pen.line(*a, *b, Stroke::new(2.0, c));
                    continue;
                }
                pen.poly(&q, Color32::from_rgb(0xFB, 0xF1, 0xE4), Stroke::NONE);
                pen.line(q[0], q[1], Stroke::new(1.2, c));
                pen.line(q[3], q[2], Stroke::new(1.2, c));
                let len = a.dist(*b) + ea + eb;
                let dir = (*b - *a).norm();
                let n = dir.perp() * (*w * 0.5);
                let start = *a - dir * ea;
                let step = 300.0f32.max(pen.mm(6.0));
                let mut s = step * 0.5;
                while s < len {
                    let m = start + dir * s;
                    pen.line(m + n, m - n, Stroke::new(0.7, c));
                    s += step;
                }
            }
        }

        // ducts
        let ducts: Vec<&&Element> = els.iter().filter(|e| e.cat() == Cat::Duct).collect();
        if detail == Detail::Coarse {
            for e in &ducts {
                if let Kind::Duct { a, b, sys, .. } = &e.kind {
                    pen.line(*a, *b, Stroke::new(2.0, self.elem_color(e, sys.line())));
                }
            }
        } else {
            for e in &ducts {
                if let Kind::Duct { a, b, w, sys, .. } = &e.kind {
                    let (ea, eb) = self.joins.ext.get(&e.id).copied().unwrap_or((0.0, 0.0));
                    let o = pen.mm(1.3);
                    let q = band(*a, *b, w + 2.0 * o, ea + o, eb + o);
                    if pen.visible(&q) {
                        pen.poly(&q, self.elem_color(e, sys.line()), Stroke::NONE);
                    }
                }
            }
            for e in &ducts {
                if let Kind::Duct { a, b, w, sys, .. } = &e.kind {
                    let (ea, eb) = self.joins.ext.get(&e.id).copied().unwrap_or((0.0, 0.0));
                    let q = band(*a, *b, *w, ea, eb);
                    if pen.visible(&q) {
                        let f = if self.sel.contains(&e.id) { mix(sys.fill(), theme::SEL, 0.45) } else if v.is_halftone(Cat::Duct) { halftone(sys.fill()) } else { sys.fill() };
                        pen.poly(&q, f, Stroke::NONE);
                    }
                }
            }
        }

        // pipes
        for e in els.iter().filter(|e| e.cat() == Cat::Pipe) {
            if let Kind::Pipe { a, b, dia, sys, .. } = &e.kind {
                let Some(bx) = pen.on_screen(&[*a, *b]) else { continue };
                let c = self.elem_color(e, sys.color());
                if tiny(bx) {
                    dots.put(bx.center(), c);
                    continue;
                }
                let wpx = pen.px(*dia);
                if detail == Detail::Fine && wpx > 4.0 {
                    let q = band(*a, *b, *dia, 0.0, 0.0);
                    pen.poly(&q, mix(c, Color32::WHITE, 0.75), Stroke::NONE);
                    pen.line(q[0], q[1], Stroke::new(1.2, c));
                    pen.line(q[3], q[2], Stroke::new(1.2, c));
                } else {
                    let lw = if self.is_hl(e) { 2.6 } else { 1.8 };
                    pen.line(*a, *b, Stroke::new(lw, c));
                    painter.circle_filled(pen.s(*a), lw * 0.5, c);
                    painter.circle_filled(pen.s(*b), lw * 0.5, c);
                }
            }
        }

        // point elements
        for e in els.iter() {
            match &e.kind {
                Kind::Terminal { p, size, sys, flow, .. } => {
                    let q = rect_corners(*p, *size, *size, 0.0);
                    let Some(b) = pen.on_screen(&q) else { continue };
                    let c = self.elem_color(e, sys.line());
                    if tiny(b) {
                        dots.put(b.center(), c);
                        continue;
                    }
                    let inner = rect_corners(*p, size * 0.55, size * 0.55, 0.0);
                    pen.poly(&q, Color32::from_rgb(0xF6, 0xF6, 0xFF), Stroke::new(1.2, c));
                    pen.poly(&inner, mix(sys.fill(), Color32::WHITE, 0.3), Stroke::new(1.0, c));
                    for i in 0..4 {
                        pen.line(q[i], inner[i], Stroke::new(1.0, c));
                    }
                    if detail == Detail::Fine && *sys == DuctSys::Supply {
                        // throw arrows
                        for k in 0..4 {
                            let ang = k as f32 * FRAC_PI_2;
                            let d = p2(ang.cos(), ang.sin());
                            let tip = *p + d * (size * 0.95);
                            pen.line(*p + d * (size * 0.5), tip, Stroke::new(1.0, c));
                            let n = d.perp();
                            pen.poly(&[tip + d * (size * 0.05), tip - d * (size * 0.14) + n * (size * 0.08), tip - d * (size * 0.14) - n * (size * 0.08)], c, Stroke::NONE);
                        }
                    }
                    if detail == Detail::Fine && self.tags_on {
                        if let Some(ts) = readable(pen.px(self.anno(1.8)), 7.5) {
                            let sp = pen.s(*p + p2(size * 0.55, -size * 0.55)) + vec2(2.0, 1.0);
                            let tc = mix(c, Color32::BLACK, 0.25);
                            let label = if e.mark.is_empty() {
                                let pre = match sys {
                                    DuctSys::Supply => "SD-",
                                    DuctSys::Return => "RG-",
                                    DuctSys::Exhaust => "EG-",
                                };
                                format!("{}{:.0}", pre, size)
                            } else {
                                e.mark.clone()
                            };
                            let r1 = painter.text(sp, Align2::LEFT_TOP, label, theme::font(ts), tc);
                            painter.text(r1.left_bottom(), Align2::LEFT_TOP, format!("{:.0} m³/h", flow), theme::font(ts), tc);
                        }
                    }
                }
                Kind::Equip { p, w, d, rot, name, et: EquipType::Custom(pid), .. } => {
                    // modelled part: its faces seen from above, lowest first
                    let q = rect_corners(*p, *w, *d, *rot);
                    let Some(b) = pen.on_screen(&q) else { continue };
                    let c = self.elem_color(e, Color32::from_rgb(0x2E, 0x5E, 0x3A));
                    if tiny(b) {
                        dots.put(b.center(), c);
                        continue;
                    }
                    let paper = Color32::from_rgb(0xEE, 0xF4, 0xEC);
                    match crate::parts::cached(*pid).filter(|m| !m.empty) {
                        Some(mesh) if pen.px(w.max(*d)) > 8.0 => {
                            let tint = crate::parts::info(*pid).map(|i| i.color).unwrap_or(Color32::from_rgb(0xB0, 0xB4, 0xBC));
                            for f in mesh.plan(*p, *rot) {
                                let fill = mix(paper, tint, 0.16 + 0.3 * (1.0 - f.up).clamp(0.0, 1.0));
                                pen.poly(&f.pts, fill, Stroke::new(0.6, fill));
                                for l in &f.lines {
                                    pen.line(l[0], l[1], Stroke::new(1.0, c));
                                }
                            }
                        }
                        _ => pen.poly(&q, paper, Stroke::new(1.4, c)),
                    }
                    // tag under the part, so small parts stay visible
                    if let Some(ts) = readable(pen.px(self.anno(2.0)), 7.5) {
                        let bottom = q.iter().map(|k| pen.s(*k).y).fold(f32::MIN, f32::max);
                        painter.text(pos2(pen.s(*p).x, bottom + ts * 0.7), Align2::CENTER_CENTER, name, theme::font(ts), c);
                    }
                }
                Kind::Equip { p, w, d, rot, name, .. } => {
                    let q = rect_corners(*p, *w, *d, *rot);
                    let Some(b) = pen.on_screen(&q) else { continue };
                    let c = self.elem_color(e, Color32::from_rgb(0x2E, 0x5E, 0x3A));
                    if tiny(b) {
                        dots.put(b.center(), c);
                        continue;
                    }
                    pen.poly(&q, Color32::from_rgb(0xEE, 0xF4, 0xEC), Stroke::new(1.4, c));
                    if b.width().max(b.height()) < SMALL {
                        continue;
                    }
                    pen.line(q[0], q[2], Stroke::new(0.7, mix(c, Color32::WHITE, 0.4)));
                    pen.line(q[1], q[3], Stroke::new(0.7, mix(c, Color32::WHITE, 0.4)));
                    let fit = readable(pen.px(self.anno(2.5)), 8.0).filter(|ts| *ts <= pen.px(w.min(*d)) * 0.9);
                    if let Some(ts) = fit {
                        let tw = painter.layout_no_wrap(name.clone(), theme::font(ts), c).size();
                        painter.rect_filled(Rect::from_center_size(pen.s(*p), tw + vec2(4.0, 0.0)), 1.0, Color32::from_rgb(0xEE, 0xF4, 0xEC));
                        pen.text(*p, name, ts, c);
                    }
                }
                Kind::Panel { p, w, d, rot, name, .. } => {
                    let q = rect_corners(*p, *w, *d, *rot);
                    let Some(b) = pen.on_screen(&q) else { continue };
                    let c = self.elem_color(e, Color32::from_rgb(0x9A, 0x1E, 0x1E));
                    if tiny(b) {
                        dots.put(b.center(), c);
                        continue;
                    }
                    pen.poly(&q, Color32::WHITE, Stroke::new(1.4, c));
                    pen.poly(&[q[0], q[1], q[2]], mix(c, Color32::WHITE, 0.2), Stroke::NONE);
                    if let Some(ts) = readable(pen.px(self.anno(2.0)), 7.5) {
                        painter.text(pen.s(*p) + vec2(0.0, pen.px(d * 0.5) + ts * 0.8), Align2::CENTER_CENTER, name, theme::font(ts), c);
                    }
                }
                Kind::Light { p, w, d, rot, .. } => {
                    let q = rect_corners(*p, *w, *d, *rot);
                    let Some(b) = pen.on_screen(&q) else { continue };
                    let c = self.elem_color(e, Color32::from_rgb(0xB0, 0x82, 0x00));
                    if tiny(b) {
                        dots.put(b.center(), c);
                        continue;
                    }
                    pen.poly(&q, Color32::from_rgb(0xFF, 0xFB, 0xE6), Stroke::new(1.0, c));
                    if b.width().max(b.height()) >= SMALL {
                        pen.line(q[0], q[2], Stroke::new(0.7, c));
                        pen.line(q[1], q[3], Stroke::new(0.7, c));
                    }
                }
                Kind::Sprinkler { p, .. } => {
                    let c = self.elem_color(e, Color32::from_rgb(0xD0, 0x10, 0x10));
                    let r = 110.0f32.max(pen.mm(2.5));
                    if !pen.visible(&[*p - p2(r, r), *p + p2(r, r)]) {
                        continue;
                    }
                    pen.circle(*p, r, Color32::WHITE, Stroke::new(1.2, c));
                    pen.line(*p + p2(-r, 0.0), *p + p2(r, 0.0), Stroke::new(1.0, c));
                    pen.line(*p + p2(0.0, -r), *p + p2(0.0, r), Stroke::new(1.0, c));
                }
                _ => {}
            }
        }
        dots.paint(painter);

        // duct size tags
        if detail == Detail::Fine && self.tags_on {
            for e in &ducts {
                if let Kind::Duct { a, b, w, h, sys, .. } = &e.kind {
                    let len_px = pen.px(a.dist(*b));
                    let Some(ts) = readable(pen.px(self.anno(1.8)), 7.0) else { continue };
                    if len_px < ts * 9.0 {
                        continue;
                    }
                    let m = a.lerp(*b, 0.5);
                    let ang = read_angle(*b - *a);
                    let c = self.elem_color(e, mix(sys.line(), Color32::BLACK, 0.35));
                    tag_box(painter, pen.s(m), ang, &format!("{:.0}x{:.0}", w, h), ts, c, mix(c, Color32::WHITE, 0.3));
                }
            }
        }

        // dimensions
        for e in els.iter().filter(|e| e.cat() == Cat::Dim) {
            if let Kind::Dim { a, b, off } = &e.kind {
                let c = self.elem_color(e, Color32::from_rgb(0x10, 0x10, 0x10));
                let dir = (*b - *a).norm();
                let n = dir.perp();
                let da = *a + n * *off;
                let db = *b + n * *off;
                let gap = self.anno(1.5) * off.signum();
                let ext = self.anno(2.0) * off.signum();
                pen.line(*a + n * gap, da + n * ext, Stroke::new(0.8, c));
                pen.line(*b + n * gap, db + n * ext, Stroke::new(0.8, c));
                pen.line(da - dir * self.anno(2.0), db + dir * self.anno(2.0), Stroke::new(0.9, c));
                let tk = self.anno(1.4);
                let diag = (dir + n).norm();
                for pt in [da, db] {
                    pen.line(pt - diag * tk, pt + diag * tk, Stroke::new(2.0, c));
                }
                if let Some(ts) = readable(pen.px(self.anno(2.5)), 7.5) {
                    let up = if read_angle(dir).abs() < 0.01 || n.y >= 0.0 { n } else { -n };
                    let m = da.lerp(db, 0.5) + up * self.anno(2.2).max(ts * 0.75 / self.plan_cam.scale);
                    text_rot(painter, pen.s(m), read_angle(dir), &fmt_len(a.dist(*b)), ts, c);
                }
            }
        }

        // room tags
        for e in els.iter().filter(|e| e.cat() == Cat::Room) {
            if let Kind::Room { a, b, name, num } = &e.kind {
                let c = self.elem_color(e, Color32::from_rgb(0x20, 0x20, 0x20));
                let Some(ts) = readable(pen.px(self.anno(2.6)), 8.5) else { continue };
                let sp = pen.s(self.room_tag_at(e.id, *a, *b));
                let area = (b.x - a.x).abs() * (b.y - a.y).abs() / 1.0e6;
                let nw = painter.layout_no_wrap(name.clone(), theme::bold_font(ts), c).size().x;
                // the paper behind it ends at the walls
                let back = Rect::from_center_size(sp + vec2(0.0, ts * 0.33), vec2(nw.max(ts * 4.6) + 6.0, ts * 3.5)).intersect(Rect::from_two_pos(pen.s(*a), pen.s(*b)).shrink(3.0));
                if back.is_positive() {
                    painter.rect_filled(back, 2.0, Color32::from_rgba_unmultiplied(255, 255, 255, 215));
                }
                painter.text(sp - vec2(0.0, ts * 0.9), Align2::CENTER_CENTER, name, theme::bold_font(ts), c);
                let nr = painter.text(sp + vec2(0.0, ts * 0.35), Align2::CENTER_CENTER, num, theme::font(ts * 0.9), c);
                painter.rect_stroke(nr.expand2(vec2(3.0, 1.0)), 0.0, Stroke::new(0.8, c), egui::StrokeKind::Middle);
                painter.text(sp + vec2(0.0, ts * 1.55), Align2::CENTER_CENTER, format!("{:.2} m²", area), theme::font(ts * 0.8), c);
            }
        }

        // text notes
        for e in els.iter().filter(|e| e.cat() == Cat::Text) {
            if let Kind::Text { p, s, size } = &e.kind {
                let c = self.elem_color(e, Color32::from_rgb(0x10, 0x10, 0x10));
                let ts = pen.px(self.anno(*size));
                if ts >= 4.0 {
                    painter.text(pen.s(*p), Align2::CENTER_CENTER, s, theme::font(ts), c);
                }
            }
        }

        // open ends warning markers (only when checking)
        if self.check_open {
            // those of this level, as the check's window lists them
            for (_, p, _) in self.check_list.iter().filter(|c| c.1 == self.level()).flat_map(|c| c.2.iter()) {
                let sp = pen.s(*p);
                if rect.expand(10.0).contains(sp) {
                    painter.circle_stroke(sp, 7.0, Stroke::new(2.0, Color32::from_rgb(0xE0, 0x80, 0x00)));
                }
            }
        }
    }

    fn draw_overlay(&self, painter: &Painter, rect: Rect) {
        let pen = Pen { p: painter, r: rect, cam: self.plan_cam };
        // grips and temporary dimensions of the selection
        if self.tool == Tool::Select && self.sel.len() <= 30 {
            for e in self.proj.elements.iter().filter(|e| self.sel.contains(&e.id) && self.visible_in_plan(e)) {
                if let Some((a, b)) = e.ends() {
                    if matches!(e.cat(), Cat::Wall | Cat::Duct | Cat::Pipe | Cat::Tray | Cat::Grid) {
                        for p in [a, b] {
                            painter.circle(pen.s(p), 4.0, Color32::from_rgb(0x2E, 0x8C, 0xF0), Stroke::new(1.0, Color32::WHITE));
                        }
                    }
                    if self.sel.len() == 1 && e.cat() != Cat::Dim {
                        let dir = (b - a).norm();
                        let n = dir.perp();
                        let off = e.width() * 0.5 + pen.mm(16.0);
                        let da = a + n * off;
                        let db = b + n * off;
                        pen.line(da, db, Stroke::new(1.0, theme::TEMP_DIM));
                        pen.line(a + n * (e.width() * 0.5), da, Stroke::new(0.7, theme::TEMP_DIM));
                        pen.line(b + n * (e.width() * 0.5), db, Stroke::new(0.7, theme::TEMP_DIM));
                        let m = pen.s(da.lerp(db, 0.5));
                        let txt = fmt_len(a.dist(b));
                        let gal = painter.layout_no_wrap(txt.clone(), theme::font(12.0), theme::TEMP_DIM);
                        let r = Rect::from_center_size(m, gal.size() + vec2(6.0, 2.0));
                        painter.rect(r, 1.0, Color32::WHITE, Stroke::new(1.0, theme::TEMP_DIM), egui::StrokeKind::Inside);
                        painter.text(m, Align2::CENTER_CENTER, txt, theme::font(12.0), theme::TEMP_DIM);
                    }
                }
            }
        }

        // box selection
        if let (Some(DragOp::Box { start }), Some(cur)) = (&self.drag, painter.ctx().pointer_hover_pos()) {
            let r = Rect::from_two_pos(*start, cur);
            let window = cur.x >= start.x;
            painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(60, 140, 255, 25));
            if window {
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, theme::SEL), egui::StrokeKind::Middle);
            } else {
                let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                painter.extend(Shape::dashed_line(&pts, Stroke::new(1.0, theme::SEL), 5.0, 3.0));
            }
        }

        // measure result
        if let Some((a, b)) = self.measure {
            pen.line(a, b, Stroke::new(1.5, Color32::from_rgb(0xE0, 0x60, 0x00)));
            let m = pen.s(a.lerp(b, 0.5));
            painter.text(m + vec2(0.0, -10.0), Align2::CENTER_CENTER, format!("{} mm", fmt_len(a.dist(b))), theme::bold_font(13.0), Color32::from_rgb(0xC0, 0x40, 0x00));
        }

        let Some(hit) = self.snap_info else { return };
        let sp = pen.s(hit.p);
        let d = &self.defaults;

        // preview of the element being drawn
        let preview = Color32::from_rgba_unmultiplied(0, 110, 230, 200);
        let ghost_fill = Color32::from_rgba_unmultiplied(0, 110, 230, 40);
        let anchor = self.pts.last().copied();
        match self.tool {
            Tool::Wall | Tool::Duct | Tool::Pipe | Tool::Tray | Tool::Grid | Tool::Measure | Tool::Move | Tool::Copy => {
                if let Some(a) = anchor {
                    let w = match self.tool {
                        Tool::Wall => d.wall_type.thickness(),
                        Tool::Duct => d.duct_w,
                        Tool::Pipe => d.pipe_dia,
                        Tool::Tray => d.tray_w,
                        _ => 0.0,
                    };
                    if w > 0.0 {
                        let q = band(a, hit.p, w, 0.0, 0.0);
                        pen.poly(&q, ghost_fill, Stroke::new(1.2, preview));
                    } else {
                        pen.line(a, hit.p, Stroke::new(1.2, preview));
                    }
                    if matches!(self.tool, Tool::Move | Tool::Copy) {
                        // ghost of the moved selection
                        let dv = hit.p - a;
                        for e in self.proj.elements.iter().filter(|e| self.sel.contains(&e.id)) {
                            let pts: Vec<P2> = self.proj.elem_points(e).iter().map(|p| *p + dv).collect();
                            if pts.len() >= 2 {
                                let v: Vec<Pos2> = pts.iter().map(|p| pen.s(*p)).collect();
                                painter.add(Shape::closed_line(v, Stroke::new(1.0, preview)));
                            }
                        }
                    }
                    // temporary dimension: length and angle
                    let len = a.dist(hit.p);
                    let dir = (hit.p - a).norm();
                    let n = dir.perp();
                    let off = w * 0.5 + pen.mm(18.0);
                    let da = a + n * off;
                    let db = hit.p + n * off;
                    pen.line(da, db, Stroke::new(1.0, theme::TEMP_DIM));
                    let m = pen.s(da.lerp(db, 0.5));
                    let ang = (hit.p.y - a.y).atan2(hit.p.x - a.x).to_degrees();
                    let txt = if self.typed.is_empty() { format!("{}  ∠{:.0}°", fmt_len(len), ang) } else { format!("{}: {}", t("길이", "Length"), self.typed) };
                    let gal = painter.layout_no_wrap(txt.clone(), theme::font(12.0), theme::TEMP_DIM);
                    let r = Rect::from_center_size(m, gal.size() + vec2(8.0, 3.0));
                    painter.rect(r, 1.0, Color32::WHITE, Stroke::new(1.0, theme::TEMP_DIM), egui::StrokeKind::Inside);
                    painter.text(m, Align2::CENTER_CENTER, txt, theme::font(12.0), theme::TEMP_DIM);
                }
            }
            Tool::Dim => {
                if self.pts.len() == 1 {
                    pen.line(self.pts[0], hit.p, Stroke::new(1.0, preview));
                } else if self.pts.len() == 2 {
                    let (a, b) = (self.pts[0], self.pts[1]);
                    let n = (b - a).norm().perp();
                    let off = (hit.p - a).dot(n);
                    pen.line(a, a + n * off, Stroke::new(0.8, preview));
                    pen.line(b, b + n * off, Stroke::new(0.8, preview));
                    pen.line(a + n * off, b + n * off, Stroke::new(1.2, preview));
                    let m = pen.s((a + n * off).lerp(b + n * off, 0.5));
                    painter.text(m + vec2(0.0, -10.0), Align2::CENTER_CENTER, fmt_len(a.dist(b)), theme::font(12.0), theme::TEMP_DIM);
                }
            }
            Tool::Column => {
                let q = rect_corners(hit.p, d.col_w, d.col_d, 0.0);
                pen.poly(&q, ghost_fill, Stroke::new(1.2, preview));
            }
            Tool::Terminal => {
                let q = rect_corners(hit.p, d.term_size, d.term_size, 0.0);
                pen.poly(&q, ghost_fill, Stroke::new(1.2, preview));
                pen.line(q[0], q[2], Stroke::new(1.0, preview));
                pen.line(q[1], q[3], Stroke::new(1.0, preview));
            }
            Tool::Equip => {
                let (w, dd, _) = d.equip_type.size();
                let q = rect_corners(hit.p, w, dd, d.rot);
                let part = match d.equip_type {
                    EquipType::Custom(pid) => crate::parts::cached(pid).filter(|m| !m.empty),
                    _ => None,
                };
                match part {
                    Some(mesh) => {
                        pen.outline(&q, Stroke::new(0.8, ghost_fill));
                        for f in mesh.plan(hit.p, d.rot) {
                            pen.poly(&f.pts, ghost_fill, Stroke::NONE);
                            for l in &f.lines {
                                pen.line(l[0], l[1], Stroke::new(1.0, preview));
                            }
                        }
                    }
                    None => {
                        pen.poly(&q, ghost_fill, Stroke::new(1.2, preview));
                        pen.line(q[0], q[2], Stroke::new(1.0, preview));
                        pen.line(q[1], q[3], Stroke::new(1.0, preview));
                    }
                }
            }
            Tool::Light => {
                let q = rect_corners(hit.p, d.light_w, d.light_d, d.rot);
                pen.poly(&q, ghost_fill, Stroke::new(1.2, preview));
            }
            Tool::Panel => {
                let q = rect_corners(hit.p, 800.0, 250.0, d.rot);
                pen.poly(&q, ghost_fill, Stroke::new(1.2, preview));
            }
            Tool::Sprinkler => {
                pen.circle(hit.p, 110.0f32.max(pen.mm(2.5)), ghost_fill, Stroke::new(1.2, preview));
            }
            Tool::Door | Tool::Window => {
                if let Some(w) = self.cursor_world {
                    if let Some((host, dist, flip, len)) = self.wall_under(w) {
                        let ow = if self.tool == Tool::Door { d.door_w } else { d.win_w };
                        if len >= ow + 100.0 {
                            let dd = crate::model::clamp_mid(snap_to(dist, 50.0), ow * 0.5 + 50.0, len - ow * 0.5 - 50.0);
                            if let Some((c, dir, th, _)) = self.proj.host_frame(host, dd) {
                                let q = band(c - dir * (ow * 0.5), c + dir * (ow * 0.5), th, 0.0, 0.0);
                                pen.poly(&q, ghost_fill, Stroke::new(1.5, preview));
                                if self.tool == Tool::Door {
                                    let n = if flip { -dir.perp() } else { dir.perp() };
                                    let hinge = c - dir * (ow * 0.5) + n * (th * 0.5);
                                    pen.line(hinge, hinge + n * ow, Stroke::new(1.5, preview));
                                }
                                painter.text(pen.s(c) + vec2(0.0, -16.0), Align2::CENTER_BOTTOM, format!("{} {}", fmt_len(dd - ow * 0.5), t("mm (벽 시작점부터)", "mm from wall start")), theme::font(11.5), theme::TEMP_DIM);
                            }
                        }
                    }
                }
            }
            Tool::Room => {
                if let Some(w) = self.cursor_world {
                    if let Some((a, b)) = self.detect_room(w) {
                        let q = [a, p2(b.x, a.y), b, p2(a.x, b.y)];
                        pen.poly(&q, Color32::from_rgba_unmultiplied(0, 160, 80, 30), Stroke::new(1.5, Color32::from_rgb(0x00, 0x90, 0x40)));
                        pen.line(a, b, Stroke::new(0.8, Color32::from_rgb(0x00, 0x90, 0x40)));
                        pen.line(p2(a.x, b.y), p2(b.x, a.y), Stroke::new(0.8, Color32::from_rgb(0x00, 0x90, 0x40)));
                    }
                }
            }
            Tool::Text => {
                painter.text(sp + vec2(6.0, -6.0), Align2::LEFT_BOTTOM, "A", theme::font(16.0), preview);
            }
            Tool::Select => {}
        }

        // alignment line for orthogonal snaps
        if hit.kind == SnapKind::Ortho {
            if let Some(a) = hit.anchor {
                let dir = (hit.p - a).norm();
                pen.dashed(a - dir * pen.mm(2000.0), hit.p + dir * pen.mm(2000.0), Stroke::new(0.8, Color32::from_rgb(0x50, 0x90, 0xE0)), 4.0, 4.0);
            }
        }
        // snap marker
        let c = theme::SNAP;
        let st = Stroke::new(1.6, c);
        match hit.kind {
            SnapKind::End => {
                painter.rect_stroke(Rect::from_center_size(sp, vec2(10.0, 10.0)), 0.0, st, egui::StrokeKind::Middle);
            }
            SnapKind::Mid => {
                painter.add(Shape::closed_line(vec![sp + vec2(0.0, -6.0), sp + vec2(6.0, 5.0), sp + vec2(-6.0, 5.0)], st));
            }
            SnapKind::Nearest => {
                painter.add(Shape::closed_line(vec![sp + vec2(-5.0, -5.0), sp + vec2(5.0, -5.0), sp + vec2(-5.0, 5.0), sp + vec2(5.0, 5.0)], st));
            }
            SnapKind::Center => {
                painter.circle_stroke(sp, 6.0, st);
                painter.line_segment([sp + vec2(-3.0, 0.0), sp + vec2(3.0, 0.0)], st);
            }
            SnapKind::Intersection => {
                painter.line_segment([sp + vec2(-6.0, -6.0), sp + vec2(6.0, 6.0)], st);
                painter.line_segment([sp + vec2(6.0, -6.0), sp + vec2(-6.0, 6.0)], st);
            }
            SnapKind::Ortho | SnapKind::Free => {
                if self.tool != Tool::Select {
                    painter.line_segment([sp + vec2(-8.0, 0.0), sp + vec2(8.0, 0.0)], Stroke::new(1.0, c));
                    painter.line_segment([sp + vec2(0.0, -8.0), sp + vec2(0.0, 8.0)], Stroke::new(1.0, c));
                }
            }
        }
        if !matches!(hit.kind, SnapKind::Ortho | SnapKind::Free) {
            let name = match hit.kind {
                SnapKind::End => t("끝점", "Endpoint"),
                SnapKind::Mid => t("중간점", "Midpoint"),
                SnapKind::Nearest => t("근처점", "Nearest"),
                SnapKind::Center => t("중심", "Center"),
                SnapKind::Intersection => t("교차점", "Intersection"),
                _ => "",
            };
            let name = if hit.from.is_empty() { name.to_string() } else { format!("{name} ({})", hit.from) };
            let gal = painter.layout_no_wrap(name, theme::font(11.0), Color32::from_rgb(0x20, 0x20, 0x20));
            let r = Rect::from_min_size(sp + vec2(10.0, 10.0), gal.size() + vec2(6.0, 2.0));
            painter.rect(r, 1.0, Color32::from_rgb(0xFF, 0xFF, 0xE1), Stroke::new(1.0, Color32::from_rgb(0x80, 0x80, 0x80)), egui::StrokeKind::Inside);
            painter.galley(r.min + vec2(3.0, 1.0), gal, Color32::BLACK);
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn exclusions_studio_new_projects_restore_the_open_sample_and_manual_tools() {
    use crate::autobim::{AutoBimUi, BriefPreset, RunRecord};
    let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
    let mut app = App::new(&cc, Some("test.png".into()), None, None);
    assert!(!app.persist);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("studio-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let file = root.join("sample.pbom");
    let mut sample = serde_json::to_value(crate::sample::sample_project()).unwrap();
    sample.as_object_mut().unwrap().remove("run_table");
    sample["name"] = "Saved example".into();
    let bytes = serde_json::to_vec(&sample).unwrap();
    std::fs::write(&file, &bytes).unwrap();
    app.load_from(&file);
    assert_eq!(app.proj.name, "Saved example");
    let original = serde_json::to_value(&app.proj).unwrap();
    for (i, preset) in BriefPreset::ALL.into_iter().enumerate() {
        let mut ui = AutoBimUi::default();
        ui.apply_preset(preset);
        ui.start_run(&egui::Context::default(), &app.proj, Some(&file));
        let start = std::time::Instant::now();
        while ui.running && start.elapsed().as_secs() < 30 {
            ui.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let run = ui.result.unwrap();
        assert!(run.built && run.project.run_table.row(0).is_some());
        let rec = RunRecord::of(&run, None, &Default::default());
        app.apply_run_result(run.project, false, None, std::sync::Arc::new(rec)).unwrap();
        assert!(app.file.is_none(), "new design must request a new save path");
        app.undo();
        assert_eq!(app.file.as_ref(), Some(&file));
        assert_eq!(serde_json::to_value(&app.proj).unwrap(), original);
        app.redo();
        assert!(app.file.is_none());
        // Supply the path the native Save As dialog would return, without opening it.
        let out = root.join(format!("new-{i}.pbom"));
        app.file = Some(out.clone());
        app.save_project(false);
        let saved: Project = serde_json::from_slice(&std::fs::read(out).unwrap()).unwrap();
        assert!(saved.run_table.row(0).is_some());
        app.undo();
        assert_eq!(serde_json::to_value(&app.proj).unwrap(), original);
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        app.load_from(&file);
    }
    for (i, tool) in [Tool::Duct, Tool::Pipe, Tool::Tray].into_iter().enumerate() {
        app.set_tool(tool);
        let n = app.proj.elements.len();
        for x in [500., 3500.] {
            app.tool_click(SnapHit { p: p2(x, -5000. - i as f32 * 1000.), kind: SnapKind::Free, id: None, anchor: None, from: "" });
        }
        assert_eq!(app.proj.elements.len(), n + 1);
        assert!(matches!((&app.proj.elements.last().unwrap().kind, tool),
            (Kind::Duct { .. }, Tool::Duct) | (Kind::Pipe { .. }, Tool::Pipe) | (Kind::Tray { .. }, Tool::Tray)));
        app.undo();
        assert_eq!(app.proj.elements.len(), n);
    }
}

/// 4C W2b: the tray tool draws with the system chosen in the properties (the tool's
/// prototype) and keeps it for the next tray; a new app draws power trays.
#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn w2b_tray_tool_draws_the_chosen_system() {
    use crate::model::TraySys;
    let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
    let mut app = App::new(&cc, Some("test.png".into()), None, None);
    app.swap_project(Project::blank(), None);
    let sys_of_last = |app: &App| match app.proj.elements.last().unwrap().kind { Kind::Tray { sys, .. } => sys, ref k => panic!("{k:?}") };
    let draw = |app: &mut App, y: f32| {
        for x in [0., 4000.] {
            app.tool_click(SnapHit { p: p2(x, y), kind: SnapKind::Free, id: None, anchor: None, from: "" });
        }
        app.pts.clear();
    };
    app.set_tool(Tool::Tray);
    draw(&mut app, 0.);
    assert_eq!(sys_of_last(&app), TraySys::Power);
    // the properties panel edits the prototype; the next trays are communication
    let mut proto = app.proto().expect("tray prototype");
    match &mut proto.kind { Kind::Tray { sys, .. } => *sys = TraySys::Comm, k => panic!("{k:?}") }
    app.apply_proto(&proto);
    assert!(matches!(app.proto().unwrap().kind, Kind::Tray { sys: TraySys::Comm, .. }));
    draw(&mut app, 1000.);
    assert_eq!(sys_of_last(&app), TraySys::Comm);
    draw(&mut app, 2000.);
    assert_eq!(sys_of_last(&app), TraySys::Comm);
}
