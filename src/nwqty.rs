//! Quantities of linked Navisworks models: how long, how large and how heavy the elements are,
//! the same things put together in rows, and the rows that are listed in the BOM.
//!
//! Models from Revit bring lengths, areas and volumes along. For everything else they are
//! measured in the triangles.

use crate::app::App;
use crate::cadqty::CadQty;
use crate::i18n::t;
use crate::model::Level;
use crate::nwd::{RecKind, NONE};
use crate::nwlink::{Item, Kind, Loaded, Scene, Src};
use crate::view3d::{v3, V3};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

pub type D3 = [f64; 3];

pub fn sub(a: D3, b: D3) -> D3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn add(a: D3, b: D3) -> D3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn mul(a: D3, k: f64) -> D3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub fn dot(a: D3, b: D3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: D3, b: D3) -> D3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn unit(a: D3) -> D3 {
    let l = dot(a, a).sqrt();
    if l > 1e-12 { mul(a, 1.0 / l) } else { [0.0, 0.0, 1.0] }
}

// ---------------------------------------------------------------------------
// measuring one element
// ---------------------------------------------------------------------------

/// The triangles of an element, in units of the file from the middle of the model. None when
/// there are none, or too many to look at closely.
pub fn triangles(f: &Loaded, item: usize, most: usize) -> Option<Vec<[D3; 3]>> {
    let it = f.info.items.get(item)?;
    let m = &f.m;
    let mid = [0, 1, 2].map(|k| (m.lo[k] + m.hi[k]) * 0.5);
    let mut out = vec![];
    for k in it.first..it.first + it.count {
        let g = &m.frags[f.info.order[k as usize] as usize];
        let r = &m.geos.recs[g.rec as usize];
        if r.kind != RecKind::Tri {
            continue;
        }
        if out.len() + r.tri_count() > most {
            return None;
        }
        let p = &m.poses[g.pose as usize];
        let w: Vec<D3> = m.geos.verts(r).iter().map(|v| sub(p.apply(*v), mid)).collect();
        for t in m.geos.index(r).chunks_exact(3) {
            let at = |i: u32| w.get(i as usize).copied();
            if let (Some(a), Some(b), Some(c)) = (at(t[0]), at(t[1]), at(t[2])) {
                out.push(if p.flip { [a, c, b] } else { [a, b, c] });
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Eigenvalues and eigenvectors of a symmetric matrix, the smallest value first.
fn eigen(mut a: [D3; 3]) -> [(f64, D3); 3] {
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let all = a[0][0].abs() + a[1][1].abs() + a[2][2].abs();
    for _ in 0..40 {
        let (mut p, mut q) = (0, 1);
        for (i, j) in [(0, 2), (1, 2)] {
            if a[i][j].abs() > a[p][q].abs() {
                (p, q) = (i, j);
            }
        }
        if a[p][q].abs() <= 1e-13 * all {
            break;
        }
        let th = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
        let t = th.signum() / (th.abs() + (th * th + 1.0).sqrt());
        let c = 1.0 / (t * t + 1.0).sqrt();
        let s = t * c;
        for r in &mut a {
            (r[p], r[q]) = (c * r[p] - s * r[q], s * r[p] + c * r[q]);
        }
        for k in 0..3 {
            (a[p][k], a[q][k]) = (c * a[p][k] - s * a[q][k], s * a[p][k] + c * a[q][k]);
        }
        for r in &mut v {
            (r[p], r[q]) = (c * r[p] - s * r[q], s * r[p] + c * r[q]);
        }
    }
    let mut out = [0, 1, 2].map(|k| (a[k][k], [v[0][k], v[1][k], v[2][k]]));
    out.sort_by(|x, y| x.0.total_cmp(&y.0));
    out
}

/// A straight piece with the same section all along: a duct, a pipe, a beam.
#[derive(Clone, Copy, Debug)]
pub struct Straight {
    /// Ends of the middle line
    pub a: D3,
    pub b: D3,
    /// Direction of `w`; level unless the piece stands or is turned about itself
    pub side: D3,
    pub w: f64,
    pub h: f64,
    pub round: bool,
}

impl Straight {
    pub fn len(&self) -> f64 {
        let d = sub(self.b, self.a);
        dot(d, d).sqrt()
    }
    /// Surface along the piece.
    pub fn skin(&self) -> f64 {
        self.len() * if self.round { self.w * std::f64::consts::PI } else { 2.0 * (self.w + self.h) }
    }
}

/// Find the way a piece runs. `len` is its length when it is known, else 0, `tol` how exactly
/// it has to fit.
pub fn straight(tris: &[[D3; 3]], len: f64, tol: f64) -> Option<Straight> {
    let mut m = [[0.0; 3]; 3];
    let mut all = 0.0;
    let mut big = (0.0, [0.0, 0.0, 1.0]);
    let mut faces: Vec<(D3, f64)> = Vec::with_capacity(tris.len());
    for t in tris {
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let l = dot(n, n).sqrt();
        if l <= 0.0 || !l.is_finite() {
            continue;
        }
        let u = mul(n, 1.0 / l);
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += l * u[i] * u[j];
            }
        }
        all += l;
        if l > big.0 {
            big = (l, u);
        }
        faces.push((u, l));
    }
    if all <= 0.0 {
        return None;
    }
    let span = |d: D3| tris.iter().flatten().fold((f64::MAX, f64::MIN), |r, p| (r.0.min(dot(*p, d)), r.1.max(dot(*p, d))));
    // surface that neither runs along the way nor closes it
    let odd = |d: D3| faces.iter().filter(|f| (0.15..0.97).contains(&dot(f.0, d).abs())).map(|f| f.1).sum::<f64>() / all;

    let e = eigen(m);
    let mut way = e[0].1;
    if len > 0.0 {
        let fits = |d: &D3| {
            let s = span(*d);
            (s.1 - s.0 - len).abs() <= (len * 0.03).max(tol)
        };
        let ways = [e[0].1, e[1].1, e[2].1, big.1, [0.0, 0.0, 1.0]];
        if let Some(d) = ways.into_iter().filter(fits).min_by(|a, b| odd(*a).total_cmp(&odd(*b))) {
            way = d;
        }
    }
    if odd(way) > 0.2 {
        return None;
    }
    let mut d = unit(way);
    // to the east, else to the north, else up
    let first = [0, 1, 2].into_iter().find(|k| d[*k].abs() > 0.02).unwrap_or(2);
    if d[first] < 0.0 {
        d = mul(d, -1.0);
    }
    let mut side = if d[2].abs() < 0.95 { unit(cross([0.0, 0.0, 1.0], d)) } else { unit(sub([1.0, 0.0, 0.0], mul(d, d[0]))) };
    let mut up = cross(d, side);
    // four times the angle of every side: the same for the four sides of a box, all over
    // the place for something round
    let (mut c4, mut s4, mut along) = (0.0, 0.0, 0.0);
    for (n, l) in &faces {
        if dot(*n, d).abs() < 0.15 {
            let a = 4.0 * dot(*n, up).atan2(dot(*n, side));
            c4 += l * a.cos();
            s4 += l * a.sin();
            along += l;
        }
    }
    let boxy = f64::hypot(c4, s4) > 0.5 * along;
    if boxy {
        let turn = s4.atan2(c4) / 4.0;
        if turn.abs() > 0.02 {
            let (s, c) = turn.sin_cos();
            (side, up) = (add(mul(side, c), mul(up, s)), sub(mul(up, c), mul(side, s)));
        }
    }
    let (l, u, v) = (span(d), span(side), span(up));
    let mid = add(mul(side, (u.0 + u.1) * 0.5), mul(up, (v.0 + v.1) * 0.5));
    let (w, h) = (u.1 - u.0, v.1 - v.0);
    Some(Straight { a: add(mid, mul(d, l.0)), b: add(mid, mul(d, l.1)), side, w, h, round: !boxy && (w - h).abs() < 0.12 * w.max(h) })
}

/// A straight piece in the world (mm).
#[derive(Clone, Copy, Debug)]
pub struct Axis {
    pub a: V3,
    pub b: V3,
    /// Size across and upwards
    pub w: f32,
    pub h: f32,
    pub round: bool,
}

impl Axis {
    pub fn len(&self) -> f32 {
        (self.b - self.a).len()
    }
    /// Lies more than it stands: drains and ramps too, risers not.
    pub fn runs(&self) -> bool {
        (self.b.z - self.a.z).abs() <= 0.35 * self.len()
    }
}

/// Kinds that run along a line.
pub fn is_run(k: Kind) -> bool {
    matches!(k, Kind::Duct | Kind::Pipe | Kind::Tray | Kind::Conduit | Kind::Beam | Kind::Column | Kind::Insulation)
}

/// The middle line of a duct, a pipe or another straight element.
pub fn axis(s: &Scene, item: usize) -> Option<Axis> {
    let f = &s.file;
    let it = f.info.items.get(item)?;
    let own = f.m.unit_mm.unwrap_or(1.0);
    let x = straight(&triangles(f, item, 40_000)?, it.len / own, 10.0 / own)?;
    let mid = [0, 1, 2].map(|k| (f.m.lo[k] + f.m.hi[k]) * 0.5);
    let at = |p: D3| {
        let q = s.link.to_world(add(p, mid));
        v3(q[0] as f32, q[1] as f32, q[2] as f32)
    };
    let u = s.link.unit_mm;
    Some(Axis { a: at(x.a), b: at(x.b), w: (x.w * u) as f32, h: (x.h * u) as f32, round: x.round })
}

/// What was measured in the triangles because the file does not say it. Units of the file.
#[derive(Clone, Copy, Debug, Default)]
pub struct Measure {
    pub len: f64,
    pub area: f64,
    pub vol: f64,
    pub w: f64,
    pub h: f64,
    pub round: bool,
}

/// One side of something flat: the surface that looks one way.
fn one_side(tris: &[[D3; 3]], d: D3) -> f64 {
    let (mut p, mut q) = (0.0, 0.0);
    for t in tris {
        let k = dot(cross(sub(t[1], t[0]), sub(t[2], t[0])), d) * 0.5;
        if k > 0.0 { p += k } else { q -= k }
    }
    p.max(q)
}

/// The volume inside. The surface has to be closed, or open at two opposite ends, as straight
/// things sometimes are; otherwise there is none.
fn volume(tris: &[[D3; 3]]) -> f64 {
    let Some(o) = tris.first().map(|t| t[0]) else { return 0.0 };
    // sum of place × area: around a closed body it is the volume in each of the three
    // directions, and nothing across; without the two ends one direction is missing
    let (mut m, mut n, mut all) = ([[0.0; 3]; 3], [0.0; 3], 0.0);
    for t in tris {
        let [a, b, c] = t.map(|p| sub(p, o));
        let x = mul(cross(sub(b, a), sub(c, a)), 0.5);
        let mid = mul(add(a, add(b, c)), 1.0 / 3.0);
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += mid[i] * x[j];
            }
        }
        n = add(n, x);
        all += dot(x, x).sqrt();
    }
    let t = m[0][0] + m[1][1] + m[2][2];
    let s: f64 = m.iter().flatten().map(|v| v * v).sum();
    if s <= 0.0 || t == 0.0 || dot(n, n).sqrt() > 0.002 * all {
        return 0.0;
    }
    let ways = t * t / s;
    if (ways - 3.0).abs() < 0.03 || (ways - 2.0).abs() < 0.02 { (s / t).abs() } else { 0.0 }
}

