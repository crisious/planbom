//! Pictures of models with very many triangles, drawn without the graphics card: a depth
//! buffer, lines where things end or bend, and which thing stands at every point.
//!
//! The work is split into bands of rows, so that several threads can draw at the same time
//! without sharing anything. The web page has one thread and draws one band.

use crate::nwd::{Geos, Rec, RecKind};
use crate::view3d::{Face, V3};
use eframe::egui::Color32;

/// Which rule of the two height ranges a piece follows.
pub const BUILDING: u8 = 0;
pub const SERVICE: u8 = 1;

/// One placed piece of geometry, ready to draw.
#[derive(Clone, Copy, Debug)]
pub struct Part {
    pub rec: u32,
    pub item: u32,
    pub rgba: [u8; 4],
    /// Images of the record's axes, and its origin in mm from the origin of the batch
    pub m: [[f32; 3]; 3],
    pub t: [f32; 3],
    /// BUILDING or SERVICE
    pub class: u8,
}

/// The pieces of one model.
pub struct Batch<'a> {
    pub geos: &'a Geos,
    pub parts: &'a [Part],
    /// Numbers of the pieces to draw
    pub shown: &'a [u32],
    /// Where the origin of the batch stands in the world (mm)
    pub org: [f64; 3],
    /// Things in the picture are numbered from here: `base + item`
    pub base: u32,
    /// Heights that are drawn of the building and of the services in it
    pub slices: [Slice; 2],
    /// The section box (world mm, low and high corner): pieces across it are cut open on
    /// all six sides and closed where they face the viewer. None: only the heights above.
    pub clip: Option<([f32; 3], [f32; 3])>,
}

/// A view without perspective.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eye {
    pub right: V3,
    pub up: V3,
    /// Towards the viewer
    pub dir: V3,
    /// The world point in the middle of the picture
    pub target: V3,
    /// Pixels in one mm
    pub scale: f32,
}

/// The heights (world mm) between which a class is drawn; `lift` puts it in front.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slice {
    pub lo: f32,
    pub hi: f32,
    pub lift: f32,
    pub on: bool,
}

impl Slice {
    pub const ALL: Slice = Slice { lo: f32::MIN, hi: f32::MAX, lift: 0.0, on: true };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Shaded,
    Consistent,
    Hidden,
    Wire,
    /// Black and grey lines on nothing, solid where the cut goes through, services in colour
    Plan,
}

/// Everything that decides how a picture looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub eye: Eye,
    /// Size in pixels
    pub w: usize,
    pub h: usize,
    /// Pixel where the target of the view is
    pub mid: [f32; 2],
    /// Samples per pixel in each direction
    pub ss: usize,
    pub style: Style,
    /// Plans: the building in black instead of grey
    pub dark: bool,
    /// Pieces smaller than this many samples are left out
    pub least: f32,
}

/// What a sample can point to.
#[derive(Clone, Copy, Debug)]
struct Drawn {
    id: u32,
    base: [u8; 3],
    alpha: u8,
    edge: [u8; 3],
    /// Light on a turned-away and on a fully lit surface
    lit: (f32, f32),
    class: u8,
}

/// A corner in the picture: samples from the top left, nearness in mm, two lights and how
/// much it faces the viewer.
#[derive(Clone, Copy, Debug, Default)]
struct Vx {
    x: f32,
    y: f32,
    z: f32,
    a: f32,
    b: f32,
    e: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Mesh,
    Lines,
    Points,
    /// So small that one sample is enough
    Dot,
    /// So thin that a line is enough
    Stick,
    Face,
}

/// A piece that is inside the picture.
#[derive(Clone, Copy)]
struct Job {
    batch: u32,
    part: u32,
    draw: u32,
    a: [[f32; 3]; 3],
    b: [f32; 3],
    y0: i32,
    y1: i32,
    way: Way,
    cut: Option<Cut>,
    /// Cut by the section box (then `cut` is None)
    six: Option<Six>,
}

/// Where a piece is cut by the section box, in mm from the batch's origin; the lids of the
/// sides that face the viewer (at most three).
#[derive(Clone, Copy)]
struct Six {
    lo: [f32; 3],
    hi: [f32; 3],
    lids: [Option<Lid6>; 3],
}

/// A lid on one side of the section box. The point of the lid seen at a sample, and its
/// nearness, are linear in the sample's column and row (centres).
#[derive(Clone, Copy)]
struct Lid6 {
    axis: usize,
    at: f32,
    /// 1 when the part below `at` stays, -1 when the part above it stays
    keep: f32,
    z: [f32; 3],
    p: [[f32; 3]; 3],
}

impl Lid6 {
    #[inline(always)]
    fn near(&self, x: f32, y: f32) -> f32 {
        self.z[0] + self.z[1] * x + self.z[2] * y
    }
    /// Is the point of the lid at a sample inside the other sides of the box?
    #[inline(always)]
    fn inside(&self, x: f32, y: f32, six: &Six) -> bool {
        (0..3).all(|a| {
            if a == self.axis {
                return true;
            }
            let v = self.p[0][a] + self.p[1][a] * x + self.p[2][a] * y;
            v >= six.lo[a] - 0.01 && v <= six.hi[a] + 0.01
        })
    }
}


/// Where a piece is cut open, as heights from the batch's origin.
#[derive(Clone, Copy)]
struct Cut {
    lo: f32,
    hi: f32,
    lid: Option<Lid>,
}

/// The cut that faces the viewer. Solid things get a lid there.
#[derive(Clone, Copy)]
struct Lid {
    at: f32,
    /// 1 when the part below the cut stays, -1 when the part above it stays
    keep: f32,
    /// Nearness at the top of the picture, and its step from row to row
    z: f32,
    dz: f32,
}

/// Light from the upper front left, and a second direction only used to tell surfaces apart:
/// no two of the six main directions look alike under both.
const L1: V3 = V3 { x: -0.3791, y: -0.5587, z: 0.7383 };
const L2: V3 = V3 { x: 0.798, y: -0.5486, z: -0.2494 };

const CUT: u32 = 1 << 16;

#[derive(Default)]
pub struct Frame {
    /// Samples across and down
    w: usize,
    h: usize,
    ss: usize,
    depth: Vec<f32>,
    draw: Vec<u32>,
    /// The two lights in 8 bits each, then flags
    light: Vec<u32>,
    rgb: Vec<[u8; 4]>,
    draws: Vec<Drawn>,
    style: Option<Style>,
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn arr(v: V3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// Rounded up. (The method of f32 is a slow call on older processors.)
#[inline(always)]
fn up(v: f32) -> i32 {
    let i = v as i32;
    i + ((i as f32) < v) as i32
}

#[inline(always)]
fn pack(a: f32, b: f32) -> u32 {
    let f = |v: f32| ((v * 0.5 + 0.5) * 255.0) as u8 as u32;
    f(a) | f(b) << 8
}

/// How many threads may draw.
pub fn threads() -> usize {
    #[cfg(target_arch = "wasm32")]
    return 1;
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 12)
}

/// Do every piece of work, with several threads where there are some.
fn spread<T: Send>(threads: usize, mut work: Vec<T>, f: impl Fn(T) + Sync) {
    #[cfg(not(target_arch = "wasm32"))]
    if threads > 1 && work.len() > 1 {
        work.reverse();
        let n = threads.min(work.len());
        let left = std::sync::Mutex::new(work);
        let run = || loop {
            let Some(w) = left.lock().ok().and_then(|mut l| l.pop()) else { break };
            f(w);
        };
        std::thread::scope(|s| {
            for _ in 1..n {
                s.spawn(run);
            }
            run();
        });
        return;
    }
    let _ = threads;
    for w in work.drain(..) {
        f(w);
    }
}

/// The rows a thread draws.
struct Band<'a> {
    w: i32,
    y0: i32,
    y1: i32,
    depth: &'a mut [f32],
    draw: &'a mut [u32],
    light: &'a mut [u32],
}

/// What is written into the samples of a triangle.
#[derive(Clone, Copy)]
struct Ink {
    draw: u32,
    flags: u32,
}

/// A run of samples inside a triangle.
struct Run {
    /// First sample of the row, and the run from there
    row: usize,
    from: usize,
    to: usize,
    /// Nearness and the two lights at the first sample, and their steps
    z: f32,
    a: f32,
    b: f32,
    dz: f32,
    da: f32,
    db: f32,
}

