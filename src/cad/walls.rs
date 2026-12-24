//! Finding walls, doors and windows in a floor plan that is only lines.
//!
//! A CAD plan holds no "walls": a wall is two parallel lines, a door is a gap with an
//! arc, a window is a gap with glass lines. This module pairs the lines up again.
//! All lengths are millimetres in the drawing's own axes.

use super::{area, layer_role, CadDrawing, LayerRole, Shape};

type V = [f64; 2];

/// A wall by its centre line and thickness.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallLine {
    pub a: V,
    pub b: V,
    pub t: f64,
}

impl WallLine {
    pub fn len(&self) -> f64 {
        dist(self.a, self.b)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opening {
    Door,
    Window,
}

/// A door or window in one of the walls.
#[derive(Clone, Copy, Debug)]
pub struct Hole {
    pub wall: usize,
    pub kind: Opening,
    /// centre, measured from the wall's first end
    pub d: f64,
    pub w: f64,
    /// opens to the right of the wall's direction
    pub flip: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Found {
    pub walls: Vec<WallLine>,
    pub holes: Vec<Hole>,
    /// drawn as single lines: the thickness is not in the drawing
    pub single: bool,
}

const TMIN: f64 = 55.0;
const TMAX: f64 = 620.0;
const DEG: f64 = std::f64::consts::PI / 180.0;

fn dist(a: V, b: V) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

/// A drawn line within one direction: `c` across, `s0..s1` along.
#[derive(Clone, Copy)]
struct Ln {
    c: f64,
    s0: f64,
    s1: f64,
    /// part of a closed outline
    closed: bool,
}

struct Dir {
    u: V,
    n: V,
    lines: Vec<Ln>,
    /// lines of the other layers (glass, sills), for finding windows
    thin: Vec<(Ln, LayerRole)>,
}

/// Two parallel faces with nothing but wall between them.
#[derive(Clone, Copy)]
struct Strip {
    dir: usize,
    c: f64,
    t: f64,
    s0: f64,
    s1: f64,
    /// its two faces, among the lines of the direction
    face: [usize; 2],
}

struct Leaf {
    /// hinge, both ends of the swing and a point in its middle
    c: V,
    e: [V; 2],
    mid: V,
    r: f64,
}

/// A door swing: points on a circle of door size, turning 40 to 185 degrees.
fn swing(p: &[V], mm: f64) -> Option<Leaf> {
    let n = p.len();
    if n < 4 {
        return None;
    }
    let q = |i: usize| [p[i][0] * mm, p[i][1] * mm];
    let (a, m, b) = (q(0), q(n / 2), q(n - 1));
    // the circle through three of them
    let (x1, y1, x2, y2) = (m[0] - a[0], m[1] - a[1], b[0] - a[0], b[1] - a[1]);
    let k = 2.0 * (x1 * y2 - y1 * x2);
    if k.abs() < 1.0 {
        return None;
    }
    let (l1, l2) = (x1 * x1 + y1 * y1, x2 * x2 + y2 * y2);
    let c = [a[0] + (y2 * l1 - y1 * l2) / k, a[1] + (x1 * l2 - x2 * l1) / k];
    let r = dist(a, c);
    if !(400.0..=1700.0).contains(&r) || [n / 4, n * 3 / 4].iter().any(|i| (dist(q(*i), c) - r).abs() > r * 0.03) {
        return None;
    }
    let half = (((a[0] - c[0]) * (m[0] - c[0]) + (a[1] - c[1]) * (m[1] - c[1])) / (r * r)).clamp(-1.0, 1.0).acos() / DEG;
    let turn = half * (n - 1) as f64 / (n / 2) as f64;
    (40.0..=185.0).contains(&turn).then_some(Leaf { c, e: [a, b], mid: m, r })
}

/// A door swing for others to use.
#[derive(Clone, Copy, Debug)]
pub struct Swing {
    pub hinge: V,
    /// both ends of the swing: one is the closed leaf's end
    pub ends: [V; 2],
    pub mid: V,
    pub r: f64,
}

/// The door swing a line draws, if it draws one.
pub fn door_swing(p: &super::Prim, mm: f64) -> Option<Swing> {
    if p.closed || !matches!(p.shape, Shape::Arc | Shape::Curve) {
        return None;
    }
    swing(&p.pts, mm).map(|l| Swing { hinge: l.c, ends: l.e, mid: l.mid, r: l.r })
}

/// Straight segments of a drawn line (arc parts of polylines are left out).
pub fn straight(p: &super::Prim, mm: f64, mut f: impl FnMut(V, V)) {
    if !matches!(p.shape, Shape::Line | Shape::Poly) {
        return;
    }
    let n = p.pts.len();
    let segs = if p.closed { n } else { n.saturating_sub(1) };
    let corner = |i: usize| p.corners.as_ref().map_or(true, |c| c.contains(&(i as u32)));
    for i in 0..segs {
        let j = (i + 1) % n;
        if corner(i) && corner(j) {
            let (a, b) = (p.pts[i], p.pts[j]);
            f([a[0] * mm, a[1] * mm], [b[0] * mm, b[1] * mm]);
        }
    }
}

fn inside(p: V, poly: &[V]) -> bool {
    let mut odd = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            odd = !odd;
        }
        j = i;
    }
    odd
}

/// `s0..s1` without the ranges in `cut`.
fn subtract(s0: f64, s1: f64, mut cut: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    cut.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = vec![];
    let mut at = s0;
    for (a, b) in cut {
        if b <= at {
            continue;
        }
        if a > at {
            out.push((at, a.min(s1)));
        }
        at = at.max(b);
        if at >= s1 {
            break;
        }
    }
    if at < s1 {
        out.push((at, s1));
    }
    out
}

/// Find the walls drawn by the lines that `is_wall` picks (by index into `d.prims`),
/// with the doors and windows found among all other lines.
pub fn find(d: &CadDrawing, mm: f64, is_wall: &dyn Fn(usize) -> bool, usable: &dyn Fn(usize) -> bool) -> Found {
    find_between(d, mm, is_wall, usable, TMIN, TMAX, false)
}

/// Ducts, pipes and trays drawn with two lines, `wmin` to `wmax` mm wide. A line is the side of
/// one of them only: what lies between two ducts side by side is no duct.
pub fn find_runs(d: &CadDrawing, mm: f64, mine: &dyn Fn(usize) -> bool, wmin: f64, wmax: f64) -> Found {
    find_between(d, mm, mine, &|_| false, wmin, wmax, true)
}

fn find_between(d: &CadDrawing, mm: f64, is_wall: &dyn Fn(usize) -> bool, usable: &dyn Fn(usize) -> bool, tmin: f64, tmax: f64, once: bool) -> Found {
    // --- collect lines, outlines and door swings
    let mut segs: Vec<(f64, V, V, bool)> = vec![];
    let mut thin: Vec<(V, V, LayerRole)> = vec![];
    let mut loops: Vec<(V, V, Vec<V>)> = vec![];
    let mut leaves: Vec<Leaf> = vec![];
    let roles: Vec<LayerRole> = d.layers.iter().map(|l| layer_role(&l.name)).collect();
    let angle = |a: V, b: V| {
        let mut g = (b[1] - a[1]).atan2(b[0] - a[0]).rem_euclid(std::f64::consts::PI);
        if g > std::f64::consts::PI - 0.4 * DEG {
            g -= std::f64::consts::PI;
        }
        g
    };
    for (i, p) in d.prims.iter().enumerate() {
        if p.shape == Shape::Aux {
            continue;
        }
        if is_wall(i) {
            let closed = p.closed && p.pts.len() >= 3 && p.shape == Shape::Poly;
            if closed && area(&p.pts) * mm * mm > 2500.0 {
                let pts: Vec<V> = p.pts.iter().map(|q| [q[0] * mm, q[1] * mm]).collect();
                let (lo, hi) = super::bounds(&pts);
                loops.push((lo, hi, pts));
            }
            straight(p, mm, |a, b| {
                if dist(a, b) > 8.0 {
                    segs.push((angle(a, b), a, b, closed));
                }
            });
        } else if usable(i) {
            let role = roles.get(p.layer as usize).copied().unwrap_or_default();
            match (p.shape, &p.corners) {
                (Shape::Arc | Shape::Curve, _) if !p.closed => leaves.extend(swing(&p.pts, mm)),
                // arcs inside a polyline: the points between two real corners
                (Shape::Poly, Some(c)) => {
                    for q in c.windows(2).filter(|q| q[1] > q[0] + 2) {
                        leaves.extend(swing(&p.pts[q[0] as usize..=q[1] as usize], mm));
                    }
                }
                _ => {}
            }
            straight(p, mm, |a, b| {
                if dist(a, b) > 150.0 {
                    thin.push((a, b, role));
                }
            });
        }
    }
    if segs.is_empty() {
        return Found::default();
    }

    // --- group by direction
    segs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut dirs: Vec<Dir> = vec![];
    let mut k = 0;
    while k < segs.len() {
        let mut e = k;
        let (mut sum, mut len) = (0.0, 0.0);
        while e < segs.len() && segs[e].0 - segs[k].0 < 0.6 * DEG {
            let l = dist(segs[e].1, segs[e].2);
            sum += segs[e].0 * l;
            len += l;
            e += 1;
        }
        let g = sum / len;
        let u = [g.cos(), g.sin()];
        let n = [-u[1], u[0]];
        let lay = |a: V, b: V, closed: bool| {
            let (s, t) = (dot(a, u), dot(b, u));
            Ln { c: (dot(a, n) + dot(b, n)) * 0.5, s0: s.min(t), s1: s.max(t), closed }
        };
        let raw: Vec<Ln> = segs[k..e].iter().map(|q| lay(q.1, q.2, q.3)).collect();
        let thin = thin
            .iter()
            .filter(|(a, b, _)| {
                let l = dist(*a, *b);
                ((b[0] - a[0]) * n[0] + (b[1] - a[1]) * n[1]).abs() < 0.02 * l
            })
            .map(|(a, b, r)| (lay(*a, *b, false), *r))
            .collect();
        dirs.push(Dir { u, n, lines: join_lines(raw), thin });
        k = e;
    }

    // --- pair up faces
    let solid = |p: V| loops.iter().filter(|(lo, hi, q)| p[0] >= lo[0] && p[0] <= hi[0] && p[1] >= lo[1] && p[1] <= hi[1] && inside(p, q)).count() % 2 == 1;
    let at = |dir: &Dir, c: f64, s: f64| -> V { [dir.u[0] * s + dir.n[0] * c, dir.u[1] * s + dir.n[1] * c] };
    let mut cand: Vec<Strip> = vec![];
    for (di, dir) in dirs.iter().enumerate() {
        let l = &dir.lines;
        for i in 0..l.len() {
            for j in i + 1..l.len() {
                let t = l[j].c - l[i].c;
                if t > tmax {
                    break;
                }
                let (s0, s1) = (l[i].s0.max(l[j].s0), l[i].s1.min(l[j].s1));
                if t < tmin || s1 - s0 < 30.0 {
                    continue;
                }
                let c = l[i].c + t * 0.5;
                if l[i].closed && l[j].closed {
                    let hits = [0.27, 0.5, 0.77].iter().filter(|k| solid(at(dir, c, s0 + (s1 - s0) * **k))).count();
                    if hits < 2 {
                        continue;
                    }
                }
                cand.push(Strip { dir: di, c, t, s0, s1, face: [i, j] });
            }
        }
    }
    // a wall is a long row of pieces: prefer rows that are long for their thickness
    let same = |a: &Strip, b: &Strip| a.dir == b.dir && (a.c - b.c).abs() < 8.0 && (a.t - b.t).abs() < 8.0;
    let mut order: Vec<(f64, usize)> = vec![];
    {
        let mut ix: Vec<usize> = (0..cand.len()).collect();
        ix.sort_by(|a, b| (cand[*a].dir, cand[*a].c).partial_cmp(&(cand[*b].dir, cand[*b].c)).unwrap());
        for (n, &i) in ix.iter().enumerate() {
            let me = cand[i];
            let mut row = 0.0;
            for &j in ix[n..].iter().take_while(|j| cand[**j].dir == me.dir && cand[**j].c - me.c < 8.0) {
                if same(&me, &cand[j]) {
                    row += cand[j].s1 - cand[j].s0;
                }
            }
            for &j in ix[..n].iter().rev().take_while(|j| cand[**j].dir == me.dir && me.c - cand[**j].c < 8.0) {
                if same(&me, &cand[j]) {
                    row += cand[j].s1 - cand[j].s0;
                }
            }
            order.push((row / me.t.max(80.0), i));
        }
    }
    order.sort_by(|a, b| b.0.total_cmp(&a.0).then(cand[a.1].t.total_cmp(&cand[b.1].t)));
    let mut strips: Vec<Strip> = vec![];
    let mut weak: Vec<Strip> = vec![];
    for (ratio, i) in order {
        let me = cand[i];
        // too short to be a wall by itself: only counts beside a door or a window
        if ratio < 1.5 || ratio * me.t.max(80.0) < 200.0 {
            weak.push(me);
            continue;
        }
        // leave out what a better strip of the same direction already covers
        let covers = |o: &Strip| (o.c - me.c).abs() < (o.t + me.t) * 0.5 - 2.0 || once && o.face.iter().any(|f| me.face.contains(f));
        let cut: Vec<(f64, f64)> = strips.iter().filter(|o| o.dir == me.dir && covers(o)).map(|o| (o.s0, o.s1)).collect();
        for (s0, s1) in subtract(me.s0, me.s1, cut) {
            if s1 - s0 < 30.0 {
                continue;
            }
            let me = Strip { s0, s1, ..me };
            // the ends of a thick wall look like a short wall across it
            let mid = at(&dirs[me.dir], me.c, (s0 + s1) * 0.5);
            let across = strips.iter().any(|o| {
                let q = &dirs[o.dir];
                o.dir != me.dir && (dot(mid, q.n) - o.c).abs() < o.t * 0.5 - 2.0 && dot(mid, q.u) > o.s0 && dot(mid, q.u) < o.s1 && s1 - s0 < o.t * 1.3 + 40.0
            });
            if !across {
                strips.push(me);
            }
        }
    }

    // --- join the pieces of a wall, putting doors and windows into the gaps
    let mut rows: Vec<Row> = vec![];
    let mut left: Vec<Strip> = strips.clone();
    left.sort_by(|a, b| (a.dir, a.c, a.s0).partial_cmp(&(b.dir, b.c, b.s0)).unwrap());
    let mut used = vec![false; left.len()];
    for i in 0..left.len() {
        if used[i] {
            continue;
        }
        let mut row: Vec<Strip> = vec![];
        for j in i..left.len() {
            if left[j].dir != left[i].dir || left[j].c - left[i].c > 12.0 {
                break;
            }
            if !used[j] && (left[j].t - left[i].t).abs() < 12.0 {
                used[j] = true;
                row.push(left[j]);
            }
        }
        row.sort_by(|a, b| a.s0.total_cmp(&b.s0));
        let dir = &dirs[row[0].dir];
        let total: f64 = row.iter().map(|r| r.s1 - r.s0).sum();
        let c = row.iter().map(|r| r.c * (r.s1 - r.s0)).sum::<f64>() / total;
        let t = row.iter().map(|r| r.t * (r.s1 - r.s0)).sum::<f64>() / total;
        let (mut s0, mut s1) = (row[0].s0, row[0].s1);
        let mut holes: Vec<(Opening, f64, f64, bool)> = vec![];
        let mut done: Vec<(f64, f64, Vec<(Opening, f64, f64, bool)>)> = vec![];
        for r in &row[1..] {
            let gap = r.s0 - s1;
            if gap <= 6.0 {
                s1 = s1.max(r.s1);
                continue;
            }
            let (g0, g1) = (s1, r.s0);
            let mid = at(dir, c, (g0 + g1) * 0.5);
            // another wall runs through here
            let through = strips.iter().any(|o| {
                let q = &dirs[o.dir];
                o.dir != row[0].dir && gap <= o.t * 1.6 + 40.0 && (dot(mid, q.n) - o.c).abs() <= o.t * 0.5 + 6.0 && dot(mid, q.u) >= o.s0 - t * 1.5 - 20.0 && dot(mid, q.u) <= o.s1 + t * 1.5 + 20.0
            }) || (gap <= tmax * 1.5 && !loops.is_empty() && solid(mid));
            if through {
                s1 = s1.max(r.s1);
                continue;
            }
            match opening(dir, c, t, g0, g1, &leaves) {
                Some(f) => {
                    let (h0, h1) = f.leaf.filter(|l| l.1 - l.0 > gap + 20.0).unwrap_or((g0, g1));
                    holes.push((f.kind, h0, h1, f.flip));
                    s1 = s1.max(r.s1);
                }
                None => {
                    done.push((s0, s1, std::mem::take(&mut holes)));
                    s0 = r.s0;
                    s1 = r.s1;
                }
            }
        }
        done.push((s0, s1, holes));
        for (s0, s1, mut holes) in done {
            // glass drawn inside a wall whose faces run on
            for (a, b) in glass_inside(dir, c, t, s0, s1) {
                if !holes.iter().any(|h| h.1 < b && h.2 > a) {
                    holes.push((Opening::Window, a, b, false));
                }
            }
            rows.push(Row { dir: row[0].dir, c, t, s0, s1, holes });
        }
    }
    for _ in 0..2 {
        reach(&mut rows, &dirs, &leaves);
    }
    strays(&mut rows, &dirs, &leaves, &weak);
    let mut out = Found::default();
    for r in rows {
        let dir = &dirs[r.dir];
        let wall = out.walls.len();
        out.walls.push(WallLine { a: at(dir, r.c, r.s0), b: at(dir, r.c, r.s1), t: r.t });
        for (kind, a, b, flip) in r.holes {
            out.holes.push(Hole { wall, kind, d: (a + b) * 0.5 - r.s0, w: b - a, flip });
        }
    }
    meet(&mut out);
    out
}

/// Merge pieces of the same line that touch.
fn join_lines(mut l: Vec<Ln>) -> Vec<Ln> {
    l.sort_by(|a, b| a.c.total_cmp(&b.c));
    let mut out: Vec<Ln> = vec![];
    let mut k = 0;
    while k < l.len() {
        let mut e = k + 1;
        while e < l.len() && l[e].c - l[e - 1].c < 1.0 && l[e].c - l[k].c < 3.0 {
            e += 1;
        }
        let mut g = l[k..e].to_vec();
        g.sort_by(|a, b| a.s0.total_cmp(&b.s0));
        let mut cur = g[0];
        for q in &g[1..] {
            if q.s0 <= cur.s1 + 1.0 {
                cur.s1 = cur.s1.max(q.s1);
                cur.closed &= q.closed;
            } else {
                out.push(cur);
                cur = *q;
            }
        }
        out.push(cur);
        k = e;
    }
    out.sort_by(|a, b| a.c.total_cmp(&b.c));
    out
}

/// What fills a gap in a wall: a door (swing arc) or a window (glass lines).
struct Fill {
    kind: Opening,
    flip: bool,
    /// the swinging leaf, hinge to lock, when there is one
    leaf: Option<(f64, f64)>,
}

/// How much of `g0..g1` the pieces cover together, 0 to 1.
fn cover(mut v: Vec<(f64, f64)>, g0: f64, g1: f64) -> f64 {
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut at, mut sum) = (g0, 0.0);
    for (a, b) in v {
        let (a, b) = (a.max(at), b.min(g1));
        if b > a {
            sum += b - a;
            at = b;
        }
    }
    sum / (g1 - g0)
}