fn measure(f: &Loaded, i: usize) -> Measure {
    let it = &f.info.items[i];
    let own = f.m.unit_mm.unwrap_or(1.0);
    let mut m = Measure::default();
    let flat = matches!(it.kind, Kind::Wall | Kind::Curtain | Kind::Floor | Kind::Ceiling | Kind::Roof);
    let plate = it.kind == Kind::Plate;
    let solid = matches!(it.kind, Kind::Foundation | Kind::Rebar | Kind::Column | Kind::Beam) || flat || plate;
    let run = is_run(it.kind);
    let need = run && (it.len <= 0.0 || it.size == 0) || (flat || plate) && it.area <= 0.0 || solid && it.vol <= 0.0 && it.kg <= 0.0 || it.kind == Kind::Duct && it.area <= 0.0;
    if !need {
        return m;
    }
    let Some(tris) = triangles(f, i, 200_000) else { return m };
    if plate {
        // both faces of something thin
        m.area = tris.iter().map(|t| cross(sub(t[1], t[0]), sub(t[2], t[0]))).map(|n| dot(n, n).sqrt() * 0.5).sum::<f64>() * 0.5;
    }
    if run {
        if let Some(x) = straight(&tris, it.len / own, 10.0 / own) {
            m.len = x.len();
            (m.w, m.h, m.round) = (x.w, x.h, x.round);
            m.area = x.skin();
        } else if it.kind == Kind::Duct {
            m.area = tris.iter().map(|t| cross(sub(t[1], t[0]), sub(t[2], t[0]))).map(|n| dot(n, n).sqrt() * 0.5).sum();
        }
    }
    if flat {
        m.area = if matches!(it.kind, Kind::Wall | Kind::Curtain) { one_side(&tris, facing(&tris)) } else { one_side(&tris, [0.0, 0.0, 1.0]) };
    }
    if solid {
        m.vol = volume(&tris);
    }
    m
}

