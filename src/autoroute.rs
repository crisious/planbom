//! Orthogonal MEP auto-routing solver and duct sheet-metal BOM calculator.
//! Pure Rust: 100% compatible with both desktop and `wasm32`.

use crate::model::*;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap};

/// Galvanized sheet steel density in kg / (m^2 * mm).
pub const GI_STEEL_DENSITY: f32 = 7.85;
/// Default fabrication seam / loss multiplier (12%).
pub const SEAM_LOSS_FACTOR: f32 = 1.12;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetMetalSpec {
    pub thickness_mm: f32,
    pub area_m2: f32,
    pub weight_kg: f32,
    pub flanges: usize,
    pub hangers: usize,
}

#[derive(Clone, Debug, Default)]
pub struct SheetMetalSummary {
    pub basis:Vec<String>,
    pub duct_count: usize,
    pub total_area_m2: f32,
    pub total_weight_kg: f32,
    pub total_flanges: usize,
    pub total_hangers: usize,
    /// Key is thickness label (e.g. "0.5T", "0.6T", "0.8T", "1.0T", "1.2T") -> weight kg.
    pub by_gauge_kg: BTreeMap<String, f32>,
}

/// 저압 덕트 판 두께 원문 대조 전 (한국토지공사 82300, 2006).
/// Standard rectangular duct sheet-metal thickness gauge by longest side (mm).
pub fn gauge_for_side(max_side_mm: f32) -> f32 {
    if max_side_mm <= 450.0 {
        0.5
    } else if max_side_mm <= 750.0 {
        0.6
    } else if max_side_mm <= 1500.0 {
        0.8
    } else if max_side_mm <= 2250.0 {
        1.0
    } else {
        1.2
    }
}

/// Compute developed sheet-metal area, thickness gauge, steel weight, flanges and hangers
/// for one straight rectangular duct segment.
pub fn duct_sheet_metal_spec(w_mm: f32, h_mm: f32, len_mm: f32) -> SheetMetalSpec {
    let max_side = w_mm.max(h_mm);
    let thickness_mm = gauge_for_side(max_side);
    let perim_m = 2.0 * (w_mm.max(0.0) + h_mm.max(0.0)) / 1000.0;
    let len_m = len_mm.max(0.0) / 1000.0;
    let area_m2 = perim_m * len_m * SEAM_LOSS_FACTOR;
    let weight_kg = area_m2 * thickness_mm * GI_STEEL_DENSITY;
    // 07f2: a length that is a whole number of spacings (2.4 m, 4.0 m) keeps its count when
    // f32 coordinates of a moved or rotated model put it at most 0.05 mm over; anything
    // longer starts the next spacing. At least one each.
    let per = |spacing_mm: f64| ((len_mm.max(0.0) as f64 - 0.05) / spacing_mm).ceil().max(1.0) as usize;
    let flanges = per(1200.0);
    let hangers = per(2000.0);
    SheetMetalSpec {
        thickness_mm,
        area_m2,
        weight_kg,
        flanges,
        hangers,
    }
}

/// Aggregate sheet-metal BOM across all ducts in a project.
pub fn sheet_metal_summary(proj: &Project) -> SheetMetalSummary {
    let mut sum = SheetMetalSummary::default();
    sum.basis.push(SHEET_BASIS.into());
    for e in &proj.elements {
        if let Kind::Duct { a, b, w, h, .. } = &e.kind {
            let spec = duct_sheet_metal_spec(*w, *h, a.dist(*b));
            sum.duct_count += 1;
            sum.total_area_m2 += spec.area_m2;
            sum.total_weight_kg += spec.weight_kg;
            sum.total_flanges += spec.flanges;
            sum.total_hangers += spec.hangers;
            let key = format!("{:.1}T", spec.thickness_mm);
            *sum.by_gauge_kg.entry(key).or_insert(0.0) += spec.weight_kg;
        }
    }
    sum
}

/// Exact segment-box test: true when segment `a`-`b` passes through the inside of the
/// box `lo`..`hi`. Touching the boundary is not a hit (0.5 mm is allowed); a segment of
/// length 0 is tested as a point.
pub fn seg_hits_box(a: P2, b: P2, lo: P2, hi: P2) -> bool {
    const SLACK: f32 = 0.5;
    let (x0, x1) = (lo.x.min(hi.x) + SLACK, lo.x.max(hi.x) - SLACK);
    let (y0, y1) = (lo.y.min(hi.y) + SLACK, lo.y.max(hi.y) - SLACK);
    if x0 >= x1 || y0 >= y1 {
        return false;
    }
    let d = b - a;
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [(-d.x, a.x - x0), (d.x, x1 - a.x), (-d.y, a.y - y0), (d.y, y1 - a.y)] {
        if p == 0.0 {
            if q <= 0.0 {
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
    if d.x == 0.0 && d.y == 0.0 {
        return true;
    }
    t1 > t0
}

/// External rectangular obstacle in plan coordinates (e.g. linked NWD member AABB).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObstacleBox {
    pub cx: f32,
    pub cy: f32,
    pub hw: f32,
    pub hd: f32,
}

/// Obstacle box in absolute project coordinates (mm; z from the project origin, not
/// from a level). The routing engine uses only the boxes that overlap a run's height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObstacleBox3 {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// Compute an orthogonal (Manhattan) path from `start` to `end` on `level`,
/// detouring around column obstacles when the direct L-shape intersects one.
pub fn route_orthogonal(proj: &Project, level: usize, start: P2, end: P2) -> Vec<(P2, P2)> {
    route_orthogonal_with_obstacles(proj, level, start, end, &[])
}

/// L-shape, then the other L-shape, then a detour round the boxes ([`detour_around`]),
/// around plan boxes `(lo, hi)`. Returns the path and whether it still passes through a
/// box (when nothing is clear, the plain L-shape is returned, marked as blocked). Pieces
/// of 1 mm or less are left out.
fn route_orth_inner(start: P2, end: P2, boxes: &[(P2, P2)]) -> (Vec<(P2, P2)>, bool) {
    let blocked = |p0: P2, p1: P2| -> bool { boxes.iter().any(|(lo, hi)| seg_hits_box(p0, p1, *lo, *hi)) };
    let path = |pts: &[P2]| -> Vec<(P2, P2)> { pts.windows(2).filter(|w| w[0].dist(w[1]) > 1.0).map(|w| (w[0], w[1])).collect() };
    let mid_hv = p2(end.x, start.y);
    if !blocked(start, mid_hv) && !blocked(mid_hv, end) {
        return (path(&[start, mid_hv, end]), false);
    }
    let mid_vh = p2(start.x, end.y);
    if !blocked(start, mid_vh) && !blocked(mid_vh, end) {
        return (path(&[start, mid_vh, end]), false);
    }
    for (p, q) in [(start, mid_hv), (start, mid_vh)] {
        let r = if p.dist(q) <= 1.0 { end } else { q };
        let first = if blocked(p, r) { detour_around(p, r, boxes, &[], 0.0, &|_| true) } else { Some(path(&[p, r])) };
        let second = if r == end { Some(Vec::new()) } else if blocked(r, end) { detour_around(r, end, boxes, &[], 0.0, &|_| true) } else { Some(path(&[r, end])) };
        if let (Some(mut f), Some(s)) = (first, second) {
            f.extend(s);
            return (f, false);
        }
    }
    (path(&[start, mid_hv, end]), true)
}

/// Go round the boxes `rects` (grown by half the run's width already) on the way along
/// one axis-aligned piece `a`-`b`: run to 50 mm before the first box it meets, step aside
/// past one side of a box (or of a wall nearby, half the wall + half the run `w` + 50 mm
/// off), pass, and step back 50 mm after the last box. Every side of the boxes met is
/// tried and the shortest clear path wins; `ok` checks the new pieces (walls, parallels).
/// `None` when no side is clear or an end of the piece lies inside a box.
fn detour_around(a: P2, b: P2, rects: &[(P2, P2)], walls: &[(P2, P2, f32)], w: f32, ok: &dyn Fn(&[(P2, P2)]) -> bool) -> Option<Vec<(P2, P2)>> {
    let horiz = (a.y - b.y).abs() < 0.5;
    if !horiz && (a.x - b.x).abs() >= 0.5 {
        return None;
    }
    // u: along the piece, v: across it
    let uv = |p: P2| if horiz { (p.x, p.y) } else { (p.y, p.x) };
    let pt = |u: f32, v: f32| if horiz { p2(u, v) } else { p2(v, u) };
    let (ua, va) = uv(a);
    let (ub, _) = uv(b);
    let dir = if ub >= ua { 1.0 } else { -1.0 };
    let inside = |p: P2| rects.iter().any(|(lo, hi)| p.x > lo.x + 0.5 && p.x < hi.x - 0.5 && p.y > lo.y + 0.5 && p.y < hi.y - 0.5);
    if inside(a) || inside(b) {
        return None;
    }
    let hits: Vec<&(P2, P2)> = rects.iter().filter(|(lo, hi)| seg_hits_box(a, b, *lo, *hi)).collect();
    if hits.is_empty() {
        return Some(vec![(a, b)]);
    }
    let span = |r: &(P2, P2)| {
        let (u0, v0) = uv(r.0);
        let (u1, v1) = uv(r.1);
        (u0.min(u1), u0.max(u1), v0.min(v1), v0.max(v1))
    };
    let (mut lo_u, mut hi_u) = (f32::INFINITY, f32::NEG_INFINITY);
    for r in &hits {
        let (u0, u1, _, _) = span(r);
        lo_u = lo_u.min(u0);
        hi_u = hi_u.max(u1);
    }
    let (enter, leave) = if dir > 0.0 { (lo_u - 50.0, hi_u + 50.0) } else { (hi_u + 50.0, lo_u - 50.0) };
    let clamp = |u: f32| if dir > 0.0 { u.clamp(ua, ub) } else { u.clamp(ub, ua) };
    let (enter, leave) = (clamp(enter), clamp(leave));
    let mut sides: Vec<f32> = Vec::new();
    for r in rects {
        let (u0, u1, v0, v1) = span(r);
        if u1 >= lo_u - 1.0 && u0 <= hi_u + 1.0 {
            sides.push(v0 - 1.0);
            sides.push(v1 + 1.0);
        }
    }
    for &(wa, wb, t) in walls {
        let (wu0, wv0) = uv(wa);
        let (wu1, wv1) = uv(wb);
        if (wv0 - wv1).abs() < 1.0 && wu0.max(wu1) >= lo_u && wu0.min(wu1) <= hi_u {
            sides.push(wv0 - t * 0.5 - w * 0.5 - 51.0);
            sides.push(wv0 + t * 0.5 + w * 0.5 + 51.0);
        }
    }
    let mut best: Option<(f32, Vec<(P2, P2)>)> = None;
    for v in sides {
        let pts = [a, pt(enter, va), pt(enter, v), pt(leave, v), pt(leave, va), b];
        let path: Vec<(P2, P2)> = pts.windows(2).filter(|w| w[0].dist(w[1]) > 1.0).map(|w| (w[0], w[1])).collect();
        if path.iter().any(|(p, q)| rects.iter().any(|(lo, hi)| seg_hits_box(*p, *q, *lo, *hi))) || !ok(&path) {
            continue;
        }
        let len: f32 = path.iter().map(|(p, q)| p.dist(*q)).sum();
        if best.as_ref().is_none_or(|(bl, _)| len < *bl - 0.5) {
            best = Some((len, path));
        }
    }
    best.map(|(_, p)| p)
}

/// Compute an orthogonal (Manhattan) path detouring around both project columns
/// and optional external AABB obstacles (such as linked NWD elements).
/// When no detour is clear the plain L-shape is returned (it still crosses an obstacle).
pub fn route_orthogonal_with_obstacles(
    proj: &Project,
    level: usize,
    start: P2,
    end: P2,
    extra: &[ObstacleBox],
) -> Vec<(P2, P2)> {
    let clearance = 350.0;
    let mut boxes: Vec<(P2, P2)> = proj
        .elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Column { p, w, d, .. } => {
                let (hw, hd) = (w * 0.5 + clearance, d * 0.5 + clearance);
                Some((p2(p.x - hw, p.y - hd), p2(p.x + hw, p.y + hd)))
            }
            _ => None,
        })
        .collect();
    for ob in extra {
        let (hw, hd) = (ob.hw + clearance, ob.hd + clearance);
        boxes.push((p2(ob.cx - hw, ob.cy - hd), p2(ob.cx + hw, ob.cy + hd)));
    }
    route_orth_inner(start, end, &boxes).0
}

// ---------------------------------------------------------------------------
// Tree routing engine: one main (or a few) with branches, sized by what flows
// downstream of each piece.
// ---------------------------------------------------------------------------

/// A point the tree must reach, with what it draws (CMH, heads, ...).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteTarget {
    pub id: u64,
    pub p: P2,
    pub demand: f64,
}

/// One straight piece of a routed tree, from `a` (towards the root) to `b`, with the
/// demand of everything downstream of it and the width that demand needs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteSeg {
    pub a: P2,
    pub b: P2,
    pub demand: f64,
    pub width: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RouteTree {
    pub segs: Vec<RouteSeg>,
    /// Targets the tree does not reach.
    pub unreached: Vec<u64>,
    /// Pieces (indices into `segs`) that still cross an obstacle, run along a wall or
    /// lie too close to a parallel piece.
    pub blocked: Vec<usize>,
    /// Longest path from the root to a target along the tree (mm).
    pub max_path_mm: f32,
    /// Number of mains the tree uses (1 for a single main with branches).
    pub trunks: usize,
    /// Not every target coordinate was tried as a main (too many distinct ones).
    pub limited: bool,
    /// No layout kept to the per-side limit, so it was routed without it:
    /// `(fewest heads on one side a single main can give, the limit)` (3, tests-10).
    pub over_cap: Option<(usize, usize)>,
}

pub struct TreeOpts<'a> {
    /// Width of a piece (mm) for the demand downstream of it.
    pub width: &'a dyn Fn(f64) -> f32,
    /// Most targets a branch may have on either side of its main.
    pub max_per_side: Option<usize>,
    /// Walls `(a, b, thickness)` a piece must not run along.
    pub walls: &'a [(P2, P2, f32)],
    /// Obstacles in absolute coordinates; only those overlapping `z` count.
    pub boxes: &'a [ObstacleBox3],
    /// Corridor centre lines (y) a horizontal main may follow.
    pub lanes_y: &'a [f32],
    /// Absolute height range of the run (mm).
    pub z: (f32, f32),
    /// Pieces already on the level at this height (other systems, earlier trees): new
    /// pieces keep the parallel spacing from them too.
    pub existing: &'a [RouteSeg],
}

/// One tolerance for grouping coordinates into rows, merging lines and dropping pieces (mm).
const COORD_TOL: f32 = 1.0;
/// Most main positions tried per direction for a single main.
const MAX_MAIN_CANDIDATES: usize = 24;

#[derive(Clone, Copy, Debug)]
struct Line {
    horiz: bool,
    c: f32,
    lo: f32,
    hi: f32,
}

impl Line {
    fn new(horiz: bool, c: f32, u: f32, v: f32) -> Line {
        Line { horiz, c, lo: u.min(v), hi: u.max(v) }
    }
    fn pt(&self, s: f32) -> P2 {
        if self.horiz {
            p2(s, self.c)
        } else {
            p2(self.c, s)
        }
    }
}

/// Points closer than `tol` are one node.
#[derive(Default)]
struct Pts {
    pts: Vec<P2>,
    cells: HashMap<(i64, i64), Vec<usize>>,
}

impl Pts {
    fn key(p: P2) -> (i64, i64) {
        ((p.x / 2.0).floor() as i64, (p.y / 2.0).floor() as i64)
    }
    fn find(&self, p: P2, tol: f32) -> Option<usize> {
        let (cx, cy) = Pts::key(p);
        let mut best: Option<(usize, f32)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &k in self.cells.get(&(cx + dx, cy + dy)).map_or(&[][..], |v| v.as_slice()) {
                    let d = self.pts[k].dist(p);
                    if d <= tol && best.is_none_or(|(_, bd)| d < bd) {
                        best = Some((k, d));
                    }
                }
            }
        }
        best.map(|(k, _)| k)
    }
    fn at(&mut self, p: P2) -> usize {
        if let Some(k) = self.find(p, 0.5) {
            return k;
        }
        let k = self.pts.len();
        self.pts.push(p);
        self.cells.entry(Pts::key(p)).or_default().push(k);
        k
    }
}

/// A laid-out candidate: its pieces, how far each target is, and how it sorts.
struct Built {
    segs: Vec<RouteSeg>,
    reached: Vec<bool>,
    len: f64,
    max_path: f32,
    vertical: bool,
    key: (f32, f32),
    trunks: usize,
}

/// Join lines on the same straight line that overlap or touch.
fn merge_lines(raw: &[Line]) -> Vec<Line> {
    let mut ls: Vec<Line> = raw.iter().copied().filter(|l| l.c.is_finite() && l.lo.is_finite() && l.hi.is_finite()).collect();
    ls.sort_by(|p, q| p.horiz.cmp(&q.horiz).then(p.c.total_cmp(&q.c)).then(p.lo.total_cmp(&q.lo)));
    let mut out: Vec<Line> = Vec::new();
    for l in ls {
        if let Some(last) = out.last_mut() {
            if last.horiz == l.horiz && (last.c - l.c).abs() <= COORD_TOL && l.lo <= last.hi + COORD_TOL {
                last.hi = last.hi.max(l.hi);
                continue;
            }
        }
        out.push(l);
    }
    out
}

/// Cut the lines at targets, crossings and branch points, find the shortest path tree
/// from the root, and keep the pieces that carry demand.
fn build_tree(root: P2, targets: &[(P2, f64)], raw: &[Line], width: &dyn Fn(f64) -> f32) -> (Vec<RouteSeg>, Vec<bool>, f64, f32) {
    let lines = merge_lines(raw);
    let mut pts = Pts::default();
    let mut adj: Vec<Vec<(usize, f32)>> = Vec::new();
    let add_edge = |pts: &mut Pts, adj: &mut Vec<Vec<(usize, f32)>>, p: P2, q: P2| {
        let a = pts.at(p);
        let b = pts.at(q);
        while adj.len() < pts.pts.len() {
            adj.push(Vec::new());
        }
        if a != b {
            let w = p.dist(q);
            adj[a].push((b, w));
            adj[b].push((a, w));
        }
    };
    for (i, l) in lines.iter().enumerate() {
        let on = |p: P2| -> Option<f32> {
            let (s, off) = if l.horiz { (p.x, p.y - l.c) } else { (p.y, p.x - l.c) };
            (off.abs() <= 1.0 && s >= l.lo - 0.5 && s <= l.hi + 0.5).then_some(s.clamp(l.lo, l.hi))
        };
        let mut cuts: Vec<f32> = vec![l.lo, l.hi];
        cuts.extend(on(root));
        cuts.extend(targets.iter().filter_map(|t| on(t.0)));
        for (j, m) in lines.iter().enumerate() {
            if j != i && m.horiz != l.horiz && m.c >= l.lo - 0.5 && m.c <= l.hi + 0.5 && l.c >= m.lo - 0.5 && l.c <= m.hi + 0.5 {
                cuts.push(m.c.clamp(l.lo, l.hi));
            }
        }
        cuts.sort_by(f32::total_cmp);
        cuts.dedup_by(|x, y| (*x - *y).abs() <= 0.5);
        for w in cuts.windows(2) {
            add_edge(&mut pts, &mut adj, l.pt(w[0]), l.pt(w[1]));
        }
    }
    let n = pts.pts.len();
    adj.resize(n, Vec::new());
    let mut reached = vec![false; targets.len()];
    let Some(r) = pts.find(root, 1.0) else {
        return (Vec::new(), reached, 0.0, 0.0);
    };
    // Dijkstra from the root
    let mut dist = vec![f32::INFINITY; n];
    let mut parent: Vec<Option<usize>> = vec![None; n];
    let mut heap = BinaryHeap::new();
    dist[r] = 0.0;
    heap.push(Reverse((0u32, r)));
    while let Some(Reverse((dbits, u))) = heap.pop() {
        let d = f32::from_bits(dbits);
        if d > dist[u] {
            continue;
        }
        for &(v, w) in &adj[u] {
            let nd = d + w;
            if nd < dist[v] {
                dist[v] = nd;
                parent[v] = Some(u);
                heap.push(Reverse((nd.to_bits(), v)));
            }
        }
    }
    // demand from the ends towards the root
    let mut sub = vec![0.0f64; n];
    let mut max_path = 0.0f32;
    for (ti, (p, dem)) in targets.iter().enumerate() {
        if let Some(k) = pts.find(*p, 1.0) {
            if dist[k].is_finite() {
                reached[ti] = true;
                sub[k] += dem;
                max_path = max_path.max(dist[k]);
            }
        }
    }
    let mut order: Vec<usize> = (0..n).filter(|&k| dist[k].is_finite()).collect();
    order.sort_by(|&x, &y| dist[y].total_cmp(&dist[x]));
    for &k in &order {
        if let Some(p) = parent[k] {
            let s = sub[k];
            sub[p] += s;
        }
    }
    let mut segs = Vec::new();
    let mut len = 0.0f64;
    for &k in order.iter().rev() {
        if let Some(p) = parent[k] {
            if sub[k] > 1e-9 {
                let (a, b) = (pts.pts[p], pts.pts[k]);
                len += a.dist(b) as f64;
                segs.push(RouteSeg { a, b, demand: sub[k], width: width(sub[k]) });
            }
        }
    }
    (segs, reached, len, max_path)
}