fn opening(dir: &Dir, c: f64, t: f64, g0: f64, g1: f64, leaves: &[Leaf]) -> Option<Fill> {
    let gap = g1 - g0;
    if !(300.0..=9000.0).contains(&gap) {
        return None;
    }
    // lines along the wall inside the gap: glass, or a sliding or roller door
    let (mut glass, mut door, mut plain) = (vec![], vec![], vec![]);
    for (q, r) in &dir.thin {
        if (q.c - c).abs() > t * 0.5 + 15.0 || q.s1.min(g1) - q.s0.max(g0) < 100.0 {
            continue;
        }
        match r {
            LayerRole::Window => glass.push((q.s0, q.s1)),
            // lines that run on past the gap are something else
            LayerRole::Door if q.s0 > g0 - 150.0 && q.s1 < g1 + 150.0 => door.push((q.s0, q.s1)),
            // on a layer that says nothing: from jamb to jamb, at least two lines
            LayerRole::Other if (q.s0 - g0).abs() < 60.0 && (q.s1 - g1).abs() < 60.0 && !plain.iter().any(|p: &f64| (p - q.c).abs() < 5.0) => plain.push(q.c),
            _ => {}
        }
    }
    const FULL: f64 = 0.75;
    let glazed = cover(glass.clone(), g0, g1) >= FULL;
    if glazed && glass.len() >= 2 {
        return Some(Fill { kind: Opening::Window, flip: false, leaf: None });
    }
    // the hinge is at one side of the gap, and the closed leaf lies across it
    let on = |q: V| (dot(q, dir.n) - c).abs() <= t * 0.5 + 120.0 && dot(q, dir.u) >= g0 - 130.0 && dot(q, dir.u) <= g1 + 130.0;
    let mut swings: Vec<(f64, f64, bool)> = vec![];
    for l in leaves.iter().filter(|l| on(l.c) && l.r <= gap * 1.2 + 60.0) {
        let h = dot(l.c, dir.u);
        for e in l.e {
            let s = dot(e, dir.u);
            if on(e) && (s - h).abs() > l.r * 0.85 {
                swings.push((h.min(s), h.max(s), dot(l.mid, dir.n) < c));
            }
        }
    }
    swings.sort_by(|a, b| (b.1 - b.0).total_cmp(&(a.1 - a.0)));
    if let Some(&(a, b, flip)) = swings.first() {
        if cover(vec![(a, b)], g0, g1) >= FULL {
            return Some(Fill { kind: Opening::Door, flip, leaf: Some((a, b)) });
        }
        // two leaves, or a leaf beside a fixed pane
        let all = swings.iter().map(|s| (s.0, s.1)).chain(glass.iter().copied()).collect();
        if cover(all, g0, g1) >= FULL {
            return Some(Fill { kind: Opening::Door, flip, leaf: None });
        }
    }
    if glazed || plain.len() >= 2 && door.is_empty() {
        Some(Fill { kind: Opening::Window, flip: false, leaf: None })
    } else if cover(door, g0, g1) >= FULL {
        Some(Fill { kind: Opening::Door, flip: false, leaf: None })
    } else {
        None
    }
}