/// The level direction most of the standing surface looks to: across a wall.
pub fn facing(tris: &[[D3; 3]]) -> D3 {
    // twice the angle, so that both sides count together
    let (mut c, mut s) = (0.0, 0.0);
    for t in tris {
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let l = n[0].hypot(n[1]);
        if l > 0.0 && l > n[2].abs() * 3.0 {
            let a = 2.0 * n[1].atan2(n[0]);
            c += l * a.cos();
            s += l * a.sin();
        }
    }
    let a = s.atan2(c) * 0.5;
    [a.cos(), a.sin(), 0.0]
}

/// How far something box-like is turned in the plan (between -45 and 45 degrees, as an angle).
/// None for round things and for those without a clear direction.
pub fn turn(tris: &[[D3; 3]]) -> Option<f64> {
    let (mut c, mut s, mut all) = (0.0, 0.0, 0.0);
    for t in tris {
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let l = n[0].hypot(n[1]);
        if l > 0.0 && l > n[2].abs() * 3.0 {
            let a = 4.0 * n[1].atan2(n[0]);
            c += l * a.cos();
            s += l * a.sin();
            all += l;
        }
    }
    (all > 0.0 && c.hypot(s) > 0.35 * all).then(|| s.atan2(c) / 4.0)
}

impl Loaded {
    /// Measures of all elements, made when they are needed for the first time: on all cores, as
    /// plant models have hundreds of thousands of elements.
    pub fn measures(&self) -> &[Measure] {
        self.measured.get_or_init(|| {
            let n = self.info.items.len();
            let threads = if cfg!(target_arch = "wasm32") || n < 5000 { 1 } else { crate::raster::threads().max(1) };
            if threads == 1 {
                return (0..n).map(|i| measure(self, i)).collect();
            }
            let mut out = vec![Measure::default(); n];
            let per = n.div_ceil(threads);
            std::thread::scope(|s| {
                for (k, part) in out.chunks_mut(per).enumerate() {
                    s.spawn(move || {
                        for (j, m) in part.iter_mut().enumerate() {
                            *m = measure(self, k * per + j);
                        }
                    });
                }
            });
            out
        })
    }

    /// The measure of one element, without measuring all the others first.
    pub fn measure_of(&self, i: usize) -> Measure {
        match self.measured.get() {
            Some(all) => all.get(i).copied().unwrap_or_default(),
            None if i < self.info.items.len() => measure(self, i),
            None => Measure::default(),
        }
    }
}

// ---------------------------------------------------------------------------
// levels
// ---------------------------------------------------------------------------

/// Level of the project an element belongs to: the one the file names, when its height fits,
/// else the storey the element stands in.
pub fn level_of(levels: &[Level], s: &Scene, item: usize) -> usize {
    let (lo, hi) = s.boxes[item];
    let name = s.file.text(s.file.info.items[item].level);
    if !name.is_empty() {
        if let Some(i) = levels.iter().position(|l| l.name == name) {
            let l = &levels[i];
            if lo[2] <= l.elev + l.height.max(2500.0) + 1500.0 && hi[2] >= l.elev - 1500.0 {
                return i;
            }
        }
    }
    storey_at(levels, lo[2])
}