/// The runs of a triangle in the rows `rows` of a picture `width` wide.
#[inline(always)]
fn runs(width: i32, rows: (i32, i32), v: [&Vx; 3], smooth: bool, mut f: impl FnMut(Run)) {
    let [mut p, mut q, mut r] = v;
    if q.y < p.y {
        std::mem::swap(&mut p, &mut q);
    }
    if r.y < q.y {
        std::mem::swap(&mut q, &mut r);
        if q.y < p.y {
            std::mem::swap(&mut p, &mut q);
        }
    }
    let first = up(p.y - 0.5).max(rows.0);
    let last = up(r.y - 0.5).min(rows.1);
    if first >= last {
        return;
    }
    let (lo, hi) = (p.x.min(q.x).min(r.x), p.x.max(q.x).max(r.x));
    if up(lo - 0.5).max(0) >= up(hi - 0.5).min(width) {
        return;
    }
    // across the widest place, at the middle corner
    let tall = 1.0 / (r.y - p.y);
    let t = (q.y - p.y) * tall;
    let wide = q.x - (p.x + t * (r.x - p.x));
    if wide.abs() < 1e-6 {
        return;
    }
    let one = 1.0 / wide;
    let dz = (q.z - (p.z + t * (r.z - p.z))) * one;
    let (mut da, mut db) = (0.0, 0.0);
    if smooth {
        da = (q.a - (p.a + t * (r.a - p.a))) * one;
        db = (q.b - (p.b + t * (r.b - p.b))) * one;
    }
    let (s1, s2) = (if q.y > p.y { (q.x - p.x) / (q.y - p.y) } else { 0.0 }, if r.y > q.y { (r.x - q.x) / (r.y - q.y) } else { 0.0 });
    for y in first..last {
        let yc = y as f32 + 0.5;
        let t = (yc - p.y) * tall;
        let x0 = p.x + t * (r.x - p.x);
        let x1 = if yc < q.y { p.x + (yc - p.y) * s1 } else { q.x + (yc - q.y) * s2 };
        let (l, h) = if wide > 0.0 { (x0, x1) } else { (x1, x0) };
        let (l, h) = (up(l - 0.5).max(0), up(h - 0.5).min(width));
        if l >= h {
            continue;
        }
        let dx = l as f32 + 0.5 - x0;
        f(Run {
            row: ((y - rows.0) * width) as usize,
            from: l as usize,
            to: h as usize,
            z: p.z + t * (r.z - p.z) + dx * dz,
            a: p.a + t * (r.a - p.a) + dx * da,
            b: p.b + t * (r.b - p.b) + dx * db,
            dz,
            da,
            db,
        });
    }
}

/// 5B-1 (review, must 2): two surfaces nearer than this (mm) are at the same place, as the
/// faces of two walls that meet; the one drawn first keeps the sample. Without it the
/// rounding of the two decided sample by sample, in a pattern of dots. A surface really in
/// front (a pipe on a wall, a plate 1 mm thick) is farther than this from the other.
pub(crate) const SAME_DEPTH_MM: f32 = 0.2;

impl Band<'_> {
    #[inline(always)]
    fn tri(&mut self, v: [&Vx; 3], ink: Ink) {
        let smooth = (v[0].a - v[1].a).abs() + (v[0].a - v[2].a).abs() + (v[0].b - v[1].b).abs() + (v[0].b - v[2].b).abs() > 0.004;
        let flat = pack(v[0].a, v[0].b) | ink.flags;
        runs(self.w, (self.y0, self.y1), v, smooth, |r| {
            let at = r.row + r.from..r.row + r.to;
            let (d, w, n) = (&mut self.depth[at.clone()], &mut self.draw[at.clone()], &mut self.light[at]);
            for (k, ((d, w), n)) in d.iter_mut().zip(w).zip(n).enumerate() {
                let k = k as f32;
                let z = r.z + k * r.dz;
                if z > *d + SAME_DEPTH_MM {
                    *d = z;
                    *w = ink.draw;
                    *n = if smooth { pack(r.a + k * r.da, r.b + k * r.db) | ink.flags } else { flat };
                }
            }
        });
    }

    #[inline(always)]
    fn dot(&mut self, x: f32, y: f32, z: f32, light: u32, draw: u32) {
        let (x, y) = (x.floor(), y.floor());
        if x < 0.0 || y < self.y0 as f32 || x >= self.w as f32 || y >= self.y1 as f32 {
            return;
        }
        let i = ((y as i32 - self.y0) * self.w + x as i32) as usize;
        if z > self.depth[i] {
            self.depth[i] = z;
            self.draw[i] = draw;
            self.light[i] = light;
        }
    }

    fn line(&mut self, p: &Vx, q: &Vx, light: u32, draw: u32) {
        walk(self.w, (self.y0, self.y1), p, q, |x, y, z| self.dot(x, y, z, light, draw));
    }
}