/// One wall while it is being put together: direction, centre, thickness, range and openings.
struct Row {
    dir: usize,
    c: f64,
    t: f64,
    s0: f64,
    s1: f64,
    holes: Vec<(Opening, f64, f64, bool)>,
}

/// A door right beside a crossing wall leaves no piece of wall on that side: run walls on to
/// the wall they face when the gap between them holds a door or a window.
fn reach(rows: &mut [Row], dirs: &[Dir], leaves: &[Leaf]) {
    for w in 0..rows.len() {
        for end in 0..2 {
            let m = &rows[w];
            let dir = &dirs[m.dir];
            let (from, sign) = if end == 0 { (m.s0, -1.0) } else { (m.s1, 1.0) };
            let base = [dir.n[0] * m.c, dir.n[1] * m.c];
            let mut gap = f64::MAX;
            for o in rows.iter().filter(|o| o.dir != m.dir) {
                let q = &dirs[o.dir];
                let cos = dot(dir.u, q.n);
                if cos.abs() < 0.5 {
                    continue;
                }
                let s = (o.c - dot(base, q.n)) / cos;
                let along = dot([base[0] + dir.u[0] * s, base[1] + dir.u[1] * s], q.u);
                if along < o.s0 - m.t * 0.5 - 40.0 || along > o.s1 + m.t * 0.5 + 40.0 {
                    continue;
                }
                let near = (s - from) * sign - o.t * 0.5 / cos.abs();
                if near > -o.t {
                    gap = gap.min(near);
                }
            }
            if !(250.0..=9000.0).contains(&gap) {
                continue;
            }
            let (g0, g1) = if end == 0 { (from - gap, from) } else { (from, from + gap) };
            let taken = rows.iter().enumerate().any(|(i, o)| i != w && o.dir == m.dir && (o.c - m.c).abs() < (o.t + m.t) * 0.5 && o.s0 < g1 - 20.0 && o.s1 > g0 + 20.0);
            if taken {
                continue;
            }
            if let Some(f) = opening(dir, m.c, m.t, g0, g1, leaves) {
                // the frame may leave a sliver of wall: the leaf tells the width
                let (h0, h1) = f.leaf.filter(|(a, b)| ((b - a) - gap).abs() < 150.0).unwrap_or((g0, g1));
                let m = &mut rows[w];
                m.s0 = m.s0.min(g0);
                m.s1 = m.s1.max(g1);
                m.holes.push((f.kind, h0, h1, f.flip));
            }
        }
    }
}