/// Is this the name of a height nobody walks on: a ceiling, the top of a wall, a footing?
pub fn no_storey(name: &str) -> bool {
    let l = name.to_lowercase();
    ["ceil", "천장", "천정", "parapet", "파라펫", "파라펱", "t.o.", "top of", "b.o.", "bottom of", "footing", "기초", "ridge", "eave", "처마", "용마루"].iter().any(|w| l.contains(w))
}

/// The storey something at height `z` (mm) stands in.
pub fn storey_at(levels: &[Level], z: f32) -> usize {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    if levels.iter().any(|l| !no_storey(&l.name)) {
        order.retain(|i| !no_storey(&levels[*i].name));
    }
    order.sort_by(|a, b| levels[*a].elev.total_cmp(&levels[*b].elev));
    let mut best = order.first().copied().unwrap_or(0);
    for i in order {
        // a level close above a floor is no storey of its own
        if levels[i].elev <= z + 350.0 && levels[i].elev >= levels[best].elev + 2000.0 {
            best = i;
        }
    }
    best
}

// ---------------------------------------------------------------------------
// rows
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unit {
    Ea,
    M,
    M2,
    M3,
    Kg,
}

impl Unit {
    pub const ALL: [Unit; 5] = [Unit::Ea, Unit::M, Unit::M2, Unit::M3, Unit::Kg];
    pub fn name(self) -> &'static str {
        match self {
            Unit::Ea => "EA",
            Unit::M => "m",
            Unit::M2 => "m²",
            Unit::M3 => "m³",
            Unit::Kg => "kg",
        }
    }
    pub fn of(s: &str) -> Option<Unit> {
        Unit::ALL.into_iter().find(|u| u.name() == s)
    }
}

/// How a kind is counted unless one chooses something else.
pub fn usual_unit(k: Kind) -> Unit {
    match k {
        Kind::Duct | Kind::Wall | Kind::Curtain | Kind::Floor | Kind::Ceiling | Kind::Roof | Kind::Plate => Unit::M2,
        Kind::Pipe | Kind::Tray | Kind::Conduit | Kind::Beam | Kind::Insulation => Unit::M,
        Kind::Foundation => Unit::M3,
        Kind::Rebar => Unit::Kg,
        _ => Unit::Ea,
    }
}

/// kg of a m³ of steel
const STEEL: f64 = 7850.0;

/// How many, and how much of it: m, m², m³, kg.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sum {
    pub n: usize,
    pub len: f64,
    pub area: f64,
    pub vol: f64,
    /// Weights the file gives; the others are reckoned from the volume
    pub kg: f64,
    /// Volume of the things without a weight of their own
    pub vol_unweighed: f64,
    /// How many of them the file gives a weight for
    pub weighed: usize,
}

impl Sum {
    fn take(&mut self, o: Sum) {
        self.n += o.n;
        self.len += o.len;
        self.area += o.area;
        self.vol += o.vol;
        self.kg += o.kg;
        self.vol_unweighed += o.vol_unweighed;
        self.weighed += o.weighed;
    }
    pub fn get(&self, u: Unit) -> f64 {
        match u {
            Unit::Ea => self.n as f64,
            Unit::M => self.len,
            Unit::M2 => self.area,
            Unit::M3 => self.vol,
            Unit::Kg => self.kg + self.vol_unweighed * STEEL,
        }
    }
}

/// The same things counted together.
#[derive(Clone, Debug)]
pub struct Row {
    /// The same for the same things, also when the file is read again
    pub key: String,
    pub kind: Kind,
    pub item: String,
    pub spec: String,
    pub system: String,
    /// When levels are listed apart
    pub level: Option<usize>,
    pub sum: Sum,
    pub by_level: BTreeMap<usize, Sum>,
    pub items: Vec<u32>,
}

impl Row {
    /// Units there is something to say in.
    pub fn units(&self) -> Vec<Unit> {
        let metal = matches!(self.kind, Kind::Rebar | Kind::Beam | Kind::Column | Kind::Plate | Kind::Bolt);
        Unit::ALL.into_iter().filter(|u| *u == Unit::Ea || self.sum.get(*u) > 0.0 && (*u != Unit::Kg || metal || self.sum.kg > 0.0)).collect()
    }
    pub fn unit(&self) -> Unit {
        // steel the file gives weights for is reckoned by its weight
        if matches!(self.kind, Kind::Beam | Kind::Column | Kind::Plate) && self.sum.kg > 0.0 && self.sum.weighed == self.sum.n {
            return Unit::Kg;
        }
        let u = usual_unit(self.kind);
        if self.sum.get(u) > 0.0 { u } else { Unit::Ea }
    }
    /// Name in the BOM: "Rectangular Duct : Radius Elbows (Supply Air)".
    pub fn title(&self) -> String {
        if self.system.is_empty() { self.item.clone() } else { format!("{} ({})", self.item, self.system) }
    }
}

/// Numbers in a text count as numbers: "Ø50" comes before "Ø100".
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    let number = |i: &mut std::iter::Peekable<std::str::Chars>| {
        let mut n = 0u64;
        while let Some(d) = i.peek().and_then(|c| c.to_digit(10)) {
            n = n.saturating_mul(10).saturating_add(d as u64);
            i.next();
        }
        n
    };
    loop {
        let o = match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => number(&mut x).cmp(&number(&mut y)),
            (Some(p), Some(q)) => {
                x.next();
                y.next();
                p.cmp(&q)
            }
        };
        if o != Ordering::Equal {
            return o;
        }
    }
}