/// The samples along a line, as far as they are in these rows of the picture.
fn walk(width: i32, rows: (i32, i32), p: &Vx, q: &Vx, mut f: impl FnMut(f32, f32, f32)) {
    let (dx, dy) = (q.x - p.x, q.y - p.y);
    let n = dx.abs().max(dy.abs());
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (s, d, lo, hi) in [(p.x, dx, 0.0, width as f32), (p.y, dy, rows.0 as f32, rows.1 as f32)] {
        if d.abs() < 1e-9 {
            if s < lo || s >= hi {
                return;
            }
            continue;
        }
        let (a, b) = ((lo - s) / d, (hi - s) / d);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    if t0 > t1 {
        return;
    }
    if n < 1.0 {
        f(p.x + dx * 0.5, p.y + dy * 0.5, p.z.max(q.z));
        return;
    }
    let step = 1.0 / n;
    for k in (t0 / step).floor() as i64..=(t1 / step).ceil() as i64 {
        let t = (k as f32 * step).min(1.0);
        f(p.x + dx * t, p.y + dy * t, p.z + (q.z - p.z) * t);
    }
}

/// Where the corners of a piece land in the picture.
struct Place {
    a: [[f32; 3]; 3],
    b: [f32; 3],
    /// The lights and the direction to the viewer as the record sees them
    la: [f32; 3],
    lb: [f32; 3],
    le: [f32; 3],
}

impl Place {
    fn new(p: &Part, j: &Job, eye: &Eye) -> Place {
        let [x, y, z] = p.m;
        let n = [cross(y, z), cross(z, x), cross(x, y)];
        let det = dot(x, n[0]);
        let k = det.signum() / det.abs().powf(2.0 / 3.0).max(1e-20) / 127.0;
        let of = |l: V3| {
            let l = arr(l);
            [dot(n[0], l) * k, dot(n[1], l) * k, dot(n[2], l) * k]
        };
        Place { a: j.a, b: j.b, la: of(L1), lb: of(L2), le: of(eye.dir) }
    }

    #[inline(always)]
    fn at(&self, p: &[f32; 3], n: &[i8; 3]) -> Vx {
        let (a, b) = (&self.a, &self.b);
        let f = |r: usize| a[r][0] * p[0] + a[r][1] * p[1] + a[r][2] * p[2] + b[r];
        let n = [n[0] as f32, n[1] as f32, n[2] as f32];
        Vx { x: f(0), y: f(1), z: f(2), a: dot(self.la, n), b: dot(self.lb, n), e: dot(self.le, n) }
    }
}

/// Things used again for every piece.
#[derive(Default)]
struct Scratch {
    v: Vec<Vx>,
    z: Vec<f32>,
    /// For each sample of the band: is a cut piece solid there? (all 0 between two pieces)
    solid: Vec<u8>,
    /// Where the surfaces of a cut piece meet the cut
    seam: Vec<[Vx; 2]>,
    /// Corners in mm from the batch's origin (pieces cut by the section box)
    w: Vec<[f32; 3]>,
}

/// Turn the lights of a triangle to the side that is seen. True when it shows its back.
#[inline(always)]
fn face(v: &mut [Vx; 3], shot: &Shot) -> bool {
    let e = v[0].e + v[1].e + v[2].e;
    if e < -0.02 {
        for c in v {
            c.a = -c.a;
            c.b = -c.b;
        }
        return true;
    }
    if e == 0.0 && v.iter().all(|c| c.a == 0.0 && c.b == 0.0) {
        // no direction stored: take it from the corners
        let k = 1.0 / (shot.eye.scale * shot.ss as f32);
        let p = |c: &Vx| [c.x * k, -c.y * k, c.z];
        let (o, q, r) = (p(&v[0]), p(&v[1]), p(&v[2]));
        let n = cross([q[0] - o[0], q[1] - o[1], q[2] - o[2]], [r[0] - o[0], r[1] - o[1], r[2] - o[2]]);
        let len = dot(n, n).sqrt();
        if len > 0.0 {
            let k = if n[2] < 0.0 { -1.0 } else { 1.0 } / len;
            let w = shot.eye.right * (n[0] * k) + shot.eye.up * (n[1] * k) + shot.eye.dir * (n[2] * k);
            for c in v {
                c.a = w.dot(L1);
                c.b = w.dot(L2);
            }
        }
    }
    false
}

/// Draw one piece into a band; `put` takes the triangles.
fn piece(j: &Job, bt: &Batch, shot: &Shot, s: &mut Scratch, bd: &mut Band, put: &mut dyn FnMut(&mut Band, [&Vx; 3], Ink)) {
    let part = &bt.parts[j.part as usize];
    let rec: &Rec = &bt.geos.recs[part.rec as usize];
    let pl = Place::new(part, j, &shot.eye);
    // a line shows on the surface it lies on
    let near = 0.7 / (shot.eye.scale * shot.ss as f32);
    if matches!(j.way, Way::Dot | Way::Stick) {
        let c = [(rec.lo[0] + rec.hi[0]) * 0.5, (rec.lo[1] + rec.hi[1]) * 0.5, (rec.lo[2] + rec.hi[2]) * 0.5];
        let light = pack(shot.eye.dir.dot(L1), shot.eye.dir.dot(L2));
        let m = pl.at(&c, &[0; 3]);
        if j.way == Way::Dot {
            bd.dot(m.x, m.y, m.z, light, j.draw);
            return;
        }
        // along the longest of the three sides
        let half = |k: usize| (rec.hi[k] - rec.lo[k]) * 0.5;
        let long = |k: usize| (j.a[0][k] * half(k)).hypot(j.a[1][k] * half(k));
        let k = if long(0) >= long(1) && long(0) >= long(2) { 0 } else if long(1) >= long(2) { 1 } else { 2 };
        let d = [j.a[0][k] * half(k), j.a[1][k] * half(k), j.a[2][k] * half(k)];
        let (p, q) = (Vx { x: m.x - d[0], y: m.y - d[1], z: m.z - d[2], ..m }, Vx { x: m.x + d[0], y: m.y + d[1], z: m.z + d[2], ..m });
        let Some(sx) = j.six else {
            bd.line(&p, &q, light, j.draw);
            return;
        };
        // the part of it inside the section box
        let world = |t: f32| {
            let mut r = c;
            r[k] += (2.0 * t - 1.0) * half(k);
            [0, 1, 2].map(|a| part.m[0][a] * r[0] + part.m[1][a] * r[1] + part.m[2][a] * r[2] + part.t[a])
        };
        let Some((t0, t1)) = seg_in_box(world(0.0), world(1.0), &sx) else { return };
        let at = |t: f32| Vx { x: p.x + (q.x - p.x) * t, y: p.y + (q.y - p.y) * t, z: p.z + (q.z - p.z) * t, ..p };
        bd.line(&at(t0), &at(t1), light, j.draw);
        return;
    }
    let (pos, nrm, idx) = (bt.geos.verts(rec), bt.geos.normals(rec), bt.geos.index(rec));
    s.v.clear();
    s.v.extend(pos.iter().zip(nrm).map(|(p, n)| pl.at(p, n)));
    let height = |p: &[f32; 3]| part.m[0][2] * p[0] + part.m[1][2] * p[1] + part.m[2][2] * p[2] + part.t[2];
    if let Some(sx) = j.six {
        let world = |p: &[f32; 3]| [0, 1, 2].map(|a| part.m[0][a] * p[0] + part.m[1][a] * p[1] + part.m[2][a] * p[2] + part.t[a]);
        s.w.clear();
        s.w.extend(pos.iter().map(world));
        let inside = |q: &[f32; 3]| (0..3).all(|a| q[a] >= sx.lo[a] && q[a] <= sx.hi[a]);
        match j.way {
            Way::Mesh => {
                for t in idx.chunks_exact(3) {
                    let k = [t[0] as usize, t[1] as usize, t[2] as usize];
                    if k.iter().any(|k| *k >= s.v.len()) {
                        continue;
                    }
                    let w = [s.w[k[0]], s.w[k[1]], s.w[k[2]]];
                    let (mut out, mut all_in) = (false, true);
                    for a in 0..3 {
                        let (least, most) = (w[0][a].min(w[1][a]).min(w[2][a]), w[0][a].max(w[1][a]).max(w[2][a]));
                        out |= most <= sx.lo[a] || least >= sx.hi[a];
                        all_in &= least >= sx.lo[a] && most <= sx.hi[a];
                    }
                    if out {
                        continue;
                    }
                    let mut c = [s.v[k[0]], s.v[k[1]], s.v[k[2]]];
                    face(&mut c, shot);
                    let ink = Ink { draw: j.draw, flags: 0 };
                    if all_in {
                        put(bd, [&c[0], &c[1], &c[2]], ink);
                        continue;
                    }
                    let mut poly = [(Vx::default(), [0f32; 3]); 10];
                    let n = clip6(&c, &w, &sx, &mut poly);
                    for i in 2..n {
                        put(bd, [&poly[0].0, &poly[i - 1].0, &poly[i].0], ink);
                    }
                }
                for lid in sx.lids.iter().flatten() {
                    close6(lid, &sx, idx, s, bd, j.draw, shot);
                }
            }
            Way::Lines => {
                let light = pack(shot.eye.dir.dot(L1), shot.eye.dir.dot(L2));
                for t in idx.chunks_exact(2) {
                    let (a, b) = (t[0] as usize, t[1] as usize);
                    let (Some(p), Some(q)) = (s.v.get(a), s.v.get(b)) else { continue };
                    // the part of the line inside the box
                    let Some((t0, t1)) = seg_in_box(s.w[a], s.w[b], &sx) else { continue };
                    let at = |t: f32| Vx { x: p.x + (q.x - p.x) * t, y: p.y + (q.y - p.y) * t, z: p.z + (q.z - p.z) * t + near, ..*p };
                    bd.line(&at(t0), &at(t1), light, j.draw);
                }
            }
            _ => {
                let light = pack(shot.eye.dir.dot(L1), shot.eye.dir.dot(L2));
                for (v, w) in s.v.iter().zip(&s.w) {
                    if inside(w) {
                        bd.dot(v.x, v.y, v.z + near, light, j.draw);
                    }
                }
            }
        }
        return;
    }
    match j.way {
        Way::Mesh => {
            let v = &s.v;
            let Some(Cut { lo, hi, lid }) = j.cut else {
                for t in idx.chunks_exact(3) {
                    let (Some(p), Some(q), Some(r)) = (v.get(t[0] as usize), v.get(t[1] as usize), v.get(t[2] as usize)) else { continue };
                    // most triangles of a big model are elsewhere or smaller than a sample
                    if up(p.y.min(q.y).min(r.y) - 0.5).max(bd.y0) >= up(p.y.max(q.y).max(r.y) - 0.5).min(bd.y1) {
                        continue;
                    }
                    let mut c = [*p, *q, *r];
                    face(&mut c, shot);
                    put(bd, [&c[0], &c[1], &c[2]], Ink { draw: j.draw, flags: 0 });
                }
                return;
            };
            s.z.clear();
            s.z.extend(pos.iter().map(height));
            for t in idx.chunks_exact(3) {
                let k = [t[0] as usize, t[1] as usize, t[2] as usize];
                if k.iter().any(|k| *k >= v.len()) {
                    continue;
                }
                let z = [s.z[k[0]], s.z[k[1]], s.z[k[2]]];
                let (least, most) = (z[0].min(z[1]).min(z[2]), z[0].max(z[1]).max(z[2]));
                if least >= hi || most <= lo {
                    continue;
                }
                let mut c = [v[k[0]], v[k[1]], v[k[2]]];
                face(&mut c, shot);
                let ink = Ink { draw: j.draw, flags: 0 };
                if least >= lo && most <= hi {
                    put(bd, [&c[0], &c[1], &c[2]], ink);
                    continue;
                }
                let mut poly = [(Vx::default(), 0.0f32); 10];
                let n = clip(&c, &z, &[(lo, 1.0), (hi, -1.0)], &mut poly);
                for i in 2..n {
                    put(bd, [&poly[0].0, &poly[i - 1].0, &poly[i].0], ink);
                }
            }
            if let Some(lid) = lid {
                close(&lid, idx, s, bd, j.draw, shot);
            }
        }
        Way::Lines => {
            let light = pack(shot.eye.dir.dot(L1), shot.eye.dir.dot(L2));
            for t in idx.chunks_exact(2) {
                let (a, b) = (t[0] as usize, t[1] as usize);
                let (Some(p), Some(q)) = (s.v.get(a), s.v.get(b)) else { continue };
                if let Some(Cut { lo, hi, .. }) = j.cut {
                    let z = (height(&pos[a]) + height(&pos[b])) * 0.5;
                    if z < lo || z > hi {
                        continue;
                    }
                }
                let (p, q) = (Vx { z: p.z + near, ..*p }, Vx { z: q.z + near, ..*q });
                bd.line(&p, &q, light, j.draw);
            }
        }
        _ => {
            let light = pack(shot.eye.dir.dot(L1), shot.eye.dir.dot(L2));
            for v in &s.v {
                bd.dot(v.x, v.y, v.z + near, light, j.draw);
            }
        }
    }
}

/// The part t0..t1 (of 0..1) of the line wa..wb inside the box, if any.
fn seg_in_box(wa: [f32; 3], wb: [f32; 3], sx: &Six) -> Option<(f32, f32)> {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for ax in 0..3 {
        let d = wb[ax] - wa[ax];
        if d.abs() < 1e-9 {
            if wa[ax] < sx.lo[ax] || wa[ax] > sx.hi[ax] {
                return None;
            }
            continue;
        }
        let (u, v) = ((sx.lo[ax] - wa[ax]) / d, (sx.hi[ax] - wa[ax]) / d);
        t0 = t0.max(u.min(v));
        t1 = t1.min(u.max(v));
    }
    (t0 < t1).then_some((t0, t1))
}

/// Close a piece that is cut open. A sample is inside the solid when an odd number of its
/// surfaces lies behind the cut; where the solid is thinner than a sample, or only a sheet,
/// the line of the cut is drawn instead.
fn close(lid: &Lid, idx: &[u32], s: &mut Scratch, bd: &mut Band, draw: u32, shot: &Shot) {
    let Scratch { v, z, solid, seam, .. } = s;
    let (w, rows) = (bd.w, (bd.y0, bd.y1));
    solid.resize(bd.depth.len(), 0);
    seam.clear();
    let (mut left, mut right, mut top, mut end) = (w as usize, 0, usize::MAX, 0);
    let mut count = |p: &Vx, q: &Vx, r: &Vx| {
        runs(w, rows, [p, q, r], false, |r| {
            solid[r.row + r.from..r.row + r.to].iter_mut().for_each(|s| *s ^= 1);
            (left, right) = (left.min(r.from), right.max(r.to));
            (top, end) = (top.min(r.row), end.max(r.row + w as usize));
        });
    };
    for t in idx.chunks_exact(3) {
        let k = [t[0] as usize, t[1] as usize, t[2] as usize];
        if k.iter().any(|k| *k >= v.len()) {
            continue;
        }
        let d = k.map(|k| (lid.at - z[k]) * lid.keep);
        if d[0] < 0.0 && d[1] < 0.0 && d[2] < 0.0 {
            continue;
        }
        let c = k.map(|k| v[k]);
        if d[0] >= 0.0 && d[1] >= 0.0 && d[2] >= 0.0 {
            count(&c[0], &c[1], &c[2]);
            continue;
        }
        let mut poly = [(Vx::default(), 0.0f32); 10];
        let n = clip(&c, &d, &[(0.0, 1.0)], &mut poly);
        for i in 2..n {
            count(&poly[0].0, &poly[i - 1].0, &poly[i].0);
        }
        // the two corners on the cut are next to each other

        if let Some(i) = (0..n).find(|i| poly[*i].1 == 0.0 && poly[(i + 1) % n].1 == 0.0) {
            seam.push([poly[i].0, poly[(i + 1) % n].0]);
        }
    }
    let light = pack(L1.z * lid.keep, L2.z * lid.keep) | CUT;
    let wide = w as usize;
    let near = |row: usize| lid.z + (row as f32 + 0.5) * lid.dz;
    for at in (top.min(end)..end).step_by(wide) {
        let z = near(at / wide + bd.y0 as usize);
        for i in at + left..at + right.max(left) {
            if solid[i] != 0 && z > bd.depth[i] {
                bd.depth[i] = z;
                bd.draw[i] = draw;
                bd.light[i] = light;
            }
        }
    }
    for [p, q] in seam.iter() {
        walk(w, rows, p, q, |x, y, _| {
            let (x, y) = (x.floor() as i32, y.floor() as i32 - rows.0);
            if x < 0 || x >= w || y < 0 || y >= rows.1 - rows.0 {
                return;
            }
            let i = (y * w + x) as usize;
            let there = |ok: bool, i: usize| ok && solid[i] != 0;
            if solid[i] != 0 || there(x > 0, i.wrapping_sub(1)) || there(x + 1 < w, i + 1) || there(y > 0, i.wrapping_sub(wide)) || there(y + 1 < rows.1 - rows.0, i + wide) {
                return;
            }
            let z = near((y + rows.0) as usize);
            // as wide as the other lines
            for i in [i, i + 1, i + wide, i + wide + 1].into_iter().take(if shot.ss > 1 { 4 } else { 1 }) {
                if i < bd.depth.len() && z > bd.depth[i] {
                    bd.depth[i] = z;
                    bd.draw[i] = draw;
                    bd.light[i] = light;
                }
            }
        });
    }
    for at in (top.min(end)..end).step_by(wide) {
        solid[at + left..at + right.max(left)].fill(0);
    }
}

/// Close a piece cut by the section box on one side that faces the viewer, as `close` does
/// for a height: the samples where an odd number of its surfaces lies behind the cut, as far
/// as the lid there is inside the other sides of the box.
fn close6(lid: &Lid6, sx: &Six, idx: &[u32], s: &mut Scratch, bd: &mut Band, draw: u32, shot: &Shot) {
    let Scratch { v, solid, seam, w: wv, .. } = s;
    let (w, rows) = (bd.w, (bd.y0, bd.y1));
    solid.resize(bd.depth.len(), 0);
    seam.clear();
    let (mut left, mut right, mut top, mut end) = (w as usize, 0, usize::MAX, 0);
    let mut count = |p: &Vx, q: &Vx, r: &Vx| {
        runs(w, rows, [p, q, r], false, |r| {
            solid[r.row + r.from..r.row + r.to].iter_mut().for_each(|s| *s ^= 1);
            (left, right) = (left.min(r.from), right.max(r.to));
            (top, end) = (top.min(r.row), end.max(r.row + w as usize));
        });
    };
    for t in idx.chunks_exact(3) {
        let k = [t[0] as usize, t[1] as usize, t[2] as usize];
        if k.iter().any(|k| *k >= v.len()) {
            continue;
        }
        let d = k.map(|k| (lid.at - wv[k][lid.axis]) * lid.keep);
        if d[0] < 0.0 && d[1] < 0.0 && d[2] < 0.0 {
            continue;
        }
        let c = k.map(|k| v[k]);
        if d[0] >= 0.0 && d[1] >= 0.0 && d[2] >= 0.0 {
            count(&c[0], &c[1], &c[2]);
            continue;
        }
        let mut poly = [(Vx::default(), 0.0f32); 10];
        let n = clip(&c, &d, &[(0.0, 1.0)], &mut poly);
        for i in 2..n {
            count(&poly[0].0, &poly[i - 1].0, &poly[i].0);
        }
        if let Some(i) = (0..n).find(|i| poly[*i].1 == 0.0 && poly[(i + 1) % n].1 == 0.0) {
            seam.push([poly[i].0, poly[(i + 1) % n].0]);
        }
    }
    let la = [L1.x, L1.y, L1.z][lid.axis] * lid.keep;
    let lb = [L2.x, L2.y, L2.z][lid.axis] * lid.keep;
    let light = pack(la, lb) | CUT;
    let wide = w as usize;
    for at in (top.min(end)..end).step_by(wide) {
        let y = (at / wide) as f32 + bd.y0 as f32 + 0.5;
        for i in at + left..at + right.max(left) {
            if solid[i] == 0 {
                continue;
            }
            let x = (i - at) as f32 + 0.5;
            let z = lid.near(x, y);
            if z > bd.depth[i] && lid.inside(x, y, sx) {
                bd.depth[i] = z;
                bd.draw[i] = draw;
                bd.light[i] = light;
            }
        }
    }
    for [p, q] in seam.iter() {
        walk(w, rows, p, q, |x, y, _| {
            let (x, y) = (x.floor() as i32, y.floor() as i32 - rows.0);
            if x < 0 || x >= w || y < 0 || y >= rows.1 - rows.0 {
                return;
            }
            let i = (y * w + x) as usize;
            let there = |ok: bool, i: usize| ok && solid[i] != 0;
            if solid[i] != 0 || there(x > 0, i.wrapping_sub(1)) || there(x + 1 < w, i + 1) || there(y > 0, i.wrapping_sub(wide)) || there(y + 1 < rows.1 - rows.0, i + wide) {
                return;
            }
            let (fx, fy) = (x as f32 + 0.5, (y + rows.0) as f32 + 0.5);
            if !lid.inside(fx, fy, sx) {
                return;
            }
            let z = lid.near(fx, fy);
            for i in [i, i + 1, i + wide, i + wide + 1].into_iter().take(if shot.ss > 1 { 4 } else { 1 }) {
                if i < bd.depth.len() && z > bd.depth[i] {
                    bd.depth[i] = z;
                    bd.draw[i] = draw;
                    bd.light[i] = light;
                }
            }
        });
    }
    for at in (top.min(end)..end).step_by(wide) {
        solid[at + left..at + right.max(left)].fill(0);
    }
}

/// The part of a triangle inside the section box. A triangle cut by n sides of a box has at
/// most 3 + n corners: 9 for all six.
fn clip6(c: &[Vx; 3], w: &[[f32; 3]; 3], sx: &Six, out: &mut [(Vx, [f32; 3]); 10]) -> usize {
    let mut buf = [(Vx::default(), [0f32; 3]); 10];
    let mut n = 3;
    for k in 0..3 {
        out[k] = (c[k], w[k]);
    }
    for ax in 0..3 {
        for (limit, sign) in [(sx.lo[ax], 1.0f32), (sx.hi[ax], -1.0)] {
            if out[..n].iter().all(|p| (p.1[ax] - limit) * sign >= 0.0) {
                continue;
            }
            buf[..n].copy_from_slice(&out[..n]);
            let mut m = 0;
            for i in 0..n {
                let (p, q) = (buf[i], buf[(i + 1) % n]);
                let (dp, dq) = ((p.1[ax] - limit) * sign, (q.1[ax] - limit) * sign);
                if dp >= 0.0 {
                    debug_assert!(m < 10, "a triangle cut by a box has at most 9 corners");
                    if m < 10 {
                        out[m] = p;
                        m += 1;
                    }
                }
                if (dp >= 0.0) != (dq >= 0.0) {
                    // always from the same side, so that neighbours get the same point
                    let ((a, da), (b, db)) = if dp < dq { ((p, dp), (q, dq)) } else { ((q, dq), (p, dp)) };
                    let t = da / (da - db);
                    let f = |x: f32, y: f32| x + (y - x) * t;
                    let mut wq = [f(a.1[0], b.1[0]), f(a.1[1], b.1[1]), f(a.1[2], b.1[2])];
                    wq[ax] = limit;
                    debug_assert!(m < 10, "a triangle cut by a box has at most 9 corners");
                    if m < 10 {
                        out[m] = (Vx { x: f(a.0.x, b.0.x), y: f(a.0.y, b.0.y), z: f(a.0.z, b.0.z), a: f(a.0.a, b.0.a), b: f(a.0.b, b.0.b), e: f(a.0.e, b.0.e) }, wq);
                        m += 1;
                    }
                }
            }
            n = m;
            if n < 3 {
                return 0;
            }
        }
    }
    n
}

/// The part of a triangle on the right side of some heights.
fn clip(c: &[Vx; 3], z: &[f32; 3], limits: &[(f32, f32)], out: &mut [(Vx, f32); 10]) -> usize {
    let mut buf = [(Vx::default(), 0.0f32); 10];
    let mut n = 3;
    for k in 0..3 {
        out[k] = (c[k], z[k]);
    }
    for &(limit, sign) in limits {
        buf[..n].copy_from_slice(&out[..n]);
        let mut m = 0;
        for i in 0..n {
            let (p, q) = (buf[i], buf[(i + 1) % n]);
            let (dp, dq) = ((p.1 - limit) * sign, (q.1 - limit) * sign);
            debug_assert!(m < 10 || dp < 0.0, "corners lost in clip");
            if dp >= 0.0 && m < 10 {
                out[m] = p;
                m += 1;
            }
            if (dp >= 0.0) != (dq >= 0.0) && m < 10 {
                // always from the same side, so that neighbours get the same point
                let ((a, da), (b, db)) = if dp < dq { ((p.0, dp), (q.0, dq)) } else { ((q.0, dq), (p.0, dp)) };
                let t = da / (da - db);
                let f = |a: f32, b: f32| a + (b - a) * t;
                out[m] = (Vx { x: f(a.x, b.x), y: f(a.y, b.y), z: f(a.z, b.z), a: f(a.a, b.a), b: f(a.b, b.b), e: f(a.e, b.e) }, limit);
                m += 1;
            }
        }
        n = m;
        if n < 3 {
            return 0;
        }
    }
    n
}

/// Colours of a thing: its outline and the light it takes.
fn drawn(id: u32, rgb: [u8; 3], alpha: u8, edge: Option<[u8; 3]>, class: u8) -> Drawn {
    let luma = (rgb[0] as f32 * 0.3 + rgb[1] as f32 * 0.59 + rgb[2] as f32 * 0.11) / 255.0;
    // light surfaces stay light (the outlines carry the shape), coloured ones look more solid
    let lit = if luma > 0.85 { (0.90, 1.0) } else { (0.60, 1.0) };
    let dark = |v: u8| (v as f32 * if luma > 0.6 { 0.5 } else { 0.38 }) as u8;
    Drawn { id, base: rgb, alpha, edge: edge.unwrap_or([dark(rgb[0]), dark(rgb[1]), dark(rgb[2])]), lit, class }
}

fn shaded(c: [u8; 3], k: f32) -> [u8; 3] {
    let f = |v: u8| (v as f32 * k + 0.5) as u8;
    [f(c[0]), f(c[1]), f(c[2])]
}

fn blend(a: [u8; 3], b: [u8; 3], k: f32) -> [u8; 3] {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k + 0.5) as u8;
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2])]
}