fn is_horiz(s: &RouteSeg) -> bool {
    (s.a.y - s.b.y).abs() < 0.5
}

/// Along-axis range and fixed coordinate of an axis-aligned piece.
fn seg_span(s: &RouteSeg) -> (f32, f32, f32) {
    if is_horiz(s) {
        (s.a.x.min(s.b.x), s.a.x.max(s.b.x), s.a.y)
    } else {
        (s.a.y.min(s.b.y), s.a.y.max(s.b.y), s.a.x)
    }
}

/// Pieces that run along a wall closer than half their width plus half the wall.
fn wall_violations(segs: &[RouteSeg], walls: &[(P2, P2, f32)]) -> Vec<usize> {
    let mut out = Vec::new();
    for (i, s) in segs.iter().enumerate() {
        let h = is_horiz(s);
        let (lo, hi, c) = seg_span(s);
        for &(wa, wb, t) in walls {
            let wall_h = (wa.y - wb.y).abs() < 1.0;
            let wall_v = (wa.x - wb.x).abs() < 1.0;
            let (wlo, whi, wc) = if h && wall_h {
                (wa.x.min(wb.x), wa.x.max(wb.x), wa.y)
            } else if !h && wall_v {
                (wa.y.min(wb.y), wa.y.max(wb.y), wa.x)
            } else {
                continue;
            };
            if hi.min(whi) - lo.max(wlo) > 0.5 && (c - wc).abs() < s.width * 0.5 + t * 0.5 {
                out.push(i);
                break;
            }
        }
    }
    out
}

/// Pieces of `segs` that overlap a parallel piece of `others` along their length with less
/// than `(w1 + w2) / 2 + 50` mm between centres.
fn parallel_against(segs: &[RouteSeg], others: &[RouteSeg]) -> Vec<usize> {
    (0..segs.len())
        .filter(|&i| {
            let s = &segs[i];
            let h = is_horiz(s);
            let (lo, hi, c) = seg_span(s);
            others.iter().any(|o| {
                if is_horiz(o) != h || o.a.dist(o.b) <= COORD_TOL {
                    return false;
                }
                let (lo2, hi2, c2) = seg_span(o);
                hi.min(hi2) - lo.max(lo2) > 0.5 && (c2 - c).abs() < (s.width + o.width) * 0.5 + 50.0
            })
        })
        .collect()
}

/// Pieces that overlap a parallel piece along their length with less than
/// `(w1 + w2) / 2 + 50` mm between centres.
fn parallel_violations(segs: &[RouteSeg]) -> Vec<usize> {
    let mut bad = vec![false; segs.len()];
    for horiz in [true, false] {
        let mut idx: Vec<usize> = (0..segs.len()).filter(|&i| is_horiz(&segs[i]) == horiz).collect();
        idx.sort_by(|&x, &y| seg_span(&segs[x]).2.total_cmp(&seg_span(&segs[y]).2));
        let max_w = idx.iter().map(|&i| segs[i].width).fold(0.0f32, f32::max);
        for (k, &i) in idx.iter().enumerate() {
            let (lo, hi, c) = seg_span(&segs[i]);
            for &j in &idx[k + 1..] {
                let (lo2, hi2, c2) = seg_span(&segs[j]);
                if c2 - c >= (segs[i].width + max_w) * 0.5 + 50.0 {
                    break;
                }
                let gap = (segs[i].width + segs[j].width) * 0.5 + 50.0;
                if hi.min(hi2) - lo.max(lo2) > 0.5 && (c2 - c).abs() < gap {
                    bad[i] = true;
                    bad[j] = true;
                }
            }
        }
    }
    (0..segs.len()).filter(|&i| bad[i]).collect()
}

/// Plan boxes of the obstacles that overlap the height range.
fn plan_boxes(boxes: &[ObstacleBox3], z: (f32, f32)) -> Vec<(P2, P2)> {
    boxes
        .iter()
        .filter(|b| b.max[2].max(b.min[2]) > z.0 && b.min[2].min(b.max[2]) < z.1)
        .map(|b| (p2(b.min[0].min(b.max[0]), b.min[1].min(b.max[1])), p2(b.min[0].max(b.max[0]), b.min[1].max(b.max[1]))))
        .collect()
}

fn grow(r: &(P2, P2), m: f32) -> (P2, P2) {
    (p2(r.0.x - m, r.0.y - m), p2(r.1.x + m, r.1.y + m))
}

fn box_violations(segs: &[RouteSeg], rects: &[(P2, P2)]) -> Vec<usize> {
    (0..segs.len())
        .filter(|&i| {
            let s = &segs[i];
            rects.iter().any(|r| {
                let (lo, hi) = grow(r, s.width * 0.5);
                seg_hits_box(s.a, s.b, lo, hi)
            })
        })
        .collect()
}

/// Distinct values, sorted, rounded to 1 mm for grouping.
fn distinct(vals: impl Iterator<Item = f32>) -> Vec<f32> {
    let mut v: Vec<f32> = vals.collect();
    v.sort_by(f32::total_cmp);
    v.dedup_by(|x, y| (*x - *y).abs() <= COORD_TOL);
    v
}

/// Lines of one candidate: mains at `trunks` (each with the targets whose along-main-
/// perpendicular coordinate is in its group), joined by `cross` (a line through the root's
/// coordinate or a corridor), and one branch per row of targets. `vertical`: mains run
/// along y (x fixed). Returns `None` when a branch has too many targets on one side.
fn candidate_lines(
    root: P2,
    targets: &[(P2, f64)],
    vertical: bool,
    trunks: &[(f32, Vec<usize>)],
    cross: Option<f32>,
    max_per_side: Option<usize>,
) -> Option<Vec<Line>> {
    // u: coordinate across the mains (x for vertical mains), v: along the mains
    let uv = |p: P2| if vertical { (p.x, p.y) } else { (p.y, p.x) };
    let (ru, rv) = uv(root);
    let mut lines = Vec::new();
    let main_horiz = !vertical;
    match cross {
        None => {
            let (c, members) = &trunks[0];
            let mut lo = rv;
            let mut hi = rv;
            for &t in members {
                let v = uv(targets[t].0).1;
                lo = lo.min(v);
                hi = hi.max(v);
            }
            lines.push(Line::new(main_horiz, *c, lo, hi));
            // from the root straight across to the main
            lines.push(Line::new(vertical, rv, ru, *c));
        }
        Some(cv) => {
            // the cross line runs across the mains at v = cv, through the root's u
            let mut lo = ru;
            let mut hi = ru;
            for (c, members) in trunks {
                lo = lo.min(*c);
                hi = hi.max(*c);
                let mut vlo = cv;
                let mut vhi = cv;
                for &t in members {
                    let v = uv(targets[t].0).1;
                    vlo = vlo.min(v);
                    vhi = vhi.max(v);
                }
                lines.push(Line::new(main_horiz, *c, vlo, vhi));
            }
            lines.push(Line::new(vertical, cv, lo, hi));
            if (rv - cv).abs() > 0.5 {
                lines.push(Line::new(main_horiz, ru, rv, cv));
            }
        }
    }
    for (c, members) in trunks {
        // one branch per row (same along-main coordinate, 1 mm)
        let mut rows: Vec<(f32, Vec<usize>)> = Vec::new();
        for &t in members {
            let v = uv(targets[t].0).1;
            match rows.iter_mut().find(|(rv2, _)| (*rv2 - v).abs() <= COORD_TOL) {
                Some((_, m)) => m.push(t),
                None => rows.push((v, vec![t])),
            }
        }
        for (v, m) in rows {
            let us: Vec<f32> = m.iter().map(|&t| uv(targets[t].0).0).collect();
            if let Some(cap) = max_per_side {
                // targets on one point of the branch count once
                let left = distinct(us.iter().copied().filter(|&u| u < c - COORD_TOL)).len();
                let right = distinct(us.iter().copied().filter(|&u| u > c + COORD_TOL)).len();
                if left > cap || right > cap {
                    return None;
                }
            }
            let lo = us.iter().copied().fold(*c, f32::min);
            let hi = us.iter().copied().fold(*c, f32::max);
            if hi - lo > 0.5 {
                lines.push(Line::new(vertical, v, lo, hi));
            }
        }
    }
    Some(lines)
}

fn sort_built(list: &mut [Built]) {
    let before = |a: &Built, b: &Built| -> bool {
        if (a.len - b.len).abs() > 1.0 {
            a.len < b.len
        } else if a.vertical != b.vertical {
            a.vertical
        } else {
            a.key.0 < b.key.0 || (a.key.0 == b.key.0 && a.key.1 < b.key.1)
        }
    };
    // insertion sort: the tie rule (lengths within 1 mm) is not a total order
    for i in 1..list.len() {
        let mut j = i;
        while j > 0 && before(&list[j], &list[j - 1]) {
            list.swap(j, j - 1);
            j -= 1;
        }
    }
}

/// Plan a tree from `root` to `targets`: one main with branches if one fits, otherwise
/// 2 to 10 mains joined by a cross line (see the stage 2 work order, A2).
pub fn plan_tree(root: P2, targets: &[RouteTarget], o: &TreeOpts) -> RouteTree {
    let mut tree = RouteTree::default();
    if !root.x.is_finite() || !root.y.is_finite() {
        tree.unreached = targets.iter().map(|t| t.id).collect();
        return tree;
    }
    // merge targets at the same point; drop those at the root
    let mut pts: Vec<(P2, f64)> = Vec::new();
    let mut ids: Vec<Vec<u64>> = Vec::new();
    for t in targets {
        if !t.p.x.is_finite() || !t.p.y.is_finite() || !t.demand.is_finite() {
            tree.unreached.push(t.id);
            continue;
        }
        if t.p.dist(root) <= COORD_TOL {
            continue;
        }
        match pts.iter().position(|(p, _)| p.dist(t.p) <= COORD_TOL) {
            Some(k) => {
                pts[k].1 += t.demand;
                ids[k].push(t.id);
            }
            None => {
                pts.push((t.p, t.demand));
                ids.push(vec![t.id]);
            }
        }
    }
    if pts.is_empty() {
        return tree;
    }
    // targets off a shared row or column by less than COORD_TOL are put on it (the root's
    // coordinate first, then the smallest), so the lines meet them exactly (router-13)
    for axis in [0usize, 1] {
        let get = |p: &P2| if axis == 0 { p.x } else { p.y };
        let mut vals: Vec<f32> = pts.iter().map(|(p, _)| get(p)).collect();
        vals.sort_by(f32::total_cmp);
        let mut reps: Vec<f32> = vec![get(&root)];
        for v in vals {
            if !reps.iter().any(|r| (v - r).abs() <= COORD_TOL) {
                reps.push(v);
            }
        }
        for (p, _) in pts.iter_mut() {
            let v = get(p);
            if let Some(r) = reps.iter().copied().find(|r| (v - r).abs() <= COORD_TOL) {
                if axis == 0 {
                    p.x = r;
                } else {
                    p.y = r;
                }
            }
        }
    }
    let rects = plan_boxes(o.boxes, o.z);
    let n = pts.len();
    let all: Vec<usize> = (0..n).collect();
    let make = |vertical: bool, trunks: Vec<(f32, Vec<usize>)>, cross: Option<f32>| -> Option<Built> {
        let lines = candidate_lines(root, &pts, vertical, &trunks, cross, o.max_per_side)?;
        let (segs, reached, len, max_path) = build_tree(root, &pts, &lines, o.width);
        Some(Built { segs, reached, len, max_path, vertical, key: (trunks[0].0, cross.unwrap_or(f32::NEG_INFINITY)), trunks: trunks.len() })
    };
    // single-main candidates
    let mut stages: Vec<Vec<Built>> = Vec::new();
    let mut singles = Vec::new();
    for vertical in [true, false] {
        let us: Vec<f32> = pts.iter().map(|(p, _)| if vertical { p.x } else { p.y }).collect();
        let mn = us.iter().copied().fold(f32::INFINITY, f32::min);
        let mx = us.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let mut cs = vec![if vertical { root.x } else { root.y }];
        cs.extend(us.iter().copied());
        cs.push((mn + mx) * 0.5);
        if !vertical {
            cs.extend(o.lanes_y.iter().copied());
        }
        let mut cs = distinct(cs.into_iter());
        if cs.len() > MAX_MAIN_CANDIDATES {
            // keep the root's line, the middle, the corridors and evenly spaced others
            tree.limited = true;
            let mut keep = vec![if vertical { root.x } else { root.y }, (mn + mx) * 0.5];
            if !vertical {
                keep.extend(o.lanes_y.iter().copied());
            }
            let room = MAX_MAIN_CANDIDATES.saturating_sub(keep.len()).max(2);
            for k in 0..room {
                keep.push(cs[k * (cs.len() - 1) / (room - 1)]);
            }
            cs = distinct(keep.into_iter());
        }
        for c in cs {
            if let Some(b) = make(vertical, vec![(c, all.clone())], None) {
                singles.push(b);
            }
        }
    }
    sort_built(&mut singles);
    stages.push(singles);
    let passes = |b: &Built| -> (bool, bool, bool) {
        let reach = b.reached.iter().all(|&r| r);
        let clean = wall_violations(&b.segs, o.walls).is_empty() && parallel_violations(&b.segs).is_empty() && parallel_against(&b.segs, o.existing).is_empty();
        let free = box_violations(&b.segs, &rects).is_empty();
        (reach, clean, free)
    };
    // every rule on the final pieces: walls, parallels (own and existing), obstacles
    let violations = |segs: &[RouteSeg]| -> Vec<usize> {
        let mut v = wall_violations(segs, o.walls);
        v.extend(parallel_violations(segs));
        v.extend(parallel_against(segs, o.existing));
        v.extend(box_violations(segs, &rects));
        v.sort_unstable();
        v.dedup();
        v
    };
    let finish = |mut tree: RouteTree, b: &Built, blocked: Vec<usize>, segs: Vec<RouteSeg>| -> RouteTree {
        // no pieces of 1 mm or less: drop them and renumber the blocked ones
        let keep: Vec<bool> = segs.iter().map(|s| s.a.dist(s.b) > COORD_TOL).collect();
        let mut new_idx = vec![usize::MAX; segs.len()];
        let mut kept = Vec::new();
        for (i, s) in segs.iter().enumerate() {
            if keep[i] {
                new_idx[i] = kept.len();
                kept.push(*s);
            }
        }
        let blocked: Vec<usize> = blocked.into_iter().filter(|&i| keep[i]).map(|i| new_idx[i]).collect();
        let segs = kept;
        for (k, r) in b.reached.iter().enumerate() {
            if !r {
                tree.unreached.extend(ids[k].iter().copied());
            }
        }
        tree.max_path_mm = path_length_max(root, &segs).max(b.max_path);
        tree.segs = segs;
        tree.blocked = blocked;
        tree.trunks = b.trunks;
        tree
    };
    if let Some(b) = stages[0].iter().find(|b| passes(b) == (true, true, true)) {
        return finish(tree, b, Vec::new(), b.segs.clone());
    }
    // several mains
    for k in 2..=10usize {
        let mut list = Vec::new();
        for vertical in [true, false] {
            let us = distinct(pts.iter().map(|(p, _)| if vertical { p.x } else { p.y }));
            let m = us.len();
            if m < k {
                continue;
            }
            let mut trunks: Vec<(f32, Vec<usize>)> = Vec::new();
            for q in 0..k {
                let g = &us[q * m / k..(q + 1) * m / k];
                if g.is_empty() {
                    continue;
                }
                let c = (g[(g.len() - 1) / 2] + g[g.len() / 2]) * 0.5;
                let (glo, ghi) = (g[0], g[g.len() - 1]);
                let members: Vec<usize> = (0..n)
                    .filter(|&t| {
                        let u = if vertical { pts[t].0.x } else { pts[t].0.y };
                        u.round() >= glo.round() && u.round() <= ghi.round()
                    })
                    .collect();
                trunks.push((c, members));
            }
            if trunks.len() != k {
                continue;
            }
            let mut crosses = vec![if vertical { root.y } else { root.x }];
            if vertical {
                crosses.extend(o.lanes_y.iter().copied());
            }
            for cv in distinct(crosses.into_iter()) {
                if let Some(b) = make(vertical, trunks.clone(), Some(cv)) {
                    list.push(b);
                }
            }
        }
        sort_built(&mut list);
        if let Some(b) = list.iter().find(|b| passes(b) == (true, true, true)) {
            return finish(tree, b, Vec::new(), b.segs.clone());
        }
        stages.push(list);
    }
    // only obstacles in the way: take the shortest otherwise good layout and go round them
    if let Some(b) = stages.iter().flatten().find(|b| {
        let (r, c, _) = passes(b);
        r && c
    }) {
        let mut segs = Vec::new();
        let bad = box_violations(&b.segs, &rects);
        let rest: Vec<RouteSeg> = b.segs.iter().enumerate().filter(|(i, _)| !bad.contains(i)).map(|(_, s)| *s).collect();
        for (i, s) in b.segs.iter().enumerate() {
            if !bad.contains(&i) {
                segs.push(*s);
                continue;
            }
            let grown: Vec<(P2, P2)> = rects.iter().map(|r| grow(r, s.width * 0.5)).collect();
            let ok = |path: &[(P2, P2)]| {
                let test: Vec<RouteSeg> = path.iter().map(|(p, q)| RouteSeg { a: *p, b: *q, ..*s }).collect();
                wall_violations(&test, o.walls).is_empty() && parallel_against(&test, &rest).is_empty() && parallel_against(&test, o.existing).is_empty()
            };
            match detour_around(s.a, s.b, &grown, o.walls, s.width, &ok) {
                Some(path) => segs.extend(path.into_iter().map(|(a, bb)| RouteSeg { a, b: bb, ..*s })),
                None => segs.push(*s),
            }
        }
        let blocked = violations(&segs);
        return finish(tree, b, blocked, segs);
    }
    // nothing keeps clear of the walls or of itself: the shortest, with the bad pieces named
    match stages.iter().flatten().next() {
        Some(b) => {
            let blocked = violations(&b.segs);
            finish(tree, b, blocked, b.segs.clone())
        }
        None => {
            // nothing keeps to the per-side limit: route without it and say by how much
            if let Some(cap) = o.max_per_side {
                let free = TreeOpts { max_per_side: None, width: o.width, walls: o.walls, boxes: o.boxes, lanes_y: o.lanes_y, z: o.z, existing: o.existing };
                let mut t = plan_tree(root, targets, &free);
                if !t.segs.is_empty() {
                    t.over_cap = Some((fewest_per_side(root, &pts), cap));
                    return t;
                }
            }
            tree.unreached.extend(ids.iter().flatten().copied());
            tree
        }
    }
}

/// Fewest targets on one side of a branch that a single main through `root` or a target
/// coordinate gives (rows by the other coordinate, points on one spot counted once).
fn fewest_per_side(root: P2, pts: &[(P2, f64)]) -> usize {
    let mut best = usize::MAX;
    for vertical in [true, false] {
        let uv = |p: P2| if vertical { (p.x, p.y) } else { (p.y, p.x) };
        let mains = distinct(std::iter::once(uv(root).0).chain(pts.iter().map(|(p, _)| uv(*p).0)));
        for c in mains {
            let mut rows: Vec<(f32, Vec<f32>)> = Vec::new();
            for (p, _) in pts {
                let (u, v) = uv(*p);
                match rows.iter_mut().find(|(rv, _)| (*rv - v).abs() <= COORD_TOL) {
                    Some((_, us)) => us.push(u),
                    None => rows.push((v, vec![u])),
                }
            }
            let worst = rows
                .iter()
                .map(|(_, us)| {
                    let l = distinct(us.iter().copied().filter(|&u| u < c - COORD_TOL)).len();
                    let r = distinct(us.iter().copied().filter(|&u| u > c + COORD_TOL)).len();
                    l.max(r)
                })
                .max()
                .unwrap_or(0);
            best = best.min(worst);
        }
    }
    best
}

/// Longest distance from the root along pieces that run root-outwards (`a` to `b`).
fn path_length_max(root: P2, segs: &[RouteSeg]) -> f32 {
    let mut pts = Pts::default();
    let mut down: Vec<Vec<(usize, f32)>> = Vec::new();
    for s in segs {
        let a = pts.at(s.a);
        let b = pts.at(s.b);
        down.resize(pts.pts.len(), Vec::new());
        down[a].push((b, s.a.dist(s.b)));
    }
    let Some(r) = pts.find(root, 1.0) else { return 0.0 };
    let mut best = 0.0f32;
    let mut stack = vec![(r, 0.0f32)];
    let mut seen = vec![false; pts.pts.len()];
    while let Some((u, d)) = stack.pop() {
        if seen[u] {
            continue;
        }
        seen[u] = true;
        best = best.max(d);
        for &(v, w) in &down[u] {
            stack.push((v, d + w));
        }
    }
    best
}

// ---------------------------------------------------------------------------
// Routing per level
// ---------------------------------------------------------------------------

/// Said when a router tried fewer main lines than it had candidates.
pub const LIMITED_NOTE: &str = "후보 경로 수를 제한함(가장 짧은 경로가 아닐 수 있음)";