/// "WALL_240" → "WALL": names that only number the things.
fn stem(s: &str) -> &str {
    s.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').trim_end_matches(['_', '-', ' ', '#', '(', '['])
}

fn side(mm: f64) -> f64 {
    // sizes are whole numbers, and measured ones mostly end in 0 or 5
    let five = (mm / 5.0).round() * 5.0;
    if (mm - five).abs() < 0.8 { five } else { mm.round() }
}

/// Size of a piece measured in mm.
pub fn size_text(w: f64, h: f64, round: bool) -> String {
    if round { format!("Ø{:.0}", side(w.max(h))) } else { format!("{:.0}×{:.0}", side(w), side(h)) }
}

/// What the elements are called in a list: item and size.
struct Names {
    /// How often a layer has something with this name
    often: HashMap<(u32, u32), usize>,
}

impl Names {
    fn new(f: &Loaded) -> Names {
        let mut often = HashMap::new();
        for it in f.info.items.iter().filter(|i| i.src == Src::Other) {
            *often.entry((it.category, it.typ)).or_default() += 1;
        }
        Names { often }
    }

    fn of(&self, f: &Loaded, it: &Item, m: &Measure, mm: f64) -> (String, String) {
        let [cat, fam, typ, size] = [it.category, it.family, it.typ, it.size].map(|i| f.text(i).trim());
        let pick = |v: &[&str]| v.iter().find(|s| !s.is_empty()).map(|s| s.to_string());
        let item = if matches!(it.src, Src::Plant | Src::Ifc) {
            match (fam, typ) {
                // steel is bought by its section, whatever the part is called ("GIRDER", "BRACE")
                _ if matches!(it.kind, Kind::Beam | Kind::Column | Kind::Plate) && !size.is_empty() => None,
                // "CS SEAMLESS PIPE", "WATER QUENCH TOWER"; the spec of a pipe before it
                (_, "") => None,
                ("", t) => Some(t.to_string()),
                (f, t) => Some(format!("{f} : {t}")),
            }
        } else if from_revit(it) {
            match it.kind {
                // the family only says "Basic Wall"
                Kind::Wall | Kind::Floor | Kind::Ceiling | Kind::Roof | Kind::Pipe | Kind::Tray | Kind::Conduit | Kind::Insulation | Kind::Rebar | Kind::Room => pick(&[typ, fam, cat]),
                _ if fam.is_empty() || typ.is_empty() || fam == typ => pick(&[fam, typ, cat]),
                _ => Some(format!("{fam} : {typ}")),
            }
        } else {
            let plain = f.text(f.m.book.key_pair(f.m.nodes[it.node as usize].kind).0);
            let what = if self.often.get(&(it.category, it.typ)).is_some_and(|n| *n > 1) { typ } else { stem(typ) };
            if cat.is_empty() || what.is_empty() || what == cat || what == plain { pick(&[cat, what]) } else { Some(format!("{cat} : {what}")) }
        };
        let spec = if !size.is_empty() {
            if it.kind == Kind::Plate { plate(size) } else { size.to_string() }
        } else if is_run(it.kind) && !from_revit(it) && m.w > 0.0 {
            size_text(m.w * mm, m.h * mm, m.round)
        } else {
            String::new()
        };
        (item.unwrap_or_else(|| it.kind.name().to_string()), spec)
    }
}

fn from_revit(it: &Item) -> bool {
    it.src == Src::Revit
}

/// Plates are bought by their thickness: "PL10*72", "10*72" and "10mm" are all "PL10". Flat
/// bars, gratings and treads keep their sizes.
fn plate(size: &str) -> String {
    let s = size.trim();
    let rest = s.strip_prefix("PL").or_else(|| s.strip_prefix("pl")).unwrap_or(s);
    if let Some(t) = rest.strip_suffix("mm").and_then(|t| t.trim().parse::<f64>().ok()).filter(|t| *t > 0.0) {
        return format!("PL{t}");
    }
    let parts: Vec<&str> = rest.split(['*', '×', 'x', 'X']).collect();
    let v: Vec<f64> = parts.iter().filter_map(|p| p.trim().parse().ok()).collect();
    match v[..] {
        [a, b] if parts.len() == 2 && a > 0.0 && b > 0.0 => format!("PL{}", a.min(b)),
        _ => size.to_string(),
    }
}