/// Colour of a surface, premultiplied.
#[inline(always)]
fn surface(d: &Drawn, light: u32, style: Style, dark: bool) -> [u8; 4] {
    let solid = |c: [u8; 3]| [c[0], c[1], c[2], 255];
    let glow = ((light & 255) as f32 / 255.0 * 2.0 - 1.0).max(0.0);
    let cut = light & CUT != 0;
    match style {
        Style::Shaded => {
            let k = d.lit.0 + (d.lit.1 - d.lit.0) * glow;
            solid(if cut { shaded(d.base, 0.62) } else { shaded(d.base, k) })
        }
        Style::Consistent => solid(if cut { shaded(d.base, 0.72) } else { d.base }),
        Style::Hidden => solid(if cut { [0x9A; 3] } else { [255; 3] }),
        Style::Wire => [0; 4],
        Style::Plan => {
            if d.class == SERVICE {
                let c = blend(d.base, [255; 3], 0.45);
                let a = 0.72;
                [(c[0] as f32 * a) as u8, (c[1] as f32 * a) as u8, (c[2] as f32 * a) as u8, (255.0 * a) as u8]
            } else if cut {
                solid(if dark { [0xC8; 3] } else { [0xDC; 3] })
            } else {
                [0; 4]
            }
        }
    }
}