/// Doors and windows that still have no wall: their wall is hardly longer than the opening
/// itself (a porch, a closet), so it did not count as one. Build it from what the opening touches.
fn strays(rows: &mut Vec<Row>, dirs: &[Dir], leaves: &[Leaf], weak: &[Strip]) {
    struct Stray {
        /// the same for the two ways one leaf may be shut
        id: usize,
        dir: usize,
        /// the line it was drawn on, across; the wall lies on this side of it (0 = both)
        c: f64,
        side: f64,
        a: f64,
        b: f64,
        kind: Opening,
        flip: bool,
        t: Option<f64>,
    }
    let mut todo: Vec<Stray> = vec![];
    for (id, l) in leaves.iter().enumerate() {
        for (di, dir) in dirs.iter().enumerate() {
            let (h, ch) = (dot(l.c, dir.u), dot(l.c, dir.n));
            for e in l.e {
                let s = dot(e, dir.u);
                if (dot(e, dir.n) - ch).abs() <= l.r * 0.06 {
                    let side = -(dot(l.mid, dir.n) - ch).signum();
                    todo.push(Stray { id, dir: di, c: ch, side, a: h.min(s), b: h.max(s), kind: Opening::Door, flip: side > 0.0, t: None });
                }
            }
        }
    }
    for (di, dir) in dirs.iter().enumerate() {
        // sliding and roller doors: a line of a door layer that is no swinging leaf
        for (q, _) in dir.thin.iter().filter(|(q, r)| *r == LayerRole::Door && (500.0..=6000.0).contains(&(q.s1 - q.s0))) {
            let end = |s: f64| [dir.u[0] * s + dir.n[0] * q.c, dir.u[1] * s + dir.n[1] * q.c];
            let leaf = leaves.iter().any(|l| [q.s0, q.s1].iter().any(|s| dist(end(*s), l.c) < 80.0));
            if !leaf {
                todo.push(Stray { id: usize::MAX - todo.len(), dir: di, c: q.c, side: 0.0, a: q.s0, b: q.s1, kind: Opening::Door, flip: false, t: None });
            }
        }
        let mut g: Vec<&Ln> = dir.thin.iter().filter(|(q, r)| *r == LayerRole::Window && (300.0..=9000.0).contains(&(q.s1 - q.s0))).map(|(q, _)| q).collect();
        g.sort_by(|a, b| a.c.total_cmp(&b.c));
        let mut used = vec![false; g.len()];
        for i in 0..g.len() {
            if used[i] {
                continue;
            }
            let (mut n, mut hi) = (1, g[i].c);
            for j in i + 1..g.len() {
                if g[j].c - g[i].c > TMAX {
                    break;
                }
                if !used[j] && (g[j].s0 - g[i].s0).abs() < 30.0 && (g[j].s1 - g[i].s1).abs() < 30.0 {
                    used[j] = true;
                    n += 1;
                    hi = g[j].c;
                }
            }
            if n >= 2 {
                let t = hi - g[i].c;
                todo.push(Stray { id: usize::MAX - todo.len(), dir: di, c: (hi + g[i].c) * 0.5, side: 0.0, a: g[i].s0, b: g[i].s1, kind: Opening::Window, flip: false, t: (n >= 3 && t >= 90.0).then_some(t) });
            }
        }
    }
    if todo.is_empty() {
        return;
    }
    // the usual thickness, by length
    let mut by: Vec<(f64, f64)> = rows.iter().map(|r| (r.t, r.s1 - r.s0)).collect();
    by.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = by.iter().map(|q| q.1).sum::<f64>() * 0.5;
    let mut sum = 0.0;
    let usual = by.iter().find(|q| {
        sum += q.1;
        sum >= half
    });
    let usual = usual.map_or(150.0, |q| q.0);
    let mut done: Vec<usize> = vec![];
    for q in &todo {
        let mid = (q.a + q.b) * 0.5;
        if rows.iter().any(|r| r.dir == q.dir && (q.c - r.c).abs() <= r.t * 0.5 + 130.0 && r.holes.iter().any(|h| h.1 < mid && h.2 > mid && (h.0 == Opening::Door || q.kind == Opening::Window))) {
            done.push(q.id);
        }
    }
    // first those that fill a space between two walls, then those drawn over a wall that runs
    // through (where an open leaf may only rest against it)
    let twice = todo.iter().map(|q| (q, false)).chain(todo.iter().map(|q| (q, true)));
    for (q, over) in twice.collect::<Vec<_>>() {
        if done.contains(&q.id) {
            continue;
        }
        let under = rows.iter_mut().find(|r| r.dir == q.dir && (q.c - r.c).abs() <= r.t * 0.5 + 5.0 && r.s0 < q.a + 60.0 && r.s1 > q.b - 60.0);
        match (under, over) {
            (Some(r), true) => {
                r.holes.push((q.kind, q.a.max(r.s0), q.b.min(r.s1), q.flip));
                done.push(q.id);
                continue;
            }
            (None, false) => {}
            _ => continue,
        }
        let dir = &dirs[q.dir];
        // both ends touch a crossing wall or a bit of this one
        let mut own: Vec<(f64, f64, f64, f64)> = vec![];
        let mut touch = |s: f64, out: f64| {
            let p = [dir.u[0] * s + dir.n[0] * q.c, dir.u[1] * s + dir.n[1] * q.c];
            let cross = rows.iter().any(|o| {
                let d = &dirs[o.dir];
                let cos = dot(dir.u, d.n);
                if cos.abs() < 0.5 {
                    return false;
                }
                let face = (o.c - dot(p, d.n)) / cos * out - o.t * 0.5 / cos.abs();
                let along = dot(p, d.u);
                (-160.0..=160.0).contains(&face) && along > o.s0 - TMAX && along < o.s1 + TMAX
            });
            let bits = weak.iter().map(|w| (w.dir, w.c, w.t, w.s0, w.s1)).chain(rows.iter().map(|r| (r.dir, r.c, r.t, r.s0, r.s1)));
            let mut mine: Vec<(f64, f64, f64, f64)> = bits
                .filter(|w| w.0 == q.dir && (w.1 - q.c).abs() <= w.2 * 0.5 + 25.0 && (if out < 0.0 { (w.4 - s).abs() } else { (w.3 - s).abs() }) < 130.0)
                .map(|w| (w.1, w.2, w.3, w.4))
                .collect();
            let any = !mine.is_empty();
            own.append(&mut mine);
            cross || any
        };
        if !touch(q.a, -1.0) | !touch(q.b, 1.0) {
            continue;
        }
        own.sort_by(|a, b| (b.3 - b.2).total_cmp(&(a.3 - a.2)));
        let (c, t) = match (own.first(), q.t) {
            (Some(w), _) => (w.0, w.1),
            (None, Some(t)) => (q.c, t),
            (None, None) => (q.c + q.side * usual * 0.5, usual),
        };
        let same = own.iter().filter(|w| (w.0 - c).abs() < 12.0 && (w.1 - t).abs() < 12.0);
        let (s0, s1) = same.fold((q.a, q.b), |r, w| if w.3 - w.2 < 1500.0 { (r.0.min(w.2), r.1.max(w.3)) } else { r });
        rows.push(Row { dir: q.dir, c, t, s0, s1, holes: vec![(q.kind, q.a, q.b, q.flip)] });
        done.push(q.id);
    }
}