/// Everything in a linked model, put together by name, size and system.
pub fn rows(s: &Scene, levels: &[Level], by_level: bool, shown_only: bool) -> Vec<Row> {
    let f = &s.file;
    let ms = f.measures();
    let names = Names::new(f);
    let u = s.link.unit_mm;
    // values of the file are in mm by its own unit; the link may have another one
    let k = u / f.m.unit_mm.unwrap_or(1.0);
    let mut at: HashMap<(String, Option<usize>), usize> = HashMap::new();
    let mut out: Vec<Row> = vec![];
    // a thing that is in the model twice is there once
    let twins = (!s.link.twins).then(|| f.twins());
    for (i, it) in f.info.items.iter().enumerate() {
        // what stands in the project is counted there
        if it.kind == Kind::Helper || shown_only && !s.shows(i) || s.built.contains(&(i as u32)) || twins.is_some_and(|t| t[i] != NONE) {
            continue;
        }
        let m = &ms[i];
        let (item, spec) = names.of(f, it, m, u);
        let system = f.text(it.system).trim();
        let key = format!("{}|{item}|{spec}|{system}", &it.kind.key()[5..]);
        let l = level_of(levels, s, i);
        let or = |a: f64, b: f64| if a > 0.0 { a } else { b };
        let vol = or(it.vol * k * k * k, m.vol * u * u * u) / 1e9;
        let weighed = it.kg > 0.0;
        let sum = Sum { n: 1, len: or(it.len * k, m.len * u) / 1e3, area: or(it.area * k * k, m.area * u * u) / 1e6, vol, kg: it.kg, vol_unweighed: if weighed { 0.0 } else { vol }, weighed: weighed as usize };
        let n = *at.entry((key, by_level.then_some(l))).or_insert_with_key(|k| {
            out.push(Row { key: k.0.clone(), kind: it.kind, item, spec, system: system.to_string(), level: k.1, sum: Sum::default(), by_level: BTreeMap::new(), items: vec![] });
            out.len() - 1
        });
        let r = &mut out[n];
        r.sum.take(sum);
        r.by_level.entry(l).or_default().take(sum);
        r.items.push(i as u32);
    }
    let elev = |l: Option<usize>| l.and_then(|l| levels.get(l)).map_or(0.0, |l| l.elev);
    out.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| natural(&a.item, &b.item)).then_with(|| a.system.cmp(&b.system)).then_with(|| natural(&a.spec, &b.spec)).then_with(|| elev(a.level).total_cmp(&elev(b.level))));
    out
}

// ---------------------------------------------------------------------------
// the BOM
// ---------------------------------------------------------------------------

/// Before the key of a quantity that comes from a Navisworks model.
pub const NWD: &str = "nwd|";

/// Before what its price is listed under.
pub const PRICE: &str = "nwd:";

/// After the key of one that was listed for its level only.
const ONE_LEVEL: &str = "|@";

/// Key of the row a quantity in the BOM belongs to, and whether it stands for one level only.
pub fn row_key(q: &CadQty) -> Option<(&str, bool)> {
    let k = q.key.strip_prefix(NWD)?;
    Some(k.strip_suffix(ONE_LEVEL).map_or((k, false), |k| (k, true)))
}

/// "Ducts (NWD)": the category of such a quantity in the BOM.
pub fn bom_category(q: &CadQty) -> Option<String> {
    let kind = row_key(q)?.0.split('|').next()?;
    let name = Kind::ALL.into_iter().find(|k| k.key()[5..] == *kind).map_or("", |k| k.name());
    Some(format!("{name} (NWD)"))
}

/// Two decimals are enough, and 0 is 0.
fn tidy(v: f64) -> f64 {
    (v * 100.0).round() / 100.0 + 0.0
}

impl App {
    /// Quantities of a linked model that are listed in the BOM.
    pub fn nw_saved(&self, link: &str, r: &Row) -> Vec<usize> {
        let v = &self.proj.cad_qty;
        (0..v.len()).filter(|i| v[*i].from == link && row_key(&v[*i]).is_some_and(|k| k.0 == r.key) && r.level.map_or(true, |l| l == v[*i].level)).collect()
    }

    /// List rows in the BOM (one entry for each level) with a unit, name and size, or take
    /// them out.
    pub fn nw_qty_set(&mut self, link: &str, sets: Vec<(Row, Option<(Unit, String, String)>)>) {
        if sets.is_empty() {
            return;
        }
        let mut gone: HashMap<&str, Vec<Option<usize>>> = HashMap::new();
        for (r, _) in &sets {
            gone.entry(&r.key).or_default().push(r.level);
        }
        let v = &mut self.proj.cad_qty;
        v.retain(|q| q.from != link || !row_key(q).and_then(|k| gone.get(k.0)).is_some_and(|l| l.iter().any(|l| l.map_or(true, |l| l == q.level))));
        for (r, to) in &sets {
            let Some((unit, item, spec)) = to else { continue };
            for (l, sum) in &r.by_level {
                let key = format!("{NWD}{}{}", r.key, if r.level.is_some() { ONE_LEVEL } else { "" });
                v.push(CadQty { key, item: item.clone(), spec: spec.clone(), unit: unit.name().into(), qty: tidy(sum.get(*unit)), from: link.to_string(), level: *l, qty_source_id: None });
            }
        }
        self.dirty = true;
        self.changed();
    }