#[inline(always)]
fn edge_of(d: &Drawn, light: u32, outline: bool, style: Style, dark: bool) -> ([u8; 3], f32) {
    match style {
        Style::Hidden | Style::Wire => ([0x30; 3], if outline { 1.0 } else { 0.8 }),
        Style::Plan if d.class == SERVICE => (d.edge, 1.0),
        Style::Plan if light & CUT != 0 => (if dark { [0x10; 3] } else { [0x70; 3] }, 1.0),
        Style::Plan if dark => ([0x40; 3], if outline { 0.9 } else { 0.6 }),
        Style::Plan => ([0x9A; 3], if outline { 0.9 } else { 0.6 }),
        _ => (d.edge, if outline { 0.8 } else { 0.55 }),
    }
}

impl Frame {
    /// Draw a picture. The things in `faces` get the ids `FACES + number`.
    pub fn draw(&mut self, batches: &[Batch], faces: &[Face], shot: &Shot, threads: usize) {
        let (w, h) = (shot.w * shot.ss, shot.h * shot.ss);
        self.w = w;
        self.h = h;
        self.ss = shot.ss;
        self.style = Some(shot.style);
        self.draws.clear();
        self.draws.push(Drawn { id: 0, base: [0; 3], alpha: 0, edge: [0; 3], lit: (1.0, 1.0), class: 0 });
        let n = w * h;
        for v in [&mut self.draw, &mut self.light] {
            v.resize(n, 0);
        }
        self.depth.resize(n, f32::MIN);
        self.rgb.resize(n, [0; 4]);
        if n == 0 {
            return;
        }

        // what is inside the picture
        let mut jobs = vec![];
        let mut clear = vec![];
        for (bi, b) in batches.iter().enumerate() {
            self.find(bi, b, shot, &mut jobs, &mut clear);
        }
        let flat = self.faces(faces, shot, &mut jobs, &mut clear);

        // rows for each thread
        let bands = if threads <= 1 { 1 } else { (threads * 4).min(h.div_ceil(16)).max(1) };
        let tall = h.div_ceil(bands);
        let sort = |jobs: &[Job]| {
            let mut lists: Vec<Vec<u32>> = vec![vec![]; h.div_ceil(tall)];
            for (i, j) in jobs.iter().enumerate() {
                let (a, b) = (j.y0.max(0) as usize / tall, (j.y1.max(1) as usize - 1).min(h - 1) / tall);
                for l in &mut lists[a..=b] {
                    l.push(i as u32);
                }
            }
            lists
        };
        let Frame { depth, draw, light, rgb, draws, .. } = self;
        let draws: &[Drawn] = draws;

        // solid things
        let lists = sort(&jobs);
        let work: Vec<_> = depth.chunks_mut(tall * w).zip(draw.chunks_mut(tall * w)).zip(light.chunks_mut(tall * w)).zip(&lists).enumerate().collect();
        spread(threads, work, |(i, (((depth, draw), light), list))| {
            depth.fill(f32::MIN);
            draw.fill(0);
            light.fill(0);
            let y0 = i * tall;
            let mut bd = Band { w: w as i32, y0: y0 as i32, y1: (y0 + depth.len() / w) as i32, depth, draw, light };
            let mut s = Scratch::default();
            for j in list {
                let j = &jobs[*j as usize];
                if j.way == Way::Face {
                    let (v, flags) = &flat[j.part as usize];
                    let ink = Ink { draw: j.draw, flags: *flags };
                    for k in 2..v.len() {
                        bd.tri([&v[0], &v[k - 1], &v[k]], ink);
                    }
                    continue;
                }
                piece(j, &batches[j.batch as usize], shot, &mut s, &mut bd, &mut |b, v, ink| b.tri(v, ink));
            }
        });

        // colours, and lines where things end or bend
        let (d, dr, li): (&[f32], &[u32], &[u32]) = (depth, draw, light);
        let work: Vec<_> = rgb.chunks_mut(tall * w).enumerate().collect();
        spread(threads, work, |(i, out)| {
            for (k, row) in out.chunks_mut(w).enumerate() {
                colour_row(d, dr, li, draws, w, h, i * tall + k, shot, row);
            }
        });

        // things one can see through, from the back to the front
        if !clear.is_empty() && shot.style != Style::Wire {
            clear.sort_by(|a: &Job, b: &Job| a.b[2].total_cmp(&b.b[2]));
            let lists = sort(&clear);
            let work: Vec<_> = depth.chunks_mut(tall * w).zip(draw.chunks_mut(tall * w)).zip(light.chunks_mut(tall * w)).zip(rgb.chunks_mut(tall * w)).zip(&lists).enumerate().collect();
            spread(threads, work, |(i, ((((depth, draw), light), rgb), list))| {
                let y0 = i * tall;
                let mut bd = Band { w: w as i32, y0: y0 as i32, y1: (y0 + depth.len() / w) as i32, depth, draw, light };
                let mut s = Scratch::default();
                let mut glass = |bd: &mut Band, v: [&Vx; 3], ink: Ink| {
                    let what = &draws[ink.draw as usize];
                    let light = pack(v[0].a, v[0].b) | ink.flags;
                    let c = surface(what, light, shot.style, shot.dark);
                    let k = what.alpha as f32 / 255.0;
                    runs(bd.w, (bd.y0, bd.y1), v, false, |r| {
                        for x in r.from..r.to {
                            let i = r.row + x;
                            if r.z + (x - r.from) as f32 * r.dz > bd.depth[i] {
                                let o = rgb[i];
                                let f = |a: u8, b: u8| (a as f32 * (1.0 - k) + b as f32 * k) as u8;
                                rgb[i] = [f(o[0], c[0]), f(o[1], c[1]), f(o[2], c[2]), f(o[3], c[3])];
                                bd.draw[i] = ink.draw;
                            }
                        }
                    });
                };
                for j in list {
                    let j = &clear[*j as usize];
                    if j.way == Way::Face {
                        let (v, flags) = &flat[j.part as usize];
                        for k in 2..v.len() {
                            glass(&mut bd, [&v[0], &v[k - 1], &v[k]], Ink { draw: j.draw, flags: *flags });
                        }
                        continue;
                    }
                    piece(j, &batches[j.batch as usize], shot, &mut s, &mut bd, &mut glass);
                }
            });
        }
    }