/// What a level router made and what it could not do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RouteReport {
    pub created: Vec<u64>,
    /// Targets left alone because a run already reaches them.
    pub skipped: usize,
    pub unreached: Vec<u64>,
    /// Pieces made that still cross an obstacle, run along a wall or lie too close
    /// to a parallel piece.
    pub blocked: usize,
    /// The elements made for those pieces (1.2: the check looks at them again).
    pub blocked_ids: Vec<u64>,
    pub max_path_mm: f32,
    /// Number of mains over all trees.
    pub trunks: usize,
    /// Why nothing (or not everything) was routed.
    pub reason: Option<String>,
    /// Fewer main lines were tried than there were candidates (large floors), so the
    /// tree may not be the shortest.
    pub limited: bool,
}

/// Fixtures an AUTOROUTE kind (`PIPE`, `TRAY`, else ducts) would connect on a level that
/// nothing serves yet: what is left unreached when it cannot run.
pub fn route_targets(proj: &Project, level: usize, kind: &str) -> Vec<u64> {
    use crate::mepnet::RunClass;
    let (classes, want): (Vec<RunClass>, &dyn Fn(&Kind) -> bool) = match kind {
        "PIPE" => (vec![RunClass::Pipe(PipeSys::Fire)], &|k| matches!(k, Kind::Sprinkler { .. })),
        "TRAY" => (vec![RunClass::Tray(crate::model::TraySys::Power)], &|k| matches!(k, Kind::Light { .. } | Kind::Equip { et: EquipType::Ahu, .. })),
        _ => (vec![RunClass::Duct(DuctSys::Supply), RunClass::Duct(DuctSys::Return), RunClass::Duct(DuctSys::Exhaust)], &|k| matches!(k, Kind::Terminal { .. })),
    };
    let served: std::collections::BTreeSet<u64> = classes.iter().flat_map(|c| crate::mepnet::served(proj, level, *c)).collect();
    proj.elements.iter().filter(|e| e.level == level && want(&e.kind) && !served.contains(&e.id)).map(|e| e.id).collect()
}

impl RouteReport {
    fn absorb(&mut self, t: &RouteTree, ids: Vec<u64>) {
        self.blocked += t.blocked.len();
        self.blocked_ids.extend(t.blocked.iter().filter_map(|&i| ids.get(i).copied()));
        self.unreached.extend(t.unreached.iter().copied());
        self.max_path_mm = self.max_path_mm.max(t.max_path_mm);
        self.trunks += t.trunks;
        self.created.extend(ids);
        self.limited |= t.limited;
        if let Some((n, cap)) = t.over_cap {
            self.why(format!("한쪽 헤드 {n}개, 한도 {cap}개"));
        }
    }
    pub fn why(&mut self, s: String) {
        self.reason = Some(match self.reason.take() {
            Some(r) => format!("{r}; {s}"),
            None => s,
        });
    }
    /// True when the run left something to look at: an unreached fixture, a blocked
    /// piece, a reason for routing less, or a limited search.
    pub fn warns(&self) -> bool {
        !self.unreached.is_empty() || self.blocked > 0 || self.reason.is_some() || self.limited
    }
    /// `, 이미 연결 n개, 미도달 n, 막힘 n` plus the reason, for command results.
    pub fn tail(&self) -> String {
        let mut s = String::new();
        if self.skipped > 0 {
            s.push_str(&format!(", 이미 연결 {}개", self.skipped));
        }
        s.push_str(&format!(", 미도달 {}, 막힘 {}", self.unreached.len(), self.blocked));
        if let Some(r) = &self.reason {
            s.push_str(&format!(" ({r})"));
        }
        if self.limited {
            s.push_str(&format!(" ({LIMITED_NOTE})"));
        }
        s
    }
}

/// Walls on a level as `(a, b, thickness)`.
fn level_walls(proj: &Project, level: usize) -> Vec<(P2, P2, f32)> {
    proj.elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Wall { a, b, t, .. } => Some((*a, *b, *t)),
            _ => None,
        })
        .collect()
}

/// The one keep-out list for routes of `kind` (1.4, revised in stage 2B fix 0): the given
/// boxes, columns the full storey high, the vertical links of other systems into AHUs and
/// panels, the panel outline for water systems, the tray drop spot of a panel not yet
/// reached by a tray, and the riser columns of other systems between levels.
pub fn keep_out_boxes(proj: &Project, level: usize, extra: &[ObstacleBox3], kind: Option<crate::mepnet::System>) -> Vec<ObstacleBox3> {
    use crate::mepnet::System;
    let (elev, h) = proj.levels.get(level).map_or((0.0, 3000.0), |l| (l.elev, l.height));
    let mut out: Vec<ObstacleBox3> = extra.to_vec();
    let above = |q: &crate::mepnet::Quad, top: f32| {
        let (lo, hi) = q.aabb();
        ObstacleBox3 { min: [lo.x, lo.y, elev + top.min(h)], max: [hi.x, hi.y, elev + h] }
    };
    for e in proj.elements.iter().filter(|e| e.level == level) {
        match &e.kind {
            Kind::Column { p, w, d, .. } => out.push(ObstacleBox3 { min: [p.x - w * 0.5, p.y - d * 0.5, elev], max: [p.x + w * 0.5, p.y + d * 0.5, elev + h] }),
            // stage 2B fix 0 (1.4 revised): no water system (fire, chilled water, drain)
            // runs over a panel's outline, from its top to the storey height
            Kind::Panel { p, w, d, h: top, rot, .. } if matches!(kind, Some(System::Fire | System::Hydronic | System::Drain)) => {
                out.push(above(&crate::mepnet::rect_quad(*p, w * 0.5, d * 0.5, *rot), *top));
            }
            _ => {}
        }
    }
    // the vertical links that attach to an AHU or a panel (its supply, return, chilled
    // water, drain and tray drops), with 50 mm round them, are kept clear by the other
    // systems; the space over the AHU is otherwise free (stage 2B fix 0). A link not made
    // yet is left to the entry choice and gate 3 (VERTICAL_LINK_BLOCKED).
    let boxes: std::collections::BTreeSet<u64> = proj
        .elements
        .iter()
        .filter(|e| e.level == level && matches!(e.kind, Kind::Equip { et: EquipType::Ahu, .. } | Kind::Panel { .. }))
        .map(|e| e.id)
        .collect();
    let mut tray_in: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();
    if !boxes.is_empty() {
        for l in crate::mepnet::links_on_level(proj,level) {
            if l.level != level || !l.fixture.is_some_and(|f| boxes.contains(&f)) {
                continue;
            }
            if l.class.system() == System::Tray {
                tray_in.extend(l.fixture);
            }
            if kind == Some(l.class.system()) {
                continue;
            }
            let (lo, hi) = l.quad().aabb();
            out.push(ObstacleBox3 { min: [lo.x - 50.0, lo.y - 50.0, elev + l.z_bot], max: [hi.x + 50.0, hi.y + 50.0, elev + l.z_top] });
        }
    }
    // trays come last and root at the panel centre: until a tray drops into a panel, the
    // other systems keep its spot clear, a square as wide as the tray for the panel's
    // lights and AHUs (which way it leaves is not known yet), with 50 mm round it
    if kind != Some(System::Tray) {
        for e in proj.elements.iter().filter(|e| e.level == level && !tray_in.contains(&e.id)) {
            let Kind::Panel { p, h: top, .. } = &e.kind else { continue };
            let zone = crate::mepeng::note_val(&e.note, "ZONE");
            let demand: f64 = proj
                .elements
                .iter()
                .filter(|o| o.level == level && (zone.is_none() || crate::mepeng::note_val(&o.note, "ZONE") == zone))
                .map(|o| match &o.kind {
                    Kind::Light { .. } => 1.0,
                    Kind::Equip { et: EquipType::Ahu, .. } => TRAY_AHU_UNIT,
                    _ => 0.0,
                })
                .sum();
            if demand <= 0.0 {
                continue;
            }
            let (l, a) = tray_demand_split(demand);
            let half = tray_width_for_area(tray_cable_area_mm2(l, a)) * 0.5 + 50.0;
            out.push(ObstacleBox3 { min: [p.x - half, p.y - half, elev + top.min(h)], max: [p.x + half, p.y + half, elev + h] });
        }
    }
    if let Some(k) = kind {
        for (lvl, _, class, q, (z0, z1)) in crate::mepnet::riser_columns(proj) {
            if lvl == level && class.system() != k {
                let (lo, hi) = q.aabb();
                out.push(ObstacleBox3 { min: [lo.x, lo.y, elev + z0], max: [hi.x, hi.y, elev + z1] });
            }
        }
    }
    out
}

fn level_boxes(proj: &Project, level: usize, extra: &[ObstacleBox3], kind: crate::mepnet::System) -> Vec<ObstacleBox3> {
    keep_out_boxes(proj, level, extra, Some(kind))
}

/// Centre lines of the corridors (rooms whose name reads as a corridor and that are
/// wider than deep) on a level.
fn level_lanes(proj: &Project, level: usize) -> Vec<f32> {
    proj.elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Room { a, b, name, .. }
                if crate::hvacload::infer_room_usage_known(name) == Some(crate::hvacload::RoomUsageKind::Lobby)
                    && (b.x - a.x).abs() > (b.y - a.y).abs() =>
            {
                Some((a.y + b.y) * 0.5)
            }
            _ => None,
        })
        .collect()
}

/// Runs already on `level` whose absolute height range overlaps `z`, as pieces a new tree
/// keeps its parallel spacing from. Riser stubs of `skip` (the system being routed, which
/// starts at them) are left out.
fn level_existing(proj: &Project, level: usize, z: (f32, f32), skip: Option<crate::mepnet::RunClass>) -> Vec<RouteSeg> {
    let elev = level_elev(proj, level);
    crate::mepnet::level_net(proj,level).runs.into_iter()
        .filter(|r| !(r.riser && Some(r.class) == skip))
        .filter(|r| elev + r.z + r.h * 0.5 > z.0 && elev + r.z - r.h * 0.5 < z.1)
        .map(|r| RouteSeg { a: r.a, b: r.b, demand: 0.0, width: r.w })
        .collect()
}

fn level_elev(proj: &Project, level: usize) -> f32 {
    proj.levels.get(level).map_or(0.0, |l| l.elev)
}

/// Group targets by root: the root with the same `ZONE=` (or `tag`) value, otherwise
/// the nearest root.
fn assign<T: Copy>(roots: &[(P2, Option<f32>)], items: &[(P2, Option<f32>, T)]) -> Vec<Vec<T>> {
    let mut out: Vec<Vec<T>> = vec![Vec::new(); roots.len()];
    for &(p, zone, it) in items {
        let by_zone = zone.and_then(|z| roots.iter().position(|(_, rz)| *rz == Some(z)));
        let k = by_zone.or_else(|| {
            (0..roots.len()).min_by(|&x, &y| roots[x].0.dist(p).total_cmp(&roots[y].0.dist(p)))
        });
        if let Some(k) = k {
            out[k].push(it);
        }
    }
    out
}

/// One demand for each exact set of possible suppliers. A terminal with
/// multiple paths is counted once by duct_assignments.
struct DuctPool {
    members: Vec<usize>,
    cmh: f64,
}

/// Positions of the new outlet groups in the cut, used only for the warning.
struct PendingDuctPools {
    first: usize,
    unrestricted: Option<usize>,
}

struct DuctCut {
    inside: Vec<bool>,
    units: usize,
    demand: f64,
    limit: f64,
}

impl DuctCut {
    fn shortage(&self) -> f64 {
        (self.demand - self.limit).max(0.0)
    }

    /// Explain the existing cut only on refusal. Each connected set of
    /// eligible suppliers needs its own whole units. Two pools can share
    /// capacity through a common unit even when their zone labels differ.
    fn warning(mut self, sys: DuctSys, roots: &[(P2, Option<f32>)], fixed: &[f64],
        pools: &[DuctPool], pending: PendingDuctPools, cap: f64) -> String {
        let (units, demands) = self.inside.split_at_mut(fixed.len());
        // An existing shared duct can serve its own outlets without making
        // the other zone a valid start for a newly tagged outlet.
        let unrestricted = pending.unrestricted.filter(|&j| demands[j]);
        let mut start_need = 0.0;
        let mut starts = Vec::new();
        let mut incident = vec![Vec::new(); fixed.len()];
        for (j, pool) in pools.iter().enumerate() {
            if demands[j] && Some(j) != unrestricted {
                // One pool per matched zone, with disjoint sets of starts.
                if j >= pending.first {
                    if let Some(z) = pool.members.first().and_then(|&i| roots[i].1) {
                        let count = (pool.cmh / cap).ceil();
                        start_need += count;
                        starts.push(format!("ZONE={z} 최소 {count}대"));
                    }
                }
                for &i in &pool.members {
                    incident[i].push(j);
                }
            }
        }

        let mut fixed_need = 0.0_f64;
        let mut parts = Vec::new();
        for start in 0..units.len() {
            if !units[start] {
                continue;
            }
            let mut stack = vec![start];
            let mut zone = roots[start].1;
            let mut q = 0.0;
            while let Some(i) = stack.pop() {
                if !std::mem::take(&mut units[i]) {
                    continue;
                }
                q += fixed[i];
                if roots[i].1 != zone {
                    zone = None;
                }
                for &j in &incident[i] {
                    if std::mem::take(&mut demands[j]) {
                        q += pools[j].cmh;
                        stack.extend_from_slice(&pools[j].members);
                    }
                }
            }
            if q == 0.0 { continue; }
            let count = (q / cap).ceil();
            fixed_need += count;
            let label = zone.map_or(String::new(), |z| format!("ZONE={z} "));
            parts.push(format!("{label}최소 {count}대"));
        }
        // The cut already counts unrestricted demand once. It can fill
        // spare capacity, so compare the two lower bounds without adding.
        let total_need = (self.demand / cap).ceil();
        let need = if unrestricted.is_some() { fixed_need.max(total_need) } else { fixed_need };
        // These new outlets are already in the cut. Keep the stronger
        // bound, never add it to the total or allocate the shared flow.
        let (sum, detail) = if start_need > need {
            starts.sort();
            ("합계 ", format!(" 신규 말단의 시작점 기준 {}.", starts.join(", ")))
        } else if parts.len() > 1 {
            parts.sort();
            if let Some(j) = unrestricted {
                let basis = if total_need > fixed_need { "총풍량 기준 " } else { "합계 " };
                (basis, format!(" 고정 수요 기준 {}. 구역 제한이 없는 {} CMH는 총풍량에만 포함했습니다.",
                    parts.join(", "), pools[j].cmh))
            } else {
                ("합계 ", format!(" 독립 공급 구역별 {}.", parts.join(", ")))
            }
        } else {
            ("", String::new())
        };
        let need = need.max(start_need);
        // Display the same f64 values that triggered the decision. In
        // particular, rounding a positive fractional shortage to 0 is false.
        format!("{} 한도 초과 구역 풍량 {} CMH, AHU/FCU {sum}최소 {need}대 필요, 지금 {}대 (자동 배정 한도 {} CMH, 최소 {} CMH 부족).{detail} 대수는 풍량 기준 하한입니다. 장비 정격과 실제 배치 가능 여부는 별도로 확인하세요.",
            sys.name(), self.demand, self.units, self.limit, self.shortage())
    }
}

/// Source -> demands -> eligible units -> sink. Dedicated demands bypass
/// the pool nodes. No finite cut can separate a pool from any of its units.
/// Thus the source side certifies the largest shortage over ALL subsets,
/// including unions such as AB + BC. Never use a witness flow as a rating
/// or as an estimate of an individual unit's share.
fn duct_cut(fixed: &[f64], pools: &[DuctPool], cap: f64) -> DuctCut {
    let n = fixed.len();
    let source = n + pools.len();
    let mut limits = vec![cap; n];
    limits.resize(source, 0.0);
    let mut arcs = Vec::new();
    for (i, &q) in fixed.iter().enumerate() {
        if q > 0.0 {
            arcs.push((source, i, q, 0.0));
        }
    }
    for (j, pool) in pools.iter().enumerate() {
        arcs.push((source, n + j, pool.cmh, 0.0));
        for &i in &pool.members {
            arcs.push((n + j, i, f64::INFINITY, 0.0));
        }
    }
    let (_, inside) = crate::airflow::max_flow_cut(&limits, arcs);
    let units = inside[..n].iter().filter(|&&yes| yes).count();
    let demand = fixed.iter().copied().chain(pools.iter().map(|p| p.cmh))
        .zip(&inside).filter_map(|(q, &yes)| yes.then_some(q)).sum();
    DuctCut { inside, units, demand, limit: cap * units as f64 }
}

/// A matching zone restricts a new target to all units in that zone.
/// Otherwise it may use any root, in the usual nearest-first order.
fn duct_zone(roots: &[(P2, Option<f32>)], zone: Option<f32>) -> Option<usize> {
    zone.and_then(|z| roots.iter().position(|r| r.1 == Some(z)))
}

/// [`assign`] with at most `cap` demand per root (1.7): diffusers tagged with a zone stay
/// with it; the others, nearest first, go to the nearest root that still has room.
/// Never overflow a full unit just because no placement was found.
fn assign_capped(roots: &[(P2, Option<f32>)], items: &[(P2, Option<f32>, RouteTarget)],
    cap: f64, mut fixed: Vec<f64>, pools: &[DuctPool], baseline: f64) -> Option<Vec<Vec<RouteTarget>>> {
    let fits = |load: &mut [f64], k: usize, extra: f64| {
        if load[k] + extra > cap + 1e-6 {
            return false;
        }
        if !pools.iter().any(|p| p.members.contains(&k)) {
            return true;
        }
        // The batch bound can split demand. A new route needs one actual
        // start, so pin this target there and recheck existing shared loads.
        let previous = load[k];
        load[k] += extra;
        let ok = duct_cut(load, pools, cap).shortage() <= baseline + 1e-6;
        load[k] = previous;
        ok
    };
    let mut out: Vec<Vec<RouteTarget>> = vec![Vec::new(); roots.len()];
    let mut free: Vec<&(P2, Option<f32>, RouteTarget)> = Vec::new();
    for it in items {
        match duct_zone(roots, it.1) {
            Some(zone) => {
                let k = roots.iter().enumerate().position(|(k, r)| {
                    r.1 == roots[zone].1 && fits(&mut fixed, k, it.2.demand)
                })?;
                fixed[k] += it.2.demand;
                out[k].push(it.2);
            }
            None => free.push(it),
        }
    }
    let near = |p: P2| roots.iter().map(|r| r.0.dist(p)).fold(f32::INFINITY, f32::min);
    free.sort_by(|a, b| near(a.0).total_cmp(&near(b.0)));
    for it in free {
        let mut order: Vec<usize> = (0..roots.len()).collect();
        order.sort_by(|&x, &y| roots[x].0.dist(it.0).total_cmp(&roots[y].0.dist(it.0)));
        let k = order.iter().copied().find(|&k| fits(&mut fixed, k, it.2.demand))?;
        fixed[k] += it.2.demand;
        out[k].push(it.2);
    }
    Some(out)
}

/// Settings for [`route_level_ducts`].
pub struct DuctRouteOpts<'a> {
    /// Duct centre height above the level (mm).
    pub z: f32,
    /// Duct height the sizes aim at (mm); see `airflow::suggest`.
    pub h0: f32,
    /// Obstacles in absolute coordinates.
    pub boxes: &'a [ObstacleBox3],
}