    /// Bring the BOM up to date after the model of a link was read again or got another unit.
    /// Says how many entries changed and how many are gone.
    pub fn nw_qty_renew(&mut self, link: usize) -> (usize, usize) {
        let Some(s) = self.nw.scene(link).cloned() else { return (0, 0) };
        let name = s.link.name.clone();
        if !self.proj.cad_qty.iter().any(|q| q.from == name && q.key.starts_with(NWD)) {
            return (0, 0);
        }
        let now: HashMap<String, Row> = rows(&s, &self.proj.levels, false, false).into_iter().map(|r| (r.key.clone(), r)).collect();
        // the first entry of each row says how it was chosen: unit, name and size
        let mut chosen: Vec<CadQty> = vec![];
        let mut seen: HashSet<(String, Option<usize>)> = HashSet::new();
        let mut before: HashMap<(String, usize), f64> = HashMap::new();
        for q in self.proj.cad_qty.iter().filter(|q| q.from == name && q.key.starts_with(NWD)) {
            before.insert((q.key.clone(), q.level), q.qty);
            if seen.insert((q.key.clone(), row_key(q).is_some_and(|k| k.1).then_some(q.level))) {
                chosen.push(q.clone());
            }
        }
        let (mut other, mut gone) = (0, 0);
        self.proj.cad_qty.retain(|q| q.from != name || !q.key.starts_with(NWD));
        for c in chosen {
            let Some((key, one)) = row_key(&c) else { continue };
            let sums: Vec<(usize, Sum)> = now.get(key).map(|r| r.by_level.iter().filter(|l| !one || *l.0 == c.level).map(|(l, s)| (*l, *s)).collect()).unwrap_or_default();
            let Some(r) = now.get(key).filter(|_| !sums.is_empty()) else {
                gone += 1;
                continue;
            };
            let unit = Unit::of(&c.unit).filter(|u| r.sum.get(*u) > 0.0).unwrap_or(r.unit());
            let had = before.keys().filter(|k| k.0 == c.key).count();
            let mut same = one || had == sums.len();
            for (l, sum) in sums {
                let qty = tidy(sum.get(unit));
                same &= before.get(&(c.key.clone(), l)) == Some(&qty);
                self.proj.cad_qty.push(CadQty { unit: unit.name().into(), qty, level: l, ..c.clone() });
            }
            other += !same as usize;
        }
        if other + gone > 0 {
            self.dirty = true;
            self.changed();
        }
        (other, gone)
    }
}