    /// The pieces of a batch that are inside the picture.
    fn find(&mut self, bi: usize, b: &Batch, shot: &Shot, jobs: &mut Vec<Job>, clear: &mut Vec<Job>) {
        let k = shot.eye.scale * shot.ss as f32;
        let e = &shot.eye;
        // rows of the view: across, down, towards the viewer
        let rows = [arr(e.right * k), arr(e.up * -k), arr(e.dir)];
        let off = [b.org[0] - e.target.x as f64, b.org[1] - e.target.y as f64, b.org[2] - e.target.z as f64];
        let mid = [shot.mid[0] as f64 * shot.ss as f64, shot.mid[1] as f64 * shot.ss as f64, 0.0];
        let base: Vec<f32> = (0..3).map(|r| ((0..3).map(|a| rows[r][a] as f64 * off[a]).sum::<f64>() + mid[r]) as f32).collect();
        let (w, h) = (self.w as f32, self.h as f32);
        for &pi in b.shown {
            let Some(p) = b.parts.get(pi as usize) else { continue };
            let r = &b.geos.recs[p.rec as usize];
            if r.kind == RecKind::None || r.vn == 0 {
                continue;
            }
            let sl = &b.slices[(p.class & 1) as usize];
            if !sl.on {
                continue;
            }
            let c = [(r.lo[0] + r.hi[0]) * 0.5, (r.lo[1] + r.hi[1]) * 0.5, (r.lo[2] + r.hi[2]) * 0.5];
            let s = [(r.hi[0] - r.lo[0]) * 0.5, (r.hi[1] - r.lo[1]) * 0.5, (r.hi[2] - r.lo[2]) * 0.5];
            let mut a = [[0f32; 3]; 3];
            let mut o = [0f32; 3];
            for i in 0..3 {
                for j in 0..3 {
                    a[i][j] = dot(rows[i], p.m[j]);
                }
                o[i] = dot(rows[i], p.t) + base[i];
            }
            let mx = dot(a[0], c) + o[0];
            let ex = (a[0][0] * s[0]).abs() + (a[0][1] * s[1]).abs() + (a[0][2] * s[2]).abs();
            if mx + ex < 0.0 || mx - ex > w {
                continue;
            }
            let my = dot(a[1], c) + o[1];
            let ey = (a[1][0] * s[0]).abs() + (a[1][1] * s[1]).abs() + (a[1][2] * s[2]).abs();
            if my + ey < 0.0 || my - ey > h {
                continue;
            }
            let size = 2.0 * ex.max(ey);
            if size < shot.least {
                continue;
            }
            // the section box, with the heights in it
            let mut six = None;
            let mut mid_at = [0f32; 3];
            if let Some((blo, bhi)) = b.clip {
                let (wl, wh) = ([blo[0], blo[1], blo[2].max(sl.lo)], [bhi[0], bhi[1], bhi[2].min(sl.hi)]);
                let lo: [f32; 3] = [0, 1, 2].map(|a| (wl[a] as f64 - b.org[a]) as f32);
                let hi: [f32; 3] = [0, 1, 2].map(|a| (wh[a] as f64 - b.org[a]) as f32);
                let (mut outside, mut across) = (false, false);
                let mut ends = [(false, false); 3];
                for ax in 0..3 {
                    let cc = p.m[0][ax] * c[0] + p.m[1][ax] * c[1] + p.m[2][ax] * c[2] + p.t[ax];
                    let ee = (p.m[0][ax] * s[0]).abs() + (p.m[1][ax] * s[1]).abs() + (p.m[2][ax] * s[2]).abs();
                    mid_at[ax] = cc;
                    outside |= cc + ee <= lo[ax] || cc - ee >= hi[ax];
                    ends[ax] = (cc - ee < lo[ax], cc + ee > hi[ax]);
                    across |= ends[ax].0 || ends[ax].1;
                }
                if outside {
                    continue;
                }
                if across {
                    let mut lids = [None; 3];
                    let kk = k as f64;
                    for (ax, lid) in lids.iter_mut().enumerate() {
                        let (dr, ur, rr) = (arr(e.dir)[ax] as f64, arr(e.up)[ax] as f64, arr(e.right)[ax] as f64);
                        // the side that faces the viewer: high when the view looks from above it
                        let (side, keep) = if dr > 0.0 { (ends[ax].1, 1.0) } else { (ends[ax].0, -1.0) };
                        if !side || dr.abs() <= 0.01 {
                            continue;
                        }
                        let at = if keep > 0.0 { hi[ax] } else { lo[ax] };
                        let aw = at as f64 + b.org[ax];
                        let tgt = [e.target.x as f64, e.target.y as f64, e.target.z as f64];
                        let cst = (aw - tgt[ax] + rr * mid[0] / kk - ur * mid[1] / kk) / dr;
                        let (bx, by) = (-rr / kk / dr, ur / kk / dr);
                        let (rv, uv, dv) = (arr(e.right), arr(e.up), arr(e.dir));
                        let p0: [f32; 3] = [0, 1, 2].map(|q| (tgt[q] - b.org[q] - rv[q] as f64 * mid[0] / kk + uv[q] as f64 * mid[1] / kk + dv[q] as f64 * cst) as f32);
                        let px: [f32; 3] = [0, 1, 2].map(|q| (rv[q] as f64 / kk + dv[q] as f64 * bx) as f32);
                        let py: [f32; 3] = [0, 1, 2].map(|q| (-uv[q] as f64 / kk + dv[q] as f64 * by) as f32);
                        *lid = Some(Lid6 { axis: ax, at, keep, z: [(cst + sl.lift as f64) as f32, bx as f32, by as f32], p: [p0, px, py] });
                    }
                    six = Some(Six { lo, hi, lids });
                }
            }
            // heights
            let mut cut = None;
            if b.clip.is_none() && (sl.lo > f32::MIN || sl.hi < f32::MAX) {
                let mz = p.m[0][2] * c[0] + p.m[1][2] * c[1] + p.m[2][2] * c[2] + p.t[2];
                let ez = (p.m[0][2] * s[0]).abs() + (p.m[1][2] * s[1]).abs() + (p.m[2][2] * s[2]).abs();
                let (lo, hi) = ((sl.lo as f64 - b.org[2]) as f32, (sl.hi as f64 - b.org[2]) as f32);
                if mz + ez <= lo || mz - ez >= hi {
                    continue;
                }
                if mz - ez < lo || mz + ez > hi {
                    let up = e.dir.z > 0.0;
                    let (at, keep) = if up { (hi, 1.0) } else { (lo, -1.0) };
                    let open = if up { mz + ez > hi } else { mz - ez < lo };
                    let lid = (open && e.dir.z.abs() > 0.01).then(|| {
                        // the nearness of the points at that height
                        let one = 1.0 / e.dir.z;
                        let h = (at as f64 + b.org[2] - e.target.z as f64) as f32;
                        Lid { at, keep, z: (h - e.up.z * mid[1] as f32 / k) * one + sl.lift, dz: e.up.z / k * one }
                    });
                    cut = Some(Cut { lo, hi, lid });
                }
            }
            o[2] += sl.lift;
            let mut way = match r.kind {
                RecKind::Tri => Way::Mesh,
                RecKind::Line => Way::Lines,
                _ => Way::Points,
            };
            let mut reach = ey;
            if way == Way::Mesh && cut.is_none() {
                let mut l = [0f32; 3];
                for k in 0..3 {
                    l[k] = 2.0 * (a[0][k] * s[k]).hypot(a[1][k] * s[k]);
                }
                let long = l[0].max(l[1]).max(l[2]);
                let second = if long == l[0] { l[1].max(l[2]) } else if long == l[1] { l[0].max(l[2]) } else { l[0].max(l[1]) };
                if let Some(sx) = six.filter(|_| second < 1.0) {
                    if long < 1.0 {
                        // a piece smaller than a sample is in or out by its middle
                        if (0..3).any(|ax| mid_at[ax] < sx.lo[ax] || mid_at[ax] > sx.hi[ax]) {
                            continue;
                        }
                        six = None;
                    } else {
                        // 5B-1 (review, must 3): a thin one is drawn as a line, and the line
                        // is cut where it leaves the box
                        way = Way::Stick;
                        reach += 1.0;
                    }
                }
            }
            if way == Way::Mesh && cut.is_none() && six.is_none() {
                let mut l = [0f32; 3];
                for k in 0..3 {
                    l[k] = 2.0 * (a[0][k] * s[k]).hypot(a[1][k] * s[k]);
                }
                let long = l[0].max(l[1]).max(l[2]);
                let second = if long == l[0] { l[1].max(l[2]) } else if long == l[1] { l[0].max(l[2]) } else { l[0].max(l[1]) };
                if long < 1.0 {
                    way = Way::Dot;
                } else if second < 1.0 {
                    way = Way::Stick;
                }
                reach += 1.0;
            }
            self.draws.push(drawn(b.base + p.item, [p.rgba[0], p.rgba[1], p.rgba[2]], p.rgba[3], None, p.class));
            let job = Job {
                batch: bi as u32,
                part: pi,
                draw: self.draws.len() as u32 - 1,
                a,
                b: o,
                y0: (my - reach - 1.0).max(0.0) as i32,
                y1: (my + reach + 2.0).min(h) as i32,
                way,
                cut,
                six,
            };
            if p.rgba[3] < 250 && way == Way::Mesh && shot.style != Style::Plan {
                clear.push(Job { cut: cut.map(|c| Cut { lid: None, ..c }), six: six.map(|s| Six { lids: [None; 3], ..s }), ..job });
            } else {
                jobs.push(job);
            }
        }
    }