/// Route supply/return ducts from each AHU, FCU or custom unit, and exhaust ducts from
/// each fan, to the diffusers of that system on `level` (by `ZONE=` tag, else nearest
/// unit). Diffusers a duct already reaches are skipped. Sizes: `airflow::suggest`
/// for the airflow downstream of each piece.
pub fn route_level_ducts(proj: &mut Project, level: usize, o: &DuctRouteOpts) -> RouteReport {
    let mut rep = RouteReport::default();
    let walls = level_walls(proj, level);
    let boxes = level_boxes(proj, level, o.boxes, crate::mepnet::System::Duct);
    let lanes = level_lanes(proj, level);
    let elev = level_elev(proj, level);
    let lim = crate::airflow::Limits::default();
    let h0 = o.h0;
    let size = |q: f64| crate::airflow::suggest(q, h0, &lim);
    let width = |q: f64| size(q).0;
    if !proj.elements.iter().any(|e| e.level == level && matches!(e.kind, Kind::Terminal { .. })) {
        rep.why("디퓨저 없음(이 명령은 AHU/FCU, 송풍기에서 디퓨저로 가는 덕트만 만듦)".to_string());
        return rep;
    }
    for sys in [DuctSys::Supply, DuctSys::Return, DuctSys::Exhaust] {
        // start: AHU/FCU, else a fan, else a custom unit (exhaust: fans only)
        let units = |want: &dyn Fn(EquipType) -> bool| -> Vec<((P2, Option<f32>),u64)> {
            proj.elements
                .iter()
                .filter(|e| e.level == level)
                .filter_map(|e| match &e.kind {
                    Kind::Equip { p, et, .. } if want(*et) => Some(((*p, crate::mepeng::note_val(&e.note, "ZONE")),e.id)),
                    _ => None,
                })
                .collect()
        };
        let (roots, from) = if sys == DuctSys::Exhaust {
            (units(&|et| et == EquipType::Fan), "송풍기")
        } else {
            let ahu = units(&|et| matches!(et, EquipType::Ahu | EquipType::Fcu));
            if !ahu.is_empty() {
                (ahu, "AHU/FCU")
            } else {
                let fan = units(&|et| et == EquipType::Fan);
                if !fan.is_empty() {
                    (fan, "송풍기")
                } else {
                    (units(&|et| matches!(et, EquipType::Custom(_))), "사용자 부품")
                }
            }
        };
        let (roots,root_ids): (Vec<_>,Vec<_>) = roots.into_iter().unzip();
        let served = crate::mepnet::served(proj, level, crate::mepnet::RunClass::Duct(sys));
        let mut items: Vec<(P2, Option<f32>, RouteTarget)> = Vec::new();
        let mut zero = Vec::new();
        for e in proj.elements.iter().filter(|e| e.level == level) {
            let Kind::Terminal { p, flow, sys: tsys, .. } = &e.kind else { continue };
            if *tsys != sys {
                continue;
            }
            // only a duct fed from a source counts as a connection
            if served.contains(&e.id) {
                rep.skipped += 1;
                continue;
            }
            if !(*flow > 0.0) {
                zero.push(e.id);
                continue;
            }
            items.push((*p, crate::mepeng::note_val(&e.note, "ZONE"), RouteTarget { id: e.id, p: *p, demand: *flow as f64 }));
        }
        if !zero.is_empty() {
            rep.why(format!("{} 풍량 0이라 연결 안 함 {}개", sys.name(), zero.len()));
            rep.unreached.extend(zero);
        }
        if items.is_empty() {
            continue;
        }
        if roots.is_empty() {
            rep.unreached.extend(items.iter().map(|i| i.2.id));
            rep.why(format!("{} 시작점 없음({})", sys.name(), if sys == DuctSys::Exhaust { "송풍기" } else { "AHU/FCU, 송풍기, 사용자 부품" }));
            continue;
        }
        if sys != DuctSys::Exhaust && from != "AHU/FCU" {
            rep.why(format!("{}: AHU/FCU가 없어 {}에서 시작", sys.name(), from));
        }
        // 1.7 limits automatic assignment, not the rating of a hand-drawn unit.
        let lim = crate::floorplan::ZONE_MAX_CMH as f64;
        let groups = if sys != DuctSys::Exhaust && from == "AHU/FCU" {
            let (assigned,shared) = if served.is_empty() { Default::default() }
                else { crate::mepnet::duct_assignments(proj,level,sys) };
            let fixed: Vec<_> = root_ids.iter().map(|id| assigned.get(id).copied().unwrap_or(0.0)).collect();
            let pending = items.iter().map(|i| i.2.demand).sum::<f64>();
            let common = shared.capped.values().sum::<f64>();
            let total = fixed.iter().sum::<f64>() + common + pending;
            if shared.terminals > 0 {
                let mut why = format!("{} 자동 배정 관련 총수요 {} CMH, 기존 공용 말단 {}개 {} CMH의 기기별 분담 미정",
                    sys.name(), total + shared.mixed_cmh, shared.terminals, common + shared.mixed_cmh);
                if shared.mixed_cmh > 0.0 {
                    why.push_str(&format!(", 다른 공급 경로가 있는 {} CMH 제외 후 AHU/FCU 수요 하한 {total} CMH", shared.mixed_cmh));
                }
                rep.why(why);
            }
            let mut pools: Vec<_> = shared.capped.iter().map(|(ids, &cmh)| DuctPool {
                members: root_ids.iter().enumerate().filter_map(|(i,id)| ids.contains(id).then_some(i)).collect(),
                cmh,
            }).collect();
            // An unrelated pre-existing overload must not block a spare unit.
            let baseline = duct_cut(&fixed, &pools, lim).shortage();
            let existing = pools.len();
            let mut by_zone = BTreeMap::new();
            for &(_, zone, target) in &items {
                *by_zone.entry(duct_zone(&roots, zone)).or_insert(0.0) += target.demand;
            }
            let mut unrestricted = None;
            for (zone, cmh) in by_zone {
                if zone.is_none() { unrestricted = Some(pools.len()); }
                let members = (0..roots.len()).filter(|&i| zone.map_or(true, |k| roots[k].1 == roots[i].1)).collect();
                pools.push(DuctPool { members, cmh });
            }
            let cut = duct_cut(&fixed, &pools, lim);
            if cut.shortage() > baseline + 1e-6 {
                rep.unreached.extend(items.iter().map(|i| i.2.id));
                let pending = PendingDuctPools { first: existing, unrestricted };
                rep.why(cut.warning(sys, &roots, &fixed, &pools, pending, lim));
                continue;
            }
            pools.truncate(existing);
            let Some(groups) = assign_capped(&roots, &items, lim, fixed, &pools, baseline) else {
                rep.unreached.extend(items.iter().map(|i| i.2.id));
                rep.why(format!("{} 풍량 {total} CMH, 기존 연결과 구역을 유지하면 AHU/FCU당 {lim} CMH 이내로 배정하지 못함", sys.name()));
                continue;
            };
            groups
        } else {
            assign(&roots, &items)
        };
        for (k, targets) in groups.iter().enumerate() {
            if targets.is_empty() {
                continue;
            }
            let z = (elev + o.z - h0 * 0.5, elev + o.z + h0 * 0.5);
            let existing = level_existing(proj, level, z, Some(crate::mepnet::RunClass::Duct(sys)));
            let opts = TreeOpts { width: &width, max_per_side: None, walls: &walls, boxes: &boxes, lanes_y: &lanes, z, existing: &existing };
            let generated=targets.iter().all(|t|proj.get(t.id).is_some_and(|e|crate::mepeng::note_val(&e.note,"ZONE").is_some()));
            let tree = if generated {plan_tree(roots[k].0,targets,&opts)}else{plan_aligned(roots[k].0, targets, &opts)};
            let mut ids = Vec::new();
            for s in &tree.segs {
                let (w, h) = size(s.demand);
                let id = proj.add(level, Kind::Duct { a: s.a, b: s.b, w, h, z: o.z, sys });
                if let Some(e) = proj.get_mut(id) {
                    e.note = format!("AUTOROUTE Q={:.0}CMH", s.demand);
                }
                ids.push(id);
            }
            rep.absorb(&tree, ids);
        }
    }
    rep
}

/// Where a run `w` wide of `class` should enter equipment `(p, hw, hd)` on `level`: the
/// point of the footprint (150 mm in from its sides, 50 mm grid) nearest to `want` that
/// keeps half its width + 50 mm from the other runs over the footprint and from the
/// vertical links of the ducts that start inside it (their section around their end).
/// `want` itself when no point is clear.
#[allow(clippy::too_many_arguments)]
fn equip_entry(proj: &Project, level: usize, p: P2, hw: f32, hd: f32, rot: f32, want: P2, w: f32, class: crate::mepnet::RunClass) -> P2 {
    let net = crate::mepnet::level_net(proj,level);
    // the outline turns by rot (radians, code-2): points are compared in its own axes
    let (sn, cs) = rot.sin_cos();
    let local = |q: P2| {
        let (dx, dy) = (q.x - p.x, q.y - p.y);
        (dx * cs + dy * sn, -dx * sn + dy * cs)
    };
    let world = |lx: f32, ly: f32| p2(p.x + lx * cs - ly * sn, p.y + lx * sn + ly * cs);
    let grown = |q: P2| {
        let (lx, ly) = local(q);
        lx.abs() <= hw + 150.0 && ly.abs() <= hd + 150.0
    };
    let near: Vec<&crate::mepnet::Run> =
        net.runs.iter().filter(|r| r.class != class && (grown(r.a) || grown(r.b) || seg_dist(p, r.a, r.b) <= hw.max(hd) + 150.0)).collect();
    let clear = |q: P2| {
        near.iter().all(|r| {
            if seg_dist(q, r.a, r.b) < r.w * 0.5 + w * 0.5 + 50.0 {
                return false;
            }
            if matches!(r.class, crate::mepnet::RunClass::Duct(_)) {
                let along_x = (r.b.x - r.a.x).abs() >= (r.b.y - r.a.y).abs();
                let (hx, hy) = if along_x { (r.h * 0.5, r.w * 0.5) } else { (r.w * 0.5, r.h * 0.5) };
                for e in [r.a, r.b].into_iter().filter(|e| grown(*e)) {
                    if (q.x - e.x).abs() < hx + w * 0.5 + 50.0 && (q.y - e.y).abs() < hy + w * 0.5 + 50.0 {
                        return false;
                    }
                }
            }
            true
        })
    };
    let (wx, wy) = local(want);
    if clear(want) && wx.abs() <= hw - 150.0 + 0.5 && wy.abs() <= hd - 150.0 + 0.5 {
        return want;
    }
    let (ix, iy) = ((hw - 150.0).max(0.0), (hd - 150.0).max(0.0));
    let nx = (2.0 * ix / 50.0).floor() as i32;
    let ny = (2.0 * iy / 50.0).floor() as i32;
    let mut best: Option<(f32, P2)> = None;
    for j in 0..=ny {
        for i in 0..=nx {
            let q = world(-ix + i as f32 * 50.0, -iy + j as f32 * 50.0);
            let d = q.dist(want);
            if best.is_none_or(|(bd, _)| d < bd) && clear(q) {
                best = Some((d, q));
            }
        }
    }
    best.map_or(want, |(_, q)| q)
}

/// Route fire pipes from each fire riser stub (`RISER` note) to the sprinkler heads on
/// `level` (by `FZ=` tag, else nearest root), at most 8 heads on either side of a branch,
/// DN from the heads downstream. Without a riser, an existing fire main (the largest fire
/// pipe the routers did not make) is used: first as the main itself, with branches square
/// to it; when that does not work, from the main's point nearest the heads. New pipes
/// never lie on existing ones; an existing main too small for its heads is reported, not
/// resized. Heads a pipe fed from a riser or main already reaches are skipped. When the
/// start is at another height than `z`, the difference is reported (a vertical link).
pub fn route_level_fire(proj: &mut Project, level: usize, z: f32, extra: &[ObstacleBox3]) -> RouteReport {
    let mut rep = RouteReport::default();
    let walls = level_walls(proj, level);
    let boxes = level_boxes(proj, level, extra, crate::mepnet::System::Fire);
    let lanes = level_lanes(proj, level);
    let elev = level_elev(proj, level);
    // (id, a, b, dia, z, riser, FZ, made by a router)
    let fire_pipes: Vec<(u64, P2, P2, f32, f32, bool, Option<f32>, bool)> = proj
        .elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Pipe { a, b, dia, z, sys: PipeSys::Fire } => Some((
                e.id,
                if e.note.starts_with("RISER ") { crate::mepnet::riser_start(e, *a, *b)? } else { *a },
                if e.note.starts_with("RISER ") { crate::mepnet::outer_end(e, *a, *b)? } else { *b },
                *dia,
                *z,
                e.note.starts_with("RISER "),
                crate::mepeng::note_val(&e.note, "FZ"),
                e.note.starts_with("AUTOROUTE"),
            )),
            _ => None,
        })
        .collect();
    let served = crate::mepnet::served(proj, level, crate::mepnet::RunClass::Pipe(PipeSys::Fire));
    let mut items: Vec<(P2, Option<f32>, RouteTarget)> = Vec::new();
    for e in proj.elements.iter().filter(|e| e.level == level) {
        let Kind::Sprinkler { p, .. } = &e.kind else { continue };
        if served.contains(&e.id) {
            rep.skipped += 1;
            continue;
        }
        items.push((*p, crate::mepeng::note_val(&e.note, "FZ"), RouteTarget { id: e.id, p: *p, demand: 1.0 }));
    }
    if items.is_empty() {
        if rep.skipped == 0 {
            rep.why("스프링클러 헤드 없음(이 명령은 소화배관만 만듦)".to_string());
        }
        return rep;
    }
    let risers: Vec<_> = fire_pipes.iter().filter(|f| f.5).collect();
    let main = fire_pipes.iter().filter(|f| !f.5 && !f.7).max_by(|x, y| x.3.total_cmp(&y.3).then(x.1.dist(x.2).total_cmp(&y.1.dist(y.2))));
    if risers.is_empty() && main.is_none() {
        rep.unreached.extend(items.iter().map(|i| i.2.id));
        rep.why("소화 입상이나 기존 소화배관이 없음 (RISER sys=fire를 먼저 두세요)".to_string());
        return rep;
    }
    let dn = |n: f64| crate::mepdim::steel_width(crate::nfpc::nfpc103_recommended_dn_for_heads(n.round() as usize));
    // off an existing main the new pipes take its height: a branch meeting a main along
    // its length at another height would not be connected
    let asked = z;
    let z = match main {
        Some(m) if risers.is_empty() => m.4,
        _ => z,
    };
    let zr = (elev + z - 75.0, elev + z + 75.0);
    let add = |proj: &mut Project, rep: &mut RouteReport, tree: &RouteTree| {
        let mut ids = Vec::new();
        for s in &tree.segs {
            let id = proj.add(level, Kind::Pipe { a: s.a, b: s.b, dia: crate::nfpc::nfpc103_recommended_dn_for_heads(s.demand.round() as usize), z, sys: PipeSys::Fire });
            if let Some(e) = proj.get_mut(id) {
                e.note = format!("AUTOROUTE HEADS={:.0}", s.demand);
            }
            ids.push(id);
        }
        // Apply the main minimum to new work only. A manual main remains a
        // review item. Use a one-level graph here to avoid rebuilding all
        // previous floors on each step of multi-storey routing.
        use crate::mepnet::graph::FireRole;
        let mut local = Project::blank();
        local.levels = proj.levels.clone();
        local.elements = proj
            .elements
            .iter()
            .filter(|e| {
                e.level == level
                    && matches!(
                        e.kind,
                        Kind::Pipe { sys: PipeSys::Fire, .. }
                            | Kind::Sprinkler { .. }
                            | Kind::Equip {
                                et: crate::model::EquipType::Pump,
                                ..
                            }
                    )
            })
            .cloned()
            .collect();
        let g = crate::mepnet::pipe_graph(&local, crate::mepnet::RunClass::Pipe(PipeSys::Fire));
        let mut roots = g.fire_roots(&local);
        if roots.is_empty() {
            roots.extend(g.open_ends().first().copied())
        }
        let heads = local
            .elements
            .iter()
            .filter(|e| matches!(e.kind, Kind::Sprinkler { .. }))
            .flat_map(|e| g.device_nodes(e.id))
            .collect();
        let w = g.walk(roots);
        let (roles, counts) = g.classify(&w, &heads);
        let created: std::collections::BTreeSet<_> = ids.iter().copied().collect();
        let mut largest = 0;
        for &j in &w.order {
            let Some((i, k)) = w.parent[j] else { continue };
            let id = g.edges[k].id;
            if !created.contains(&id) {
                continue;
            }
            if matches!(roles[k], FireRole::Main | FireRole::Extension) && !g.edges[k].vertical && g.edges[k].w < 40. {
                if let Some(e) = proj.get_mut(id) {
                    if let Kind::Pipe { dia, .. } = &mut e.kind {
                        *dia = 40.;
                    }
                }
            } else if roles[k] == FireRole::Branch
                && w.parent[i].is_none_or(|(_, up)| matches!(roles[up], FireRole::Main | FireRole::Extension))
            {
                largest = largest.max(counts[j]);
            }
        }
        if largest > 8 {
            rep.why(format!("한쪽 헤드 {largest}개, 한도 8개"))
        }
        rep.absorb(tree, ids);
    };
    if !risers.is_empty() {
        let roots: Vec<(P2, Option<f32>)> = risers.iter().map(|f| (f.1, f.6)).collect();
        for f in &risers {
            if (f.4 - z).abs() > 1.0 {
                rep.why(format!("소화 입상 #{} 높이 {:.0} mm, 새 배관 {:.0} mm: 높이 차 {:.0} mm는 수직 구간으로 계산", f.0, f.4, z, (f.4 - z).abs()));
            }
        }
        for (k, targets) in assign(&roots, &items).iter().enumerate() {
            if targets.is_empty() {
                continue;
            }
            let existing = level_existing(proj, level, zr, Some(crate::mepnet::RunClass::Pipe(PipeSys::Fire)));
            let opts = TreeOpts { width: &dn, max_per_side: Some(8), walls: &walls, boxes: &boxes, lanes_y: &lanes, z: zr, existing: &existing };
            let generated=targets.iter().all(|t|proj.get(t.id).is_some_and(|e|crate::mepeng::note_val(&e.note,"FZ").is_some()));
            let tree = if generated {plan_tree(roots[k].0,targets,&opts)}else{plan_aligned(roots[k].0, targets, &opts)};
            add(proj, &mut rep, &tree);
        }
        return rep;
    }
    let Some(&(mid, ma, mb, mdia, mz, ..)) = main else { return rep };
    if (mz - asked).abs() > 1.0 {
        rep.why(format!("기존 소화배관 #{mid} 높이 {mz:.0} mm에 맞춰 만듦 (요청 {asked:.0} mm, 높이 차 {:.0} mm)", (mz - asked).abs()));
    }
    let targets: Vec<RouteTarget> = items.iter().map(|i| i.2).collect();
    let existing = level_existing(proj, level, zr, None);
    let opts = TreeOpts { width: &dn, max_per_side: Some(8), walls: &walls, boxes: &boxes, lanes_y: &lanes, z: zr, existing: &existing };
    // 1. the main itself as the trunk, branches square to it
    if let Some(tree) = branches_off_main(ma, mb, &aligned_targets(ma,&targets), &opts) {
        let need: usize = targets.len();
        let need_dn = crate::nfpc::nfpc103_recommended_dn_for_heads(need);
        if mdia + 0.5 < need_dn {
            rep.why(format!("기존 소화배관 #{mid} DN{mdia:.0}: 헤드 {need}개에는 DN{need_dn:.0} 필요 (바꾸지 않음)"));
        }
        add(proj, &mut rep, &tree);
        return rep;
    }
    // 2. from the main's point nearest the heads
    let c = targets.iter().fold(p2(0.0, 0.0), |s, t| s + t.p) * (1.0 / targets.len() as f32);
    let root = crate::model::seg_closest(c, ma, mb).0;
    let tree = plan_aligned(root, &targets, &opts);
    let need_dn = crate::nfpc::nfpc103_recommended_dn_for_heads(targets.len());
    if mdia + 0.5 < need_dn {
        rep.why(format!("기존 소화배관 #{mid} DN{mdia:.0}: 헤드 {}개에는 DN{need_dn:.0} 필요 (바꾸지 않음)", targets.len()));
    }
    add(proj, &mut rep, &tree);
    rep
}

/// Branches from an existing axis-aligned main `a`-`b` square to it, one per column of
/// targets whose foot lies on the main, at most `max_per_side` targets on either side.
/// The pieces along the main are not returned (it is there already). `None` when a
/// target's foot is off the main, a side has too many targets, or a branch breaks a rule.
fn branches_off_main(a: P2, b: P2, targets: &[RouteTarget], o: &TreeOpts) -> Option<RouteTree> {
    let horiz = (a.y - b.y).abs() < 0.5;
    if !horiz && (a.x - b.x).abs() >= 0.5 {
        return None;
    }
    let (lo, hi, c) = if horiz { (a.x.min(b.x), a.x.max(b.x), a.y) } else { (a.y.min(b.y), a.y.max(b.y), a.x) };
    let uv = |p: P2| if horiz { (p.x, p.y) } else { (p.y, p.x) };
    let pt = |u: f32, v: f32| if horiz { p2(u, v) } else { p2(v, u) };
    let mut cols: Vec<(f32, Vec<f32>)> = Vec::new();
    for t in targets {
        let (u, v) = uv(t.p);
        if u < lo - COORD_TOL || u > hi + COORD_TOL {
            return None;
        }
        match cols.iter_mut().find(|(cu, _)| (*cu - u).abs() <= COORD_TOL) {
            Some((_, vs)) => vs.push(v),
            None => cols.push((u, vec![v])),
        }
    }
    let mut lines = vec![Line::new(horiz, c, lo, hi)];
    for (u, vs) in &cols {
        let side = |f: &dyn Fn(f32) -> bool| distinct(vs.iter().copied().filter(|v| f(*v))).len();
        if let Some(cap) = o.max_per_side {
            if side(&|v| v < c - COORD_TOL) > cap || side(&|v| v > c + COORD_TOL) > cap {
                return None;
            }
        }
        let vlo = vs.iter().copied().fold(c, f32::min);
        let vhi = vs.iter().copied().fold(c, f32::max);
        if vhi - vlo > COORD_TOL {
            lines.push(Line::new(!horiz, *u, vlo, vhi));
        }
    }
    let root = pt(lo, c);
    let pts: Vec<(P2, f64)> = targets.iter().map(|t| (t.p, t.demand)).collect();
    let (segs, reached, _, max_path) = build_tree(root, &pts, &lines, o.width);
    if !reached.iter().all(|r| *r) {
        return None;
    }
    // keep the branches: pieces along the main exist already
    let segs: Vec<RouteSeg> = segs.into_iter().filter(|s| !(is_horiz(s) == horiz && (seg_span(s).2 - c).abs() <= COORD_TOL)).collect();
    let rects = plan_boxes(o.boxes, o.z);
    let others: Vec<RouteSeg> = o.existing.iter().copied().filter(|e| !(is_horiz(e) == horiz && (seg_span(e).2 - c).abs() <= COORD_TOL)).collect();
    if !wall_violations(&segs, o.walls).is_empty() || !box_violations(&segs, &rects).is_empty() || !parallel_against(&segs, &others).is_empty() || !parallel_violations(&segs).is_empty() {
        return None;
    }
    Some(RouteTree { segs, unreached: Vec::new(), blocked: Vec::new(), max_path_mm: max_path, trunks: 1, limited: false, over_cap: None })
}