/// Stretches of a continuous wall with glass lines (of a window layer) inside.
fn glass_inside(dir: &Dir, c: f64, t: f64, s0: f64, s1: f64) -> Vec<(f64, f64)> {
    let mut v: Vec<(f64, f64)> = dir
        .thin
        .iter()
        .filter(|(q, r)| *r == LayerRole::Window && (q.c - c).abs() < t * 0.5 - 4.0 && q.s0 >= s0 - 5.0 && q.s1 <= s1 + 5.0 && (300.0..=9000.0).contains(&(q.s1 - q.s0)))
        .map(|(q, _)| (q.s0, q.s1))
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = vec![];
    for (a, b) in v {
        match out.last_mut() {
            Some(l) if a <= l.1 + 5.0 => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// Run wall ends on to the centre line of the wall they meet.
fn meet(f: &mut Found) {
    let w = f.walls.clone();
    for i in 0..w.len() {
        let len = w[i].len();
        if len < 1.0 {
            continue;
        }
        let u = [(w[i].b[0] - w[i].a[0]) / len, (w[i].b[1] - w[i].a[1]) / len];
        for end in 0..2 {
            let (e, out) = if end == 0 { (w[i].a, [-u[0], -u[1]]) } else { (w[i].b, u) };
            let mut best: Option<f64> = None;
            for (j, o) in w.iter().enumerate() {
                let ol = o.len();
                if j == i || ol < 1.0 {
                    continue;
                }
                let v = [(o.b[0] - o.a[0]) / ol, (o.b[1] - o.a[1]) / ol];
                let sin = out[0] * v[1] - out[1] * v[0];
                if sin.abs() < 0.17 {
                    continue;
                }
                // e + out * s lies on the other centre line
                let q = [o.a[0] - e[0], o.a[1] - e[1]];
                let s = (q[0] * v[1] - q[1] * v[0]) / sin;
                let along = (q[0] * out[1] - q[1] * out[0]) / sin;
                let reach = (o.t * 0.5 + 30.0) / sin.abs() + w[i].t * 0.5 * (1.0 - sin.abs());
                let slack = w[i].t * 0.5 + o.t * 0.5 + 40.0;
                if s.abs() <= reach && along >= -slack && along <= ol + slack && best.map_or(true, |b: f64| s.abs() < b.abs()) {
                    best = Some(s);
                }
            }
            if let Some(s) = best {
                let p = [e[0] + out[0] * s, e[1] + out[1] * s];
                if end == 0 {
                    f.walls[i].a = p;
                    for h in f.holes.iter_mut().filter(|h| h.wall == i) {
                        h.d += s;
                    }
                } else {
                    f.walls[i].b = p;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{dxf, flatten};
    use super::*;

    /// A 6 × 4 m room: 200 mm walls, a 900 mm door with its swing, a 1800 mm window.
    fn room(closed: bool) -> CadDrawing {
        let mut s = String::from("0\nSECTION\n2\nENTITIES\n");
        let mut line = |l: &str, a: V, b: V| s += &format!("0\nLINE\n8\n{l}\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n", a[0], a[1], b[0], b[1]);
        let mut poly: Vec<Vec<V>> = vec![];
        if closed {
            // outline pieces between the door (bottom, 2000..2900) and window (top, 2000..3800)
            poly.push(vec![[0.0, 0.0], [2000.0, 0.0], [2000.0, 200.0], [200.0, 200.0], [200.0, 3800.0], [2000.0, 3800.0], [2000.0, 4000.0], [0.0, 4000.0]]);
            poly.push(vec![[2900.0, 0.0], [6000.0, 0.0], [6000.0, 4000.0], [3800.0, 4000.0], [3800.0, 3800.0], [5800.0, 3800.0], [5800.0, 200.0], [2900.0, 200.0]]);
        } else {
            line("WALL", [0.0, 0.0], [2000.0, 0.0]);
            line("WALL", [2900.0, 0.0], [6000.0, 0.0]);
            line("WALL", [200.0, 200.0], [2000.0, 200.0]);
            line("WALL", [2900.0, 200.0], [5800.0, 200.0]);
            line("WALL", [0.0, 0.0], [0.0, 4000.0]);
            line("WALL", [200.0, 200.0], [200.0, 3800.0]);
            line("WALL", [6000.0, 0.0], [6000.0, 4000.0]);
            line("WALL", [5800.0, 200.0], [5800.0, 3800.0]);
            line("WALL", [0.0, 4000.0], [2000.0, 4000.0]);
            line("WALL", [3800.0, 4000.0], [6000.0, 4000.0]);
            line("WALL", [200.0, 3800.0], [2000.0, 3800.0]);
            line("WALL", [3800.0, 3800.0], [5800.0, 3800.0]);
        }
        for y in [3860.0, 3900.0, 3940.0] {
            line("GLASS", [2000.0, y], [3800.0, y]);
        }
        line("DOOR", [2000.0, 200.0], [2000.0, 1100.0]);
        s += "0\nARC\n8\nDOOR\n10\n2000\n20\n200\n40\n900\n50\n0\n51\n90\n";
        for p in poly {
            s += &format!("0\nLWPOLYLINE\n8\nWALL\n90\n{}\n70\n1\n", p.len());
            for q in p {
                s += &format!("10\n{}\n20\n{}\n", q[0], q[1]);
            }
        }
        s += "0\nENDSEC\n0\nEOF\n";
        flatten(&dxf::read(s.as_bytes()).unwrap())
    }

    #[test]
    fn a_room_becomes_four_walls_with_a_door_and_a_window() {
        for closed in [false, true] {
            let d = room(closed);
            let wall = d.layers.iter().position(|l| l.name == "WALL").unwrap() as u32;
            let f = find(&d, 1.0, &|i| d.prims[i].layer == wall, &|_| true);
            assert_eq!(f.walls.len(), 4, "closed {closed}: {:?}", f.walls);
            let total: f64 = f.walls.iter().map(|w| w.len()).sum();
            // centre lines: 2 × 5800 + 2 × 3800
            assert!((total - 19200.0).abs() < 1.0, "closed {closed}: {total}");
            assert!(f.walls.iter().all(|w| (w.t - 200.0).abs() < 0.1));
            assert_eq!(f.holes.len(), 2, "closed {closed}: {:?}", f.holes);
            let door = f.holes.iter().find(|h| h.kind == Opening::Door).unwrap();
            let win = f.holes.iter().find(|h| h.kind == Opening::Window).unwrap();
            assert!((door.w - 900.0).abs() < 0.1 && (win.w - 1800.0).abs() < 0.1);
            // door centre at x = 2450, measured from the wall's end at x = 100
            assert!((door.d - 2350.0).abs() < 0.1, "{}", door.d);
            assert!(!door.flip);
        }
    }
}