    /// The faces of the program's own things as polygons in the picture, with the flags of
    /// their samples (a lid of the section box is drawn like a cut).
    fn faces(&mut self, faces: &[Face], shot: &Shot, jobs: &mut Vec<Job>, clear: &mut Vec<Job>) -> Vec<(Vec<Vx>, u32)> {
        let e = &shot.eye;
        let k = e.scale * shot.ss as f32;
        let (w, h) = (self.w as f32, self.h as f32);
        let mid = [shot.mid[0] * shot.ss as f32, shot.mid[1] * shot.ss as f32];
        let mut out = vec![];
        // the pieces of one lid are one thing: no lines between them
        let mut lid: Option<(u32, V3, u32)> = None;
        for (i, f) in faces.iter().enumerate() {
            let me = match lid {
                Some((s, n, first)) if f.cut && f.solid == s && f.n == n => first,
                _ => i as u32,
            };
            lid = f.cut.then_some((f.solid, f.n, me));
            if f.n.dot(e.dir) <= 1e-4 || f.pts.len() < 3 {
                continue;
            }
            let (a, b) = (f.n.dot(L1), f.n.dot(L2));
            let v: Vec<Vx> = f
                .pts
                .iter()
                .map(|p| {
                    let d = *p - e.target;
                    Vx { x: mid[0] + d.dot(e.right) * k, y: mid[1] - d.dot(e.up) * k, z: d.dot(e.dir), a, b, e: 1.0 }
                })
                .collect();
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for c in &v {
                lo = [lo[0].min(c.x), lo[1].min(c.y)];
                hi = [hi[0].max(c.x), hi[1].max(c.y)];
            }
            if hi[0] < 0.0 || hi[1] < 0.0 || lo[0] > w || lo[1] > h {
                continue;
            }
            let rgb = |c: Color32| [c.r(), c.g(), c.b()];
            self.draws.push(drawn(FACES + me, rgb(f.color), f.alpha, Some(rgb(f.edge)), BUILDING));

            let z = v.iter().map(|c| c.z).sum::<f32>() / v.len() as f32;
            let job = Job {
                batch: 0,
                part: out.len() as u32,
                draw: self.draws.len() as u32 - 1,
                a: [[0.0; 3]; 3],
                b: [0.0, 0.0, z],
                y0: (lo[1] - 1.0).max(0.0) as i32,
                y1: (hi[1] + 2.0).min(h) as i32,
                way: Way::Face,
                cut: None,
                six: None,
            };

            out.push((v, if f.cut { CUT } else { 0 }));
            if f.alpha < 255 { clear.push(job) } else { jobs.push(job) }

        }
        out
    }