/// Connect each AHU on `level` to the nearest chilled water supply and return riser stubs
/// (flow: the AHU's `CHW=` tag, LPM; DN by `recommend_pipe_dn(q, 120, 1.8, 350)`), and its
/// condensate drain (DN40, `z_drain` above the floor, slope 1/100) to the nearest drain
/// riser stub.
pub fn route_level_hydronic(proj: &mut Project, level: usize, z: f32, z_drain: f32, extra: &[ObstacleBox3]) -> RouteReport {
    let mut rep = RouteReport::default();
    let walls = level_walls(proj, level);
    let boxes = level_boxes(proj, level, extra, crate::mepnet::System::Hydronic);
    let elev = level_elev(proj, level);
    let risers: Vec<(PipeSys, P2)> = proj
        .elements
        .iter()
        .filter(|e| e.level == level && e.note.starts_with("RISER "))
        .filter_map(|e| match &e.kind {
            Kind::Pipe { a, b, sys, .. } if matches!(sys, PipeSys::HwSupply | PipeSys::HwReturn | PipeSys::Sanitary) => Some((*sys, crate::mepnet::riser_start(e, *a, *b)?)),
            _ => None,
        })
        .collect();
    let ahus: Vec<(u64, P2, f32, f32, f32, Option<f32>)> = proj
        .elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Equip { p, w, d, rot, et: EquipType::Ahu, .. } => Some((e.id, *p, *w, *d, *rot, crate::mepeng::water_lpm(&e.note, "CHW").map(|(q, _)| q))),
            _ => None,
        })
        .collect();
    let dn = |q: f64| crate::mepeng::recommend_pipe_dn(q as f32, 120.0, 1.8, 350.0);
    let drain = |_: f64| 40.0f32;
    let served: Vec<(PipeSys, std::collections::BTreeSet<u64>)> = [PipeSys::HwSupply, PipeSys::HwReturn, PipeSys::Sanitary].into_iter().map(|s| (s, crate::mepnet::served(proj, level, crate::mepnet::RunClass::Pipe(s)))).collect();
    for (ahu_id, p, w, d, rot, chw) in ahus {
        for sys in [PipeSys::HwSupply, PipeSys::HwReturn, PipeSys::Sanitary] {
            if served.iter().any(|(s, ids)| *s == sys && ids.contains(&ahu_id)) {
                rep.skipped += 1;
                continue;
            }
            let Some(&(_, r)) = risers.iter().filter(|(s, _)| *s == sys).min_by(|x, y| x.1.dist(p).total_cmp(&y.1.dist(p))) else {
                rep.unreached.push(ahu_id);
                rep.why(format!("{} 입상 없음", sys.name()));
                continue;
            };
            let q = if sys == PipeSys::Sanitary {
                1.0
            } else {
                match chw {
                    Some(q) => q as f64,
                    None => {
                        rep.unreached.push(ahu_id);
                        rep.why(format!("AHU #{ahu_id}에 CHW= 유량 태그 없음"));
                        continue;
                    }
                }
            };
            // into the AHU in line with the riser, inside its footprint, clear of the
            // duct leaving it and the pipes already there
            let half = (w * 0.5 - 150.0).max(0.0);
            let want = p2(r.x.clamp(p.x - half, p.x + half), p.y);
            let (zz, width): (f32, &dyn Fn(f64) -> f32) = if sys == PipeSys::Sanitary { (z_drain, &drain) } else { (z, &dn) };
            let od=crate::mepdim::steel_width(width(q));
            let mut target = equip_entry(proj, level, p, w * 0.5, d * 0.5, rot, want, od, crate::mepnet::RunClass::Pipe(sys));
            // The plan projection of a high duct can push a supply entry
            // across the return stub. Prefer the axial port if the actual
            // swept pipe clears the AHU connections and the duct at its Z.
            if sys==PipeSys::HwSupply && rot==0. && want.x==r.x
                && risers.iter().any(|&(s,v)|s==PipeSys::HwReturn && (r.y-v.y).abs()<1. && v.x>r.x && v.x<=target.x+od) {
                let gap=od*0.5+50.;
                let clear=boxes.iter().all(|b|b.max[2]<elev || b.min[2]>elev+zz+gap
                    || !seg_hits_box(r,want,p2(b.min[0]-gap,b.min[1]-gap),p2(b.max[0]+gap,b.max[1]+gap)))
                    && proj.elements.iter().filter(|e|e.level==level).all(|e|!matches!(e.kind,
                        Kind::Duct{a,b,w,h,z,..} if z-h*0.5 < zz+gap && seg_dist(want,a,b)<gap+w*0.5));
                if clear {target=want;}
            }
            let zr = (elev + zz - 50.0, elev + zz + 50.0);
            let existing = level_existing(proj, level, zr, Some(crate::mepnet::RunClass::Pipe(sys)));
            let opts = TreeOpts { width, max_per_side: None, walls: &walls, boxes: &boxes, lanes_y: &[], z: zr, existing: &existing };
            let tree = plan_tree(r, &[RouteTarget { id: ahu_id, p: target, demand: q }], &opts);
            let mut ids = Vec::new();
            for s in &tree.segs {
                let id = proj.add(level, Kind::Pipe { a: s.a, b: s.b, dia: s.width, z: zz, sys });
                if let Some(e) = proj.get_mut(id) {
                    e.note = if sys == PipeSys::Sanitary {
                        "AUTOROUTE SLOPE=1/100".to_string()
                    } else {
                        format!("AUTOROUTE Q={:.1}LPM", s.demand)
                    };
                }
                ids.push(id);
            }
            rep.absorb(&tree, ids);
        }
    }
    rep
}

/// Lights and AHUs a tray piece feeds, packed in one demand number.
const TRAY_AHU_UNIT: f64 = 1_000_000.0;

/// Cable cross-section (mm2) assumed for a tray feeding `lights` lights and `ahus` AHUs.
pub fn tray_cable_area_mm2(lights: usize, ahus: usize) -> f32 {
    130.0 * lights.div_ceil(10) as f32 + 170.0 * ahus as f32
}

fn tray_demand_split(d: f64) -> (usize, usize) {
    let ahus = (d / TRAY_AHU_UNIT).floor();
    (((d - ahus * TRAY_AHU_UNIT).round()) as usize, ahus as usize)
}

/// Tray width for a cable cross-section: `max(150, recommend_tray_width(a, 100, 40))`.
pub fn tray_width_for_area(area: f32) -> f32 {
    crate::mepeng::recommend_tray_width(area, 100.0, 40.0).max(150.0)
}

/// Route cable trays (100 mm high) from each panel on `level` to the lights and AHUs
/// (by `ZONE=` tag, else nearest panel). Lights a tray already reaches are skipped.
pub fn route_level_trays(proj: &mut Project, level: usize, z: f32, extra: &[ObstacleBox3]) -> RouteReport {
    let mut rep = RouteReport::default();
    let walls = level_walls(proj, level);
    let boxes = level_boxes(proj, level, extra, crate::mepnet::System::Tray);
    let lanes = level_lanes(proj, level);
    let elev = level_elev(proj, level);
    let roots: Vec<(P2, Option<f32>)> = proj
        .elements
        .iter()
        .filter(|e| e.level == level)
        .filter_map(|e| match &e.kind {
            Kind::Panel { p, w, d, h, rot, .. } => {
                // In a short bay the centre of a panel can lie under a supply
                // branch despite the routing keep-out. Move the tray takeoff
                // within the panel, leaving the panel and manual paths fixed.
                let blocked = proj.elements.iter().any(|other| other.level == level &&
                    matches!(other.kind, Kind::Duct{a,b,w,h:dh,z:dz,..}
                        if dz+0.5*dh > *h && dz-0.5*dh < z-50. && seg_dist(*p,a,b) < w*0.5+75.));
                let root = if blocked {
                    equip_entry(proj,level,*p,*w*0.5,*d*0.5,*rot,*p,150.,crate::mepnet::RunClass::Tray(crate::model::TraySys::Power))
                } else { *p };
                Some((root, crate::mepeng::note_val(&e.note, "ZONE")))
            },
            _ => None,
        })
        .collect();
    let served = crate::mepnet::served(proj, level, crate::mepnet::RunClass::Tray(crate::model::TraySys::Power));
    let mut items: Vec<(P2, Option<f32>, RouteTarget)> = Vec::new();
    for e in proj.elements.iter().filter(|e| e.level == level) {
        let (p, demand) = match &e.kind {
            Kind::Light { p, .. } => (*p, 1.0),
            Kind::Equip { p, w, d, rot, et: EquipType::Ahu, .. } => {
                // into the AHU at the point nearest its panel that is clear of its duct
                // and pipes
                let zone = crate::mepeng::note_val(&e.note, "ZONE");
                let panel = roots.iter().find(|(_, z)| zone.is_some() && *z == zone).or_else(|| roots.iter().min_by(|x, y| x.0.dist(*p).total_cmp(&y.0.dist(*p)))).map_or(*p, |r| r.0);
                let want = p2(crate::model::clamp_mid(panel.x, p.x - w * 0.5 + 150.0, p.x + w * 0.5 - 150.0), crate::model::clamp_mid(panel.y, p.y - d * 0.5 + 150.0, p.y + d * 0.5 - 150.0));
                (equip_entry(proj, level, *p, w * 0.5, d * 0.5, *rot, want, 150.0, crate::mepnet::RunClass::Tray(crate::model::TraySys::Power)), TRAY_AHU_UNIT)
            }
            _ => continue,
        };
        if served.contains(&e.id) {
            rep.skipped += 1;
            continue;
        }
        items.push((p, crate::mepeng::note_val(&e.note, "ZONE"), RouteTarget { id: e.id, p, demand }));
    }
    if items.is_empty() {
        if rep.skipped == 0 {
            rep.why("조명이나 AHU 없음(이 명령은 분전반에서 조명과 AHU로 가는 트레이만 만듦)".to_string());
        }
        return rep;
    }
    if roots.is_empty() {
        rep.unreached.extend(items.iter().map(|i| i.2.id));
        rep.why("분전반 없음 (PANEL을 먼저 두세요)".to_string());
        return rep;
    }
    let width = |d: f64| {
        let (l, a) = tray_demand_split(d);
        tray_width_for_area(tray_cable_area_mm2(l, a))
    };
    for (k, targets) in assign(&roots, &items).iter().enumerate() {
        if targets.is_empty() {
            continue;
        }
        let zr = (elev + z - 50.0, elev + z + 50.0);
        let existing = level_existing(proj, level, zr, Some(crate::mepnet::RunClass::Tray(crate::model::TraySys::Power)));
        let opts = TreeOpts { width: &width, max_per_side: None, walls: &walls, boxes: &boxes, lanes_y: &lanes, z: zr, existing: &existing };
        let tree = plan_tree(roots[k].0, targets, &opts);
        let mut ids = Vec::new();
        for s in &tree.segs {
            let (l, a) = tray_demand_split(s.demand);
            let area = tray_cable_area_mm2(l, a);
            let id = proj.add(level, Kind::Tray { a: s.a, b: s.b, w: tray_width_for_area(area), h: 100.0, z, sys: crate::model::TraySys::Power });
            if let Some(e) = proj.get_mut(id) {
                e.note = format!("AUTOROUTE A={area:.0}MM2");
            }
            ids.push(id);
        }
        rep.absorb(&tree, ids);
    }
    rep
}

/// Auto-route ducts on `level` at height `z` (aiming at 400 mm high ducts); see
/// [`route_level_ducts`]. Returns the number of ducts made.
pub fn autoroute_level_ducts(proj: &mut Project, level: usize, z: f32) -> usize {
    route_level_ducts(proj, level, &DuctRouteOpts { z, h0: 400.0, boxes: &[] }).created.len()
}

// ---------------------------------------------------------------------------
// Phase 4: Brownfield NWD/IFC Tie-In auto-routing
// ---------------------------------------------------------------------------

/// MEP service kind for brownfield Tie-In routing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TieInKind {
    Duct,
    Pipe,
    Tray,
}

impl TieInKind {
    /// `duct`, `pipe`, `tray` in any case, or 덕트, 배관, 트레이 (brief-11).
    pub fn from_word(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "duct" | "덕트" => Some(TieInKind::Duct),
            "pipe" | "배관" => Some(TieInKind::Pipe),
            "tray" | "트레이" => Some(TieInKind::Tray),
            _ => None,
        }
    }
}

/// Target connection point on an existing/linked NWD or IFC service.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TieInPoint {
    pub name: String,
    pub kind: TieInKind,
    pub level: usize,
    pub x_mm: f32,
    pub y_mm: f32,
    pub elev_mm: f32,
    pub size_mm: f32,
}

/// What a tie-in made: pieces, and how many of them still pass through an obstacle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TieInReport {
    pub created: usize,
    pub blocked: usize,
    /// Height from the run it taps to the connection point (mm): a vertical piece outside
    /// the model.
    pub dz: f32,
    /// Height the pieces were made at (mm from the level).
    pub z: f32,
    /// The run it taps and that run's system, or None when it starts at a fixture.
    pub tapped: Option<(u64, String)>,
    /// 2d 2.1: the pieces made through an obstacle, counted again on the model.
    pub blocked_ids: Vec<u64>,
    /// 4C W2: communication trays on the level passed over as the main of a tray tie-in
    /// (a tie-in makes a power tray, which never joins one); said when nothing was tapped.
    pub skipped_comm: usize,
}

impl TieInReport {
    /// `TIE_IN <name>: n segs`, the height, the run it taps (id and system) and the
    /// height left to the connection point, plus `, 장애물 통과 n구간` when the path is
    /// blocked; why when nothing was made.
    pub fn message(&self, name: &str) -> String {
        let mut s = format!("TIE_IN {name}: {} segs, 높이 {:.0} mm", self.created, self.z);
        match &self.tapped {
            Some((id, sys)) => s.push_str(&format!(", 붙은 조각 #{id} ({sys})")),
            None => s.push_str(", 붙을 조각이 없어 기구에서 시작"),
        }
        if self.tapped.is_none() && self.skipped_comm > 0 {
            s.push_str(&format!(" (통신 트레이 {}개는 전력 본선이 될 수 없어 제외)", self.skipped_comm));
        }
        if self.created == 0 {
            s.push_str(" (연결점이 붙을 조각 위에 있어 새 조각 없음)");
        }
        if self.blocked > 0 {
            s.push_str(&format!(", 장애물 통과 {}구간", self.blocked));
        }
        if self.dz > 1.0 {
            s.push_str(&format!(", 연결점까지 높이 차 {:.0} mm(수직 구간, 모델 요소 아님)", self.dz));
        }
        s
    }
}