/// All rows as a table.
pub fn csv(rows: &[Row], levels: &[Level]) -> String {
    let esc = |s: &str| if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() };
    let num = |v: f64| if v > 0.0 { format!("{v:.3}") } else { String::new() };
    let mut out = String::from("\u{FEFF}");
    out += &[t("종류", "Kind"), t("이름", "Name"), t("시스템", "System"), t("규격", "Size"), t("레벨", "Level"), t("개수", "Count"), t("길이 (m)", "Length (m)"), t("면적 (m²)", "Area (m²)"), t("체적 (m³)", "Volume (m³)")].join(",");
    out.push('\n');
    for r in rows {
        for (l, s) in &r.by_level {
            let level = levels.get(*l).map_or("", |l| &l.name);
            out += &[r.kind.name(), &r.item, &r.system, &r.spec, level].iter().map(|c| esc(c)).collect::<Vec<_>>().join(",");
            out += &format!(",{},{},{},{}\n", s.n, num(s.len), num(s.area), num(s.vol));
        }
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn a_floor_and_a_roof_of_one_type_have_prices_of_their_own() {
        let q = |kind: &str| CadQty { key: format!("{NWD}{kind}|Concrete 200||"), item: "Concrete 200".into(), spec: String::new(), unit: "m²".into(), qty: 1.0, from: "a.nwd".into(), level: 0, qty_source_id: None };
        assert_ne!(q("floor").price_key(), q("roof").price_key());
        assert!(q("floor").price_key().starts_with(PRICE));
        // listed for one level only, it is still the same thing
        let mut one = q("floor");
        one.key += ONE_LEVEL;
        assert_eq!(one.price_key(), q("floor").price_key());
        let cad = CadQty { key: "symbol|VAV".into(), ..q("floor") };
        assert_eq!(cad.price_key(), "cad:Concrete 200||m²");
    }

    /// A box from the middle of its bottom end: length along `d`, `w` across, `h` up.
    pub fn block(at: D3, d: D3, side: D3, l: f64, w: f64, h: f64, caps: bool) -> Vec<[D3; 3]> {
        let up = cross(d, side);
        let p = |i: f64, j: f64, k: f64| add(at, add(mul(d, i * l), add(mul(side, j * w), mul(up, k * h))));
        let c = [p(0.0, -0.5, -0.5), p(0.0, 0.5, -0.5), p(0.0, 0.5, 0.5), p(0.0, -0.5, 0.5), p(1.0, -0.5, -0.5), p(1.0, 0.5, -0.5), p(1.0, 0.5, 0.5), p(1.0, -0.5, 0.5)];
        let mut out = vec![];
        let mut quad = |a: usize, b: usize, e: usize, f: usize| out.extend([[c[a], c[b], c[e]], [c[a], c[e], c[f]]]);
        for (a, b) in [(0, 1), (1, 2), (2, 3), (3, 0)] {
            quad(b, a, a + 4, b + 4);
        }
        if caps {
            quad(0, 1, 2, 3);
            quad(7, 6, 5, 4);
        }
        out
    }

    fn tube(at: D3, d: D3, l: f64, r: f64, n: usize) -> Vec<[D3; 3]> {
        let x = unit(cross(d, if d[2].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] }));
        let y = cross(d, x);
        let p = |k: usize, e: f64| {
            let a = k as f64 / n as f64 * std::f64::consts::TAU;
            add(at, add(mul(d, e * l), add(mul(x, a.cos() * r), mul(y, a.sin() * r))))
        };
        (0..n).flat_map(|k| [[p(k, 0.0), p(k + 1, 0.0), p(k + 1, 1.0)], [p(k, 0.0), p(k + 1, 1.0), p(k, 1.0)]]).collect()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6 * b.abs().max(1.0)
    }

    #[test]
    fn a_duct_knows_where_it_runs() {
        let d = unit([3.0, 1.0, 0.0]);
        let s = [-d[1], d[0], 0.0];
        let x = straight(&block([100.0, 50.0, 2800.0], d, s, 4000.0, 600.0, 300.0, false), 0.0, 1.0).unwrap();
        assert!(near(x.len(), 4000.0) && near(x.w, 600.0) && near(x.h, 300.0) && !x.round, "{x:?}");
        assert!(near(x.a[0], 100.0) && near(x.a[1], 50.0) && near(x.a[2], 2800.0), "{x:?}");
        assert!(near(x.skin(), 4000.0 * 1800.0));
    }

    #[test]
    fn a_short_wide_duct_needs_its_length() {
        // wider than it is long: only the length tells which way it runs
        let t = block([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 200.0, 900.0, 400.0, true);
        let x = straight(&t, 200.0, 1.0).unwrap();
        assert!(near(x.len(), 200.0) && near(x.w, 900.0) && near(x.h, 400.0), "{x:?}");
    }

    #[test]
    fn pipes_are_round_and_boxes_are_not() {
        for d in [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], unit([1.0, 2.0, 0.02])] {
            for n in [8, 12, 24, 30] {
                let x = straight(&tube([1.0, 2.0, 3.0], d, 3000.0, 50.0, n), 0.0, 1.0).unwrap();
                assert!(x.round && near(x.len(), 3000.0) && (x.w - 100.0).abs() < 1.0, "{n} {d:?} {x:?}");
            }
        }
        // a square riser turned by 30 degrees
        let a = 30f64.to_radians();
        let x = straight(&block([0.0; 3], [0.0, 0.0, 1.0], [a.cos(), a.sin(), 0.0], 3000.0, 500.0, 500.0, true), 0.0, 1.0).unwrap();
        assert!(!x.round && near(x.w, 500.0) && near(x.h, 500.0) && near(x.len(), 3000.0), "{x:?}");
    }

    #[test]
    fn a_ball_is_not_straight() {
        let mut t = vec![];
        let p = |i: usize, j: usize| {
            let (a, b) = (i as f64 / 12.0 * std::f64::consts::TAU, j as f64 / 8.0 * std::f64::consts::PI);
            [b.sin() * a.cos() * 100.0, b.sin() * a.sin() * 100.0, b.cos() * 100.0]
        };
        for i in 0..12 {
            for j in 0..8 {
                t.extend([[p(i, j), p(i, j + 1), p(i + 1, j + 1)], [p(i, j), p(i + 1, j + 1), p(i + 1, j)]]);
            }
        }
        assert!(straight(&t, 0.0, 1.0).is_none());
        // 96 % of a true ball: the surface is made of flat pieces
        let v = volume(&t);
        assert!((3.7e6..4.19e6).contains(&v), "{v}");
    }

    #[test]
    fn closed_and_flat_things_are_measured() {
        let wall = block([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 5000.0, 200.0, 3000.0, true);
        assert!(near(volume(&wall), 5000.0 * 200.0 * 3000.0));
        let f = facing(&wall);
        assert!(near(f[1].abs(), 1.0));
        assert!(near(one_side(&wall, f), 5000.0 * 3000.0));
        // without its ends, and turned: the same
        let d = unit([2.0, 1.0, 0.0]);
        let open = block([700.0, -30.0, 90.0], d, [-d[1], d[0], 0.0], 5000.0, 200.0, 3000.0, false);
        assert!(near(volume(&open), 5000.0 * 200.0 * 3000.0), "{}", volume(&open));
        assert!(near(one_side(&open, facing(&open)), 5000.0 * 3000.0));
        // a box without its lid, a single sheet and a corner have none
        assert_eq!(volume(&wall[..10]), 0.0);
        assert_eq!(volume(&wall[..2]), 0.0);
        assert_eq!(volume(&wall[..4]), 0.0);
    }

    #[test]
    fn storeys_and_names() {
        let l = |n: &str, e: f32| Level { name: n.into(), elev: e, height: 4000.0 };
        let ls = [l("2F", 4000.0), l("1F", 0.0), l("ceiling", 2700.0), l("RF", 8000.0)];
        assert_eq!(storey_at(&ls, 0.0), 1);
        assert_eq!(storey_at(&ls, 2900.0), 1);
        assert_eq!(storey_at(&ls, 3700.0), 0);
        assert_eq!(storey_at(&ls, -3000.0), 1);
        assert_eq!(storey_at(&ls, 9000.0), 3);
        assert_eq!(natural("Ø50", "Ø100"), Ordering::Less);
        assert_eq!(natural("400×200", "400×50"), Ordering::Greater);
        assert_eq!(natural("a", "a"), Ordering::Equal);
        assert_eq!(stem("WALL_240"), "WALL");
        assert_eq!(stem("Pump (12"), "Pump");
        assert_eq!(size_text(399.6, 200.2, false), "400×200");
        assert_eq!(size_text(101.6, 101.7, true), "Ø102");
    }

    #[test]
    fn plates_are_listed_by_thickness() {
        assert_eq!(plate("PL10*72"), "PL10");
        assert_eq!(plate("PL250*12"), "PL12");
        assert_eq!(plate("10*144"), "PL10");
        assert_eq!(plate("10mm"), "PL10");
        assert_eq!(plate("PL4.5*100"), "PL4.5");
        // other steel keeps its size
        assert_eq!(plate("FB50*6"), "FB50*6");
        assert_eq!(plate("GRT-I32*5*3*995"), "GRT-I32*5*3*995");
        assert_eq!(plate("TREAD-FB25*5*275"), "TREAD-FB25*5*275");
        assert_eq!(plate("10*20*30"), "10*20*30");
    }
}