    /// What stands at a pixel: the number of the thing, or 0.
    pub fn id_at(&self, x: f32, y: f32) -> u32 {
        self.sample(x, y).map(|i| self.draws[self.draw[i] as usize].id).unwrap_or(0)
    }

    /// How near it is to the viewer (mm in front of the target).
    pub fn near_at(&self, x: f32, y: f32) -> Option<f32> {
        self.sample(x, y).map(|i| self.depth[i]).filter(|z| *z > f32::MIN)
    }

    fn sample(&self, x: f32, y: f32) -> Option<usize> {
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let (x, y) = ((x * self.ss as f32) as usize, (y * self.ss as f32) as usize);
        (x < self.w && y < self.h).then_some(y * self.w + x)
    }

    /// Let what is in `ghost`, a picture of the same size with one sample per pixel, show
    /// faintly through a finished picture where something else stands in front of it.
    pub fn shine(&self, ghost: &Frame, out: &mut [Color32], c: [u8; 3], k: f32) {
        let s = self.ss.max(1);
        let (w, h) = (self.w / s, self.h / s);
        if ghost.w != w || ghost.h != h || ghost.ss != 1 || out.len() != w * h {
            return;
        }
        let mine: std::collections::HashSet<u32> = ghost.draws.iter().map(|d| d.id).filter(|i| *i != 0).collect();
        if mine.is_empty() {
            return;
        }
        let front: Vec<bool> = self.draws.iter().map(|d| mine.contains(&d.id)).collect();
        let m = |a: u8, b: u8| (a as f32 * (1.0 - k) + b as f32 * k) as u8;
        for (y, row) in out.chunks_mut(w).enumerate() {
            let at = (y * s + s / 2) * self.w + s / 2;
            for (x, o) in row.iter_mut().enumerate() {
                if ghost.draws[ghost.draw[y * w + x] as usize].id != 0 && !front[self.draw[at + x * s] as usize] {
                    *o = Color32::from_rgba_premultiplied(m(o.r(), c[0]), m(o.g(), c[1]), m(o.b(), c[2]), m(o.a(), 255));
                }
            }
        }
    }

    /// The finished picture. `tint` colours single things (colour and strength).
    pub fn image(&self, tint: &(dyn Fn(u32) -> Option<([u8; 3], f32)> + Sync), threads: usize) -> Vec<Color32> {
        let s = self.ss.max(1);
        let (w, h) = (self.w / s, self.h / s);
        let mut out = vec![Color32::TRANSPARENT; w * h];
        if out.is_empty() {
            return out;
        }
        let tints: Vec<Option<([u8; 3], f32)>> = {
            let mut last = (0, None);
            self.draws
                .iter()
                .map(|d| {
                    if d.id != last.0 {
                        last = (d.id, tint(d.id));
                    }
                    last.1
                })
                .collect()
        };
        let any = tints.iter().any(|t| t.is_some());
        let tall = h.div_ceil((threads * 3).max(1)).max(1);
        let work: Vec<_> = out.chunks_mut(tall * w).enumerate().collect();
        spread(threads, work, |(i, rows)| {
            for (k, row) in rows.chunks_mut(w).enumerate() {
                let y = i * tall + k;
                for (x, o) in row.iter_mut().enumerate() {
                    let mut c = [0u32; 4];
                    for sy in 0..s {
                        let at = (y * s + sy) * self.w + x * s;
                        for i in at..at + s {
                            let mut p = self.rgb[i];
                            if any {
                                if let Some((t, f)) = tints[self.draw[i] as usize] {
                                    // also where nothing is painted (a plan has empty surfaces)
                                    let m = |a: u8, b: u8| (a as f32 * (1.0 - f) + b as f32 * f) as u8;
                                    p = [m(p[0], t[0]), m(p[1], t[1]), m(p[2], t[2]), m(p[3], 255)];
                                }
                            }
                            for k in 0..4 {
                                c[k] += p[k] as u32;
                            }
                        }
                    }
                    let n = (s * s) as u32;
                    let f = |v: u32| ((v + n / 2) / n) as u8;
                    *o = Color32::from_rgba_premultiplied(f(c[0]), f(c[1]), f(c[2]), f(c[3]));
                }
            }
        });
        out
    }
}

/// Numbers from here on are faces of the program's own things.
pub const FACES: u32 = 0x8000_0000;

/// Colours of one row, with lines where something ends or its surface bends.
#[allow(clippy::too_many_arguments)]
fn colour_row(depth: &[f32], draw: &[u32], light: &[u32], draws: &[Drawn], w: usize, h: usize, y: usize, shot: &Shot, out: &mut [[u8; 4]]) {
    let row = y * w;
    let far = if shot.ss > 1 { 2 } else { 1 };
    // how much a surface may jump between neighbours before it counts as an end
    let step = 4.0 / (shot.eye.scale * shot.ss as f32) + 4.0;
    let part = |v: u32| [(v & 255) as i32, (v >> 8 & 255) as i32];
    for x in 0..w {
        let i = row + x;
        let me = draw[i];
        if me == 0 {
            out[x] = [0; 4];
            continue;
        }
        let d = &draws[me as usize];
        let (z, l) = (depth[i], light[i]);
        // 1 bend, 2 end
        let mut edge = 0;
        let sides = [
            (if x > 0 { i - 1 } else { i }, if x + 1 < w { i + 1 } else { i }, if x >= far { i - far } else { i }, if x + far < w { i + far } else { i }),
            (if y > 0 { i - w } else { i }, if y + 1 < h { i + w } else { i }, if y >= far { i - far * w } else { i }, if y + far < h { i + far * w } else { i }),
        ];
        for (p, q, pp, qq) in sides {
            let mut same = true;
            for k in [p, q, pp, qq] {
                let o = draw[k];
                if o != me && draws[o as usize].id != d.id {
                    if k == p || k == q {
                        same = false;
                    }
                    if depth[k] <= z + 1.0 {
                        edge = 2;
                    }
                }
            }
            if edge == 2 {
                break;
            }
            if same && p != i && q != i {
                let (lp, lq) = (light[p], light[q]);
                if lp != l || lq != l {
                    let (a, b, c) = (part(lp), part(l), part(lq));
                    if (a[0] - 2 * b[0] + c[0]).abs() + (a[1] - 2 * b[1] + c[1]).abs() > 34 || (lp ^ l | lq ^ l) & CUT != 0 {
                        edge = 1;
                    }
                }
                if 2.0 * z - depth[p] - depth[q] > step {
                    edge = 2;
                    break;
                }
            }
        }
        let c = surface(d, l, shot.style, shot.dark);
        out[x] = if edge == 0 {
            c
        } else {
            let (e, k) = edge_of(d, l, edge == 2, shot.style, shot.dark);
            let f = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * k) as u8;
            [f(c[0], e[0]), f(c[1], e[1]), f(c[2], e[2]), f(c[3], 255)]
        };
    }
}

#[cfg(test)]
#[path = "raster_box_tests.rs"]
mod box_tests;

#[cfg(test)]
#[path = "raster_fix_tests.rs"]
mod fix_tests;