/// Find the closest compatible MEP trunk/terminal/equipment on `target.level`
/// and route an orthogonal path to `target`, detouring around project columns/walls
/// and inflated `external_obstacles` (`[min, max]` 3D AABBs in mm).
/// When no clear path exists the plain L-shape is made and its pieces that still pass
/// through an obstacle are counted in [`TieInReport::blocked`].
pub fn route_tie_in(
    proj: &mut Project,
    target: &TieInPoint,
    external_obstacles: &[([f32; 3], [f32; 3])],
    clearance_mm: f32,
) -> Result<TieInReport, String> {
    let dst = p2(target.x_mm, target.y_mm);
    let clearance = clearance_mm.max(0.0);
    let half_size = (target.size_mm * 0.5).max(25.0);
    // obstacles are in absolute heights; the tie-in height is from its level
    let elev = proj.levels.get(target.level).map_or(0.0, |l| l.elev);
    let z_lo = elev + target.elev_mm - half_size - clearance;
    let z_hi = elev + target.elev_mm + half_size + clearance;

    // 1. Find nearest compatible anchor on target.level
    // (distance, point, the run it taps when it taps one); a run of the tie-in's kind is
    // preferred to a fixture
    let mut best: Option<(f32, P2, Option<&Element>)> = None;
    let mut skipped_comm = 0usize;
    for e in &proj.elements {
        if e.level != target.level {
            continue;
        }
        // 4C W2: the tie-in makes a power tray, so a communication tray is never its main
        if target.kind == TieInKind::Tray && matches!(e.kind, Kind::Tray { sys: crate::model::TraySys::Comm, .. }) {
            skipped_comm += 1;
            continue;
        }
        let linear = matches!(e.kind, Kind::Duct { .. } | Kind::Pipe { .. } | Kind::Tray { .. });
        let candidate = match (target.kind, &e.kind) {
            (TieInKind::Duct, Kind::Duct { a, b, .. }) => Some(seg_closest(dst, *a, *b).0),
            (TieInKind::Duct, Kind::Terminal { p, .. }) => Some(*p),
            // pumps and chillers have no air connection
            (TieInKind::Duct, Kind::Equip { p, et, .. }) if !matches!(et, EquipType::Pump | EquipType::Chiller) => Some(*p),
            (TieInKind::Pipe, Kind::Pipe { a, b, .. }) => Some(seg_closest(dst, *a, *b).0),
            (TieInKind::Pipe, Kind::Sprinkler { p, .. }) => Some(*p),
            (TieInKind::Pipe, Kind::Equip { p, .. }) => Some(*p),
            (TieInKind::Tray, Kind::Tray { a, b, .. }) => Some(seg_closest(dst, *a, *b).0),
            (TieInKind::Tray, Kind::Light { p, .. }) => Some(*p),
            (TieInKind::Tray, Kind::Panel { p, .. }) => Some(*p),
            (TieInKind::Tray, Kind::Equip { p, .. }) => Some(*p),
            _ => None,
        };
        if let Some(p) = candidate {
            let d = p.dist(dst);
            // a run of the same kind before any fixture
            if best.map_or(true, |(bd, _, be)| (linear && be.is_none()) || (linear == be.is_some() && d < bd)) {
                best = Some((d, p, linear.then_some(e)));
            }
        }
    }

    let tap: Option<(Kind, String)> = best.and_then(|b| b.2).map(|e| (e.kind.clone(), e.note.clone()));
    let tapped = best.and_then(|b| b.2).map(|e| {
        let sys = match &e.kind {
            Kind::Duct { sys, .. } => sys.name().to_string(),
            Kind::Pipe { sys, .. } => sys.name().to_string(),
            _ => "트레이".to_string(),
        };
        (e.id, sys)
    });
    let Some((_, src, _)) = best else {
        let why = if skipped_comm > 0 { format!(" (통신 트레이 {skipped_comm}개는 전력 본선이 될 수 없어 제외)") } else { String::new() };
        return Err(format!(
            "No compatible {:?} anchor found on level {} for Tie-In '{}'{why}",
            target.kind, target.level, target.name
        ));
    };

    // 2. Collect inflated 2D obstacles (columns + Z-overlapping external AABBs). Walls are
    //    not obstacles: crossing one is a penetration (a sleeve); only running inside one
    //    is blocked.
    let mut boxes: Vec<(f32, f32, f32, f32)> = Vec::new();
    let mut walls: Vec<(P2, P2, f32)> = Vec::new();
    let pad = half_size + clearance;
    for e in &proj.elements {
        if e.level != target.level {
            continue;
        }
        match &e.kind {
            Kind::Column { p, w, d, .. } => {
                boxes.push((
                    p.x - w * 0.5 - pad,
                    p.y - d * 0.5 - pad,
                    p.x + w * 0.5 + pad,
                    p.y + d * 0.5 + pad,
                ));
            }
            Kind::Wall { a, b, t, .. } => walls.push((*a, *b, *t)),
            _ => {}
        }
    }
    for (mn, mx) in external_obstacles {
        let min_z = mn[2].min(mx[2]);
        let max_z = mn[2].max(mx[2]);
        if max_z < z_lo || min_z > z_hi {
            continue;
        }
        let min_x = mn[0].min(mx[0]) - pad;
        let max_x = mn[0].max(mx[0]) + pad;
        let min_y = mn[1].min(mx[1]) - pad;
        let max_y = mn[1].max(mx[1]) + pad;
        boxes.push((min_x, min_y, max_x, max_y));
    }

    let in_wall = |a: P2, b: P2| -> bool {
        let len = a.dist(b);
        if len <= 1.0 {
            return false;
        }
        let (ux, uy) = ((b.x - a.x) / len, (b.y - a.y) / len);
        walls.iter().any(|&(wa, wb, t)| {
            let wl = wa.dist(wb);
            if wl <= 1.0 {
                return false;
            }
            let (vx, vy) = ((wb.x - wa.x) / wl, (wb.y - wa.y) / wl);
            if (ux * vy - uy * vx).abs() > 0.01 {
                return false;
            }
            // distance of the run from the wall's centre line, and the shared length
            let off = ((a.x - wa.x) * vy - (a.y - wa.y) * vx).abs();
            let s0 = (a.x - wa.x) * vx + (a.y - wa.y) * vy;
            let s1 = (b.x - wa.x) * vx + (b.y - wa.y) * vy;
            let shared = s0.max(s1).min(wl) - s0.min(s1).max(0.0);
            off < t * 0.5 + pad && shared > 1.0
        })
    };
    let blocked = |a: P2, b: P2| -> bool {
        in_wall(a, b)
            || boxes
                .iter()
                .any(|&(lx, ly, hx, hy)| seg_hits_box(a, b, p2(lx, ly), p2(hx, hy)))
    };

    // 3. Build orthogonal path avoiding all obstacles
    let mut path: Option<Vec<(P2, P2)>> = None;

    // Try direct segment if already axis-aligned
    if (src.x - dst.x).abs() < 1.0 || (src.y - dst.y).abs() < 1.0 {
        if !blocked(src, dst) {
            path = Some(vec![(src, dst)]);
        }
    }

    // Try L-shapes
    if path.is_none() {
        for mid in [p2(dst.x, src.y), p2(src.x, dst.y)] {
            if !blocked(src, mid) && !blocked(mid, dst) {
                let mut segs = Vec::new();
                if src.dist(mid) > 1.0 {
                    segs.push((src, mid));
                }
                if mid.dist(dst) > 1.0 {
                    segs.push((mid, dst));
                }
                if !segs.is_empty() {
                    path = Some(segs);
                    break;
                }
            }
        }
    }

    // Try Z-detours with expanding offsets along Y and X
    if path.is_none() {
        let mut offsets: Vec<f32> = Vec::new();
        for step in [600.0, 1200.0, 2000.0, 3000.0, 4500.0, 6000.0] {
            offsets.push(step);
            offsets.push(-step);
        }
        for &(_, ly, _, hy) in &boxes {
            offsets.push(hy + 150.0 - src.y);
            offsets.push(ly - 150.0 - src.y);
        }
        for off in offsets {
            let y_det = src.y + off;
            let p1 = p2(src.x, y_det);
            let p2_pt = p2(dst.x, y_det);
            if !blocked(src, p1) && !blocked(p1, p2_pt) && !blocked(p2_pt, dst) {
                let mut segs = Vec::new();
                if src.dist(p1) > 1.0 {
                    segs.push((src, p1));
                }
                if p1.dist(p2_pt) > 1.0 {
                    segs.push((p1, p2_pt));
                }
                if p2_pt.dist(dst) > 1.0 {
                    segs.push((p2_pt, dst));
                }
                if !segs.is_empty() {
                    path = Some(segs);
                    break;
                }
            }
        }
    }

    if path.is_none() {
        let mut offsets: Vec<f32> = Vec::new();
        for step in [600.0, 1200.0, 2000.0, 3000.0, 4500.0, 6000.0] {
            offsets.push(step);
            offsets.push(-step);
        }
        for &(lx, _, hx, _) in &boxes {
            offsets.push(hx + 150.0 - src.x);
            offsets.push(lx - 150.0 - src.x);
        }
        for off in offsets {
            let x_det = src.x + off;
            let p1 = p2(x_det, src.y);
            let p2_pt = p2(x_det, dst.y);
            if !blocked(src, p1) && !blocked(p1, p2_pt) && !blocked(p2_pt, dst) {
                let mut segs = Vec::new();
                if src.dist(p1) > 1.0 {
                    segs.push((src, p1));
                }
                if p1.dist(p2_pt) > 1.0 {
                    segs.push((p1, p2_pt));
                }
                if p2_pt.dist(dst) > 1.0 {
                    segs.push((p2_pt, dst));
                }
                if !segs.is_empty() {
                    path = Some(segs);
                    break;
                }
            }
        }
    }

    // nothing clear: the plain L-shape, with its blocked pieces counted
    let segs = match path {
        Some(segs) => segs,
        None => {
            let mid = p2(dst.x, src.y);
            [(src, mid), (mid, dst)].into_iter().filter(|(a, b)| a.dist(*b) > 1.0).collect()
        }
    };
    let mut blocked_count = 0usize;

    // 4. Emit elements into project: a tie-in that taps a run takes its height and system
    //    (a tray its width and cable tag), so it joins it; the height to the connection
    //    point is reported
    let (z, dsys, psys, tray_w, tag) = match &tap {
        Some((Kind::Duct { z, sys, .. }, _)) => (*z, *sys, PipeSys::ColdWater, 0.0, String::new()),
        Some((Kind::Pipe { z, sys, .. }, _)) => (*z, DuctSys::Supply, *sys, 0.0, String::new()),
        Some((Kind::Tray { z, w, .. }, n)) => (
            *z,
            DuctSys::Supply,
            PipeSys::ColdWater,
            *w,
            crate::mepeng::note_val(n, "A").map(|a| format!(" A={a:.0}MM2")).unwrap_or_default(),
        ),
        _ => (target.elev_mm, DuctSys::Supply, PipeSys::ColdWater, 0.0, String::new()),
    };
    let dz = (z - target.elev_mm).abs();
    let note = format!("TIE_IN:{} OUT={:.1},{:.1}{tag}", target.name, dst.x, dst.y);
    let mut created = 0usize;
    let mut blocked_ids: Vec<u64> = Vec::new();
    for (a, b) in segs {
        if a.dist(b) <= 1.0 {
            continue;
        }
        let id = proj.new_id();
        if blocked(a, b) {
            blocked_count += 1;
            blocked_ids.push(id);
        }
        let kind = match target.kind {
            TieInKind::Duct => Kind::Duct {
                a,
                b,
                w: target.size_mm.max(150.0),
                h: (target.size_mm * 0.6).max(150.0),
                z,
                sys: dsys,
            },
            TieInKind::Pipe => Kind::Pipe {
                a,
                b,
                dia: target.size_mm.max(25.0),
                z,
                sys: psys,
            },
            TieInKind::Tray => Kind::Tray {
                a,
                b,
                w: target.size_mm.max(150.0).max(tray_w),
                h: 100.0,
                z,
                sys: crate::model::TraySys::Power,
            },
        };
        proj.elements.push(Element {
            id,
            level: target.level,
            kind,
            mark: target.name.clone(),
            note: note.clone(),
        });
        created += 1;
    }
    Ok(TieInReport { created, blocked: blocked_count, dz, z, tapped, blocked_ids, skipped_comm })
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Stage 2B fix 0 (1.4 revised): over an AHU the other systems keep only its own
    /// vertical links clear (+50 mm); over a panel water stays off the outline and the
    /// duct keeps clear only the tray drop: predicted (tray width for its loads, here one
    /// light: 150 mm, a 250 mm square) until a tray drops there, then the real drop.
    #[test]
    fn keep_out_over_ahus_and_panels() {
        use crate::mepnet::System;
        let mut proj = Project::blank();
        proj.add(0, Kind::Equip { p: p2(0.0, 0.0), w: 2000.0, d: 1000.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() });
        proj.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(5000.0, 0.0), w: 600.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
        proj.add(0, Kind::Panel { p: p2(10_000.0, 0.0), w: 800.0, d: 250.0, h: 1800.0, rot: 0.0, name: "LP-1".into() });
        proj.add(0, Kind::Light { p: p2(12_000.0, 3000.0), w: 1200.0, d: 300.0, z: 2700.0, rot: 0.0 });
        let covers = |b: &[ObstacleBox3], q: [f32; 3]| b.iter().any(|o| (0..3).all(|k| q[k] > o.min[k] && q[k] < o.max[k]));
        let fire = keep_out_boxes(&proj, 0, &[], Some(System::Fire));
        // the supply drop (x 150, y 300 half sizes, z 1600 to 2650) with 50 mm round it
        assert!(covers(&fire, [190.0, 340.0, 2000.0]) && !covers(&fire, [210.0, 0.0, 2000.0]) && !covers(&fire, [0.0, 360.0, 2000.0]));
        assert!(!covers(&fire, [900.0, 400.0, 2000.0]), "the rest of the AHU is free");
        assert!(covers(&fire, [10_390.0, 120.0, 2500.0]), "water keeps off the panel outline");
        let duct = keep_out_boxes(&proj, 0, &[], Some(System::Duct));
        assert!(!covers(&duct, [0.0, 0.0, 2000.0]), "its own drop");
        assert!(covers(&duct, [10_120.0, 120.0, 2500.0]) && !covers(&duct, [10_130.0, 0.0, 2500.0]) && !covers(&duct, [10_390.0, 120.0, 2500.0]));
        assert!(!covers(&duct, [10_000.0, 0.0, 1700.0]), "below the panel top");
        let tray = keep_out_boxes(&proj, 0, &[], Some(System::Tray));
        assert!(covers(&tray, [0.0, 0.0, 2000.0]) && !covers(&tray, [10_000.0, 0.0, 2500.0]));
        // a tray leaving the panel along x: its drop (x 50, y 75) + 50 replaces the guess
        proj.add(0, Kind::Tray { a: p2(10_000.0, 0.0), b: p2(12_000.0, 0.0), w: 150.0, h: 100.0, z: 3000.0, sys: crate::model::TraySys::Power });
        let duct = keep_out_boxes(&proj, 0, &[], Some(System::Duct));
        assert!(covers(&duct, [10_090.0, 120.0, 2500.0]) && !covers(&duct, [10_110.0, 0.0, 2500.0]));
    }

    /// Stage 2 fix (router-13): heads off the grid by under 1 mm give the same tree as on
    /// it: no piece of 5 mm or less, the same number of pieces and the same largest DN.
    #[test]
    fn sub_millimetre_offsets_do_not_split_rows() {
        let build = |jit: &dyn Fn(usize, usize) -> (f32, f32)| {
            let mut proj = Project::blank();
            let r = proj.add(0, Kind::Pipe { a: p2(500.0, 500.0), b: p2(500.0, 300.0), dia: 100.0, z: 3200.0, sys: PipeSys::Fire });
            if let Some(e) = proj.get_mut(r) {
                e.note = "RISER FP".into();
            }
            for i in 0..20 {
                for j in 0..20 {
                    let (dx, dy) = jit(i, j);
                    proj.add(0, Kind::Sprinkler { p: p2(1500.0 + 3000.0 * i as f32 + dx, 2000.0 + 3000.0 * j as f32 + dy), z: 2700.0 });
                }
            }
            let rep = route_level_fire(&mut proj, 0, 3200.0, &[]);
            let pipes: Vec<(f32, f32)> = rep.created.iter().filter_map(|id| proj.get(*id)).filter_map(|e| match e.kind {
                Kind::Pipe { a, b, dia, .. } => Some((a.dist(b), dia)),
                _ => None,
            }).collect();
            (rep, pipes)
        };
        let (r0, p0) = build(&|_, _| (0.0, 0.0));
        assert!(r0.unreached.is_empty(), "{}", r0.tail());
        for (name, jit) in [("0.4/0.6", &(|i: usize, j: usize| (if (i + j) % 2 == 0 { 0.4f32 } else { 0.6 }, if (i + j) % 2 == 0 { 0.6f32 } else { 0.4 })) as &dyn Fn(usize, usize) -> (f32, f32)), ("0/0.6", &|i: usize, _j: usize| (if i % 2 == 0 { 0.0f32 } else { 0.6 }, 0.0f32))] {
            let (r, p) = build(jit);
            assert!(r.unreached.is_empty() && r.blocked == 0, "{name}: {} {:?}", r.tail(), r.unreached);
            assert!(p.iter().all(|(l, _)| *l > 5.0), "{name}: short pieces {:?}", p.iter().filter(|(l, _)| *l <= 5.0).collect::<Vec<_>>());
            assert_eq!(p.len(), p0.len(), "{name}");
            let dmax = |v: &[(f32, f32)]| v.iter().map(|x| x.1).fold(0.0f32, f32::max);
            assert_eq!(dmax(&p), dmax(&p0), "{name}");
        }
    }

    /// Stage 2 fix (router-14): 800 diffusers at scattered positions route within 2 s
    /// (optimised test build), and the report says when the main candidates were limited.
    #[test]
    fn many_scattered_diffusers_route_quickly() {
        // 800 x 250 = 200,000 CMH: one AHU (at most 18,000) is refused (1.7), so the speed
        // is measured from a fan, which has no such limit here
        let mut proj = Project::blank();
        let ahu = proj.add(0, Kind::Equip { p: p2(1000.0, 1000.0), w: 2600.0, d: 1200.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() });
        let mut seed = 12345u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as f32) / ((1u64 << 31) as f32)
        };
        for _ in 0..800 {
            let p = p2(3000.0 + next() * 97_000.0, 3000.0 + next() * 57_000.0);
            proj.add(0, Kind::Terminal { p, size: 600.0, flow: 250.0, z: 2700.0, sys: DuctSys::Supply });
        }
        let mut refused = proj.clone();
        let rep = route_level_ducts(&mut refused, 0, &DuctRouteOpts { z: 2950.0, h0: 400.0, boxes: &[] });
        assert!(rep.created.is_empty() && rep.unreached.len() == 800 && rep.tail().contains("풍량 200000 CMH, AHU/FCU 최소 12대 필요, 지금 1대"), "{}", rep.tail());
        if let Some(Kind::Equip { et, .. }) = proj.get_mut(ahu).map(|e| &mut e.kind) {
            *et = EquipType::Fan;
        }
        let t0 = std::time::Instant::now();
        let rep = route_level_ducts(&mut proj, 0, &DuctRouteOpts { z: 2950.0, h0: 400.0, boxes: &[] });
        let dt = t0.elapsed();
        assert!(dt.as_secs_f32() < 2.0, "{dt:?}");
        assert!(rep.unreached.is_empty(), "{}", rep.tail());
        assert!(rep.limited && rep.tail().contains(LIMITED_NOTE), "{}", rep.tail());
    }

    /// Stage 2 fix (router-11): with no riser, AUTOROUTE PIPE uses the existing fire main
    /// (DN50, 22 m at y 8,000, z 3,500) as the main: branches square to it at its height,
    /// none along it; the main stays DN50 and the shortfall and height are reported.
    /// A second run adds nothing.
    #[test]
    fn fire_branches_off_an_existing_main() {
        let mut proj = Project::blank();
        let main = proj.add(0, Kind::Pipe { a: p2(1000.0, 8000.0), b: p2(23000.0, 8000.0), dia: 50.0, z: 3500.0, sys: PipeSys::Fire });
        let mut heads = 0usize;
        for i in 0..8 {
            for y in [2000.0, 5000.0, 11000.0, 14000.0] {
                proj.add(0, Kind::Sprinkler { p: p2(1500.0 + 3000.0 * i as f32, y), z: 2700.0 });
                heads += 1;
            }
        }
        let rep = route_level_fire(&mut proj, 0, 3200.0, &[]);
        assert!(rep.unreached.is_empty() && rep.blocked == 0, "{rep:?}");
        let why = rep.reason.clone().unwrap_or_default();
        assert!(why.contains(&format!("기존 소화배관 #{main} DN50: 헤드 {heads}개에는 DN")) && why.contains("필요 (바꾸지 않음)"), "{why}");
        assert!(why.contains("높이 3500 mm에 맞춰 만듦 (요청 3200 mm, 높이 차 300 mm)"), "{why}");
        let new: Vec<(P2, P2, f32)> = rep.created.iter().filter_map(|id| proj.get(*id)).filter_map(|e| match e.kind {
            Kind::Pipe { a, b, z, .. } => Some((a, b, z)),
            _ => None,
        }).collect();
        assert_eq!(new.len(), 8 * 4, "{new:?}");
        for (a, b, z) in &new {
            assert!((a.x - b.x).abs() < 0.5, "not square to the main: {a:?} {b:?}");
            assert!((z - 3500.0).abs() < 0.5);
        }
        assert!(matches!(proj.get(main).map(|e| &e.kind), Some(Kind::Pipe { dia, .. }) if *dia == 50.0));
        // every head is reached from the main through the network
        let served = crate::mepnet::served(&proj, 0, crate::mepnet::RunClass::Pipe(PipeSys::Fire));
        assert_eq!(served.len(), heads);
        let again = route_level_fire(&mut proj, 0, 3200.0, &[]);
        assert!(again.created.is_empty() && again.skipped == heads, "{again:?}");
    }

    fn duct_width(q: f64) -> f32 {
        crate::airflow::suggest(q, 400.0, &crate::airflow::Limits::default()).0
    }

    fn open_opts<'a>(width: &'a dyn Fn(f64) -> f32) -> TreeOpts<'a> {
        TreeOpts { width, max_per_side: None, walls: &[], boxes: &[], lanes_y: &[], z: (2900.0, 3300.0), existing: &[] }
    }

    /// 3 (tests-10): when no layout keeps to the per-side limit the tree is made without
    /// it and the result says so. An 11 x 11 grid at 3 m with a limit of 0: ten mains at
    /// most leave one group of two columns, a main between them has one head each side,
    /// so every layout breaks it. The fewest a single main gives is the middle column:
    /// 5 heads each side.
    #[test]
    fn heads_over_the_per_side_limit_are_routed_and_reported() {
        let targets: Vec<RouteTarget> = (0..121)
            .map(|i| RouteTarget { id: i as u64 + 1, p: p2((i % 11) as f32 * 3000.0, (i / 11) as f32 * 3000.0), demand: 1.0 })
            .collect();
        let w = |_: f64| 50.0f32;
        let capped = TreeOpts { max_per_side: Some(0), ..open_opts(&w) };
        let tree = plan_tree(p2(0.0, -3000.0), &targets, &capped);
        assert!(tree.unreached.is_empty(), "{:?}", tree.unreached);
        assert_eq!(tree.over_cap, Some((5, 0)));
        let mut rep = RouteReport::default();
        rep.absorb(&tree, vec![]);
        assert!(rep.warns() && rep.tail().contains("한쪽 헤드 5개, 한도 0개"), "{}", rep.tail());
        // within the limit nothing is said
        let tree = plan_tree(p2(0.0, -3000.0), &targets[..3], &TreeOpts { max_per_side: Some(8), ..open_opts(&w) });
        assert_eq!(tree.over_cap, None);
    }

    /// A7: three 550 CMH outlets on a row are one tree of 4 pieces and 13,000 mm
    /// (the old one-run-per-outlet layout was 5 + 9 + 13 = 27 m), sized from the demand
    /// downstream of each piece.
    #[test]
    fn tree_shares_the_main_and_sizes_by_demand() {
        let targets: Vec<RouteTarget> = [2000.0f32, 6000.0, 10000.0]
            .iter()
            .enumerate()
            .map(|(i, &x)| RouteTarget { id: i as u64 + 1, p: p2(x, 3000.0), demand: 550.0 })
            .collect();
        let w = |q: f64| duct_width(q);
        let tree = plan_tree(p2(0.0, 0.0), &targets, &open_opts(&w));
        assert!(tree.unreached.is_empty() && tree.blocked.is_empty(), "{tree:?}");
        assert_eq!(tree.segs.len(), 4, "{:?}", tree.segs);
        let total: f32 = tree.segs.iter().map(|s| s.a.dist(s.b)).sum();
        assert!((total - 13_000.0).abs() < 1.0, "{total}");
        let mut demand: Vec<f64> = tree.segs.iter().map(|s| s.demand).collect();
        demand.sort_by(|a, b| b.total_cmp(a));
        assert_eq!(demand, vec![1650.0, 1650.0, 1100.0, 550.0]);
        let lim = crate::airflow::Limits::default();
        for (q, size, v) in [(1650.0, (400.0, 250.0), 4.58), (1100.0, (350.0, 200.0), 4.37), (550.0, (200.0, 200.0), 3.82)] {
            assert_eq!(crate::airflow::suggest(q, 400.0, &lim), size, "{q} CMH");
            let got = crate::airflow::velocity(q, size.0 as f64, size.1 as f64);
            assert!((got - v).abs() < 0.005, "{q} CMH: {got:.3} m/s");
        }
        for s in &tree.segs {
            assert_eq!(s.width, duct_width(s.demand));
        }
        // children add up to their parent at every inner point
        for s in &tree.segs {
            let kids: f64 = tree.segs.iter().filter(|c| c.a.dist(s.b) < 1.0).map(|c| c.demand).sum();
            if kids > 0.0 {
                let own: f64 = targets.iter().filter(|t| t.p.dist(s.b) < 1.0).map(|t| t.demand).sum();
                assert!((kids + own - s.demand).abs() < 1e-6, "{s:?}");
            }
        }
    }

    /// A7: the exact segment test sees boxes that sampling 16 or 32 points missed.
    #[test]
    fn segment_box_test_does_not_sample() {
        let (a, b) = (p2(0.0, 0.0), p2(24_000.0, 0.0));
        assert!(seg_hits_box(a, b, p2(9_500.0, -300.0), p2(10_000.0, 300.0)));
        assert!(seg_hits_box(a, b, p2(9_100.0, -300.0), p2(9_600.0, 300.0)));
        assert!(!seg_hits_box(a, b, p2(9_100.0, 400.0), p2(9_600.0, 900.0)));
        // touching an edge is not a hit
        assert!(!seg_hits_box(a, b, p2(9_100.0, 0.0), p2(9_600.0, 500.0)));
        // a point inside
        assert!(seg_hits_box(p2(9_300.0, 0.0), p2(9_300.0, 0.0), p2(9_100.0, -300.0), p2(9_600.0, 300.0)));
    }

    /// A7: parallel pieces 110 mm apart with widths 1500 and 250 need (1500+250)/2+50 = 925.
    #[test]
    fn close_parallel_pieces_are_rejected() {
        let segs = [
            RouteSeg { a: p2(0.0, 2200.0), b: p2(6000.0, 2200.0), demand: 1.0, width: 1500.0 },
            RouteSeg { a: p2(0.0, 2310.0), b: p2(6000.0, 2310.0), demand: 1.0, width: 250.0 },
        ];
        assert!(!parallel_violations(&segs).is_empty());
        let apart = [segs[0], RouteSeg { a: p2(0.0, 3125.0), b: p2(6000.0, 3125.0), ..segs[1] }];
        assert!(parallel_violations(&apart).is_empty());
    }

    #[test]
    fn sheet_metal_gauge_area_and_weight_follow_standard() {
        assert_eq!(gauge_for_side(400.0), 0.5);
        assert_eq!(gauge_for_side(600.0), 0.6);
        assert_eq!(gauge_for_side(1200.0), 0.8);
        assert_eq!(gauge_for_side(1800.0), 1.0);
        assert_eq!(gauge_for_side(2400.0), 1.2);

        let s = duct_sheet_metal_spec(600.0, 400.0, 5000.0);
        assert_eq!(s.thickness_mm, 0.6);
        // perimeter = 2.0m, length = 5.0m, loss = 1.12 -> area = 11.2 m^2
        assert!((s.area_m2 - 11.2).abs() < 1e-3);
        let expected_kg = 11.2 * 0.6 * GI_STEEL_DENSITY;
        assert!((s.weight_kg - expected_kg).abs() < 1e-2);
        assert!(s.flanges >= 4);
        assert!(s.hangers >= 2);
    }

    #[test]
    fn orthogonal_router_detours_around_column() {
        let mut proj = Project::blank();
        let col_id = proj.new_id();
        proj.elements.push(Element {
            id: col_id,
            level: 0,
            kind: Kind::Column { p: p2(2500.0, 0.0), w: 500.0, d: 500.0, h: 4000.0 },
            mark: "C1".into(),
            note: String::new(),
        });
        let segs = route_orthogonal(&proj, 0, p2(0.0, 0.0), p2(5000.0, 0.0));
        assert!(segs.len() >= 2, "expected detour around column, got {segs:?}");
    }

    #[test]
    fn orthogonal_router_detours_around_external_obstacle_aabb() {
        let proj = Project::blank();
        let extra = [ObstacleBox { cx: 2500.0, cy: 0.0, hw: 400.0, hd: 400.0 }];
        let segs = route_orthogonal_with_obstacles(&proj, 0, p2(0.0, 0.0), p2(5000.0, 0.0), &extra);
        assert!(segs.len() >= 2, "expected detour around external AABB, got {segs:?}");
    }

    #[test]
    fn autoroute_connects_equipment_to_terminals() {
        let mut proj = Project::blank();
        let id1 = proj.new_id();
        proj.elements.push(Element {
            id: id1,
            level: 0,
            kind: Kind::Equip { p: p2(0.0, 0.0), w: 1200.0, d: 800.0, h: 1200.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() },
            mark: "AHU-1".into(),
            note: String::new(),
        });
        let id2 = proj.new_id();
        proj.elements.push(Element {
            id: id2,
            level: 0,
            kind: Kind::Terminal { p: p2(4000.0, 2000.0), size: 600.0, flow: 600.0, z: 2700.0, sys: DuctSys::Supply },
            mark: "D-1".into(),
            note: String::new(),
        });
        let n = autoroute_level_ducts(&mut proj, 0, 2950.0);
        assert!(n >= 1);
        let sm = sheet_metal_summary(&proj);
        assert_eq!(sm.duct_count, n);
        assert!(sm.total_weight_kg > 0.0);
    }

    /// Stage 2 fix (router-7, checks-9): a tie-in through an outside wall is a
    /// penetration, not a blocked piece; one running inside a wall is blocked.
    #[test]
    fn tie_in_crosses_walls_but_not_along_them() {
        let mut proj = Project::blank();
        proj.add(0, Kind::Pipe { a: p2(1000.0, 8000.0), b: p2(5000.0, 8000.0), dia: 50.0, z: 2800.0, sys: PipeSys::ColdWater });
        proj.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(0.0, 16000.0), t: 250.0, h: 3900.0, wt: crate::model::WallType::Ext300 });
        let out = TieInPoint { name: "EX-P".into(), kind: TieInKind::Pipe, level: 0, x_mm: -1500.0, y_mm: 8000.0, elev_mm: 2800.0, size_mm: 50.0 };
        let rep = route_tie_in(&mut proj, &out, &[], 50.0).expect("route");
        assert_eq!((rep.created, rep.blocked), (1, 0), "{rep:?}");
        // along the wall's centre line: blocked
        let mut proj = Project::blank();
        proj.add(0, Kind::Pipe { a: p2(0.0, 1000.0), b: p2(0.0, 2000.0), dia: 50.0, z: 2800.0, sys: PipeSys::ColdWater });
        proj.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(0.0, 16000.0), t: 250.0, h: 3900.0, wt: crate::model::WallType::Ext300 });
        let along = TieInPoint { name: "IN-W".into(), kind: TieInKind::Pipe, level: 0, x_mm: 0.0, y_mm: 9000.0, elev_mm: 2800.0, size_mm: 50.0 };
        let rep = route_tie_in(&mut proj, &along, &[], 50.0).expect("route");
        assert!(rep.blocked == 0 && rep.created >= 3, "should leave the wall: {rep:?}");
        for e in &proj.elements {
            if let Kind::Pipe { a, b, .. } = e.kind {
                if e.note.starts_with("TIE_IN") && (a.x - b.x).abs() < 0.5 {
                    assert!(a.x.abs() >= 125.0 + 25.0 + 50.0 - 0.5, "runs inside the wall: {a:?} {b:?}");
                }
            }
        }
    }

    /// Stage 2 fix (router-8): on level 2 (elev 4,000) a duct tie-in at 3,300 is at
    /// 7,300 absolute: a box at 7,000 .. 7,600 is avoided, one at 3,000 .. 3,600 (level 1
    /// height) is not in the way.
    #[test]
    fn upper_level_tie_in_uses_absolute_heights() {
        let make = || {
            let mut proj = Project::blank();
            proj.levels.push(crate::model::Level { name: "2F".into(), elev: 4000.0, height: 4000.0 });
            proj.add(1, Kind::Duct { a: p2(0.0, 0.0), b: p2(2000.0, 0.0), w: 400.0, h: 300.0, z: 3300.0, sys: DuctSys::Supply });
            proj
        };
        let tie = TieInPoint { name: "EX-D".into(), kind: TieInKind::Duct, level: 1, x_mm: 8000.0, y_mm: 0.0, elev_mm: 3300.0, size_mm: 300.0 };
        let high = [([4000.0, -500.0, 7000.0], [5000.0, 500.0, 7600.0])];
        let mut proj = make();
        let rep = route_tie_in(&mut proj, &tie, &high, 50.0).expect("route");
        assert!(rep.blocked == 0 && rep.created >= 3, "box at the tie-in height not avoided: {rep:?}");
        let low = [([4000.0, -500.0, 3000.0], [5000.0, 500.0, 3600.0])];
        let mut proj = make();
        let rep = route_tie_in(&mut proj, &tie, &low, 50.0).expect("route");
        assert_eq!((rep.created, rep.blocked), (1, 0), "level 1 box taken for level 2: {rep:?}");
    }

    #[test]
    fn route_tie_in_detours_around_external_obstacle_with_zero_intersections() {
        let mut proj = Project::blank();
        let eq_id = proj.new_id();
        proj.elements.push(Element {
            id: eq_id,
            level: 0,
            kind: Kind::Equip {
                p: p2(0.0, 0.0),
                w: 800.0,
                d: 600.0,
                h: 1000.0,
                rot: 0.0,
                et: EquipType::Pump,
                name: "P-1".into(),
            },
            mark: "P-1".into(),
            note: String::new(),
        });

        let target = TieInPoint {
            name: "EX-TIE-1".into(),
            kind: TieInKind::Pipe,
            level: 0,
            x_mm: 5000.0,
            y_mm: 0.0,
            elev_mm: 2800.0,
            size_mm: 100.0,
        };
        let obstacles = [([2000.0, -500.0, 2400.0], [3000.0, 500.0, 3200.0])];
        let rep = route_tie_in(&mut proj, &target, &obstacles, 100.0)
            .expect("should route detour around obstacle");
        assert!(rep.created >= 3, "expected Z-detour with >= 3 segments, got {rep:?}");
        assert_eq!(rep.blocked, 0);
        assert!(!rep.message("EX-TIE-1").contains("장애물 통과"));

        for e in &proj.elements {
            if let Kind::Pipe { a, b, .. } = &e.kind {
                for (mn, mx) in &obstacles {
                    assert!(
                        !seg_hits_box(*a, *b, p2(mn[0], mn[1]), p2(mx[0], mx[1])),
                        "generated tie-in segment ({a:?} -> {b:?}) intersects obstacle"
                    );
                }
            }
        }
    }

    /// Section 3 (commands-1): fixtures down to 50 mm do not panic any router (the
    /// AUTOROUTE TRAY entry point into a 200 x 200 AHU used `f32::clamp` with lo > hi).
    #[test]
    fn tiny_fixtures_do_not_panic_the_routers() {
        for s in [50.0f32, 100.0, 200.0, 299.0, 300.0] {
            let mut p = Project::blank();
            p.add(0, Kind::Equip { p: p2(1000.0, 1000.0), w: s, d: s, h: s, rot: 0.3, et: EquipType::Ahu, name: "AHU".into() });
            p.add(0, Kind::Panel { p: p2(500.0, 4000.0), w: s, d: s, h: s.max(200.0), rot: 0.0, name: "EP".into() });
            p.add(0, Kind::Light { p: p2(6000.0, 3000.0), w: s, d: s, z: 2700.0, rot: 0.0 });
            p.add(0, Kind::Terminal { p: p2(6000.0, 5000.0), size: s, flow: 300.0, z: 2700.0, sys: DuctSys::Supply });
            p.add(0, Kind::Sprinkler { p: p2(4000.0, 3000.0), z: 2700.0 });
            let spec = |sys| crate::mepeng::RiserSpec { kind: crate::mepeng::RiserKind::Pipe(sys), x: 300.0, y: 300.0, z_by_level: vec![3000.0], size_by_level: vec![(s.min(100.0), 0.0)], dir: p2(-1.0, 0.0), levels: vec![0], tag: vec![String::new()] };
            for sys in [PipeSys::Fire, PipeSys::HwSupply, PipeSys::HwReturn, PipeSys::Sanitary] {
                crate::mepeng::create_riser_stubs(&mut p, &spec(sys));
            }
            if let Some(e) = p.elements.iter_mut().find(|e| matches!(e.kind, Kind::Equip { .. })) {
                e.note = "CHW=50LPM".into();
            }
            route_level_ducts(&mut p, 0, &DuctRouteOpts { z: 3000.0, h0: 400.0, boxes: &[] });
            route_level_fire(&mut p, 0, 2900.0, &[]);
            route_level_hydronic(&mut p, 0, 2800.0, 150.0, &[]);
            route_level_trays(&mut p, 0, 3600.0, &[]);
            let links = crate::mepnet::vertical_links(&p);
            let _ = crate::mepnet::blocked_links(&p, &links, 1.0, &[]);
            let _ = crate::bimcheck::evaluate_bim_gates(&p, &crate::bimcheck::BimCheckConfig::default());
        }
    }

    #[test]
    fn autoroute_reserves_the_same_terminals_in_one_or_two_calls() {
        let route = |p:&mut Project| route_level_ducts(p,0,&DuctRouteOpts {z:3100.,h0:400.,boxes:&[]});
        let unit = |p:&mut Project, x, et| p.add(0,Kind::Equip {
            p:p2(x,0.),w:2600.,d:1200.,h:1600.,rot:0.,et,name:"plant".into()
        });
        let terminal = |p:&mut Project, x,y,flow| p.add(0,Kind::Terminal {
            p:p2(x,y),size:600.,flow,z:2100.,sys:DuctSys::Supply
        });
        for et in [EquipType::Ahu,EquipType::Fcu] {
            for zone in ["","ZONE=1"] {
                let mut p=Project::blank();
                let first=unit(&mut p,0.,et);
                for i in 1..=4 { terminal(&mut p,3000.*i as f32,5000.,4500.); }
                for e in &mut p.elements { e.note=zone.into(); }
                let add=|p:&mut Project|{
                    let last=terminal(p,-10000.,-4000.,2000.);
                    p.get_mut(last).unwrap().note=zone.into();
                    last
                };
                let mut together=p.clone();
                add(&mut together);
                let batch=route(&mut together);
                assert!(batch.created.is_empty() && batch.unreached.len()==5);
                assert!(batch.tail().contains("20000 CMH, AHU/FCU 최소 2대 필요, 지금 1대"));
                let initial=route(&mut p);
                assert_eq!(initial.created.len(),5);
                // Several pieces reach the same terminal. Their Q tags and
                // element order must not change the assigned terminal sum.
                for id in initial.created { p.get_mut(id).unwrap().note="Q=1CMH".into(); }
                p.elements.reverse();
                let last=add(&mut p);
                let (used,unknown)=crate::mepnet::duct_assignments(&p,0,DuctSys::Supply);
                assert_eq!((used.get(&first).copied(),unknown.terminals),(Some(18000.),0));
                let before=serde_json::to_vec(&p).unwrap();
                let split=route(&mut p);
                assert!(split.created.is_empty() && split.unreached==[last] && split.skipped==4);
                assert!(split.tail().contains("20000 CMH, AHU/FCU 최소 2대 필요, 지금 1대"));
                assert_eq!(before,serde_json::to_vec(&p).unwrap());
                for (more,expected) in [(0.,2),(1.,0)] {
                    let mut fitting=p.clone();
                    if let Kind::Terminal {flow,..}=&mut fitting.get_mut(2).unwrap().kind { *flow=2500.+more; }
                    assert_eq!(route(&mut fitting).created.len(),expected);
                }
                let mut other=p.clone();
                if let Kind::Terminal {sys,..}=&mut other.get_mut(last).unwrap().kind { *sys=DuctSys::Return; }
                assert_eq!(route(&mut other).created.len(),2);
                let mut shared=p.clone();
                unit(&mut shared,0.,et);
                let (multi,uncertain)=crate::mepnet::duct_assignments(&shared,0,DuctSys::Supply);
                assert!(multi.is_empty());
                assert_eq!(uncertain.terminals,4);
                assert_eq!(uncertain.capped.values().sum::<f64>(),18000.);
                let shared_result=route(&mut shared);
                assert!(shared_result.tail().contains("총수요 20000 CMH"));
                assert!(shared_result.tail().contains("기기별 분담 미정"));
                let second=unit(&mut p,40000.,et);
                p.get_mut(second).unwrap().note="ZONE=2".into();
                let more=route(&mut p);
                if zone.is_empty() {
                    assert!(!more.created.is_empty() && more.unreached.is_empty());
                    assert!(more.created.iter().any(|&id| matches!(p.get(id).unwrap().kind,Kind::Duct {a,..} if a==p2(40000.,0.))));
                } else {
                    assert!(more.created.is_empty() && more.unreached==[last]);
                }
            }
        }
        let mut p=Project::blank();
        unit(&mut p,0.,EquipType::Fan);
        terminal(&mut p,5000.,5000.,20000.);
        assert!(!route(&mut p).created.is_empty());
    }

    #[test]
    fn shared_duct_demand_is_counted_once_without_a_unit_split() {
        use crate::mepnet::duct_assignments;
        let unit = |p:&mut Project, x, et| p.add(0,Kind::Equip {
            p:p2(x,0.),w:2600.,d:1200.,h:1600.,rot:0.,et,name:"supply".into()
        });
        let terminal = |p:&mut Project, x,y,flow| p.add(0,Kind::Terminal {
            p:p2(x,y),size:600.,flow,z:2100.,sys:DuctSys::Supply
        });
        let route = |p:&mut Project| route_level_ducts(p,0,&DuctRouteOpts {z:3100.,h0:400.,boxes:&[]});
        for other in [EquipType::Ahu,EquipType::Fcu,EquipType::Fan] {
            let mut base = Project::blank();
            unit(&mut base,0.,EquipType::Ahu);
            unit(&mut base,30000.,other);
            for x in [0.,15000.] {
                base.add(0,Kind::Duct {a:p2(x,0.), b:p2(x+15000.,0.), w:1600., h:750., z:3100., sys:DuctSys::Supply});
            }
            // The terminal at the common endpoint touches both ducts.
            for i in 1..=8 { terminal(&mut base,3000.*i as f32,0.,4500.); }
            for _ in 0..2 {
                base.elements.reverse();
                let (fixed,shared)=duct_assignments(&base,0,DuctSys::Supply);
                assert!(fixed.is_empty());
                assert_eq!(shared.terminals,8);
                let mut p=base.clone();
                let last=terminal(&mut p,-10000.,-4000.,2000.);
                let before=serde_json::to_vec(&p).unwrap();
                let rep=route(&mut p);
                let text=rep.tail();
                assert!(text.contains("총수요 38000 CMH") && text.contains("36000 CMH의 기기별 분담 미정"),"{text}");
                if other==EquipType::Fan {
                    assert!(shared.capped.is_empty() && shared.mixed_cmh==36000.);
                    assert!(!text.contains("3대 필요") && text.contains("수요 하한 2000 CMH"));
                    continue;
                }
                assert_eq!(shared.capped.values().sum::<f64>(),36000.);
                assert_eq!(shared.mixed_cmh,0.);
                assert_eq!(rep.skipped,8);
                assert!(rep.created.is_empty() && rep.unreached==[last]);
                assert!(text.contains("3대 필요") && text.contains("최소 2000 CMH 부족"),"{text}");
                assert_eq!(before,serde_json::to_vec(&p).unwrap());
                // A distant independent AHU is available, but the pair is full.
                unit(&mut p,-40000.,EquipType::Ahu);
                let extra=route(&mut p);
                assert!(extra.created.iter().any(|&id|matches!(p.get(id).unwrap().kind,
                    Kind::Duct {a,..} if a==p2(-40000.,0.))),"{}",extra.tail());
                for (q,over) in [(2500.,false),(2501.,true)] {
                    let mut boundary=base.clone();
                    let e=boundary.elements.iter_mut().find(|e|matches!(e.kind,Kind::Terminal {..})).unwrap();
                    if let Kind::Terminal {flow,..}=&mut e.kind { *flow=q; }
                    terminal(&mut boundary,-10000.,-4000.,2000.);
                    let report=route(&mut boundary);
                    assert_eq!(report.created.is_empty(),over,"{}",report.tail());
                    assert_eq!(report.tail().contains("3대 필요"),over);
                    assert!(report.tail().contains("기기별 분담 미정"));
                }
            }
        }
    }

    #[test]
    fn overlapping_outlets_bind_only_the_reachable_units() {
        use crate::mepnet::duct_assignments;
        use std::collections::BTreeSet;
        let route = |p: &mut Project| route_level_ducts(p, 0, &DuctRouteOpts { z: 3100., h0: 400., boxes: &[] });
        let duct = |p: &mut Project, a, b| p.add(0, Kind::Duct {
            a: p2(a, 0.), b: p2(b, 0.), w: 1600., h: 750., z: 3100., sys: DuctSys::Supply,
        });
        let outlet = |p: &mut Project, x, y, flow| p.add(0, Kind::Terminal {
            p: p2(x, y), size: 600., flow, z: 2100., sys: DuctSys::Supply,
        });
        let add_b = |p: &mut Project, y, q| {
            let id = outlet(p, 0., y, q);
            p.get_mut(id).unwrap().note = "ZONE=1".into();
            id
        };
        let starts_at = |p: &Project, rep: &RouteReport, x| rep.created.iter().any(|&id|
            matches!(p.get(id).unwrap().kind, Kind::Duct { a, .. } if a == p2(x, 0.)));
        let fixture = |order: [usize; 4]| {
            let mut base = Project::blank();
            let mut ids = [0; 4];
            for i in order {
                ids[i] = base.add(0, Kind::Equip {
                    p: p2((i as f32 - 1.) * 30000., 0.), w: 2600., d: 1200., h: 1600.,
                    rot: 0., et: EquipType::Ahu, name: format!("unit-{i}"),
                });
            }
            base.get_mut(ids[1]).unwrap().note = "ZONE=1".into();
            duct(&mut base, -30000., -1100.);
            duct(&mut base, 1100., 30000.);
            for sign in [-1., 1.] {
                for i in 1..=6 {
                    outlet(&mut base, sign * 3000. * i as f32, 0., 4500.);
                }
            }
            (base, ids)
        };
        for order in [[0, 1, 2, 3], [3, 2, 1, 0]] {
            let (base, [a, b, c, d]) = fixture(order);
            for reverse in [false, true] {
                let mut p = base.clone();
                let last = add_b(&mut p, 6000., 2000.);
                if reverse { p.elements.reverse(); }
                let (used, shared) = duct_assignments(&p, 0, DuctSys::Supply);
                assert!(used.is_empty());
                assert_eq!(shared.terminals, 12);
                assert_eq!(shared.capped, BTreeMap::from([
                    (BTreeSet::from([a, b]), 27000.),
                    (BTreeSet::from([b, c]), 27000.),
                ]));
                let before = serde_json::to_vec(&p).unwrap();
                let rep = route(&mut p);
                assert!(rep.created.is_empty() && rep.unreached == [last] && rep.skipped == 12);
                let text = rep.tail();
                for msg in ["총수요 56000 CMH", "기기별 분담 미정", "4대 필요, 지금 3대",
                    "자동 배정 한도 54000 CMH", "최소 2000 CMH 부족"] {
                    assert!(text.contains(msg), "{text}");
                }
                assert_eq!(before, serde_json::to_vec(&p).unwrap());

                // D can take the free outlet. The ABC cut must exclude both.
                let mut mixed = p.clone();
                outlet(&mut mixed, 0., -6000., 1.);
                let text = route(&mut mixed).tail();
                assert!(text.contains("총수요 56001 CMH") && text.contains("구역 풍량 56000 CMH"));
                assert!(text.contains("4대 필요, 지금 3대") && text.contains("최소 2000 CMH 부족"));

                // Free assignment must skip A, B and C. Connecting D to
                // the right duct instead allows redistribution for a B start.
                let mut free = p.clone();
                free.get_mut(last).unwrap().note.clear();
                let rep = route(&mut free);
                assert!(rep.unreached.is_empty() && starts_at(&free, &rep, 60000.), "{}", rep.tail());
                duct(&mut p, 30000., 60000.);
                let (_, connected) = duct_assignments(&p, 0, DuctSys::Supply);
                assert_eq!(connected.capped.get(&BTreeSet::from([b, c, d])), Some(&27000.));
                let rep = route(&mut p);
                assert!(rep.unreached.is_empty() && starts_at(&p, &rep, 0.), "{}", rep.tail());
            }
        }

        let (mut overloaded, _) = fixture([0, 1, 2, 3]);
        let e = overloaded.elements.iter_mut().find(|e| matches!(e.kind, Kind::Terminal { .. })).unwrap();
        if let Kind::Terminal { flow, .. } = &mut e.kind { *flow += 1.; }
        outlet(&mut overloaded, 0., 6000., 2000.);
        let rep = route(&mut overloaded);
        assert!(rep.unreached.is_empty() && starts_at(&overloaded, &rep, 60000.));

        // The first 1000 fits. Check the second against the same boundary
        // as both together, including the 1 CMH overrun.
        for (first, deficit) in [(2500., 0), (2501., 1), (3500., 1000)] {
            let (mut p, _) = fixture([0, 1, 2, 3]);
            let e = p.elements.iter_mut().find(|e| matches!(e.kind, Kind::Terminal { .. })).unwrap();
            if let Kind::Terminal { flow, .. } = &mut e.kind { *flow = first; }
            add_b(&mut p, 6000., 1000.);
            let mut batch = p.clone();
            add_b(&mut batch, -6000., 1000.);
            let one = route(&mut p);
            assert!(one.unreached.is_empty() && starts_at(&p, &one, 0.));
            add_b(&mut p, -6000., 1000.);
            for (model, n) in [(&mut batch, 2), (&mut p, 1)] {
                let rep = route(model);
                assert_eq!(rep.skipped, 14 - n);
                if deficit == 0 {
                    assert!(rep.unreached.is_empty() && !rep.created.is_empty(), "{}", rep.tail());
                } else {
                    assert!(rep.created.is_empty() && rep.unreached.len() == n);
                    assert!(rep.tail().contains(&format!("최소 {deficit} CMH 부족")), "{}", rep.tail());
                }
            }
        }
    }

    fn duct_outcome(input: &str) -> crate::planscript::LineOutcome {
        let script = format!("{input}\nAUTOROUTE DUCT z=3100");
        let result = crate::planscript::preview_script(&Project::blank(), 0, &script);
        assert_eq!(result.err_count, 0, "{:?}", result.outcomes);
        let last = result.outcomes.into_iter().last().unwrap();
        assert!(last.ok && last.message.starts_with("AUTOROUTE DUCT created"), "{last:?}");
        last
    }

    #[test]
    fn duct_warning_preserves_positive_fractional_shortages() {
        let input = "EQUIP type=ahu pos=(0,0)\nTERMINAL pos=(3000,0,2100) flow=";
        let sys = DuctSys::Supply.name();
        for (q, gap) in [("18000.25", "0.25"), ("18000.001953125", "0.001953125")] {
            let line = duct_outcome(&format!("{input}{q}"));
            assert!(line.warn);
            assert_eq!(line.message, format!("AUTOROUTE DUCT created 0 ducts, 미도달 1, 막힘 0 ({sys} 한도 초과 구역 풍량 {q} CMH, AHU/FCU 최소 2대 필요, 지금 1대 (자동 배정 한도 18000 CMH, 최소 {gap} CMH 부족). 대수는 풍량 기준 하한입니다. 장비 정격과 실제 배치 가능 여부는 별도로 확인하세요.) [1층]"));
        }
        for q in ["17999.998046875", "18000"] {
            let line = duct_outcome(&format!("{input}{q}"));
            assert!(line.message.contains("미도달 0") && !line.message.contains("부족"), "{line:?}");
        }
        // Separate, exactly representable f32 inputs, summed in f64.
        for (extra, refused) in [("0.00000095367431640625", false), ("0.0000019073486328125", true)] {
            let line = duct_outcome(&format!("{input}18000\nTERMINAL pos=(6000,0,2100) flow={extra}"));
            assert_eq!(line.message.contains("CMH 부족"), refused, "{line:?}");
            if refused {
                assert!(line.warn && line.message.contains(&format!("최소 {extra} CMH 부족")), "{line:?}");
            }
        }
    }

    #[test]
    fn duct_warning_rounds_each_independent_supply_group_up() {
        let sys = DuctSys::Supply.name();
        for second in [1, 2] {
            let mut lines = vec![
                "EQUIP type=ahu pos=(0,0) note=\"ZONE=1\"".to_string(),
                format!("EQUIP type=ahu pos=(30000,0) note=\"ZONE={second}\""),
            ];
            for (x, zone, flow) in [(3000, 1, 9000), (6000, 1, 9001), (24000, second, 9000), (27000, second, 9001)] {
                lines.push(format!("TERMINAL pos=({x},0,2100) flow={flow} note=\"ZONE={zone}\""));
            }
            for _ in 0..2 {
                let line = duct_outcome(&lines.join("\n"));
                assert!(line.warn);
                if second == 2 {
                    assert_eq!(line.message, format!("AUTOROUTE DUCT created 0 ducts, 미도달 4, 막힘 0 ({sys} 한도 초과 구역 풍량 36002 CMH, AHU/FCU 합계 최소 4대 필요, 지금 2대 (자동 배정 한도 36000 CMH, 최소 2 CMH 부족). 독립 공급 구역별 ZONE=1 최소 2대, ZONE=2 최소 2대. 대수는 풍량 기준 하한입니다. 장비 정격과 실제 배치 가능 여부는 별도로 확인하세요.) [1층]"));
                } else {
                    assert!(line.message.contains("36002 CMH, AHU/FCU 최소 3대 필요, 지금 2대"), "{line:?}");
                    assert!(line.message.contains("최소 2 CMH 부족") && !line.message.contains("독립 공급 구역"));
                }
                lines.reverse();
            }
        }

        // Distinct tags, but all four existing outlets actually reach both
        // units. Each new outlet is restricted to its own zone.
        let shared = "EQUIP type=ahu pos=(0,0) note=\"ZONE=1\"\n\
            EQUIP type=ahu pos=(30000,0) note=\"ZONE=2\"\n\
            DUCT from=(0,0,3100) to=(30000,0,3100) w=1600 h=750\n\
            TERMINAL pos=(3000,0,2100) flow=9000\n\
            TERMINAL pos=(6000,0,2100) flow=9000\n\
            TERMINAL pos=(24000,0,2100) flow=9000\n\
            TERMINAL pos=(27000,0,2100) flow=9000";
        let mixed = duct_outcome(&format!("{shared}\nTERMINAL pos=(0,6000,2100) flow=1 note=\"ZONE=1\"\n\
            TERMINAL pos=(30000,6000,2100) flow=1 note=\"ZONE=2\"\nTERMINAL pos=(15000,6000,2100) flow=1"));
        assert!(mixed.warn && mixed.message.contains("기존 공용 말단 4개 36000 CMH"));
        assert!(mixed.message.contains("36003 CMH, AHU/FCU 최소 3대 필요"));
        assert!(!mixed.message.contains("고정 수요 기준"));
        for (q, total, gap) in [("1", "36002", "2"), ("0.125", "36000.25", "0.25")] {
            let line = duct_outcome(&format!("{shared}\nTERMINAL pos=(0,6000,2100) flow={q} note=\"ZONE=1\"\nTERMINAL pos=(30000,6000,2100) flow={q} note=\"ZONE=2\""));
            assert!(line.warn && line.message.contains("이미 연결 4개, 미도달 2"), "{line:?}");
            assert!(line.message.contains(&format!("총수요 {total} CMH")));
            assert!(line.message.contains("기기별 분담 미정"));
            assert!(line.message.contains("AHU/FCU 최소 3대 필요, 지금 2대"));
            assert!(line.message.contains(&format!("최소 {gap} CMH 부족")));
            assert!(!line.message.contains("독립 공급 구역"));
        }
    }

    #[test]
    fn unrestricted_outlets_cannot_reduce_a_fixed_zone_bound() {
        let fixed = "EQUIP type=ahu pos=(0,0) note=\"ZONE=1\"\n\
            EQUIP type=ahu pos=(30000,0) note=\"ZONE=2\"\n\
            TERMINAL pos=(3000,0,2100) flow=9000 note=\"ZONE=1\"\n\
            TERMINAL pos=(6000,0,2100) flow=9001 note=\"ZONE=1\"\n\
            TERMINAL pos=(24000,0,2100) flow=9000 note=\"ZONE=2\"\n\
            TERMINAL pos=(27000,0,2100) flow=9001 note=\"ZONE=2\"";
        let mixed = format!("{fixed}\nTERMINAL pos=(15000,6000,2100) flow=1");
        for input in [mixed.clone(), mixed.lines().rev().collect::<Vec<_>>().join("\n")] {
            let line = duct_outcome(&input);
            let sys = DuctSys::Supply.name();
            assert!(line.warn);
            assert_eq!(line.message, format!("AUTOROUTE DUCT created 0 ducts, 미도달 5, 막힘 0 ({sys} 한도 초과 구역 풍량 36003 CMH, AHU/FCU 합계 최소 4대 필요, 지금 2대 (자동 배정 한도 36000 CMH, 최소 3 CMH 부족). 고정 수요 기준 ZONE=1 최소 2대, ZONE=2 최소 2대. 구역 제한이 없는 1 CMH는 총풍량에만 포함했습니다. 대수는 풍량 기준 하한입니다. 장비 정격과 실제 배치 가능 여부는 별도로 확인하세요.) [1층]"));
        }
        let shared = duct_outcome(&mixed.replace("ZONE=2", "ZONE=1"));
        assert!(shared.warn && shared.message.contains("36003 CMH, AHU/FCU 최소 3대 필요"));
        assert!(!shared.message.contains("고정 수요 기준"));
        // Four units have exactly 35998 CMH left after both fixed zones.
        for (q, total, need) in [("8999", "72000", 4), ("8999.25", "72000.25", 5)] {
            let line = duct_outcome(&format!("{fixed}\nTERMINAL pos=(0,6000,2100) flow=9000\n\
                TERMINAL pos=(6000,6000,2100) flow=8999\nTERMINAL pos=(24000,6000,2100) flow=9000\n\
                TERMINAL pos=(30000,6000,2100) flow={q}"));
            assert!(line.warn && line.message.contains(&format!("풍량 {total} CMH")), "{line:?}");
            assert!(line.message.contains(&format!("최소 {need}대 필요, 지금 2대")), "{line:?}");
            assert!(line.message.contains("ZONE=1 최소 2대, ZONE=2 최소 2대"));
        }
    }

    #[test]
    fn shared_outlet_does_not_merge_restricted_starts() {
        use crate::planscript::preview_script;
        let input = "EQUIP type=ahu pos=(0,0) note=\"ZONE=1\"\n\
            EQUIP type=ahu pos=(30000,0) note=\"ZONE=2\"\n\
            DUCT from=(0,0,3100) to=(30000,0,3100) w=1600 h=750\n\
            TERMINAL pos=(15000,0,2100) flow=1\n\
            TERMINAL pos=(3000,6000,2100) flow=9000 note=\"ZONE=1\"\n\
            TERMINAL pos=(6000,6000,2100) flow=9001 note=\"ZONE=1\"\n\
            TERMINAL pos=(24000,6000,2100) flow=9000 note=\"ZONE=2\"\n\
            TERMINAL pos=(27000,6000,2100) flow=9001 note=\"ZONE=2\"\n\
            TERMINAL pos=(15000,6000,2100) flow=1";
        // The same 36004 CMH with both starts allowed, or with both
        // 9000 CMH outlets already on the real shared duct.
        let connected = input.replace(",6000,2100) flow=9000", ",0,2100) flow=9000");
        for (script, served, shared, need) in [
            (input.to_string(), 1, 1., 4),
            (input.replace("ZONE=2", "ZONE=1"), 1, 1., 3),
            (connected, 3, 18001., 3),
        ] {
            let reverse = script.lines().rev().collect::<Vec<_>>().join("\n");
            for model in [script, reverse] {
                let setup = preview_script(&Project::blank(), 0, &model);
                assert_eq!(setup.err_count, 0);
                let p = setup.proj;
                let (dedicated, common) = crate::mepnet::duct_assignments(&p, 0, DuctSys::Supply);
                assert!(dedicated.is_empty());
                assert_eq!(common.terminals, served);
                assert_eq!(common.capped.values().sum::<f64>(), shared);
                let before = serde_json::to_vec(&p).unwrap();
                let run = preview_script(&p, 0, "AUTOROUTE DUCT z=3100");
                assert_eq!(before, serde_json::to_vec(&run.proj).unwrap());
                let line = &run.outcomes[0];
                let msg = &line.message;
                assert!(line.ok && line.warn, "{line:?}");
                assert!(msg.contains(&format!("created 0 ducts, 이미 연결 {served}개, 미도달 {}, 막힘 0", 6 - served)), "{msg}");
                assert!(msg.contains("총수요 36004 CMH") && msg.contains("기기별 분담 미정"), "{msg}");
                assert!(msg.contains("구역 풍량 36004 CMH") && msg.contains("한도 36000 CMH, 최소 4 CMH 부족"), "{msg}");
                assert!(msg.contains(&format!("최소 {need}대 필요, 지금 2대")), "{msg}");
                assert_eq!(msg.contains("신규 말단의 시작점 기준 ZONE=1 최소 2대, ZONE=2 최소 2대"), need == 4);
            }
        }
    }

    #[test]
    fn unrestricted_outlets_use_spare_capacity_once() {
        let units = "EQUIP type=ahu pos=(0,0) note=\"ZONE=1\"\n\
            EQUIP type=ahu pos=(30000,0) note=\"ZONE=2\"";
        let only = duct_outcome(&format!("{units}\nTERMINAL pos=(0,6000,2100) flow=18000\n\
            TERMINAL pos=(30000,6000,2100) flow=18000\nTERMINAL pos=(15000,6000,2100) flow=0.25"));
        assert!(only.warn && only.message.contains("36000.25 CMH, AHU/FCU 최소 3대 필요"));
        assert!(only.message.contains("최소 0.25 CMH 부족") && !only.message.contains("ZONE="));
        let served = format!("{units}\nDUCT from=(0,0,3100) to=(6000,0,3100)\n\
            DUCT from=(30000,0,3100) to=(24000,0,3100)\n\
            TERMINAL pos=(3000,0,2100) flow=17999\nTERMINAL pos=(27000,0,2100) flow=17999");
        for q in ["0.75", "1", "1.125"] {
            let line = duct_outcome(&format!("{served}\nTERMINAL pos=(0,6000,2100) flow={q}\nTERMINAL pos=(30000,6000,2100) flow={q}"));
            if q == "1.125" {
                assert!(line.warn && line.message.contains("이미 연결 2개, 미도달 2"), "{line:?}");
                assert!(line.message.contains("36000.25 CMH, AHU/FCU 총풍량 기준 최소 3대 필요"));
                assert!(line.message.contains("최소 0.25 CMH 부족"));
            } else {
                assert!(line.message.contains("이미 연결 2개, 미도달 0"), "{line:?}");
                assert!(!line.message.contains("부족") && !line.message.contains("대 필요"));
            }
        }
    }

    #[test]
    fn duct_sequential_failure_is_not_a_capacity_shortage() {
        let run = |targets: [(u32, u32); 4]| {
            let mut script = "EQUIP type=ahu pos=(0,0) note=\"ZONE=1\"\n\
                EQUIP type=ahu pos=(30000,0) note=\"ZONE=1\"".to_string();
            for (x, q) in targets {
                script.push_str(&format!("\nTERMINAL pos=({x},0,2100) flow={q} note=\"ZONE=1\""));
            }
            duct_outcome(&script)
        };
        let mut targets = [(3000, 8000), (24000, 8000), (6000, 10000), (27000, 10000)];
        let failed = run(targets);
        assert!(failed.warn && failed.message.contains("created 0 ducts, 미도달 4"));
        assert!(failed.message.contains("배정하지 못함"));
        assert!(!failed.message.contains("대 필요") && !failed.message.contains("부족"));
        targets.swap(1, 2);
        let ok = run(targets);
        assert!(ok.message.contains("미도달 0") && !ok.message.contains("created 0 ducts"), "{ok:?}");
        assert!(!ok.message.contains("대 필요") && !ok.message.contains("부족"));
    }

    #[test]
    fn duct_capacity_matches_every_small_subset_cut() {
        // All binary demand patterns for four units, including proper
        // subsets for which there is no corresponding input pool.
        for code in 0..(1usize << 15) {
            let mut q = [0.; 16];
            let mut fixed = [0.; 4];
            let mut pools = Vec::new();
            for mask in 1usize..16 {
                q[mask] = ((code >> (mask - 1)) & 1) as f64;
                if mask.is_power_of_two() {
                    fixed[mask.trailing_zeros() as usize] = q[mask];
                } else if q[mask] > 0. {
                    pools.push(DuctPool {
                        members: (0..4).filter(|&i| mask & (1 << i) != 0).collect(),
                        cmh: q[mask],
                    });
                }
            }
            let mut expected = 0.0_f64;
            for subset in 1usize..16 {
                let committed: f64 = (1usize..16).filter(|&m| m & !subset == 0).map(|m| q[m]).sum();
                expected = expected.max(committed - subset.count_ones() as f64);
            }
            assert_eq!(duct_cut(&fixed, &pools, 1.).shortage(), expected, "{q:?}");
        }
    }

    /// 1.7: with enough AHUs the diffusers are split so none carries over 18,000 CMH.
    #[test]
    fn diffusers_are_split_between_ahus_by_the_limit() {
        let mut proj = Project::blank();
        let a = proj.add(0, Kind::Equip { p: p2(0.0, 0.0), w: 2600.0, d: 1200.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() });
        let b = proj.add(0, Kind::Equip { p: p2(40_000.0, 0.0), w: 2600.0, d: 1200.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-2".into() });
        // 30 x 1000 CMH, all nearer AHU-1: 18 go to it, 12 to AHU-2
        for i in 0..30 {
            proj.add(0, Kind::Terminal { p: p2(3000.0 + (i % 10) as f32 * 1500.0, 3000.0 + (i / 10) as f32 * 2000.0), size: 600.0, flow: 1000.0, z: 2700.0, sys: DuctSys::Supply });
        }
        let rep = route_level_ducts(&mut proj, 0, &DuctRouteOpts { z: 3100.0, h0: 400.0, boxes: &[] });
        assert!(rep.unreached.is_empty(), "{}", rep.tail());
        let from = |id: u64| -> f32 {
            let Some(Kind::Equip { p, .. }) = proj.get(id).map(|e| &e.kind) else { return 0.0 };
            proj.elements.iter().filter_map(|e| match &e.kind {
                Kind::Duct { a, .. } if a.dist(*p) < 1.0 => crate::mepeng::note_val(&e.note, "Q"),
                _ => None,
            }).sum()
        };
        assert_eq!((from(a), from(b)), (18_000.0, 12_000.0));
    }
}

/// Align the route only. Each endpoint remains within 50 mm per axis of
/// its original target. Bounded spans avoid chaining a row of small offsets.
fn plan_aligned(root:P2,targets:&[RouteTarget],opts:&TreeOpts)->RouteTree{
    plan_tree(root,&aligned_targets(root,targets),opts)
}
fn aligned_targets(root:P2,targets:&[RouteTarget])->Vec<RouteTarget>{
    let mut aligned=targets.to_vec();
    for x in [true,false]{
        let axis=|p:P2| if x{p.x}else{p.y};
        let mut coord:Vec<_>=targets.iter().enumerate().map(|(i,t)|(axis(t.p),i)).filter(|t|t.0.is_finite()).collect();
        coord.sort_by(|a,b|a.0.total_cmp(&b.0));
        let mut rest=coord.as_slice();
        while let Some(&(lo,_))=rest.first(){
            let n=rest.partition_point(|t|t.0-lo<=100.);
            let hi=rest[n-1].0;
            let mid=if axis(root)>=hi-50. && axis(root)<=lo+50.{axis(root)}else{(hi+lo)*0.5};
            for &(_,i) in &rest[..n]{
                if x {aligned[i].p.x=mid}else{aligned[i].p.y=mid}
            }
            rest=&rest[n..];
        }
    }
    aligned
}

pub const SHEET_BASIS:&str="판금은 이음 할증 12%, 플랜지 1.2 m, 행거 2.0 m 가정. 두께는 긴 변 기준표(원문 대조 전).";
