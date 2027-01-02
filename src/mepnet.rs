//! The MEP network of a project, level by level: the runs (ducts, pipes, trays), the
//! fixtures they serve, which pieces join, what each source reaches, and the vertical
//! links the model does not draw (the height between a run and the fixture under it).
//!
//! Every test here uses the real plan shapes (stage 2 A part, second correction, 2.1):
//! a fixture is a rectangle turned by its `rot` (radians), a run a rectangle along its
//! centre line as wide as the run (no end caps), and one gap function measures both.
//!
//! Joining rules (2.2):
//! - a duct serves diffusers, AHUs, FCUs, fans and custom units; a fire pipe serves
//!   sprinkler heads; any other pipe serves equipment; a tray serves panels, lights and
//!   equipment;
//! - a run reaches a fixture when the plan gap between the two rectangles is 150 mm or
//!   less; for a ceiling fixture its section must not lie wholly below the fixture (an
//!   upright head may sit up to 300 mm over its pipe); equipment and panels are reached
//!   by a run end;
//! - two runs of the same kind and system join when an end of one lies within 150 mm of
//!   the other's rectangle and their height ranges overlap or are 150 mm apart or less;
//!   ends that meet in plan (50 mm) at heights further apart join through a vertical
//!   link (one per pair of neighbouring heights);
//! - the outer end of a `RISER ` stub (its `OUT=x,y`, or end `b` for stubs made before
//!   the tag) and of a tie-in leaves the model.

use crate::model::{p2, seg_dist, DuctSys, EquipType, Kind, PipeSys, Project, TraySys, P2};
use std::collections::{BTreeMap, BTreeSet};

/// Plan gap within which a run reaches a fixture, and an end joins a run (mm).
pub const JOIN_MM: f32 = 150.0;
/// Gap between height ranges within which runs of the same system join directly (mm).
pub const JOIN_DZ_MM: f32 = 150.0;
/// Plan distance within which two ends meet for a vertical link (mm).
pub const END_MEET_MM: f32 = 50.0;

/// 07j: margin for a plan distance compared with JOIN_MM or END_MEET_MM, from the largest
/// coordinate magnitude among the points compared. Drawn gaps sit on the 0.1 mm grid; the
/// f32 coordinates of a moved or rotated copy put a drawn 150.0 mm gap off by a few ulp of
/// those coordinates (0.03 mm at 3e5 mm), past a fixed 0.01 mm margin, so whether it joined
/// depended on the placement. k = 4: the gap carries four f32 roundings of half an ulp per
/// coordinate (the placed point, the run end, the corner a +- n of `run_quad`, the closest
/// point a + ab t of `seg_closest`; p - closest is exact), each at most sqrt 2 / 2 ulp
/// across the gap, 2.8 ulp, rounded up for the turn of the normal over the run. At least
/// the old 0.01 mm (near the origin 150.02 mm stays apart), at most half of TIE_MM (150.1
/// mm never joins). 150.0 and 150.1 mm are told apart for certain while 4 ulp <= 0.05 mm,
/// coordinates under 2^17 = 131,072 mm; beyond that the margin stays 0.05 mm.
pub(crate) fn grid_margin(pts: impl IntoIterator<Item = P2>) -> f32 {
    let m = pts.into_iter().fold(0f32, |m, p| m.max(p.x.abs()).max(p.y.abs()));
    let ulp = if m.is_normal() { f32::from_bits(m.to_bits() & 0x7f80_0000) * f32::EPSILON } else { 0. };
    (4. * ulp).clamp(0.01, TIE_MM / 2.)
}
fn near_quad(p: P2, q: &Quad) -> f32 {
    grid_margin(std::iter::once(p).chain(q.0))
}
/// An upright head may sit this far over the top of its pipe (mm).
pub const UPRIGHT_MM: f32 = 300.0;
/// Height assumed for the body of a light or diffuser above its face (mm).
pub const BODY_MM: f32 = 100.0;
/// Diameter used for the drop from a fire pipe to a head (mm, DN25).
pub const HEAD_DROP_DN: f32 = 25.0;

// ---------------------------------------------------------------------------
// Plan shapes
// ---------------------------------------------------------------------------

/// A convex quadrilateral in plan (corners in order).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad(pub [P2; 4]);

/// The rectangle `2 hw` x `2 hd` about `c`, turned by `rot` radians.
pub fn rect_quad(c: P2, hw: f32, hd: f32, rot: f32) -> Quad {
    Quad(crate::model::rect_corners(c, 2.0 * hw, 2.0 * hd, rot))
}

/// The rectangle of a run `w` wide along `a`-`b` (no end caps).
pub fn run_quad(a: P2, b: P2, w: f32) -> Quad {
    let n = (b - a).norm().perp() * (w * 0.5);
    Quad([a - n, b - n, b + n, a + n])
}

/// The axis rectangle `x0..x1` x `y0..y1`.
pub fn box_quad(x0: f32, y0: f32, x1: f32, y1: f32) -> Quad {
    Quad([p2(x0, y0), p2(x1, y0), p2(x1, y1), p2(x0, y1)])
}

impl Quad {
    fn axes(&self) -> [P2; 2] {
        [(self.0[1] - self.0[0]).norm(), (self.0[2] - self.0[1]).norm()]
    }
    fn span(&self, ax: P2) -> (f32, f32) {
        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        for c in self.0 {
            let v = c.dot(ax);
            lo = lo.min(v);
            hi = hi.max(v);
        }
        (lo, hi)
    }
    fn edges(&self) -> [(P2, P2); 4] {
        let c = self.0;
        [(c[0], c[1]), (c[1], c[2]), (c[2], c[3]), (c[3], c[0])]
    }
    /// Plan bounding box `(min, max)`.
    pub fn aabb(&self) -> (P2, P2) {
        let xs = self.0.map(|c| c.x);
        let ys = self.0.map(|c| c.y);
        (p2(xs.iter().copied().fold(f32::INFINITY, f32::min), ys.iter().copied().fold(f32::INFINITY, f32::min)), p2(xs.iter().copied().fold(f32::NEG_INFINITY, f32::max), ys.iter().copied().fold(f32::NEG_INFINITY, f32::max)))
    }
    pub fn contains(&self, p: P2) -> bool {
        self.axes().iter().all(|&ax| {
            let (lo, hi) = self.span(ax);
            let v = p.dot(ax);
            v >= lo - 1e-3 && v <= hi + 1e-3
        })
    }
}

/// Smallest overlap of the two shapes over the separating axes (negative: a gap along
/// the best axis).
fn sat_depth(p: &Quad, q: &Quad) -> f32 {
    let mut depth = f32::INFINITY;
    for ax in p.axes().into_iter().chain(q.axes()) {
        let (a0, a1) = p.span(ax);
        let (b0, b1) = q.span(ax);
        depth = depth.min(a1.min(b1) - a0.max(b0));
    }
    depth
}

/// Distance between two segments (0 when they cross).
pub fn seg_seg_dist(a: P2, b: P2, c: P2, d: P2) -> f32 {
    if crate::model::seg_intersect(a, b, c, d).is_some() {
        return 0.0;
    }
    seg_dist(a, c, d).min(seg_dist(b, c, d)).min(seg_dist(c, a, b)).min(seg_dist(d, a, b))
}

/// Plan gap between two shapes (0 when they overlap).
pub fn quad_gap(p: &Quad, q: &Quad) -> f32 {
    if sat_depth(p, q) >= 0.0 {
        return 0.0;
    }
    let mut best = f32::INFINITY;
    for (a, b) in p.edges() {
        for (c, d) in q.edges() {
            best = best.min(seg_seg_dist(a, b, c, d));
        }
    }
    best
}

/// Do the shapes overlap by more than `tol` (mm) across every axis?
pub fn quads_overlap(p: &Quad, q: &Quad, tol: f32) -> bool {
    sat_depth(p, q) > tol
}

/// Distance from a point to a shape (0 inside).
pub fn point_gap(p: P2, q: &Quad) -> f32 {
    if q.contains(p) {
        return 0.0;
    }
    q.edges().iter().map(|&(a, b)| seg_dist(p, a, b)).fold(f32::INFINITY, f32::min)
}

/// Do the height ranges `a` and `b` overlap by more than `tol`?
fn z_overlap(a: (f32, f32), b: (f32, f32), tol: f32) -> bool {
    a.1.min(b.1) - a.0.max(b.0) > tol
}

/// Gap between height ranges (negative when they overlap).
fn z_gap(a: (f32, f32), b: (f32, f32)) -> f32 {
    a.0.max(b.0) - a.1.min(b.1)
}

// ---------------------------------------------------------------------------
// Runs and fixtures
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RunKind {
    Duct,
    Pipe,
    Tray,
}

/// Kind and system of a run: runs join only within one class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RunClass {
    Duct(DuctSys),
    Pipe(PipeSys),
    /// Cable tray of one system (4C W2): power and communication trays never join.
    Tray(TraySys),
}

impl RunClass {
    pub fn kind(self) -> RunKind {
        match self {
            RunClass::Duct(_) => RunKind::Duct,
            RunClass::Pipe(_) => RunKind::Pipe,
            RunClass::Tray(_) => RunKind::Tray,
        }
    }
    /// Short name for reports (ASCII and Korean only).
    pub fn label(self) -> String {
        match self {
            RunClass::Duct(s) => format!("덕트 {}", s.name()),
            RunClass::Pipe(s) => format!("배관 {}", s.name()),
            RunClass::Tray(TraySys::Power) => "트레이".to_string(),
            RunClass::Tray(TraySys::Comm) => "통신 트레이".to_string(),
        }
    }
    /// The system the connection score groups this class in.
    pub fn system(self) -> System {
        match self {
            RunClass::Duct(_) => System::Duct,
            RunClass::Pipe(PipeSys::Fire) => System::Fire,
            RunClass::Tray(_) => System::Tray,
            RunClass::Pipe(PipeSys::HwSupply | PipeSys::HwReturn) => System::Hydronic,
            RunClass::Pipe(PipeSys::Sanitary) => System::Drain,
            RunClass::Pipe(_) => System::OtherPipe,
        }
    }
}

/// Systems of the connection score (stage 2 second correction, 0.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum System {
    Duct,
    Fire,
    Tray,
    Hydronic,
    Drain,
    OtherPipe,
}

impl System {
    pub fn label(self) -> &'static str {
        match self {
            System::Duct => "덕트",
            System::Fire => "소화",
            System::Tray => "트레이",
            System::Hydronic => "냉온수",
            System::Drain => "배수",
            System::OtherPipe => "기타 배관",
        }
    }
}

/// A duct, pipe or tray piece.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub id: u64,
    pub level: usize,
    pub class: RunClass,
    pub a: P2,
    pub b: P2,
    /// Plan width (pipe: diameter).
    pub w: f32,
    /// Height of the section (pipe: diameter).
    pub h: f32,
    /// Centre height above the level.
    pub z: f32,
    /// Height the vertical links are measured from: the bottom of a duct or tray, the
    /// centre of a pipe.
    pub base: f32,
    /// A `RISER ` stub (300 mm or shorter); its end at `out` leaves the model.
    pub riser: bool,
    /// Note starts with `AUTOROUTE` (made by a router).
    pub routed: bool,
    /// The end that leaves the model: a tie-in's connection point (`TIE_IN:` with
    /// `OUT=x,y`) or a riser stub's outer end.
    pub out: Option<P2>,
}

impl Run {
    pub fn quad(&self) -> Quad {
        // Maintain the model section used by joins, shafts and edit guards.
        // Hydraulic and material dimensions are looked up separately.
        run_quad(self.a, self.b, self.w)
    }
    /// Bottom and top of the section above the level.
    pub fn zr(&self) -> (f32, f32) {
        (self.z - self.h * 0.5, self.z + self.h * 0.5)
    }
    pub fn len(&self) -> f32 {
        self.a.dist(self.b)
    }
    fn end(&self, k: usize) -> P2 {
        if k == 0 {
            self.a
        } else {
            self.b
        }
    }
    fn end_is_out(&self, k: usize) -> bool {
        self.out.is_some_and(|o| self.end(k).dist(o) < 1.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FixKind {
    Terminal(DuctSys),
    Sprinkler,
    Light,
    Equip(EquipType),
    Panel,
}

impl FixKind {
    pub fn label(self) -> &'static str {
        match self {
            FixKind::Terminal(_) => "디퓨저",
            FixKind::Sprinkler => "헤드",
            FixKind::Light => "조명",
            FixKind::Equip(EquipType::Ahu) => "AHU",
            FixKind::Equip(_) => "장비",
            FixKind::Panel => "분전반",
        }
    }
}

/// A fixture a run may serve.
#[derive(Clone, Debug, PartialEq)]
pub struct Fixture {
    pub id: u64,
    pub level: usize,
    pub kind: FixKind,
    pub p: P2,
    /// Half sizes in plan before turning.
    pub hw: f32,
    pub hd: f32,
    /// Turn (radians).
    pub rot: f32,
    /// A ceiling fixture's face height, or the top of equipment and panels.
    pub z: f32,
    /// Bottom of equipment and panels (0: on the floor); the face for the rest.
    pub bot: f32,
    /// Diffuser airflow (CMH), 0 for the rest.
    pub flow: f32,
}

impl Fixture {
    pub fn is_box(&self) -> bool {
        matches!(self.kind, FixKind::Equip(_) | FixKind::Panel)
    }
    pub fn quad(&self) -> Quad {
        rect_quad(self.p, self.hw, self.hd, self.rot)
    }
}

/// Runs and fixtures of one level.
#[derive(Clone, Debug, Default)]
pub struct LevelNet {
    pub level: usize,
    pub elev: f32,
    /// Storey height (0 when the level is not defined).
    pub height: f32,
    pub runs: Vec<Run>,
    pub fixtures: Vec<Fixture>,
}

/// Can a run of `class` serve fixture kind `f`?
pub fn serves(class: RunClass, f: FixKind) -> bool {
    match (class, f) {
        (RunClass::Duct(s), FixKind::Terminal(t)) => s == t,
        (RunClass::Duct(_), FixKind::Equip(et)) => matches!(et, EquipType::Ahu | EquipType::Fcu | EquipType::Fan | EquipType::Custom(_)),
        (RunClass::Pipe(PipeSys::Fire), FixKind::Sprinkler) => true,
        // 2e 2.2: a fire pump is the source of a fire riser
        (RunClass::Pipe(PipeSys::Fire), FixKind::Equip(EquipType::Pump)) => true,
        (RunClass::Pipe(PipeSys::Fire), _) => false,
        (RunClass::Pipe(_), FixKind::Equip(_)) => true,
        (RunClass::Tray(TraySys::Power), FixKind::Panel | FixKind::Light | FixKind::Equip(_)) => true,
        // 4C W2 rule 1: a communication tray reaches only panels, it feeds no load
        (RunClass::Tray(TraySys::Comm), FixKind::Panel) => true,
        _ => false,
    }
}

/// Is the run's section high enough for ceiling fixture `f` (not wholly below it; an
/// upright head may sit up to 300 mm over its pipe)?
pub fn high_enough(r: &Run, f: &Fixture) -> bool {
    let top = r.zr().1;
    match f.kind {
        FixKind::Sprinkler => f.z <= top + UPRIGHT_MM + 0.5,
        _ => f.z <= top + 0.5,
    }
}

/// Ends of `r` (0 = `a`, 1 = `b`) within the join gap of box fixture `f`.
fn box_ends(r: &Run, fq: &Quad) -> Vec<usize> {
    (0..2).filter(|&k| !(r.riser && r.end_is_out(k)) && point_gap(r.end(k), fq) <= JOIN_MM + near_quad(r.end(k), fq)).collect()
}

/// Where run `r` reaches fixture `f` in plan, if it does: an end of the run within 150 mm
/// of equipment and panels (the end nearest the fixture), otherwise the point of the run
/// nearest the fixture when the two rectangles are 150 mm apart or less and the run is
/// high enough for it.
pub fn touch_point(r: &Run, f: &Fixture) -> Option<P2> {
    let fq = f.quad();
    if f.is_box() {
        let ends = box_ends(r, &fq);
        return ends.into_iter().min_by(|&x, &y| point_gap(r.end(x), &fq).total_cmp(&point_gap(r.end(y), &fq)).then(r.end(x).dist(f.p).total_cmp(&r.end(y).dist(f.p)))).map(|k| r.end(k));
    }
    if !high_enough(r, f) {
        return None;
    }
    let rq = r.quad();
    if quad_gap(&rq, &fq) <= JOIN_MM + grid_margin(rq.0.into_iter().chain(fq.0)) {
        Some(crate::model::seg_closest(f.p, r.a, r.b).0)
    } else {
        None
    }
}

/// `이` or `가` after `word` (by its last syllable's final consonant).
pub fn iga(word: &str) -> &'static str {
    match word.chars().last() {
        Some(c) if ('\u{AC00}'..='\u{D7A3}').contains(&c) => {
            if (c as u32 - 0xAC00) % 28 == 0 {
                "가"
            } else {
                "이"
            }
        }
        _ => "이(가)",
    }
}

/// Connection point `OUT=x,y` of a tie-in or riser stub note.
pub fn tie_in_out(note: &str) -> Option<P2> {
    let v = note.split_whitespace().find_map(|t| t.strip_prefix("OUT="))?;
    let (x, y) = v.split_once(',')?;
    Some(p2(x.parse().ok()?, y.parse().ok()?))
}

/// OUT in older files can refer to the position before a MOVE, even the
/// opposite endpoint. Prefer the endpoint identity recorded by the creator.
pub(crate) fn riser_end(note: &str, a: P2, b: P2) -> Option<P2> {
    if let Some(end) = note.split_whitespace().find_map(|w| w.strip_prefix("END=")) {
        return match end { "A" => Some(a), "B" => Some(b), _ => None };
    }
    let Some(o) = tie_in_out(note) else { return (!note.contains("OUT=")).then_some(b) };
    // Older generated stubs ran from the main to B; the interactive
    // RISER command started at A. Only use identifiable legacy formats.
    if note.split_whitespace().any(|w| w.starts_with("FZ=") || w.starts_with("ZONE=")) {
        return Some(b);
    }
    let kind = note.split_whitespace().nth(2).unwrap_or("");
    if matches!(kind, "급기"|"환기"|"배기"|"케이블"|"급수"|"급탕"|"냉온수"|"소화"|"오수"|
        "Supply"|"Return"|"Exhaust"|"Cable"|"Domestic"|"Hydronic"|"Fire"|"Sanitary")
        && (b-a-p2(crate::mepeng::RISER_STUB_MM,0.0)).len() < 0.1 {
        return Some(a);
    }
    // OUT coordinates were written to 0.1 mm. An unrecognised stale tag
    // cannot justify connecting the nearest endpoint to another floor.
    if o.dist(a) < 0.1 { Some(a) } else if o.dist(b) < 0.1 { Some(b) } else { None }
}

/// Old, automatically drawn SHAFT stubs had an R- mark and a fixed code
/// but did not always carry the ZONE or FZ tag.
pub(crate) fn outer_end(e: &crate::model::Element, a: P2, b: P2) -> Option<P2> {
    if e.mark.starts_with("R-") && !e.note.split_whitespace().any(|t| t.starts_with("END="))
        && matches!(e.note.split_whitespace().nth(2),Some("SA"|"RA"|"EA"|"HW-S"|"HW-R"|"CW"|"HOT"|"SAN"|"FP"|"TRAY")) {
        return Some(b);
    }
    riser_end(&e.note, a, b)
}

/// Route from the inner end only if the outside connection is known.
pub fn riser_start(e: &crate::model::Element, a: P2, b: P2) -> Option<P2> {
    outer_end(e, a, b).map(|end| if end == a { b } else { a })
}

/// A uniform plan grid of boxes (2 m cells) so the pair checks of a level look only at
/// neighbours: models with hundreds of thousands of runs stay linear.
pub struct Bins {
    cell: f32,
    map: std::collections::HashMap<(i32, i32), Vec<usize>>,
}

impl Bins {
    pub fn new(cell: f32) -> Self {
        Bins { cell, map: std::collections::HashMap::new() }
    }
    fn range(&self, lo: P2, hi: P2) -> (i32, i32, i32, i32) {
        let f = |v: f32| (v / self.cell).floor().clamp(-1e6, 1e6) as i32;
        (f(lo.x), f(hi.x), f(lo.y), f(hi.y))
    }
    /// Index `i` over the box `lo..hi` (very large boxes are capped at 4096 cells).
    pub fn insert(&mut self, lo: P2, hi: P2, i: usize) {
        let (x0, x1, y0, y1) = self.range(lo, hi);
        if (x1 - x0 + 1) as i64 * (y1 - y0 + 1) as i64 > 4096 {
            self.map.entry((i32::MIN, i32::MIN)).or_default().push(i);
            return;
        }
        for x in x0..=x1 {
            for y in y0..=y1 {
                self.map.entry((x, y)).or_default().push(i);
            }
        }
    }
    /// Indices whose box may meet `lo..hi` (sorted, no repeats).
    pub fn query(&self, lo: P2, hi: P2) -> Vec<usize> {
        let (x0, x1, y0, y1) = self.range(lo, hi);
        let mut out: Vec<usize> = self.map.get(&(i32::MIN, i32::MIN)).cloned().unwrap_or_default();
        if (x1 - x0 + 1) as i64 * (y1 - y0 + 1) as i64 > 4096 {
            out.extend(self.map.values().flatten().copied());
        } else {
            for x in x0..=x1 {
                for y in y0..=y1 {
                    if let Some(v) = self.map.get(&(x, y)) {
                        out.extend(v.iter().copied());
                    }
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

fn grow(b: (P2, P2), d: f32) -> (P2, P2) {
    (p2(b.0.x - d, b.0.y - d), p2(b.1.x + d, b.1.y + d))
}

/// Runs of a level in [`Bins`].
pub fn run_bins(runs: &[Run]) -> Bins {
    let mut b = Bins::new(2000.0);
    for (i, r) in runs.iter().enumerate() {
        let (lo, hi) = r.quad().aabb();
        b.insert(lo, hi, i);
    }
    b
}

/// Fixture of an element, if it is one.
fn fixture_of(e: &crate::model::Element) -> Option<Fixture> {
    let f = |kind, p, hw, hd, rot, z, bot, flow| Fixture { id: e.id, level: e.level, kind, p, hw, hd, rot, z, bot, flow };
    match &e.kind {
        Kind::Terminal { p, size, flow, z, sys } => Some(f(FixKind::Terminal(*sys), *p, size * 0.5, size * 0.5, 0.0, *z, *z, *flow)),
        Kind::Sprinkler { p, z } => Some(f(FixKind::Sprinkler, *p, 50.0, 50.0, 0.0, *z, *z, 0.0)),
        Kind::Light { p, w, d, z, rot } => Some(f(FixKind::Light, *p, w * 0.5, d * 0.5, *rot, *z, *z, 0.0)),
        Kind::Equip { p, w, d, h, rot, et, .. } => Some(f(FixKind::Equip(*et), *p, w * 0.5, d * 0.5, *rot, *h, 0.0, 0.0)),
        Kind::Panel { p, w, d, h, rot, .. } => Some(f(FixKind::Panel, *p, w * 0.5, d * 0.5, *rot, *h, 0.0, 0.0)),
        _ => None,
    }
}

/// Run of an element, if it is one (pieces shorter than 1 mm are left out).
pub(crate) fn run_of(e: &crate::model::Element) -> Option<Run> {
    let riser = e.note.starts_with("RISER ");
    let routed = e.note.starts_with("AUTOROUTE");
    let mut r = match &e.kind {
        Kind::Duct { a, b, w, h, z, sys } => Run { id: e.id, level: e.level, class: RunClass::Duct(*sys), a: *a, b: *b, w: *w, h: *h, z: *z, base: z - h * 0.5, riser, routed, out: None },
        Kind::Pipe { a, b, dia, z, sys } => Run { id: e.id, level: e.level, class: RunClass::Pipe(*sys), a: *a, b: *b, w: *dia, h: *dia, z: *z, base: *z, riser, routed, out: None },
        Kind::Tray { a, b, w, h, z, sys } => Run { id: e.id, level: e.level, class: RunClass::Tray(*sys), a: *a, b: *b, w: *w, h: *h, z: *z, base: z - h * 0.5, riser, routed, out: None },
        _ => return None,
    };
    if r.a.dist(r.b) < 1.0 {
        return None;
    }
    r.riser = r.riser && r.a.dist(r.b) <= 300.0;
    if e.note.starts_with("TIE_IN:") {
        r.out = tie_in_out(&e.note);
    } else if r.riser {
        // stubs made before the OUT tag leave the model at `b`
        r.out = outer_end(e, r.a, r.b);
        r.riser = r.out.is_some();
    }
    Some(r)
}

/// Pairs `(new, other)` where a piece in `new` overlaps a piece of another system in
/// plan and height, whatever their directions (3, commands-7). Pieces of one system meet
/// by joining, so only other classes count; two new pieces are compared once.
pub fn clashing_pieces(proj: &Project, new: &BTreeSet<u64>) -> Vec<(u64, u64)> {
    let mut by_level: BTreeMap<usize, Vec<Run>> = BTreeMap::new();
    for r in proj.elements.iter().filter_map(run_of) {
        by_level.entry(r.level).or_default().push(r);
    }
    let mut out = Vec::new();
    for runs in by_level.values() {
        if !runs.iter().any(|r| new.contains(&r.id)) {
            continue;
        }
        let bins = run_bins(runs);
        for (i, r) in runs.iter().enumerate().filter(|(_, r)| new.contains(&r.id)) {
            let (lo, hi) = r.quad().aabb();
            let (r0, r1) = r.zr();
            for j in bins.query(lo, hi) {
                let o = &runs[j];
                if o.class == r.class || (new.contains(&o.id) && j < i) {
                    continue;
                }
                let (o0, o1) = o.zr();
                if r1.min(o1) - r0.max(o0) > 1.0 && quads_overlap(&r.quad(), &o.quad(), 1.0) {
                    out.push((r.id, o.id));
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// `, 다른 계통과 겹침 n곳 (#a-#b, ..)` for up to five pairs, or nothing.
pub fn clash_note(pairs: &[(u64, u64)]) -> String {
    if pairs.is_empty() {
        return String::new();
    }
    let shown: Vec<String> = pairs.iter().take(5).map(|(a, b)| format!("#{a}-#{b}")).collect();
    let more = if pairs.len() > 5 { " 외" } else { "" };
    format!(", 다른 계통과 겹침 {}곳 ({}{more})", pairs.len(), shown.join(", "))
}

/// The network of every level that has runs or fixtures.
pub fn level_nets(proj: &Project) -> Vec<LevelNet> {
    nets_for(proj,None)
}

pub fn level_net(proj:&Project, level:usize)->LevelNet {
    nets_for(proj,Some(level)).pop().unwrap_or_default()
}

pub fn links_on_level(proj:&Project,level:usize)->Vec<VerticalLink> {
    let net=level_net(proj,level);
    let mut links=vec![];
    level_links(&net,&level_joins(&net),&mut links);
    links
}
fn nets_for(proj:&Project,only:Option<usize>)->Vec<LevelNet>{
    let mut by: BTreeMap<usize, LevelNet> = BTreeMap::new();
    let new_net = |level: usize| LevelNet {
        level,
        elev: proj.levels.get(level).map_or(0.0, |l| l.elev),
        height: proj.levels.get(level).map_or(0.0, |l| l.height),
        ..LevelNet::default()
    };
    for e in &proj.elements {
        if only.is_some_and(|l|l!=e.level){continue;}
        if let Some(r) = run_of(e) {
            by.entry(e.level).or_insert_with(|| new_net(e.level)).runs.push(r);
        } else if let Some(f) = fixture_of(e) {
            by.entry(e.level).or_insert_with(|| new_net(e.level)).fixtures.push(f);
        }
    }
    by.into_values().collect()
}

// ---------------------------------------------------------------------------
// Joins
// ---------------------------------------------------------------------------

/// How the runs of one level join.
struct Joins {
    /// `end_join[i][k]`: end k of run i joins another run of its class.
    end_join: Vec<[bool; 2]>,
    adj: Vec<BTreeSet<usize>>,
    /// Joins of an end to the middle or end of another run: `(i, k, j, along j mm)`.
    on_run: Vec<(usize, usize, usize, f32)>,
    /// Vertical links between runs: `(upper, end, lower, end, plan point)`.
    steps: Vec<(usize, usize, usize, usize, P2)>,
}

/// Do runs `r` and `s` join at end `e` of `r` (same class, end within 150 mm of `s`, height
/// ranges 150 mm apart or less)?
fn joins_at(r: &Run, e: P2, s: &Run) -> bool {
    r.class == s.class && point_gap(e, &s.quad()) <= JOIN_MM + near_quad(e, &s.quad()) && z_gap(r.zr(), s.zr()) <= JOIN_DZ_MM + 0.01
}

fn level_joins(net: &LevelNet) -> Joins {
    let n = net.runs.len();
    let quads: Vec<Quad> = net.runs.iter().map(Run::quad).collect();
    let bins = run_bins(&net.runs);
    let mut j = Joins { end_join: vec![[false; 2]; n], adj: vec![BTreeSet::new(); n], on_run: Vec::new(), steps: Vec::new() };
    for i in 0..n {
        let r = &net.runs[i];
        for k in 0..2 {
            let e = r.end(k);
            let (lo, hi) = grow((e, e), JOIN_MM + 1.0);
            for t in bins.query(lo, hi) {
                let s = &net.runs[t];
                if t == i || s.class != r.class || z_gap(r.zr(), s.zr()) > JOIN_DZ_MM + 0.01 || point_gap(e, &quads[t]) > JOIN_MM + near_quad(e, &quads[t]) {
                    continue;
                }
                // stage 2B fix 0: a piece shorter than the join distance that meets `s` at
                // its other end does not join it again at this one (its free end stays free,
                // so the drop into a box is where the piece really ends)
                let nearer = seg_dist(r.end(1 - k), s.a, s.b) + 1.0 < seg_dist(e, s.a, s.b);
                if nearer && r.len() <= JOIN_MM + grid_margin([r.a, r.b]) {
                    continue;
                }
                // 07c: a longer branch whose other end meets `s` closer does not join it
                // again at this end when this end lies outside the outline of `s` and both
                // ends fall on one spot of `s` (within JOIN_MM along it). Joining put both
                // ends on one node, `finish()` dropped the branch and its length and
                // fittings went with it (a DN50 end 150 mm outside a DN100, a 350 duct leg
                // ending up to 150 mm outside an 850 or 700 main). The end stays free, as it
                // is drawn. An end inside or on the outline is inside that run's body and
                // still joins it, as before.
                let o = r.end(1 - k);
                let spot = |p: P2| crate::model::seg_closest(p, s.a, s.b).1 * s.len();
                if nearer
                    && point_gap(e, &quads[t]) > TIE_MM
                    && point_gap(o, &quads[t]) <= JOIN_MM + near_quad(o, &quads[t])
                    && (spot(e) - spot(o)).abs() <= JOIN_MM + grid_margin([e, o, s.a, s.b])
                {
                    continue;
                }
                j.end_join[i][k] = true;
                j.adj[i].insert(t);
                j.adj[t].insert(i);
                let along = crate::model::seg_closest(e, s.a, s.b).1 * s.len();
                j.on_run.push((i, k, t, along));
            }
        }
    }
    // ends meeting in plan at heights too far apart: group the ends of one point, sort the
    // heights and link neighbouring heights once (gates-8)
    let mut ends: Vec<(usize, usize, P2)> = Vec::new();
    for (i, r) in net.runs.iter().enumerate() {
        for k in 0..2 {
            ends.push((i, k, r.end(k)));
        }
    }
    let mut done = vec![false; ends.len()];
    let mut end_bins = Bins::new(500.0);
    for (q, e) in ends.iter().enumerate() {
        end_bins.insert(e.2, e.2, q);
    }
    for s0 in 0..ends.len() {
        if done[s0] {
            continue;
        }
        // single-linkage cluster of ends of one class within 50 mm (07j: with the
        // `grid_margin` of the two ends, as the JOIN_MM comparisons)
        let class = net.runs[ends[s0].0].class;
        let mut cl = vec![s0];
        done[s0] = true;
        let mut q = 0;
        while q < cl.len() {
            let p = ends[cl[q]].2;
            let (lo, hi) = grow((p, p), END_MEET_MM + 1.0);
            for t in end_bins.query(lo, hi) {
                if !done[t] && net.runs[ends[t].0].class == class && ends[t].2.dist(p) <= END_MEET_MM + grid_margin([ends[t].2, p]) {
                    done[t] = true;
                    cl.push(t);
                }
            }
            q += 1;
        }
        if cl.len() < 2 {
            continue;
        }
        // height groups: ranges that join directly are one group
        let mut members: Vec<usize> = cl.clone();
        members.sort_by(|&x, &y| net.runs[ends[x].0].base.total_cmp(&net.runs[ends[y].0].base));
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for m in members {
            let zr = net.runs[ends[m].0].zr();
            match groups.last_mut() {
                Some(g) if g.iter().any(|&o| z_gap(net.runs[ends[o].0].zr(), zr) <= JOIN_DZ_MM + 0.01) => g.push(m),
                _ => groups.push(vec![m]),
            }
        }
        if groups.len() < 2 {
            continue;
        }
        for w in groups.windows(2) {
            // the lower group's highest base and the upper group's lowest base
            let lo = *w[0].iter().max_by(|&&x, &&y| net.runs[ends[x].0].base.total_cmp(&net.runs[ends[y].0].base)).unwrap_or(&w[0][0]);
            let hi = w[1][0];
            let (li, lk, _) = ends[lo];
            let (hi_i, hk, hp) = ends[hi];
            j.steps.push((hi_i, hk, li, lk, hp));
        }
        for &a in &cl {
            for &b in &cl {
                let (ia, ka, _) = ends[a];
                let (ib, _, _) = ends[b];
                if ia != ib {
                    j.end_join[ia][ka] = true;
                    j.adj[ia].insert(ib);
                }
            }
        }
    }
    j
}

// ---------------------------------------------------------------------------
// Vertical links
// ---------------------------------------------------------------------------

/// One vertical link: the height between a run and the fixture under it (or between two
/// runs whose ends meet in plan), which the model does not draw.
#[derive(Clone, Debug, PartialEq)]
pub struct VerticalLink {
    /// 1-based number over the project.
    pub no: usize,
    pub level: usize,
    pub run: u64,
    /// The fixture, or the other run for a link between two runs.
    pub fixture: Option<u64>,
    pub other_run: Option<u64>,
    pub class: RunClass,
    /// Section of the link (mm): a duct's width and height, a diffuser's neck, a pipe's
    /// diameter (DN25 to a head), a tray's width and height.
    pub w: f32,
    pub h: f32,
    /// Plan position.
    pub p: P2,
    /// Along x (true) or y the run arrives; the link's width is across it.
    pub along_x: bool,
    /// Top and bottom above the level (mm).
    pub z_top: f32,
    pub z_bot: f32,
}

impl VerticalLink {
    pub fn len_mm(&self) -> f32 {
        self.z_top - self.z_bot
    }
    /// Half sizes in plan (x, y).
    pub fn half(&self) -> (f32, f32) {
        if self.along_x {
            (self.h * 0.5, self.w * 0.5)
        } else {
            (self.w * 0.5, self.h * 0.5)
        }
    }
    pub fn quad(&self) -> Quad {
        let (hx, hy) = self.half();
        box_quad(self.p.x - hx, self.p.y - hy, self.p.x + hx, self.p.y + hy)
    }
}

fn run_along_x(r: &Run) -> bool {
    (r.b.x - r.a.x).abs() >= (r.b.y - r.a.y).abs()
}

/// Height of the link from a run at `base` to a box from `bot` to `top`: none when the run
/// is between them; `(top, bottom)` otherwise.
fn box_link(base: f32, bot: f32, top: f32) -> Option<(f32, f32)> {
    if base > top + 0.5 {
        Some((base, top))
    } else if base < bot - 0.5 {
        Some((bot, base))
    } else {
        None
    }
}

/// One contact of the connection graph: element `a` touches element `b`, at `p` on
/// `a` and `q` on `b` (absolute mm, z from the project datum), in one run class.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Joint {
    pub a: u64,
    pub b: u64,
    pub p: [f32; 3],
    pub q: [f32; 3],
    pub class: RunClass,
}

/// Stage 5 O3: every contact of the stage-4 connection graph ([`pipe_graph`]) of
/// every run class, the same pairs the connection checks use. Read only.
pub fn joints(proj: &Project) -> Vec<Joint> {
    let classes = DuctSys::ALL.into_iter().map(RunClass::Duct)
        .chain(PipeSys::ALL.into_iter().map(RunClass::Pipe))
        .chain(TraySys::ALL.into_iter().map(RunClass::Tray));
    let mut out = Vec::new();
    for class in classes {
        for c in pipe_graph(proj, class).pairs {
            if c.ids[0] == c.ids[1] {
                continue;
            }
            let at = |n: &graph::Node| [n.p.x, n.p.y, n.z];
            out.push(Joint { a: c.ids[0], b: c.ids[1], p: at(&c.points[0]), q: at(&c.points[1]), class });
        }
    }
    out
}

/// Vertical links of one level.
pub mod graph;
pub use graph::{fitting_graph, pipe_graph};

fn level_links(net: &LevelNet, jn: &Joins, out: &mut Vec<VerticalLink>) {
    contacts(net,jn,out,false)
}

/// Two contact distances or soffits closer than this are a tie (mm). A saved
/// f32 coordinate up to 2^19 mm (524 m) from the origin is within half an ulp,
/// 1/32 mm, of the drawn point; a distance between two such points, and the
/// same distance after the model is rotated or moved and rounded again, can
/// differ by up to 4 x 1/32 x sqrt 2 = 0.18 mm in the worst case but by under
/// 0.1 mm in practice. 0.1 mm stays well inside the 0.5 mm same-point rule.
pub(crate) const TIE_MM: f32 = 0.1;

/// Keep the candidates whose `key` is within `tol` of the smallest. The band is
/// fixed to that smallest value, so a chain of near ties cannot slide it.
fn nearest_band<T: Copy>(v: Vec<T>, key: impl Fn(T) -> f32, tol: f32) -> Vec<T> {
    let low = v.iter().map(|&x| key(x)).fold(f32::INFINITY, f32::min);
    v.into_iter().filter(|&x| key(x) <= low + tol).collect()
}

/// After the distance and soffit ties, the larger section, then the stable ID.
fn larger_section(a: &Run, b: &Run) -> std::cmp::Ordering {
    (b.w as f64 * b.h as f64).total_cmp(&(a.w as f64 * a.h as f64))
        .then_with(|| b.w.total_cmp(&a.w))
        .then_with(|| a.id.cmp(&b.id))
}

// With no free end, a duct system, a pipe system or the trays have one drop into
// the equipment. Choose the junction just as touch_point does (outline gap, then
// distance to the centre), then the lowest soffit, then the larger section; the
// ID decides only when all of these tie. Distances and soffits tie within TIE_MM
// of the nearest value. Resolve the lowest soffit relative to that fixed point,
// so a chain of nearby points cannot move the junction as the runs are visited.
fn joined_end(net: &LevelNet, f: &Fixture, fq: &Quad, ends: &[(usize, usize)]) -> (usize, usize) {
    let point = |(i, k): (usize, usize)| net.runs[i].end(k);
    let base = |(i, _): (usize, usize)| net.runs[i].base;
    let pick = |v: Vec<(usize, usize)>| v.into_iter().min_by(|&a, &b| {
        larger_section(&net.runs[a.0], &net.runs[b.0])
            .then_with(|| point(a).x.total_cmp(&point(b).x))
            .then_with(|| point(a).y.total_cmp(&point(b).y))
    });
    let v = nearest_band(ends.to_vec(), |e| point_gap(point(e), fq), TIE_MM);
    let v = nearest_band(v, |e| point(e).dist(f.p), TIE_MM);
    let anchor = pick(nearest_band(v, base, TIE_MM)).expect("joined end");
    let p = point(anchor);
    let same: Vec<_> = ends.iter().copied().filter(|&e| point(e).dist(p) < 0.5).collect();
    pick(nearest_band(same, base, TIE_MM)).unwrap_or(anchor)
}

fn contacts(net: &LevelNet, jn: &Joins, out: &mut Vec<VerticalLink>, include_flush:bool) {
    let candidates=run_bins(&net.runs);
    for f in &net.fixtures {
        let fq = f.quad();
        if f.is_box() {
            // one link per run end in the outline that joins no other run (gates-9); when
            // every end of a class there joins another (two runs leaving the box from one
            // point), that point still drops to the box once
            let mut linked: BTreeSet<RunClass> = BTreeSet::new();
            let mut joined_at: BTreeMap<RunClass, Vec<(usize, usize)>> = BTreeMap::new();
            for (i, r) in net.runs.iter().enumerate() {
                if !serves(r.class, f.kind) {
                    continue;
                }
                for k in box_ends(r, &fq) {
                    if r.end_is_out(k) {
                        continue;
                    }
                    // an end that feeds a diffuser, head or light it is over drops to that
                    // fixture, not to the box under or next to it
                    let e = r.end(k);
                    if net.fixtures.iter().any(|g| !g.is_box() && serves(r.class, g.kind) && point_gap(e, &g.quad()) <= 0.5) {
                        continue;
                    }
                    if jn.end_join[i][k] {
                        joined_at.entry(r.class).or_default().push((i, k));
                        continue;
                    }
                    let Some((top, bot)) = box_link(r.base, f.bot, f.z).or_else(||include_flush.then_some((r.base,r.base))) else { continue };
                    linked.insert(r.class);
                    out.push(VerticalLink { no: 0, level: net.level, run: r.id, fixture: Some(f.id), other_run: None, class: r.class, w: r.w, h: r.h, p: r.end(k), along_x: run_along_x(r), z_top: top, z_bot: bot });
                }
            }
            for (class, ends) in joined_at {
                if linked.contains(&class) {
                    continue;
                }
                let (i, k) = joined_end(net, f, &fq, &ends);
                let r = &net.runs[i];
                let Some((top, bot)) = box_link(r.base, f.bot, f.z).or_else(||include_flush.then_some((r.base,r.base))) else { continue };
                out.push(VerticalLink { no: 0, level: net.level, run: r.id, fixture: Some(f.id), other_run: None, class, w: r.w, h: r.h, p: r.end(k), along_x: run_along_x(r), z_top: top, z_bot: bot });
            }
            continue;
        }
        // The half-mm tie is relative to the nearest contact, not the last
        // winner. Otherwise successive ties can drift outside the band.
        let mut reaching: BTreeMap<RunClass, Vec<(usize, f32)>> = BTreeMap::new();
        let (lo, hi) = grow(fq.aabb(), JOIN_MM + 1.);
        for i in candidates.query(lo, hi) {
            let r = &net.runs[i];
            if serves(r.class, f.kind) && touch_point(r, f).is_some() {
                reaching.entry(r.class).or_default().push((i, point_gap(f.p, &r.quad())));
            }
        }
        for (class, ends) in reaching {
            // Within half a millimetre of the nearest contact: the lowest
            // soffit, the nearest rectangle, then the duct whose axis passes
            // closest to the fixture centre, then the larger section, then ID.
            let ends = nearest_band(ends, |e| e.1, 0.5);
            let ends = nearest_band(ends, |(i, _)| net.runs[i].base, TIE_MM);
            let ends = nearest_band(ends, |e| e.1, TIE_MM);
            let axis = |i: usize| {
                let r = &net.runs[i];
                crate::model::seg_closest(f.p, r.a, r.b).0.dist(f.p)
            };
            let ends = nearest_band(ends, |(i, _)| axis(i), TIE_MM);
            let Some((i, _)) = ends.into_iter()
                .min_by(|&(a, _), &(b, _)| larger_section(&net.runs[a], &net.runs[b])) else { continue };
            let r = &net.runs[i];
            let (top, bot) = (r.base.max(f.z), r.base.min(f.z));
            if top - bot < 1.0 && !include_flush {
                continue;
            }
            let (w, h) = match (class, f.kind) {
                (RunClass::Duct(_), FixKind::Terminal(_)) => {
                    let n = crate::floorplan::neck_mm(f.flow);
                    (n, n)
                }
                (_, FixKind::Sprinkler) => (HEAD_DROP_DN, HEAD_DROP_DN),
                _ => (r.w, r.h),
            };
            out.push(VerticalLink { no: 0, level: net.level, run: r.id, fixture: Some(f.id), other_run: None, class, w, h, p: f.p, along_x: run_along_x(r), z_top: top, z_bot: bot });
        }
    }
    for &(hi, _, lo, _, p) in &jn.steps {
        let (u, l) = (&net.runs[hi], &net.runs[lo]);
        out.push(VerticalLink {
            no: 0,
            level: net.level,
            run: u.id,
            fixture: None,
            other_run: Some(l.id),
            class: u.class,
            w: u.w.min(l.w),
            h: u.h.min(l.h),
            p,
            along_x: run_along_x(u),
            z_top: u.base,
            z_bot: l.base,
        });
    }
}

/// Every vertical link of the project, level by level.
pub fn vertical_links(proj: &Project) -> Vec<VerticalLink> {
    let mut out = Vec::new();
    for net in level_nets(proj) {
        let jn = level_joins(&net);
        level_links(&net, &jn, &mut out);
    }
    for (k, l) in out.iter_mut().enumerate() {
        l.no = k + 1;
    }
    out
}

/// Count and total length (m) of vertical links (an empty total is 0.0, not -0.0).
pub fn links_total(links: &[VerticalLink]) -> (usize, f32) {
    (links.len(), links.iter().fold(0.0f32, |s, l| s + l.len_mm()) / 1000.0 + 0.0)
}

/// `수직 연결 n곳, 합계 x m, 모델 요소 아님`
pub fn links_summary(links: &[VerticalLink]) -> String {
    let (n, m) = links_total(links);
    format!("수직 연결 {n}곳, 합계 {m:.1} m, 모델 요소 아님")
}

/// A riser between two levels: the stubs of one class at the same plan point (50 mm) on
/// neighbouring levels, and the height between them (geometry-6).
#[derive(Clone, Debug, PartialEq)]
pub struct RiserLink {
    pub class: RunClass,
    pub lower: u64,
    pub upper: u64,
    pub lower_level: usize,
    pub p: P2,
    /// Section (mm), the smaller of the two stubs.
    pub w: f32,
    pub h: f32,
    pub len_mm: f32,
}

/// A shared landing can terminate one span and start a different one. The
/// original span remains readable by older files. Only its end on the
/// requested side, or the additional endpoint on that side, selects a tower.
pub(crate) fn riser_target(proj: &Project, e: &crate::model::Element, up: bool) -> Option<usize> {
    let z = proj.levels.get(e.level)?.elev;
    let mut words = e.note.split_whitespace();
    let span = words.nth(1)?.split_once("->");
    let key = if up { "UP=" } else { "DOWN=" };
    let name = words.find_map(|w| w.strip_prefix(key))
        .or_else(|| span.map(|(a,b)| if up { b } else { a }))?;
    let mut levels = proj.levels.iter().enumerate().filter(|(_, l)|
        (if up { l.elev > z + 1.0 } else { l.elev < z - 1.0 })
            && crate::mepeng::riser_level_word(&l.name) == name);
    let (i, _) = levels.next()?;
    levels.next().is_none().then_some(i)
}

/// An old shared landing may name just one of its two spans. When the
/// only record of the other side is about to be removed, preserve the
/// actual peer on the surviving landing. Never infer it from a tower name
/// on the opposite side, or overwrite an existing directional record.
pub(crate) fn remember_removed_peers(proj: &mut Project, removed: &BTreeSet<u64>) {
    if !proj.elements.iter().any(|e| removed.contains(&e.id) && e.note.starts_with("RISER ")) {
        return;
    }
    let columns = proj.storey_columns();
    if columns.len() < 2 {
        return;
    }
    for link in riser_links(proj) {
        let (keep, gone, up, key) = match (removed.contains(&link.lower), removed.contains(&link.upper)) {
            (true, false) => (link.upper, link.lower, false, "DOWN="),
            (false, true) => (link.lower, link.upper, true, "UP="),
            _ => continue,
        };
        let (Some(e), Some(peer)) = (proj.get(keep), proj.get(gone)) else { continue };
        if columns.iter().filter(|c| c.contains(&e.level)).count() < 2
            || riser_target(proj, e, up).is_some()
            || e.note.split_whitespace().any(|w| w.starts_with(key))
            || riser_target(proj, peer, !up).is_none() {
            continue;
        }
        let name = crate::mepeng::riser_level_word(&proj.levels[peer.level].name);
        let mut marked = e.clone();
        marked.note.push_str(&format!(" {key}{name}"));
        if riser_target(proj, &marked, up) == Some(peer.level) {
            proj.get_mut(keep).unwrap().note = marked.note;
        }
    }
}

#[path = "riser_match.rs"]
mod riser_match;

type RiserEdge = (usize, usize, usize, usize, f32);

/// 2g 3.1: the sections between storeys: a stub and one of its class on a storey
/// directly above it (in its building) whose outer ends meet within 50 mm:
/// `(lower net, lower run, upper net, upper run, length mm)`.
fn riser_candidates(proj: &Project, nets: &[LevelNet]) -> Vec<RiserEdge> {
    let mut out = Vec::new();
    for (ni, net) in nets.iter().enumerate() {
        let ups: Vec<usize> = proj.storeys_next(net.level, true).into_iter().filter_map(|a| nets.iter().position(|n| n.level == a)).collect();
        for (ri, r) in net.runs.iter().enumerate().filter(|(_, r)| r.riser) {
            let Some(o) = r.out else { continue };
            for &nu in &ups {
                let up = &nets[nu];
                for (si, s) in up.runs.iter().enumerate() {
                    if s.riser && s.class == r.class && s.out.is_some_and(|q| riser_match::within(q, o)) {
                        let len = (up.elev + s.base) - (net.elev + r.base);
                        if len > 0.5 {
                            out.push((ni, ri, nu, si, len));
                        }
                    }
                }
            }
        }
    }
    // A landing's DOWN and UP can point to different towers. For an older
    // file only the first leg is on the landing. The opposite stub can
    // establish the other leg if its own span actually reaches the landing.
    let cols = proj.storey_columns();
    let same_height_drawings = cols.iter().any(|col| col.windows(2).any(|p|
        proj.levels[p[1]].elev <= proj.levels[p[0]].elev + 1.0));
    let select = |level: usize, id: u64, other: usize, peer: u64, up: bool| {
        if same_height_drawings {
            // At one elevation SHAFT can explicitly select one of multiple
            // drawings. A span label alone does not resolve that ambiguity.
            let key = if up { "UP=" } else { "DOWN=" };
            if let Some(e) = proj.get(id).filter(|e| e.note.split_whitespace().any(|w| w.starts_with(key))) {
                if let Some(target) = riser_target(proj, e, up) {
                    if target != other && (proj.levels[target].elev - proj.levels[other].elev).abs() <= 1.0
                        && cols.iter().any(|col| col.contains(&target) && col.contains(&other)) {
                        return false;
                    }
                }
            }
        }
        if cols.iter().filter(|c| c.contains(&level)).count() < 2 { return true; }
        let Some(e) = proj.get(id) else { return false };
        let compatible = |target: usize| cols.iter().any(|c|
            c.contains(&level) && c.contains(&target) && c.contains(&other));
        if let Some(target) = riser_target(proj, e, up) {
            return compatible(target);
        }
        if let Some(target) = proj.get(peer).and_then(|p| riser_target(proj, p, !up)) {
            let z = proj.levels[level].elev;
            let end = proj.levels[target].elev;
            if (if up { end <= z } else { end >= z }) && compatible(target) {
                return true;
            }
        }
        // A span on the other side of this landing does not authorize
        // continuing into that tower. Untagged stubs still go through
        // the geometric ambiguity check below.
        riser_target(proj, e, !up).is_none()
    };
    out.retain(|&(n,r,m,s,_)| {
        let (lo,hi) = (&nets[n], &nets[m]);
        select(lo.level, lo.runs[r].id, hi.level, hi.runs[s].id, true)
            && select(hi.level, hi.runs[s].id, lo.level, lo.runs[r].id, false)
    });
    out
}

/// A request anchored at one existing OUT may be an answer to the tower
/// question, or a repeat of that answer. A nearby detached parallel stub
/// alone is not a reason to move the requested axis.
pub(crate) fn landing_pair(proj: &Project, levels: [usize;2], anchor: [Option<u64>;2])
    -> Result<Option<[u64;2]>,String>
{
    let nets = level_nets(proj);
    let edges = riser_candidates(proj, &nets);
    let mut candidates = BTreeSet::new();
    let mut disputed = false;
    for &(n,r,m,s,_) in &edges {
        if [nets[n].level,nets[m].level] != levels { continue; }
        let ids = [nets[n].runs[r].id,nets[m].runs[s].id];
        if (0..2).any(|i| anchor[i].is_some_and(|id| id != ids[i])) { continue; }
        let choice = edges.iter().any(|&(a,b,c,d,_)|
            (n==a && r==b && m!=c) || (m==c && s==d && n!=a));
        disputed |= choice;
        candidates.insert(ids);
    }
    if candidates.is_empty() { return Ok(None); }
    // Use the same one-to-one solver for a floor choice. The user selects a
    // tower, not a particular permutation of the remaining parallel lines.
    let id_pair = |&(n,r,m,s,_): &RiserEdge| [nets[n].runs[r].id,nets[m].runs[s].id];
    let live = match_risers(proj,&nets,edges.clone(),None);
    if let Some(ids) = live.iter().map(id_pair).find(|ids| candidates.contains(ids)) {
        return Ok(Some(ids));
    }
    if !disputed { return Ok(None); }
    if candidates.len() != 1 {
        // Restrict only the named endpoint's side, never force a different
        // shared landing to choose a tower just because it is nearby.
        let selected = edges.into_iter().filter(|edge| {
            let ids = id_pair(edge);
            (anchor[0] != Some(ids[0]) || nets[edge.2].level==levels[1])
                && (anchor[1] != Some(ids[1]) || nets[edge.0].level==levels[0])
        }).collect();
        let forced = match_risers(proj,&nets,selected,None);
        if let Some(ids) = forced.iter().map(id_pair).find(|ids| candidates.contains(ids)) {
            return Ok(Some(ids));
        }
        let choices = candidates.iter().map(|[a,b]|format!("#{a} → #{b}")).collect::<Vec<_>>().join(", ");
        return Err(format!("{} → {} 입상 후보가 여러 개입니다 ({choices}). 바깥 끝 위치를 지정하세요",
            proj.level_name(levels[0]),proj.level_name(levels[1])));
    }
    Ok(candidates.into_iter().next())
}

fn riser_edges(proj: &Project, nets: &[LevelNet], choices: Option<&mut Vec<String>>) -> Vec<(usize, usize, usize, usize, f32)> {
    match_risers(proj,nets,riser_candidates(proj,nets),choices)
}

fn match_risers(proj: &Project, nets: &[LevelNet], mut out: Vec<RiserEdge>, choices: Option<&mut Vec<String>>) -> Vec<RiserEdge> {
    // One side cannot choose a tower by proximity or by maximising the
    // number of connections. Reject ambiguous storeys before pairing runs.
    let mut storeys = BTreeMap::new();
    for &(n, r, m, s, _) in &out {
        for (side, level) in [((n, r, true), m), ((m, s, false), n)] {
            let choice = storeys.entry(side).or_insert(Some(level));
            if *choice != Some(level) { *choice = None; }
        }
    }
    // Report only alternatives surviving both ends' direction and tower
    // constraints, before discarding ambiguous sides. No guessed repair.
    if let Some(notes) = choices {
        let mut options = BTreeMap::<(u64, bool), BTreeSet<usize>>::new();
        for &(n, r, m, s, _) in &out {
            for (side, peer) in [((n,r,true),m), ((m,s,false),n)] {
                if storeys[&side].is_none() {
                    let (net, run, up) = side;
                    options.entry((nets[net].runs[run].id, up)).or_default().insert(nets[peer].level);
                }
            }
        }
        for ((id, up), levels) in options {
            let side = if up { "위쪽" } else { "아래쪽" };
            let names = levels.into_iter().map(|l| format!("{} ({}번)", proj.level_name(l), l))
                .collect::<Vec<_>>().join(", ");
            notes.push(format!("입상 #{id} {side} 미연결. 연결할 동을 선택하세요 ({names})"));
        }
    }
    out.retain(|&(n, r, m, s, _)| storeys[&(n, r, true)] == Some(m)
        && storeys[&(m, s, false)] == Some(n));
    let pairs: Vec<_> = out.iter().map(|&(n, r, m, s, _)| {
        let distance = riser_match::Distance::between(nets[n].runs[r].out.unwrap(), nets[m].runs[s].out.unwrap());
        ((n, r, true), (m, s, false), distance)
    }).collect();
    let matches = riser_match::forced(&pairs);
    out.into_iter().zip(matches).filter_map(|(edge, keep)| keep.then_some(edge)).collect()
}

/// The risers between levels, from the riser stubs of the model (2g 3.1: the sections
/// of the riser networks).
pub fn riser_links(proj: &Project) -> Vec<RiserLink> {
    links_with_choices(proj, None)
}

pub(crate) fn riser_check_summary(proj: &Project) -> String {
    let mut choices = Vec::new();
    let links = links_with_choices(proj, Some(&mut choices));
    let mut summary = riser_summary(&links);
    for note in choices {
        summary.push_str(" · ");
        summary.push_str(&note);
    }
    summary
}

fn links_with_choices(proj: &Project, choices: Option<&mut Vec<String>>) -> Vec<RiserLink> {
    let nets = level_nets(proj);
    riser_edges(proj, &nets, choices)
        .into_iter()
        .map(|(ni, ri, nu, si, len)| {
            let (r, s) = (&nets[ni].runs[ri], &nets[nu].runs[si]);
            RiserLink { class: r.class, lower: r.id, upper: s.id, lower_level: nets[ni].level, p: r.out.unwrap_or(P2 { x: 0.0, y: 0.0 }), w: r.w.min(s.w), h: r.h.min(s.h), len_mm: len }
        })
        .collect()
}

/// `층간 입상 n개, 합계 x m`
pub fn riser_summary(links: &[RiserLink]) -> String {
    let m = links.iter().fold(0.0f32, |s, l| s + l.len_mm) / 1000.0 + 0.0;
    format!("층간 입상 {}개, 합계 {m:.1} m", links.len())
}

// ---------------------------------------------------------------------------
// Blocked links
// ---------------------------------------------------------------------------

/// What a vertical link runs into.
#[derive(Clone, Debug, PartialEq)]
pub enum Blocker {
    Run(u64, RunClass),
    /// Index of a reference box.
    Obstacle(usize),
    /// A light or diffuser body.
    Fixture(u64, FixKind),
    /// The riser of another system between levels (its stub id).
    Riser(u64, RunClass),
    /// A run of another storey reaching into this one (2c 1.1): id, its storey.
    Other(u64, RunClass, usize),
    /// A column (2e 2.3).
    Column(u64),
}

impl Blocker {
    pub fn label(&self) -> String {
        match self {
            Blocker::Run(id, c) => format!("{} #{id}", c.label()),
            Blocker::Obstacle(k) => format!("참조 장애물 #{k}"),
            Blocker::Fixture(id, k) => format!("{} #{id} 몸체", k.label()),
            Blocker::Riser(id, c) => format!("{} 입상(#{id})", c.label()),
            Blocker::Other(id, c, l) => format!("{}층 {} #{id}", l + 1, c.label()),
            Blocker::Column(id) => format!("기둥 #{id}"),
        }
    }
    /// The label with storey and box names (2c 1.3): `1층 배관 #5`, `브리프 장애물 2`.
    pub fn label_in(&self, proj: &Project, names: &[String]) -> String {
        match self {
            Blocker::Obstacle(k) => names.get(*k).cloned().unwrap_or_else(|| self.label()),
            Blocker::Other(id, c, l) => format!("{} {} #{id}", proj.level_name(*l), c.label()),
            _ => self.label(),
        }
    }
    pub fn id(&self) -> Option<u64> {
        match self {
            Blocker::Run(id, _) | Blocker::Fixture(id, _) | Blocker::Riser(id, _) | Blocker::Other(id, _, _) | Blocker::Column(id) => Some(*id),
            Blocker::Obstacle(_) => None,
        }
    }
}

/// A vertical link whose box meets something else.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockedLink {
    pub link: VerticalLink,
    pub by: Blocker,
}

/// The riser column of a stub on its level: plan box and height range above the level
/// (from the floor up to the stub when one is below, from the stub up to the storey when
/// one is above).
pub fn riser_columns(proj: &Project) -> Vec<(usize, u64, RunClass, Quad, (f32, f32))> {
    let nets = level_nets(proj);
    // 2g 3.1: the sections of the riser networks
    let edges = riser_edges(proj, &nets, None);
    let mut out = Vec::new();
    for (ni, net) in nets.iter().enumerate() {
        for (ri, r) in net.runs.iter().enumerate().filter(|(_, r)| r.riser) {
            let Some(o) = r.out else { continue };
            let below = edges.iter().any(|e| (e.2, e.3) == (ni, ri));
            let above = edges.iter().any(|e| (e.0, e.1) == (ni, ri));
            if !below && !above {
                continue;
            }
            let lo = if below { 0.0 } else { r.base };
            let hi = if above { net.height.max(r.zr().1) } else { r.base };
            let q = box_quad(o.x - r.w * 0.5, o.y - r.w * 0.5, o.x + r.w * 0.5, o.y + r.w * 0.5);
            out.push((net.level, r.id, r.class, q, (lo, hi)));
        }
    }
    out
}

/// Vertical links whose box (link section, from bottom to top) meets, by more than `tol`
/// mm: a duct, pipe or tray of another system, a reference box (absolute heights), the
/// body of a light or diffuser (100 mm above its face) other than its own, or the riser
/// of another system.
pub fn blocked_links(proj: &Project, links: &[VerticalLink], tol: f32, obstacles: &[([f32; 3], [f32; 3])]) -> Vec<BlockedLink> {
    let nets = level_nets(proj);
    let columns = riser_columns(proj);
    // 2c 1.1: runs that leave their own storey's heights (absolute), to check links of
    // the storeys they reach into
    let mut reaching: Vec<(usize, u64, RunClass, Quad, (f32, f32))> = Vec::new();
    let riser_ids: std::collections::BTreeSet<u64> = columns.iter().map(|c| c.1).collect();
    for n in &nets {
        let (lo, hi) = proj.levels.get(n.level).map_or((n.elev, f32::MAX), |l| (l.elev, l.elev + l.height));
        for r in &n.runs {
            let z = (r.zr().0 + n.elev, r.zr().1 + n.elev);
            if (z.0 < lo - tol || z.1 > hi + tol) && !riser_ids.contains(&r.id) {
                reaching.push((n.level, r.id, r.class, r.quad(), z));
            }
        }
    }
    let mut out = Vec::new();
    for l in links {
        let Some(net) = nets.iter().find(|n| n.level == l.level) else { continue };
        let lq = l.quad();
        let lz = (l.z_bot, l.z_top);
        let mut hit: Option<Blocker> = None;
        for r in &net.runs {
            if r.class == l.class || r.id == l.run || Some(r.id) == l.other_run {
                continue;
            }
            if z_overlap(lz, r.zr(), tol) && quads_overlap(&lq, &r.quad(), tol) {
                hit = Some(Blocker::Run(r.id, r.class));
                break;
            }
        }
        if hit.is_none() {
            for (k, (mn, mx)) in obstacles.iter().enumerate() {
                let oq = box_quad(mn[0].min(mx[0]), mn[1].min(mx[1]), mn[0].max(mx[0]), mn[1].max(mx[1]));
                let oz = (mn[2].min(mx[2]) - net.elev, mn[2].max(mx[2]) - net.elev);
                if z_overlap(lz, oz, tol) && quads_overlap(&lq, &oq, tol) {
                    hit = Some(Blocker::Obstacle(k));
                    break;
                }
            }
        }
        if hit.is_none() {
            for f in net.fixtures.iter().filter(|f| matches!(f.kind, FixKind::Light | FixKind::Terminal(_))) {
                if Some(f.id) == l.fixture {
                    continue;
                }
                if z_overlap(lz, (f.z, f.z + BODY_MM), tol) && quads_overlap(&lq, &f.quad(), tol) {
                    hit = Some(Blocker::Fixture(f.id, f.kind));
                    break;
                }
            }
        }
        if hit.is_none() {
            let abs = (lz.0 + net.elev, lz.1 + net.elev);
            for (lvl, id, class, q, z) in &reaching {
                if *lvl == l.level || *class == l.class || *id == l.run {
                    continue;
                }
                if z_overlap(abs, *z, tol) && quads_overlap(&lq, q, tol) {
                    hit = Some(Blocker::Other(*id, *class, *lvl));
                    break;
                }
            }
        }
        if hit.is_none() {
            for (lvl, id, class, q, zr) in &columns {
                if *lvl != l.level || *class == l.class || *id == l.run {
                    continue;
                }
                if z_overlap(lz, *zr, tol) && quads_overlap(&lq, q, tol) {
                    hit = Some(Blocker::Riser(*id, *class));
                    break;
                }
            }
        }
        if let Some(by) = hit {
            out.push(BlockedLink { link: l.clone(), by });
        }
    }
    out
}

/// Links to diffusers whose neck a lower duct of the same system partly covers
/// (geometry-11): `(link, duct)`.
pub fn shadowed_links(proj: &Project, links: &[VerticalLink], tol: f32) -> Vec<(VerticalLink, u64)> {
    let nets = level_nets(proj);
    let mut out = Vec::new();
    for l in links.iter().filter(|l| l.fixture.is_some() && matches!(l.class, RunClass::Duct(_))) {
        let Some(net) = nets.iter().find(|n| n.level == l.level) else { continue };
        let lq = l.quad();
        for r in &net.runs {
            if r.class != l.class || r.id == l.run || !z_overlap((l.z_bot, l.z_top), r.zr(), tol) {
                continue;
            }
            if quads_overlap(&lq, &r.quad(), tol) {
                out.push((l.clone(), r.id));
                break;
            }
        }
    }
    out
}

/// Runs that cross the riser of another system between levels: `(level, run, stub)`.
pub fn runs_through_risers(proj: &Project, tol: f32) -> Vec<(usize, u64, u64)> {
    let nets = level_nets(proj);
    let mut out = Vec::new();
    for (lvl, id, class, q, zr) in riser_columns(proj) {
        let Some(net) = nets.iter().find(|n| n.level == lvl) else { continue };
        for r in &net.runs {
            if r.class == class || r.id == id {
                continue;
            }
            if z_overlap(zr, r.zr(), tol) && quads_overlap(&q, &r.quad(), tol) {
                out.push((lvl, r.id, id));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Risers (2e 2): one function for every riser check and size
// ---------------------------------------------------------------------------

/// Which way a riser's load runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    /// Fed from below the lowest storey (no source in the model: assumed).
    Up,
    /// Fed from the source on this storey.
    From(usize),
    /// A drain: down to the lowest storey.
    Down,
    /// A duct or tray with no source in the model.
    Unknown,
    /// Two or more sources.
    Many,
}

/// One storey's stub of a riser.
#[derive(Clone, Debug, PartialEq)]
pub struct RiserStub {
    pub id: u64,
    pub level: usize,
    /// DN of a pipe, width of a duct or tray.
    pub size: f32,
    /// What its storey takes from the riser, counted on the model (heads, LPM, CMH),
    /// shared by the stubs of its storey's run network.
    pub own: f32,
    /// What passes through this section.
    pub carried: f32,
    /// Sources joined to it on its storey (AHU or fan, panel, pump or chiller).
    pub sources: Vec<u64>,
    /// 2g 3.1: its outer end (the spot of this section) and plan size.
    pub at: P2,
    pub w: f32,
}

/// 2g 3.1: one riser network of a system: the storeys' run networks that hold its
/// stubs, joined by the sections between directly adjacent storeys; lowest floor first.
#[derive(Clone, Debug, PartialEq)]
pub struct RiserGroup {
    pub class: RunClass,
    /// The riser's spot (the lowest stub's outer end).
    pub at: P2,
    /// Its section in plan (the widest stub).
    pub w: f32,
    pub stubs: Vec<RiserStub>,
    pub flow: Flow,
    /// Why the size is not evaluated, for a fire or water riser whose load cannot be
    /// counted on the model.
    pub uncounted: Option<String>,
    /// Equipment the group's runs join (its own: never in its way).
    pub own_equipment: BTreeSet<u64>,
    connected_runs: BTreeSet<u64>,
    /// 2g 3.3: with two or more sources, what each section carries when the source
    /// that needs most feeds it alone (for sizing new risers); else the same as `carried`.
    pub carried_max: Vec<f32>,
}

impl RiserGroup {
    /// Unit of the load: heads, LPM or CMH; none for the kinds whose load the model does
    /// not hold (drain, tray, cold and hot water).
    pub fn unit(&self) -> Option<&'static str> {
        match self.class {
            RunClass::Pipe(PipeSys::Fire) => Some("헤드"),
            RunClass::Pipe(PipeSys::HwSupply | PipeSys::HwReturn) => Some("LPM"),
            RunClass::Duct(_) => Some("CMH"),
            _ => None,
        }
    }
    /// The DN a load needs, as a run sizes it (NFPC 103 table for heads; 1.8 m/s and
    /// 350 Pa/m for LPM). Ducts are not sized here.
    pub fn need(&self, load: f32) -> Option<f32> {
        match self.class {
            RunClass::Pipe(PipeSys::Fire) => Some(crate::nfpc::nfpc103_recommended_dn_for_heads(load.round().max(0.0) as usize)),
            RunClass::Pipe(PipeSys::HwSupply | PipeSys::HwReturn) => Some(crate::mepeng::recommend_pipe_dn(load, 120.0, 1.8, 350.0)),
            _ => None,
        }
    }
    /// Is the size evaluated: a pipe kind with a size rule, its load counted and one
    /// way for it to run.
    pub fn sized(&self) -> bool {
        self.need(1.0).is_some() && self.uncounted.is_none() && !matches!(self.flow, Flow::Many | Flow::Unknown)
    }
    /// `1F 소화 입상 #12` (its lowest stub).
    pub fn name(&self, proj: &Project) -> String {
        self.stub_name(proj, &self.stubs[0])
    }
    /// `2F 냉온수 공급 입상 #14`: one section.
    pub fn stub_name(&self, proj: &Project, s: &RiserStub) -> String {
        format!("{} {} 입상 #{}", proj.level_name(s.level), self.kind_name(), s.id)
    }
    /// `소화`, `냉온수 공급`, `급기 덕트`, `트레이`.
    pub fn kind_name(&self) -> String {
        match self.class {
            RunClass::Pipe(p) => p.name().to_string(),
            RunClass::Duct(d) => format!("{} 덕트", d.name()),
            RunClass::Tray(TraySys::Power) => "트레이".to_string(),
            RunClass::Tray(TraySys::Comm) => "통신 트레이".to_string(),
        }
    }
    /// What is assumed about where it is fed, for a reply or a reason.
    pub fn source_note(&self, proj: &Project) -> String {
        match self.flow {
            Flow::Up => "공급원을 아래로 가정".to_string(),
            Flow::From(l) => format!("공급원 {}", proj.level_name(l)),
            Flow::Down => "아래로 배수".to_string(),
            Flow::Unknown => "공급원이 모델에 없음".to_string(),
            Flow::Many => "공급원이 2개 이상이라 크기 평가 안 함".to_string(),
        }
    }
}

/// Does equipment `f` feed runs of `class` (the source of a riser of it)? 2g 3.4: drains
/// (오수, 배수, 우수, 통기) flow down and have no source.
fn feeds(class: RunClass, f: FixKind) -> bool {
    match (class, f) {
        (RunClass::Duct(_), FixKind::Equip(et)) => matches!(et, EquipType::Ahu | EquipType::Fcu | EquipType::Fan | EquipType::Custom(_)),
        (RunClass::Pipe(PipeSys::Sanitary), _) => false,
        (RunClass::Pipe(PipeSys::Fire), FixKind::Equip(et)) => matches!(et, EquipType::Pump),
        (RunClass::Pipe(_), FixKind::Equip(et)) => matches!(et, EquipType::Pump | EquipType::Chiller),
        (RunClass::Tray(_), FixKind::Panel) => true,
        _ => false,
    }
}

/// Runs joined to run `i` on its storey (its class), `i` too.
fn component(an: &Analysis, i: usize) -> Vec<usize> {
    let mut seen = BTreeSet::from([i]);
    let mut st = vec![i];
    while let Some(u) = st.pop() {
        for &v in &an.joins.adj[u] {
            if seen.insert(v) {
                st.push(v);
            }
        }
    }
    seen.into_iter().collect()
}

/// Union these IDs before assigning the room load. Two AHUs on the same
/// supply duct both reach the same terminals.
fn ahu_terminals(net: &LevelNet, an: &Analysis, ahu: usize) -> BTreeSet<usize> {
    let mut runs = BTreeSet::new();
    for (i, r) in net.runs.iter().enumerate() {
        if r.class == RunClass::Duct(DuctSys::Supply) && an.run_fix[i].contains(&ahu) {
            runs.extend(component(an, i));
        }
    }
    runs.iter().flat_map(|&i| an.run_fix[i].iter().copied())
        .filter(|&fi| net.fixtures[fi].kind == FixKind::Terminal(DuctSys::Supply)).collect()
}

// Resolve boundary ownership once per terminal and storey. Use the same
// inclusive rectangles and lowest room id as TAB and the room-load table.
struct ServedRooms {
    owners: Vec<Option<usize>>,
    totals: Vec<(usize,f32)>,
}
impl ServedRooms {
    fn new(net:&LevelNet,rooms:&[(P2,P2,f32)])->Self {
        let mut totals:Vec<_>=rooms.iter().map(|r|(0,r.2)).collect();
        let owners=net.fixtures.iter().map(|f|{
            if f.kind!=FixKind::Terminal(DuctSys::Supply){return None;}
            let i=rooms.iter().position(|&(a,b,_)|crate::hvacload::room_contains(a,b,f.p))?;
            totals[i].0+=1;
            Some(i)
        }).collect();
        Self{owners,totals}
    }
    fn terminal_lpm(&self,mine:&BTreeSet<usize>)->f32 {
        let mut counts=vec![0;self.totals.len()];
        for &fi in mine {if let Some(i)=self.owners[fi]{counts[i]+=1;}}
        self.totals.iter().zip(counts).filter(|((n,_),_)|*n>0)
            .map(|(&(all,w),own)|w*own as f32/all as f32).sum()
    }
}

/// 2g 3.1: what each stub of one network carries with the load fed from `root` (a node):
/// a stub joined toward the root carries all beyond its node (shared by the parallel
/// sections between the same two nodes), a stub joined away from it what is beyond it;
/// with the feed assumed from below, the root's stubs with no lower section share all.
/// `nodes`: own load of each node; `pairs`: (node a, node b, sections); `stub_node`,
/// `stub_edges`: per stub its node and (other node, stub is the lower one).
fn carried_from(root: usize, below: bool, own: &[f32], pairs: &BTreeMap<(usize, usize), usize>, stub_node: &[usize], stub_edges: &[Vec<(usize, bool)>]) -> Vec<f32> {
    let n = own.len();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(a, b) in pairs.keys() {
        adj[a].push(b);
        adj[b].push(a);
    }
    let mut parent: Vec<Option<usize>> = vec![None; n];
    let mut seen = vec![false; n];
    let mut order = vec![root];
    seen[root] = true;
    let mut k = 0;
    while k < order.len() {
        let u = order[k];
        k += 1;
        for &v in &adj[u] {
            if !seen[v] {
                seen[v] = true;
                parent[v] = Some(u);
                order.push(v);
            }
        }
    }
    let mut sub: Vec<f32> = own.to_vec();
    for &u in order.iter().rev() {
        if let Some(p) = parent[u] {
            sub[p] += sub[u];
        }
    }
    let mult = |a: usize, b: usize| pairs.get(&(a.min(b), a.max(b))).copied().unwrap_or(1).max(1) as f32;
    let total: f32 = own.iter().sum();
    let entries = (0..stub_node.len()).filter(|&s| stub_node[s] == root && !stub_edges[s].iter().any(|&(_, lower)| !lower)).count().max(1) as f32;
    (0..stub_node.len())
        .map(|s| {
            let u = stub_node[s];
            // One physical stub must accommodate either side of a landing.
            let incoming = if let Some(p) = parent[u].filter(|p| stub_edges[s].iter().any(|&(v, _)| v == *p)) {
                sub[u] / mult(u, p)
            } else if u == root && below && !stub_edges[s].iter().any(|&(_, lower)| !lower) {
                total / entries
            } else { 0.0 };
            let mut beyond: BTreeSet<usize> = BTreeSet::new();
            beyond.extend(stub_edges[s].iter().map(|&(v, _)| v).filter(|&v| parent[v] == Some(u)));
            incoming.max(beyond.iter().map(|&v| sub[v] / mult(u, v)).sum())
        })
        .collect()
}

/// 2e 2, 2g 3.1: every riser network of the model. Its points are the storeys' run
/// networks that hold stubs, its lines the sections between stubs of directly adjacent
/// storeys meeting within 50 mm (as `riser_links`); each storey's load is counted on the
/// model as it is now (heads joined to its runs, the water of the AHUs they join, the
/// air of the diffusers), the sources joined to them, which way the load runs and what
/// passes through each section. The notes' HEADS, Q and storey text are not read.
pub fn riser_groups(proj: &Project) -> Vec<RiserGroup> {
    let nets = level_nets(proj);
    let order = proj.levels_by_height();
    let rank = |l: usize| order.iter().position(|&x| x == l).unwrap_or(usize::MAX);
    // (net index, run index) of every stub
    let stubs: Vec<(usize, usize)> = nets.iter().enumerate().flat_map(|(ni, n)| n.runs.iter().enumerate().filter(|(_, r)| r.riser && r.out.is_some()).map(move |(ri, _)| (ni, ri))).collect();
    if stubs.is_empty() {
        return Vec::new();
    }
    let index: BTreeMap<(usize, usize), usize> = stubs.iter().enumerate().map(|(k, &s)| (s, k)).collect();
    let analyses: Vec<Option<Analysis>> = nets.iter().map(|n| n.runs.iter().any(|r| r.riser).then(|| analyse(n))).collect();
    let water = stubs.iter().any(|&(ni, ri)| matches!(nets[ni].runs[ri].class, RunClass::Pipe(PipeSys::HwSupply | PipeSys::HwReturn)));
    let loads = if water { crate::hvacload::compute_room_loads(proj) } else { Vec::new() };
    let mut by_level=BTreeMap::<usize,Vec<_>>::new();
    let mut served_rooms=BTreeMap::new();
    if water {
        let rates:BTreeMap<_,_>=loads.iter().map(|x|(x.room_id,x.chilled_water_lpm)).collect();
        for e in &proj.elements {
            if let Kind::Room{a,b,..}=e.kind{
                by_level.entry(e.level).or_default().push((e.id,a,b,*rates.get(&e.id).unwrap_or(&0.)));
            }
        }
        for net in &nets {
            let mut rooms=by_level.remove(&net.level).unwrap_or_default();
            rooms.sort_unstable_by_key(|r|r.0);
            let bounds=rooms.into_iter().map(|(_,a,b,q)|(a,b,q)).collect::<Vec<_>>();
            served_rooms.insert(net.level,ServedRooms::new(net,&bounds));
        }
    }
    // the points: per stub, its storey's run network (stubs sharing one share a point)
    let mut node_of: Vec<usize> = vec![usize::MAX; stubs.len()];
    let mut nodes: Vec<(usize, Vec<usize>)> = Vec::new(); // (net, run component)
    for k in 0..stubs.len() {
        if node_of[k] != usize::MAX {
            continue;
        }
        let (ni, ri) = stubs[k];
        let Some(an) = analyses[ni].as_ref() else { continue };
        let comp = component(an, ri);
        for &c in &comp {
            if let Some(&j) = index.get(&(ni, c)) {
                node_of[j] = nodes.len();
            }
        }
        nodes.push((ni, comp));
    }
    // the lines
    let edges: Vec<(usize, usize)> = riser_edges(proj, &nets, None).into_iter().filter_map(|(a, ra, b, rb, _)| Some((*index.get(&(a, ra))?, *index.get(&(b, rb))?))).collect();
    let mut uf: Vec<usize> = (0..nodes.len()).collect();
    fn find(uf: &mut [usize], x: usize) -> usize {
        let mut r = x;
        while uf[r] != r {
            r = uf[r];
        }
        let mut y = x;
        while uf[y] != r {
            let n = uf[y];
            uf[y] = r;
            y = n;
        }
        r
    }
    for &(a, b) in &edges {
        let (x, y) = (find(&mut uf, node_of[a]), find(&mut uf, node_of[b]));
        if x != y {
            uf[x] = y;
        }
    }
    let mut done: BTreeSet<usize> = BTreeSet::new();
    let mut out = Vec::new();
    for k0 in 0..stubs.len() {
        let g0 = find(&mut uf, node_of[k0]);
        if !done.insert(g0) {
            continue;
        }
        let gnodes: Vec<usize> = (0..nodes.len()).filter(|&n| find(&mut uf, n) == g0).collect();
        let local = |n: usize| gnodes.iter().position(|&x| x == n).unwrap_or(0);
        let mut members: Vec<usize> = (0..stubs.len()).filter(|&k| gnodes.contains(&node_of[k])).collect();
        members.sort_by_key(|&k| (rank(nets[stubs[k].0].level), nets[stubs[k].0].level, k));
        let class = nets[stubs[k0].0].runs[stubs[k0].1].class;
        let mut uncounted: Option<String> = None;
        let mut own_equipment = BTreeSet::new();
        let mut connected_runs = BTreeSet::new();
        let mut node_own: Vec<f32> = vec![0.0; gnodes.len()];
        let mut node_src: Vec<Vec<u64>> = vec![Vec::new(); gnodes.len()];
        for (li, &n) in gnodes.iter().enumerate() {
            let (ni, comp) = &nodes[n];
            let net = &nets[*ni];
            let Some(an) = analyses[*ni].as_ref() else { continue };
            connected_runs.extend(comp.iter().map(|&c| net.runs[c].id));
            let fixes: BTreeSet<usize> = comp.iter().flat_map(|&c| an.run_fix[c].iter().copied()).collect();
            node_src[li] = fixes.iter().filter(|&&fi| feeds(class, net.fixtures[fi].kind)).map(|&fi| net.fixtures[fi].id).collect();
            // A fan can touch a water stub in plan without being its equipment.
            own_equipment.extend(fixes.iter().map(|&fi| &net.fixtures[fi]).filter(|f| {
                f.is_box() && !matches!((class, f.kind), (RunClass::Pipe(_), FixKind::Equip(EquipType::Fan)))
            }).map(|f| f.id));
            node_own[li] = match class {
                RunClass::Pipe(PipeSys::Fire) => fixes.iter().filter(|&&fi| net.fixtures[fi].kind == FixKind::Sprinkler).count() as f32,
                RunClass::Pipe(PipeSys::HwSupply | PipeSys::HwReturn) => {
                    let mut terminals = BTreeSet::new();
                    for &fi in fixes.iter().filter(|&&fi| net.fixtures[fi].kind == FixKind::Equip(EquipType::Ahu)) {
                        let served = ahu_terminals(net, an, fi);
                        if served.is_empty() {
                            uncounted = Some(format!("{} AHU #{}에 이어진 공급 디퓨저 없음", proj.level_name(net.level), net.fixtures[fi].id));
                        }
                        terminals.extend(served);
                    }
                    served_rooms[&net.level].terminal_lpm(&terminals)
                }
                RunClass::Duct(sys) => fixes.iter().filter(|&&fi| net.fixtures[fi].kind == FixKind::Terminal(sys)).map(|&fi| net.fixtures[fi].flow).sum(),
                _ => 0.0,
            };
        }
        // sections between the points (parallel ones counted)
        let mut pairs: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        let mut stub_edges: Vec<Vec<(usize, bool)>> = vec![Vec::new(); members.len()];
        let pos = |k: usize| members.iter().position(|&m| m == k);
        for &(a, b) in &edges {
            let (Some(pa), Some(pb)) = (pos(a), pos(b)) else { continue };
            let (na, nb) = (local(node_of[a]), local(node_of[b]));
            *pairs.entry((na.min(nb), na.max(nb))).or_default() += 1;
            stub_edges[pa].push((nb, true));
            stub_edges[pb].push((na, false));
        }
        if pairs.len() + 1 > gnodes.len() {
            uncounted = Some("두 입상이 이어짐".to_string());
        }
        let stub_node: Vec<usize> = members.iter().map(|&k| local(node_of[k])).collect();
        let src_nodes: Vec<usize> = (0..gnodes.len()).filter(|&li| !node_src[li].is_empty()).collect();
        let level_of = |li: usize| nets[nodes[gnodes[li]].0].level;
        let flow = match (src_nodes.len(), class) {
            (_, RunClass::Pipe(PipeSys::Sanitary)) => Flow::Down,
            (0, RunClass::Pipe(_)) => Flow::Up,
            (0, _) => Flow::Unknown,
            (1, _) => Flow::From(level_of(src_nodes[0])),
            _ => Flow::Many,
        };
        let lowest = stub_node[0];
        let carried = match flow {
            Flow::From(_) => carried_from(src_nodes[0], false, &node_own, &pairs, &stub_node, &stub_edges),
            _ => carried_from(lowest, true, &node_own, &pairs, &stub_node, &stub_edges),
        };
        let carried_max = if flow == Flow::Many {
            let each: Vec<Vec<f32>> = src_nodes.iter().map(|&r| carried_from(r, false, &node_own, &pairs, &stub_node, &stub_edges)).collect();
            (0..members.len()).map(|s| each.iter().map(|c| c[s]).fold(0.0, f32::max)).collect()
        } else {
            carried.clone()
        };
        let per_node = |li: usize| stub_node.iter().filter(|&&x| x == li).count().max(1) as f32;
        let list: Vec<RiserStub> = members
            .iter()
            .enumerate()
            .map(|(s, &k)| {
                let (ni, ri) = stubs[k];
                let r = &nets[ni].runs[ri];
                let li = stub_node[s];
                RiserStub { id: r.id, level: nets[ni].level, size: r.w, own: node_own[li] / per_node(li), carried: carried[s], sources: node_src[li].clone(), at: r.out.unwrap_or(P2 { x: 0.0, y: 0.0 }), w: r.w }
            })
            .collect();
        let total: f32 = node_own.iter().sum();
        let w = list.iter().map(|s| s.w).fold(0.0f32, f32::max);
        let mut g = RiserGroup { class, at: list[0].at, w, stubs: list, flow, uncounted, own_equipment, connected_runs, carried_max };
        if g.need(1.0).is_some() && g.uncounted.is_none() && total <= 0.0 {
            g.uncounted = Some(format!("이어진 {} 없음", if class == RunClass::Pipe(PipeSys::Fire) { "헤드" } else { "AHU" }));
        }
        out.push(g);
    }
    out
}

/// A storey a riser must pass with no stub of it there, or a section of it blocked on a
/// storey with a stub: what is in its way (2e 2.3, 2g 3.2).
#[derive(Clone, Debug, PartialEq)]
pub struct RiserGap {
    /// Index in the list of groups.
    pub group: usize,
    pub level: usize,
    pub by: Option<Blocker>,
    /// 2g 3.2: the spot checked (the nearest stub's) and whether the storey has a stub
    /// of the riser there (a blocked section, never a storey to carry it on).
    pub at: P2,
    pub stubbed: bool,
    /// The local stub, or the source stub for a missing section.
    pub stub_id: u64,
}

/// Preserve each contact while checking a resize. Scoring still counts the
/// section once, regardless of the number or order of its obstructions.
#[derive(Clone, Debug)]
pub(crate) struct PathContact {
    stub: u64,
    level: usize,
    z: (f32, f32),
    partner: Blocker,
    depth: [f32;4],
}

impl PathContact {
    pub(crate) fn covered_by(&self, old: &[Self]) -> bool {
        old.iter().any(|c| self.stub == c.stub && self.level == c.level && self.z == c.z
            && self.partner == c.partner && (0..4).all(|k| self.depth[k] <= c.depth[k]))
    }
}

#[allow(clippy::too_many_arguments)]
fn riser_blocker(proj: &Project, net: Option<&LevelNet>, g: &RiserGroup, l: usize, stub: &RiserStub,
                 z: (f32, f32), tol: f32, boxes: &[([f32; 3], [f32; 3])],
                 contacts: &mut Option<&mut Vec<PathContact>>) -> Option<Blocker> {
    let at = stub.at;
    let r = stub.w * 0.5;
    let q = box_quad(at.x-r, at.y-r, at.x+r, at.y+r);
    let elev = proj.levels.get(l).map_or(0.0, |x| x.elev);
    let mut first = None;
    let mut hit = |by: Blocker, other: &Quad| {
        let depth = sat_depth(&q, other);
        if depth > tol {
            if let Some(all) = contacts.as_deref_mut() {
                let [a,b] = q.axes();
                let [c,d] = other.axes();
                let depth = [a,b,c,d].map(|axis| {
                    let (x,y) = q.span(axis);
                    let (u,v) = other.span(axis);
                    y.min(v) - x.max(u)
                });
                all.push(PathContact { stub: stub.id, level: l, z, partner: by.clone(), depth });
            }
            first.get_or_insert(by);
        }
    };
    if let Some(n) = net {
        for s in &n.runs {
            let unrelated = stub.level == l && !s.riser && !g.connected_runs.contains(&s.id);
            if (s.class != g.class || unrelated) && z_overlap(z, s.zr(), tol) {
                hit(Blocker::Run(s.id, s.class), &s.quad());
            }
        }
        for f in &n.fixtures {
            if f.is_box() && !g.own_equipment.contains(&f.id) && z_overlap(z, (f.bot, f.z), tol) {
                hit(Blocker::Fixture(f.id, f.kind), &f.quad());
            }
        }
    }
    for e in proj.elements.iter().filter(|e| e.level == l) {
        if let Kind::Column { p, w, d, h } = &e.kind {
            if z_overlap(z, (0.0, *h), tol) {
                hit(Blocker::Column(e.id), &rect_quad(*p, w*0.5, d*0.5, 0.0));
            }
        }
    }
    for (k, (mn,mx)) in boxes.iter().enumerate() {
        if z_overlap((elev+z.0, elev+z.1), (mn[2].min(mx[2]), mn[2].max(mx[2])), tol) {
            hit(Blocker::Obstacle(k), &box_quad(mn[0].min(mx[0]),mn[1].min(mx[1]),mn[0].max(mx[0]),mn[1].max(mx[1])));
        }
    }
    first
}

/// The gaps of every riser and what blocks each, and (2g 3.2) its blocked sections on
/// storeys with a stub. 2g 3.3: the storeys checked run from the lowest stub to the top
/// stub of the network, whatever its sources (from the building's lowest storey when fed
/// from below or a drain), in the storeys of the riser's building; a storey with a stub
/// of the system at a spot of the riser (50 mm) is not a gap. A section runs from a stub
/// to the stub of the storey above (from the lowest storey's floor when fed from below
/// or a drain).
pub fn riser_gaps(proj: &Project, groups: &[RiserGroup], tol: f32, boxes: &[([f32; 3], [f32; 3])]) -> Vec<RiserGap> {
    riser_gaps_with(proj, groups, tol, boxes, None)
}

pub(crate) fn riser_gaps_with(proj: &Project, groups: &[RiserGroup], tol: f32,
    boxes: &[([f32;3],[f32;3])], mut contacts: Option<&mut Vec<PathContact>>) -> Vec<RiserGap> {
    let nets = level_nets(proj);
    let net_of = |l: usize| nets.iter().find(|n| n.level == l);
    let elev = |l: usize| proj.levels.get(l).map_or(0.0, |x| x.elev);
    let height = |l: usize| proj.levels.get(l).map_or(0.0, |x| x.height);
    let base = |l: usize, id: u64| net_of(l).and_then(|n| n.runs.iter().find(|r| r.id == id)).map(|r| r.base);
    let columns = proj.storey_columns();
    let links = riser_links(proj);
    let mut out: Vec<RiserGap> = Vec::new();
    for (gi, g) in groups.iter().enumerate() {
        let below = matches!(g.flow, Flow::Up | Flow::Down);
        // A common landing can join different shafts or different buildings.
        // Trace only a missing incoming leg of the stub at this actual spot.
        for s in g.stubs.iter().filter(|s| !links.iter().any(|lk| lk.upper == s.id)) {
            // An explicit incoming span outranks the outgoing leg. In
            // particular, a lower shared storey is not evidence for every
            // tower when the roof names the missing storey below it.
            let incoming = if columns.len() > 1 {
                proj.get(s.id).and_then(|e| riser_target(proj, e, false))
            } else { None };
            // The tower above a landing cannot identify the missing tower below.
            let candidates: Vec<_> = columns.iter().filter(|c| c.contains(&s.level)
                && incoming.is_none_or(|target| c.contains(&target))).collect();
            let lower = |l: usize| groups.iter().any(|o| o.class == g.class &&
                o.stubs.iter().any(|t| t.level == l && riser_match::within(t.at, s.at)));
            let matching: Vec<_> = candidates.iter().copied().filter(|c| c.iter().any(|&l|
                elev(l) < elev(s.level) - 1.0 && lower(l))).collect();
            let cols = if matching.is_empty() { &candidates } else { &matching };
            let Some(col) = cols.first() else { continue };
            if matching.is_empty() && !(below && elev(s.level) == elev(g.stubs[0].level)) {
                continue;
            }
            for &l in col.iter().rev().filter(|&&l| elev(l) < elev(s.level) - 1.0) {
                if lower(l) { break; }
                if !cols.iter().all(|c| c.contains(&l)) {
                    break;
                }
                if !out.iter().any(|x| !x.stubbed && x.level == l && groups[x.group].class == g.class && riser_match::within(x.at, s.at)) {
                    let by = riser_blocker(proj, net_of(l), g, l, s, (0.0, height(l)), tol, boxes, &mut contacts);
                    out.push(RiserGap { group: gi, level: l, by, at: s.at, stubbed: false, stub_id: s.id });
                }
                // Repair a missing common landing first. Its lower leg can
                // cross to another tower, unless this span actually goes
                // through the landing to a named lower storey.
                if columns.iter().filter(|c| c.contains(&l)).count() > 1
                    && incoming.is_none_or(|target| elev(target) >= elev(l) - 1.0)
                    && proj.storeys_next(l, false).len() > 1 {
                    break;
                }
            }
        }
        // 2g 3.2: sections on storeys with a stub
        let mut push = |l: usize, s: &RiserStub, z: (f32, f32), out: &mut Vec<RiserGap>| {
            if z.1 - z.0 <= tol {
                return;
            }
            if let Some(by) = riser_blocker(proj, net_of(l), g, l, s, z, tol, boxes, &mut contacts) {
                if !out.iter().any(|x| x.level == l && groups[x.group].class == g.class && riser_match::within(x.at, s.at) && x.by.as_ref() == Some(&by)) {
                    out.push(RiserGap { group: gi, level: l, by: Some(by), at: s.at, stubbed: true, stub_id: s.id });
                }
            }
        };
        for lk in links.iter().filter(|k| g.stubs.iter().any(|s| s.id == k.lower)) {
            let (Some(ls), Some(us)) = (g.stubs.iter().find(|s| s.id == lk.lower), g.stubs.iter().find(|s| s.id == lk.upper)) else { continue };
            if let Some(b) = base(ls.level, ls.id) {
                push(ls.level, ls, (b, height(ls.level)), &mut out);
            }
            if let Some(b) = base(us.level, us.id) {
                push(us.level, us, (0.0, b), &mut out);
            }
        }
        if below {
            // Parallel inlets may join the same main above the floor.
            for s in g.stubs.iter().filter(|s| elev(s.level) == elev(g.stubs[0].level)) {
                if let Some(b) = base(s.level, s.id) {
                    push(s.level, s, (0.0, b), &mut out);
                }
            }
        }
    }
    out
}

/// 2e 2.4: set the DN of the stubs `new` to what they carry in the whole building (the
/// loads of the storeys there before too), and their tags to the load counted. Other
/// stubs are left as they are. Returns the stubs changed.
pub fn size_new_risers(proj: &mut Project, new: &BTreeSet<u64>) -> usize {
    size_new_risers_in(proj, new).iter().filter(|s| s.changed).count()
}

/// One new stub sized by `size_new_risers_in`.
#[derive(Clone, Debug, PartialEq)]
pub struct StubSized {
    pub id: u64,
    pub level: usize,
    pub dn: f32,
    pub changed: bool,
    /// 2g 3.6: why a section with no load got its size.
    pub note: Option<String>,
}

/// 2e 2.4, 2g 3.3, 3.6: as `size_new_risers`; on a network with two or more sources
/// each section takes what it needs when the source that needs most feeds it alone. A
/// section no load passes takes the default DN100, or the larger size of a section next
/// to it on the same riser, and says so.
pub fn size_new_risers_in(proj: &mut Project, new: &BTreeSet<u64>) -> Vec<StubSized> {
    let links = riser_links(proj);
    let mut out: Vec<StubSized> = Vec::new();
    for g in riser_groups(proj) {
        if g.need(1.0).is_none() || g.uncounted.is_some() || g.flow == Flow::Unknown {
            continue;
        }
        let mut sized: BTreeMap<u64, f32> = g.stubs.iter().map(|s| (s.id, s.size)).collect();
        let mut todo: Vec<(usize, Option<String>)> = Vec::new();
        for (k, s) in g.stubs.iter().enumerate().filter(|(_, s)| new.contains(&s.id)) {
            let load = g.carried_max.get(k).copied().unwrap_or(s.carried);
            if load > 0.0 {
                if let Some(need) = g.need(load) {
                    sized.insert(s.id, need);
                }
                todo.push((k, None));
            } else {
                todo.push((k, Some(String::new())));
            }
        }
        for (k, note) in todo {
            let s = &g.stubs[k];
            let mut dn = sized.get(&s.id).copied().unwrap_or(s.size);
            let mut why = None;
            if note.is_some() {
                let next = links.iter().filter_map(|l| if l.lower == s.id { Some(l.upper) } else if l.upper == s.id { Some(l.lower) } else { None }).filter_map(|o| sized.get(&o).copied()).filter(|&d| d > 100.0 + 0.5).fold(0.0f32, f32::max);
                if next > 0.0 {
                    dn = next;
                    why = Some(format!("{} 이 구간을 지나는 부하가 없어 옆 구간과 같은 DN{dn:.0}", proj.level_name(s.level)));
                } else {
                    dn = 100.0;
                    why = Some(format!("{} 이 구간을 지나는 부하가 없어 기본 DN100", proj.level_name(s.level)));
                }
                sized.insert(s.id, dn);
            }
            let load = g.carried_max.get(k).copied().unwrap_or(s.carried);
            let Some(e) = proj.get_mut(s.id) else { continue };
            let mut changed = false;
            if let Kind::Pipe { dia, .. } = &mut e.kind {
                if (*dia - dn).abs() > 0.5 {
                    *dia = dn;
                    changed = true;
                }
            }
            let tag = if g.class == RunClass::Pipe(PipeSys::Fire) { format!("HEADS={load}") } else { format!("Q={load:.1}LPM") };
            let key = if g.class == RunClass::Pipe(PipeSys::Fire) { "HEADS=" } else { "Q=" };
            e.note = e.note.split(' ').map(|t| if t.starts_with(key) { tag.clone() } else { t.to_string() }).collect::<Vec<_>>().join(" ");
            out.push(StubSized { id: s.id, level: s.level, dn, changed, note: why });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Connectivity
// ---------------------------------------------------------------------------

/// Systems a brief left out: their fixtures are counted as excluded, not unserved.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ConnOpts {
    pub no_duct: bool,
    pub no_pipe: bool,
    pub no_tray: bool,
    /// 2d 1.1: the same per storey (bit l: storey l; storeys from 64 are never left out).
    pub no_duct_at: u64,
    pub no_pipe_at: u64,
    pub no_tray_at: u64,
}

impl ConnOpts {
    /// (no duct, no pipe, no tray) on storey `l`.
    pub fn at(&self, l: usize) -> (bool, bool, bool) {
        let bit = |m: u64| l < 64 && m & (1u64 << l) != 0;
        (self.no_duct || bit(self.no_duct_at), self.no_pipe || bit(self.no_pipe_at), self.no_tray || bit(self.no_tray_at))
    }
}

/// What the connectivity check found on all levels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Connectivity {
    pub runs: usize,
    /// `(run, level, end position)` of run ends that join nothing.
    pub open_ends: Vec<(u64, usize, P2)>,
    /// Runs with both ends open.
    pub isolated: Vec<(u64, usize, P2)>,
    /// Outer ends of riser stubs and tie-ins (always counted, never checked).
    pub outside: usize,
    /// Vertical links between two runs (ends meeting at another height).
    pub run_links: usize,
    /// Fixtures no source reaches: `(level, class, kind, fixture ids)`.
    pub unserved: Vec<(usize, RunClass, FixKind, Vec<u64>)>,
    /// Trays no panel or tray riser feeds: `(level, tray ids)`.
    pub tray_no_panel: Vec<(usize, Vec<u64>)>,
    /// Fixture and system pairs checked for `unserved` (the score's denominator).
    pub needs: usize,
    /// Per system: (pairs checked, pairs served).
    pub systems: BTreeMap<System, (usize, usize)>,
    /// Fixtures of systems the brief left out.
    pub excluded: usize,
    /// Levels whose fire network has no riser: the group with the largest pipe is taken
    /// as the source.
    pub fire_assumed: Vec<usize>,
    /// Pipe systems with runs but no source on a level (no riser, pump or chiller):
    /// `(level, class)`; their equipment is not required to be reached.
    pub no_source: Vec<(usize, RunClass)>,
}

impl Connectivity {
    /// Mean over the systems checked of the share of fixtures served (1 with none).
    pub fn served_share(&self) -> f32 {
        let v: Vec<f32> = self.systems.values().filter(|(n, _)| *n > 0).map(|(n, s)| *s as f32 / *n as f32).collect();
        if v.is_empty() {
            1.0
        } else {
            v.iter().sum::<f32>() / v.len() as f32
        }
    }
    /// Open ends (an isolated run counts two).
    pub fn open_count(&self) -> usize {
        self.open_ends.len() + 2 * self.isolated.len()
    }
    /// The connection score (0.1): served share x (1 - open ends / (2 x runs)).
    pub fn ratio(&self) -> f32 {
        self.ratio_with(0, 0)
    }
    /// 2e 2.5: the score with the storey sections of the risers as connections too, of
    /// which `broken` have a critical size or path defect.
    pub fn ratio_with(&self, sections: usize, broken: usize) -> f32 {
        let n = 2 * self.runs + sections;
        let ends = if n == 0 { 1.0 } else { 1.0 - (self.open_count() + broken.min(sections)) as f32 / n as f32 };
        (self.served_share() * ends).clamp(0.0, 1.0)
    }
}

/// Fixture kinds the model connects somewhere (gates-6): a tray to a light, a tray to an
/// AHU, chilled water to an AHU, a drain to an AHU.
#[derive(Clone, Debug, Default)]
struct ModelWide {
    /// 2e 2 (gates-0): riser stubs that feed nothing (a duct or tray riser that reaches no
    /// AHU, fan or panel on any storey): not a source.
    dead_stubs: BTreeSet<u64>,
    /// The model has a fire riser: a storey whose fire pipes have none is cut off from
    /// it, not fed from an assumed source.
    fire_risers: bool,
    light_tray: bool,
    ahu_tray: bool,
    ahu_supply: bool,
    ahu_return: bool,
    ahu_drain: bool,
}

fn model_wide(nets: &[LevelNet]) -> ModelWide {
    let mut m = ModelWide::default();
    for net in nets {
        for r in &net.runs {
            for f in &net.fixtures {
                let is_ahu = f.kind == FixKind::Equip(EquipType::Ahu);
                let relevant = match r.class {
                    // 4C W2 rule 1: only a power tray makes lights and AHUs need one
                    RunClass::Tray(TraySys::Power) => f.kind == FixKind::Light || is_ahu,
                    RunClass::Pipe(PipeSys::HwSupply | PipeSys::HwReturn | PipeSys::Sanitary) => is_ahu,
                    _ => false,
                };
                if !relevant || touch_point(r, f).is_none() {
                    continue;
                }
                match (r.class, f.kind) {
                    (RunClass::Tray(_), FixKind::Light) => m.light_tray = true,
                    (RunClass::Tray(_), _) => m.ahu_tray = true,
                    (RunClass::Pipe(PipeSys::Sanitary), _) => m.ahu_drain = true,
                    (RunClass::Pipe(PipeSys::HwSupply), _) => m.ahu_supply = true,
                    _ => m.ahu_return = true,
                }
            }
        }
    }
    m
}

/// Joins, fixtures reached and runs fed from a source, on one level.
struct Analysis {
    joins: Joins,
    end_ok: Vec<[bool; 2]>,
    run_fix: Vec<Vec<usize>>,
    reached: Vec<bool>,
    classes: BTreeSet<RunClass>,
    /// Classes with runs and a source on the level.
    sourced: BTreeSet<RunClass>,
    fire_assumed: bool,
}

fn analyse(net: &LevelNet) -> Analysis {
    analyse_in(net, &BTreeSet::new(), false)
}

fn analyse_in(net: &LevelNet, dead: &BTreeSet<u64>, no_fire_assume: bool) -> Analysis {
    let n = net.runs.len();
    let joins = level_joins(net);
    let mut end_ok = joins.end_join.clone();
    // runs that reach fixtures
    let mut run_fix: Vec<Vec<usize>> = vec![Vec::new(); n];
    let fquads: Vec<Quad> = net.fixtures.iter().map(Fixture::quad).collect();
    let mut fbins = Bins::new(2000.0);
    for (fi, q) in fquads.iter().enumerate() {
        let (lo, hi) = q.aabb();
        fbins.insert(lo, hi, fi);
    }
    for (i, r) in net.runs.iter().enumerate() {
        let (lo, hi) = grow(r.quad().aabb(), JOIN_MM + 1.0);
        for fi in fbins.query(lo, hi) {
            let f = &net.fixtures[fi];
            if !serves(r.class, f.kind) || touch_point(r, f).is_none() {
                continue;
            }
            run_fix[i].push(fi);
            if f.is_box() {
                for k in box_ends(r, &fquads[fi]) {
                    end_ok[i][k] = true;
                }
            } else {
                for k in 0..2 {
                    if point_gap(r.end(k), &fquads[fi]) <= JOIN_MM + near_quad(r.end(k), &fquads[fi]) {
                        end_ok[i][k] = true;
                    }
                }
            }
        }
    }
    for (i, r) in net.runs.iter().enumerate() {
        for k in 0..2 {
            if r.end_is_out(k) {
                end_ok[i][k] = true;
            }
        }
    }
    // sources
    let classes: BTreeSet<RunClass> = net.runs.iter().map(|r| r.class).collect();
    let mut reached = vec![false; n];
    let mut sourced = BTreeSet::new();
    let mut fire_assumed = false;
    let mut stack: Vec<usize> = Vec::new();
    for class in &classes {
        let members: Vec<usize> = (0..n).filter(|&i| net.runs[i].class == *class).collect();
        let mut src: Vec<usize> = Vec::new();
        for &i in &members {
            let r = &net.runs[i];
            let from_fix = run_fix[i].iter().any(|&fi| match (class, net.fixtures[fi].kind) {
                (RunClass::Duct(_), FixKind::Equip(et)) => matches!(et, EquipType::Ahu | EquipType::Fcu | EquipType::Fan | EquipType::Custom(_)),
                (RunClass::Pipe(PipeSys::Fire), _) => false,
                (RunClass::Pipe(_), FixKind::Equip(et)) => matches!(et, EquipType::Pump | EquipType::Chiller),
                (RunClass::Tray(_), FixKind::Panel) => true,
                _ => false,
            });
            if from_fix || (r.riser && !dead.contains(&r.id)) {
                src.push(i);
            }
        }
        // a fire network with no riser on the level: the group with the largest pipe
        // (then the longest group) is taken as fed from outside the model (gates-1)
        if src.is_empty() && *class == RunClass::Pipe(PipeSys::Fire) && !members.is_empty() && !no_fire_assume {
            let mut group = vec![usize::MAX; n];
            let mut groups: Vec<Vec<usize>> = Vec::new();
            for &i in &members {
                if group[i] != usize::MAX {
                    continue;
                }
                let g = groups.len();
                let mut st = vec![i];
                group[i] = g;
                let mut all = Vec::new();
                while let Some(u) = st.pop() {
                    all.push(u);
                    for &v in &joins.adj[u] {
                        if group[v] == usize::MAX {
                            group[v] = g;
                            st.push(v);
                        }
                    }
                }
                groups.push(all);
            }
            let key = |g: &Vec<usize>| {
                let d = g.iter().map(|&i| net.runs[i].w).fold(0.0f32, f32::max);
                let l: f32 = g.iter().map(|&i| net.runs[i].len()).sum();
                (d, l)
            };
            if let Some(best) = groups.iter().max_by(|x, y| {
                let (a, b) = (key(x), key(y));
                a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
            }) {
                src = best.clone();
                fire_assumed = true;
            }
        }
        if !src.is_empty() {
            sourced.insert(*class);
        }
        for i in src {
            if !reached[i] {
                reached[i] = true;
                stack.push(i);
            }
        }
    }
    while let Some(i) = stack.pop() {
        for &j in &joins.adj[i] {
            if !reached[j] {
                reached[j] = true;
                stack.push(j);
            }
        }
    }
    Analysis { joins, end_ok, run_fix, reached, classes, sourced, fire_assumed }
}

fn level_connectivity(net: &LevelNet, wide: &ModelWide, opts: &ConnOpts, out: &mut Connectivity) {
    let n = net.runs.len();
    out.runs += n;
    let an = analyse_in(net, &wide.dead_stubs, wide.fire_risers);
    out.run_links += an.joins.steps.len();
    if an.fire_assumed {
        out.fire_assumed.push(net.level);
    }
    for (i, r) in net.runs.iter().enumerate() {
        if r.end_is_out(0) || r.end_is_out(1) {
            out.outside += 1;
        }
        match (an.end_ok[i][0], an.end_ok[i][1]) {
            // both ends free but other runs tee into its body: two open ends, not isolated
            (false, false) if !an.joins.adj[i].is_empty() => {
                out.open_ends.push((r.id, net.level, r.a));
                out.open_ends.push((r.id, net.level, r.b));
            }
            (false, false) => out.isolated.push((r.id, net.level, r.a)),
            (false, true) => out.open_ends.push((r.id, net.level, r.a)),
            (true, false) => out.open_ends.push((r.id, net.level, r.b)),
            _ => {}
        }
    }
    // a pipe system (chilled/hot water, drain) with runs here but no riser, pump or
    // chiller: one Info per system and level, its equipment is not required
    let unsourced = |sys: System| an.classes.iter().any(|c| c.system() == sys) && !an.sourced.iter().any(|c| c.system() == sys);
    let mut seen: Vec<System> = Vec::new();
    for c in &an.classes {
        let sys = c.system();
        if matches!(c, RunClass::Pipe(s) if *s != PipeSys::Fire) && unsourced(sys) && !seen.contains(&sys) {
            seen.push(sys);
            out.no_source.push((net.level, *c));
        }
    }
    // fixtures each needed system must reach (2.5)
    let mut unserved: BTreeMap<(RunClass, u8), (FixKind, Vec<u64>)> = BTreeMap::new();
    let (no_duct, no_pipe, no_tray) = opts.at(net.level);
    for (fi, f) in net.fixtures.iter().enumerate() {
        let mut needs: Vec<RunClass> = Vec::new();
        let mut excluded = false;
        match f.kind {
            FixKind::Terminal(s) => {
                if no_duct {
                    excluded = true;
                } else {
                    needs.push(RunClass::Duct(s));
                }
            }
            FixKind::Sprinkler => {
                if no_pipe {
                    excluded = true;
                } else {
                    needs.push(RunClass::Pipe(PipeSys::Fire));
                }
            }
            FixKind::Light => {
                if no_tray {
                    excluded = wide.light_tray;
                } else if wide.light_tray {
                    needs.push(RunClass::Tray(TraySys::Power));
                }
            }
            FixKind::Equip(EquipType::Ahu) => {
                if wide.ahu_tray && !no_tray {
                    needs.push(RunClass::Tray(TraySys::Power));
                }
                for (on, sys) in [(wide.ahu_supply, PipeSys::HwSupply), (wide.ahu_return, PipeSys::HwReturn), (wide.ahu_drain, PipeSys::Sanitary)] {
                    let c = RunClass::Pipe(sys);
                    // a system with runs but no source here is reported once, not per AHU
                    if (on || net.runs.iter().any(|r| r.riser && r.class == c)) && !unsourced(c.system()) {
                        needs.push(c);
                    }
                }
            }
            _ => {}
        }
        if excluded {
            out.excluded += 1;
        }
        for c in needs {
            out.needs += 1;
            let ok = (0..n).any(|i| an.reached[i] && net.runs[i].class == c && an.run_fix[i].contains(&fi));
            let e = out.systems.entry(c.system()).or_insert((0, 0));
            e.0 += 1;
            if ok {
                e.1 += 1;
            } else {
                let tag = match f.kind {
                    FixKind::Terminal(_) => 0,
                    FixKind::Sprinkler => 1,
                    FixKind::Light => 2,
                    _ => 3,
                };
                unserved.entry((c, tag)).or_insert((f.kind, Vec::new())).1.push(f.id);
            }
        }
    }
    for ((c, _), (k, ids)) in unserved {
        out.unserved.push((net.level, c, k, ids));
    }
    // 4C W2 rule 2: a communication tray needs no panel (no rack element to feed it)
    let bad: Vec<u64> = (0..n).filter(|&i| net.runs[i].class == RunClass::Tray(TraySys::Power) && !an.reached[i]).map(|i| net.runs[i].id).collect();
    if !bad.is_empty() {
        out.tray_no_panel.push((net.level, bad));
    }
}

/// Connectivity of every level (each level on its own; what the model connects anywhere
/// decides which lights and AHU connections are required).
pub fn connectivity_with(proj: &Project, opts: &ConnOpts) -> Connectivity {
    let nets = level_nets(proj);
    let mut wide = model_wide(&nets);
    if nets.iter().any(|n| n.runs.iter().any(|r| r.riser)) {
        let groups = riser_groups(proj);
        wide.dead_stubs = groups.iter().filter(|g| g.flow == Flow::Unknown).flat_map(|g| g.stubs.iter().map(|s| s.id)).collect();
        wide.fire_risers = groups.iter().any(|g| g.class == RunClass::Pipe(PipeSys::Fire));
    }
    let mut out = Connectivity::default();
    for net in &nets {
        level_connectivity(net, &wide, opts, &mut out);
    }
    out
}

/// Connectivity with every system required.
pub fn connectivity(proj: &Project) -> Connectivity {
    connectivity_with(proj, &ConnOpts::default())
}

/// Trays (ids) no panel or tray riser feeds.
pub fn trays_without_panel(proj: &Project) -> BTreeSet<u64> {
    connectivity(proj).tray_no_panel.into_iter().flat_map(|(_, ids)| ids).collect()
}

/// Fixtures on `level` that a run of `class` fed from a source reaches.
pub fn served(proj: &Project, level: usize, class: RunClass) -> BTreeSet<u64> {
    let Some(net) = level_nets(proj).into_iter().find(|n| n.level == level) else { return BTreeSet::new() };
    let an = analyse(&net);
    let mut out = BTreeSet::new();
    for (i, r) in net.runs.iter().enumerate() {
        if an.reached[i] && r.class == class {
            out.extend(an.run_fix[i].iter().map(|&fi| net.fixtures[fi].id));
        }
    }
    out
}

/// Demand known at the terminals, without inventing a per-unit split.
#[derive(Default)]
pub(crate) struct SharedDuctDemand {
    pub ambiguous: BTreeSet<u64>,
    pub terminals: usize,
    /// Every possible supply is a local AHU/FCU. Key by the actual IDs.
    pub capped: BTreeMap<BTreeSet<u64>, f64>,
    /// A fan, a custom source or a riser could also be supplying these.
    pub mixed_cmh: f64,
}

/// Existing demand for a new, level-local AUTOROUTE assignment. Count each
/// terminal once, even at a junction or a loop. A duct's Q note is not a
/// terminal and an equipment note is not a rating. Mixed supplies cannot
/// be divided between units from geometry alone.
pub(crate) fn duct_assignments(proj: &Project, level: usize, sys: DuctSys) -> (BTreeMap<u64,f64>,SharedDuctDemand) {
    level_nets(proj).into_iter().find(|n| n.level==level).map(|n|duct_loads(&n,sys)).unwrap_or_default()
}

pub(crate) fn duct_loads(net:&LevelNet,sys:DuctSys) -> (BTreeMap<u64,f64>,SharedDuctDemand) {
    let mut load=BTreeMap::new();
    let an = analyse(net);
    let mut visited = BTreeSet::new();
    let units: BTreeSet<_> = net.fixtures.iter().filter(|f| matches!(f.kind,
        FixKind::Equip(EquipType::Ahu | EquipType::Fcu))).map(|f| f.id).collect();
    let mut providers = BTreeMap::<usize,BTreeSet<u64>>::new();
    for (i,r) in net.runs.iter().enumerate() {
        if !an.reached[i] || r.class != RunClass::Duct(sys) || visited.contains(&i) { continue; }
        let mut sources = BTreeSet::new();
        let mut ends = BTreeSet::new();
        for j in component(&an,i) {
            visited.insert(j);
            if net.runs[j].riser { sources.insert(net.runs[j].id); }
            for &fi in &an.run_fix[j] {
                let f = &net.fixtures[fi];
                match f.kind {
                    FixKind::Equip(EquipType::Ahu | EquipType::Fcu | EquipType::Fan | EquipType::Custom(_)) => { sources.insert(f.id); }
                    FixKind::Terminal(s) if s == sys && f.flow>0.0 => { ends.insert(fi); }
                    _ => {}
                }
            }
        }
        for fi in ends {
            providers.entry(fi).or_default().extend(&sources);
        }
    }
    let mut shared = SharedDuctDemand::default();
    for (fi,ids) in providers {
        let Some(&id) = ids.intersection(&units).next() else {continue};
        let q = net.fixtures[fi].flow as f64;
        if ids.len()==1 {
            *load.entry(id).or_default() += q;
        } else {
            shared.ambiguous.extend(&ids);
            shared.terminals += 1;
            if ids.is_subset(&units) {
                *shared.capped.entry(ids).or_default() += q;
            } else {
                shared.mixed_cmh += q;
            }
        }
    }
    (load,shared)
}

/// Runs on `level` of `class` fed from a source (ids).
pub fn fed_runs(proj: &Project, level: usize, class: RunClass) -> BTreeSet<u64> {
    let Some(net) = level_nets(proj).into_iter().find(|n| n.level == level) else { return BTreeSet::new() };
    let an = analyse(&net);
    net.runs.iter().enumerate().filter(|(i, r)| an.reached[*i] && r.class == class).map(|(_, r)| r.id).collect()
}

/// 4C W3 (rule E1, decision 2.1): one load's feed traced over the power tray graph
/// ([`graph::pipe_graph`] of `Tray(Power)`, the only tray graph) from the panels of its
/// own level.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadFeed {
    /// The nearest panel along the trays (equal within [`FEED_TIE_M`]: the smaller id).
    pub panel: u64,
    /// Along the trays from the panel's tray end inside its box to the tray point of the
    /// load's link (a light: the tray point nearest its centre; equipment: the tray end
    /// inside its box), m.
    pub trace_m: f64,
    /// Vertical at the panel: tray bottom to panel top, m.
    pub panel_drop_m: f64,
    /// Vertical at the load: its link from the tray, m.
    pub load_drop_m: f64,
    /// Tray pieces (graph edge indices) the cable runs on, panel end first.
    pub pieces: Vec<usize>,
}

impl LoadFeed {
    /// Trace plus the two verticals, m.
    pub fn length_m(&self) -> f64 {
        self.trace_m + self.panel_drop_m + self.load_drop_m
    }
}

/// A panel-to-panel trace (the `ROLE=MDB` feeder, rule E6), across levels by the tray
/// risers.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelFeed {
    pub trace_m: f64,
    /// Verticals at both panels (tray bottom to panel top), m.
    pub drops_m: f64,
    pub pieces: Vec<usize>,
}

/// Result of [`tray_feeds`].
#[derive(Clone, Debug, Default)]
pub struct TrayFeeds {
    /// Traced lights and equipment by id. A load missing here reaches no panel of its
    /// level by power trays (the caller then estimates).
    pub loads: BTreeMap<u64, LoadFeed>,
    /// Power tray id -> (run length m from the feeding panel to its farthest point,
    /// the panel or the tray riser stub feeding it). Trays no panel reaches get the
    /// longest path of their connected group and `None` (`분전반 미연결`).
    pub trays: BTreeMap<u64, (f32, Option<u64>)>,
    /// 4C W6b: a power tray whose owner in `trays` is a tray riser stub -> the model panel
    /// its run length is measured from (the nearest panel over the risers; the owner rule
    /// of `trays` is unchanged).
    pub origin: BTreeMap<u64, u64>,
    /// From the `mdb` panel to every other panel it reaches.
    pub mdb: BTreeMap<u64, PanelFeed>,
    /// The connected element pairs with their points (decision 2.1, for COBie).
    pub pairs: Vec<graph::Contact>,
    /// Tray piece count (graph edges), for per-piece cable counts.
    pub pieces: usize,
    /// 4C W6: the element id of every piece (graph edge index -> id), to find the trays
    /// a circuit passes.
    pub piece_ids: Vec<u64>,
}

impl TrayFeeds {
    /// The ids of `pieces` (sorted, once each).
    pub fn ids_of(&self, pieces: &[usize]) -> Vec<u64> {
        let mut ids: Vec<u64> = pieces.iter().filter_map(|&i| self.piece_ids.get(i).copied()).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

/// Two traced distances within this many metres are equal (then the smaller panel id
/// wins). Above the f32 noise of a moved or turned model (about 1e-5 m at 1e5 mm).
pub const FEED_TIE_M: f64 = 1e-4;

/// The tray graph with the height of every edge end. `pipe_graph` makes one node of two
/// runs that join in plan (an end on the other run), also at different heights; the
/// trace then climbs the difference when it changes run there (as the tray check
/// always did: an end meeting another tray at another height adds the height).
struct FeedGraph<'a> {
    g: &'a graph::PipeGraph,
    /// Absolute height (mm) of each run's bottom by run id.
    run_z: BTreeMap<u64, f64>,
    /// Fixture nodes not on a tray: a trace ends there, never passes.
    blocked: Vec<bool>,
}

impl FeedGraph<'_> {
    /// Height (mm) of end `k` of edge `ei`.
    fn z_end(&self, ei: usize, k: usize) -> f64 {
        let e = &self.g.edges[ei];
        let z = self.run_z.get(&e.id).copied().unwrap_or(self.g.nodes[e.ends[k]].z as f64);
        if !e.vertical || k == 0 {
            z
        } else if (self.g.nodes[e.ends[1]].z as f64) > z {
            z + e.len_mm as f64
        } else {
            z - e.len_mm as f64
        }
    }
}

/// Shortest paths from the starts; a state is a node and the height it was reached at.
struct FeedRun {
    /// (node, height key 0.1 mm) -> state index
    index: BTreeMap<(usize, i64), usize>,
    node: Vec<usize>,
    z: Vec<f64>,
    dist: Vec<f64>,
    owner: Vec<Option<u64>>,
    /// (edge, previous state)
    pred: Vec<Option<(usize, usize)>>,
}

fn zkey(z: f64) -> i64 {
    (z * 10.0).round() as i64
}

impl FeedRun {
    fn state(&mut self, v: usize, z: f64) -> usize {
        let n = self.node.len();
        let i = *self.index.entry((v, zkey(z))).or_insert(n);
        if i == n {
            self.node.push(v);
            self.z.push(z);
            self.dist.push(f64::INFINITY);
            self.owner.push(None);
            self.pred.push(None);
        }
        i
    }
    /// Distance (m) to node `v` arriving at height `z` (the climb from the nearest state
    /// at `v` added), with that state's owner; equal within [`FEED_TIE_M`]: smaller owner.
    fn at(&self, v: usize, z: f64) -> Option<(f64, Option<u64>, usize)> {
        let mut best: Option<(f64, Option<u64>, usize)> = None;
        for (&(n, _), &i) in self.index.range((v, i64::MIN)..=(v, i64::MAX)) {
            debug_assert_eq!(n, v);
            if !self.dist[i].is_finite() {
                continue;
            }
            let d = self.dist[i] + (self.z[i] - z).abs() * 0.001;
            let better = best.is_none_or(|(bd, bo, _)| d < bd - FEED_TIE_M || (d <= bd + FEED_TIE_M && self.owner[i].zip(bo).is_some_and(|(a, b)| a < b)));
            if better {
                best = Some((d, self.owner[i], i));
            }
        }
        best
    }
    /// Pieces (edge indices) from state `s` back to its start, start first.
    fn pieces(&self, mut s: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut guard = self.node.len() + 1;
        while let Some((ei, prev)) = self.pred[s] {
            out.push(ei);
            s = prev;
            guard -= 1;
            if guard == 0 {
                break;
            }
        }
        out.reverse();
        out
    }
}

/// Multi-source shortest paths (m). `risers`: also over the riser edges between levels;
/// `landing` then gives the owner after crossing one (the stub's id, as the tray check
/// reported it). Starts: (node, height mm, owner).
fn feed_paths(fg: &FeedGraph, risers: bool, starts: &[(usize, f64, u64)], landing: &dyn Fn(usize, usize) -> Option<u64>) -> FeedRun {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let g = fg.g;
    let mut r = FeedRun { index: BTreeMap::new(), node: Vec::new(), z: Vec::new(), dist: Vec::new(), owner: Vec::new(), pred: Vec::new() };
    // (dist in 1e-9 m steps, owner, state): exact integer order for the heap
    let key = |d: f64| (d * 1e9).round() as i128;
    let mut heap = BinaryHeap::new();
    for &(v, z, id) in starts {
        let s = r.state(v, z);
        if r.dist[s] > 0.0 || r.owner[s].is_none_or(|o| id < o) {
            r.dist[s] = 0.0;
            r.owner[s] = Some(id);
            r.pred[s] = None;
            heap.push(Reverse((0i128, id, s)));
        }
    }
    while let Some(Reverse((dk, oid, s))) = heap.pop() {
        let u = r.node[s];
        if key(r.dist[s]) != dk || r.owner[s] != Some(oid) || fg.blocked[u] {
            continue;
        }
        for &(v, ei) in &g.adj[u] {
            let e = &g.edges[ei];
            if e.riser && !risers {
                continue;
            }
            let (ku, kv) = if e.ends[0] == u { (0, 1) } else { (1, 0) };
            let climb = (r.z[s] - fg.z_end(ei, ku)).abs() * 0.001;
            let nd = r.dist[s] + climb + e.len_mm as f64 * 0.001;
            let no = if e.riser { landing(ei, v).or(r.owner[s]) } else { r.owner[s] };
            let t = r.state(v, fg.z_end(ei, kv));
            let take = nd < r.dist[t] - FEED_TIE_M || (nd <= r.dist[t] + FEED_TIE_M && no.zip(r.owner[t]).is_some_and(|(a, b)| a < b));
            if take {
                r.dist[t] = r.dist[t].min(nd);
                r.owner[t] = no;
                r.pred[t] = Some((ei, s));
                if let Some(o) = no {
                    heap.push(Reverse((key(r.dist[t]), o, t)));
                }
            }
        }
    }
    r
}

/// 4C W3 rule E1: every power tray feed from one graph ([`graph::pipe_graph`] of
/// `Tray(Power)`; communication trays are never on it, W2 rule 4).
/// - Loads (lights, equipment): the nearest panel of the same level along the trays,
///   from the tray ends inside the panel box (as the tray check: every such end), not
///   across risers.
/// - Trays: the run length to their farthest point and the feeding panel, across the
///   tray risers (the owner after a riser is the landing stub), for the tray check.
/// - `mdb`: the trace from that panel to every other panel, across the risers (E6).
pub fn tray_feeds(proj: &Project, mdb: Option<u64>) -> TrayFeeds {
    let class = RunClass::Tray(TraySys::Power);
    let g = pipe_graph(proj, class);
    let n = g.nodes.len();
    let mut horizontal = vec![false; n];
    for e in g.edges.iter().filter(|e| !e.vertical) {
        horizontal[e.ends[0]] = true;
        horizontal[e.ends[1]] = true;
    }
    // a fixture node not on a tray (a link of zero height joins the fixture to the tray)
    let mut blocked = vec![false; n];
    for nodes in g.devices.values() {
        for &v in nodes {
            blocked[v] = !horizontal[v];
        }
    }
    let elev = |l: usize| proj.levels.get(l).map_or(0.0, |x| x.elev) as f64;
    let runs: Vec<Run> = proj.elements.iter().filter_map(run_of).filter(|r| r.class == class).collect();
    let run_z: BTreeMap<u64, f64> = runs.iter().map(|r| (r.id, elev(r.level) + r.base as f64)).collect();
    let riser_ids: BTreeSet<u64> = runs.iter().filter(|r| r.riser).map(|r| r.id).collect();
    let fg = FeedGraph { g: &g, run_z, blocked };
    // the end node k of run r: of its pieces, the node farthest along in that direction
    let mut by_run: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (i, e) in g.edges.iter().enumerate() {
        if !e.vertical {
            by_run.entry(e.id).or_default().push(i);
        }
    }
    let end_node = |r: &Run, k: usize| -> Option<usize> {
        let dir = r.b - r.a;
        let along = |v: usize| {
            let p = g.nodes[v].p - r.a;
            p.x * dir.x + p.y * dir.y
        };
        let nodes = by_run.get(&r.id)?.iter().flat_map(|&i| g.edges[i].ends);
        if k == 0 {
            nodes.min_by(|&x, &y| along(x).total_cmp(&along(y)).then(x.cmp(&y)))
        } else {
            nodes.max_by(|&x, &y| along(x).total_cmp(&along(y)).then(y.cmp(&x)))
        }
    };
    // panels: every tray end inside the box (as `box_ends`), with the vertical to the top
    let panels: Vec<Fixture> = proj.elements.iter().filter_map(fixture_of).filter(|f| f.kind == FixKind::Panel).collect();
    let mut starts: Vec<(usize, f64, u64)> = Vec::new();
    let mut panel_drop: BTreeMap<u64, f64> = BTreeMap::new();
    let mut panel_nodes: BTreeMap<u64, Vec<(usize, f64)>> = BTreeMap::new();
    for f in &panels {
        let top = elev(f.level) + f.z as f64;
        for r in runs.iter().filter(|r| r.level == f.level) {
            for k in box_ends(r, &f.quad()) {
                if let Some(v) = end_node(r, k) {
                    let z = fg.run_z[&r.id];
                    starts.push((v, z, f.id));
                    panel_nodes.entry(f.id).or_default().push((v, z));
                    let drop = (z - top).abs() * 0.001;
                    let d = panel_drop.entry(f.id).or_insert(drop);
                    *d = d.min(drop);
                }
            }
        }
    }
    let no_landing = |_: usize, _: usize| None;
    let mut out = TrayFeeds { pairs: g.pairs.clone(), pieces: g.edges.len(), piece_ids: g.edges.iter().map(|e| e.id).collect(), ..TrayFeeds::default() };

    // loads, same level only
    let feed = feed_paths(&fg, false, &starts, &no_landing);
    let panel_ids: BTreeSet<u64> = panels.iter().map(|f| f.id).collect();
    for (&id, nodes) in &g.devices {
        if panel_ids.contains(&id) {
            continue;
        }
        // (total, owner, load vertical, state, extra edge from the tray)
        let mut best: Option<(f64, u64, f64, usize, Option<usize>)> = None;
        let mut offer = |cand: (f64, u64, f64, usize, Option<usize>)| {
            if best.is_none_or(|(t, o, ..)| cand.0 < t - FEED_TIE_M || (cand.0 <= t + FEED_TIE_M && cand.1 < o)) {
                best = Some(cand);
            }
        };
        for &v in nodes {
            if !fg.blocked[v] {
                // a link of zero height: the fixture node is the tray node
                if let Some((d, Some(owner), s)) = feed.at(v, g.nodes[v].z as f64) {
                    offer((d, owner, 0.0, s, None));
                }
                continue;
            }
            for &(u, ei) in &g.adj[v] {
                if fg.blocked[u] {
                    continue;
                }
                let ku = if g.edges[ei].ends[0] == u { 0 } else { 1 };
                if let Some((d, Some(owner), s)) = feed.at(u, fg.z_end(ei, ku)) {
                    let drop = g.edges[ei].len_mm as f64 * 0.001;
                    offer((d + drop, owner, drop, s, Some(ei)));
                }
            }
        }
        if let Some((total, owner, drop, s, _)) = best {
            out.loads.insert(id, LoadFeed { panel: owner, trace_m: total - drop, panel_drop_m: panel_drop.get(&owner).copied().unwrap_or(0.0), load_drop_m: drop, pieces: feed.pieces(s) });
        }
    }

    // trays, across risers: crossing a riser the owner becomes the landing stub
    let landing = |ei: usize, v: usize| -> Option<u64> {
        let e = &g.edges[ei];
        if v == e.ends[0] {
            Some(e.id)
        } else {
            g.adj[v].iter().map(|&(_, i)| &g.edges[i]).find(|x| !x.vertical && riser_ids.contains(&x.id)).map(|x| x.id)
        }
    };
    let tray = feed_paths(&fg, true, &starts, &landing);
    // 4C W6b: the same paths, the owner kept across the risers (the panel behind a stub)
    let behind = feed_paths(&fg, true, &starts, &no_landing);
    let origin_at = |v: usize, z: f64| behind.at(v, z).and_then(|x| x.1).filter(|o| panel_ids.contains(o));
    // groups no panel reaches: the longest path in each (two sweeps; exact on trees)
    let reached = |v: usize| tray.at(v, g.nodes[v].z as f64).is_some();
    let mut group_len = vec![f64::NAN; n];
    for s in 0..n {
        if fg.blocked[s] || !horizontal[s] || !group_len[s].is_nan() || reached(s) {
            continue;
        }
        let z0 = g.nodes[s].z as f64;
        let d1 = feed_paths(&fg, true, &[(s, z0, 0)], &no_landing);
        let mut far = (s, z0, 0.0f64);
        for (i, &v) in d1.node.iter().enumerate() {
            if d1.dist[i].is_finite() && !fg.blocked[v] && (d1.dist[i] > far.2 + 1e-9 || ((d1.dist[i] - far.2).abs() <= 1e-9 && v < far.0)) {
                far = (v, d1.z[i], d1.dist[i]);
            }
        }
        let d2 = feed_paths(&fg, true, &[(far.0, far.1, 0)], &no_landing);
        let diam = (0..d2.node.len()).filter(|&i| d2.dist[i].is_finite() && !fg.blocked[d2.node[i]]).fold(0.0f64, |m, i| m.max(d2.dist[i]));
        for (i, &v) in d2.node.iter().enumerate() {
            if d2.dist[i].is_finite() {
                group_len[v] = diam;
            }
        }
    }
    for (&id, pieces) in &by_run {
        // the farthest point of each piece between two nodes is (d0 + d1 + length) / 2
        // from the panels (checks-5: a tray fed from both ends is farthest at its middle)
        let z = fg.run_z.get(&id).copied().unwrap_or(0.0);
        let mut far = f64::NEG_INFINITY;
        let mut near: Option<(f64, u64)> = None;
        let mut near_origin: Option<(f64, u64)> = None;
        for &i in pieces {
            let e = &g.edges[i];
            let [a, b] = e.ends;
            for v in [a, b] {
                if let (Some((d, ..)), Some(o)) = (behind.at(v, z), origin_at(v, z)) {
                    if near_origin.is_none_or(|(nd, no)| d < nd - FEED_TIE_M || (d <= nd + FEED_TIE_M && o < no)) {
                        near_origin = Some((d, o));
                    }
                }
            }
            let (da, db) = (tray.at(a, z), tray.at(b, z));
            if let (Some(x), Some(y)) = (da, db) {
                far = far.max((x.0 + y.0 + e.len_mm as f64 * 0.001) * 0.5);
            }
            for (d, o, _) in [da, db].into_iter().flatten() {
                if let Some(o) = o {
                    if near.is_none_or(|(nd, no)| d < nd - FEED_TIE_M || (d <= nd + FEED_TIE_M && o < no)) {
                        near = Some((d, o));
                    }
                }
            }
        }
        let entry = if far.is_finite() {
            (far as f32, near.map(|x| x.1))
        } else {
            let v = g.edges[pieces[0]].ends[0];
            (group_len[v].max(0.0) as f32, None)
        };
        if let (Some(o), Some((_, p))) = (entry.1, near_origin) {
            if !panel_ids.contains(&o) {
                out.origin.insert(id, p);
            }
        }
        out.trays.insert(id, entry);
    }
    // a run shorter than the join distance folds into its neighbour's node and has no
    // piece of its own: it takes the distance and owner of the nearest tray node at its
    // height (lower node index on a tie)
    for r in &runs {
        if out.trays.contains_key(&r.id) {
            continue;
        }
        let z = fg.run_z[&r.id];
        // the tray end of its own vertical link (a fixture on the folded run), else the
        // nearest tray node within the join distance of the run
        let own = g.edges.iter().filter(|e| e.id == r.id && e.vertical && !e.riser).map(|e| e.ends[0]).filter(|&v| !fg.blocked[v]).min();
        let gap = |q: P2| {
            let d = r.b - r.a;
            let t = if d.dot(d) > 0.0 { ((q - r.a).dot(d) / d.dot(d)).clamp(0.0, 1.0) } else { 0.0 };
            (q - (r.a + d * t)).len()
        };
        let v = own.map(|v| (v, 0.0)).or_else(|| {
            (0..n)
                .filter(|&v| horizontal[v] && !fg.blocked[v] && (g.nodes[v].z as f64 - z).abs() <= 1.0)
                .map(|v| (v, gap(g.nodes[v].p)))
                .filter(|x| x.1 <= JOIN_MM + 1.0)
                .min_by(|x, y| x.1.total_cmp(&y.1).then(x.0.cmp(&y.0)))
        });
        if let Some((v, _)) = v {
            if let (Some((_, Some(o), _)), Some(p)) = (tray.at(v, z), origin_at(v, z)) {
                if !panel_ids.contains(&o) {
                    out.origin.insert(r.id, p);
                }
            }
        }
        let entry = match v.map(|(v, _)| (v, tray.at(v, z))) {
            Some((_, Some((d, owner, _)))) => (d as f32, owner),
            Some((v, None)) => (group_len[v].max(0.0) as f32, None),
            None => ((r.b - r.a).len() * 0.001, None),
        };
        out.trays.insert(r.id, entry);
    }

    // E6: from the MDB to the other panels, across risers
    if let Some(m) = mdb {
        let seeds: Vec<(usize, f64, u64)> = starts.iter().filter(|s| s.2 == m).copied().collect();
        if !seeds.is_empty() {
            let run = feed_paths(&fg, true, &seeds, &no_landing);
            for (&pid, nodes) in &panel_nodes {
                if pid == m {
                    continue;
                }
                let best = nodes.iter().filter_map(|&(v, z)| run.at(v, z)).min_by(|x, y| x.0.total_cmp(&y.0).then(x.2.cmp(&y.2)));
                if let Some((d, _, s)) = best {
                    let drops = panel_drop.get(&m).copied().unwrap_or(0.0) + panel_drop.get(&pid).copied().unwrap_or(0.0);
                    out.mdb.insert(pid, PanelFeed { trace_m: d, drops_m: drops, pieces: run.pieces(s) });
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EquipType, Kind, Project};

    fn proj() -> Project {
        Project::blank()
    }

    // Coordinates below are local to a 250 x 600 mm box, top at 1800.
    // Reverse the runs as well as their storage order, without renumbering.
    fn box05(pipe: bool, rot: bool, offset: P2, rows: &[(f32, f32, f32, f32)]) -> Project {
        let mut p = proj();
        let angle = if rot { std::f32::consts::FRAC_PI_2 } else { 0. };
        let point = |x: f32, y: f32| offset + if rot { p2(-y, x) } else { p2(x, y) };
        let fixture = if pipe {
            Kind::Equip { p: offset, w: 250., d: 600., h: 1800., rot: angle, et: EquipType::Pump, name: "pump".into() }
        } else {
            Kind::Panel { p: offset, w: 250., d: 600., h: 1800., rot: angle, name: "EP".into() }
        };
        p.add(0, fixture);
        for &(x, y, w, z) in rows {
            let a = point(x, y);
            let b = point(if p.elements.len() == 2 { -3000. } else { 3000. }, y);
            p.add(0, if pipe {
                Kind::Pipe { a, b, dia: w, z, sys: PipeSys::ColdWater }
            } else {
                Kind::Tray { a, b, w, h: 100., z, sys: crate::model::TraySys::Power }
            });
        }
        p
    }

    fn check_box05(mut p: Project, expected: u64, length: f32) {
        use crate::kestimate::compute_korean_estimate;
        let estimate = |p: &Project| compute_korean_estimate(p, &Default::default());
        let ref_bill = estimate(&p);
        let fittings = crate::fabspool::analyze_fab_spools(&p).fitting_counts;
        let n = p.elements.len() - 1;
        for _ in 0..n {
            for _ in 0..2 {
                for _ in 0..2 {
                    let drops = vertical_links(&p);
                    assert_eq!(drops.len(), 1);
                    assert_eq!((drops[0].fixture, drops[0].run, drops[0].len_mm()), (Some(1), expected, length));
                    let output = estimate(&p);
                    assert_eq!(output.summary, ref_bill.summary);
                    assert_eq!(serde_json::to_value(output.lines).unwrap(), serde_json::to_value(&ref_bill.lines).unwrap());
                    assert_eq!(crate::fabspool::analyze_fab_spools(&p).fitting_counts, fittings);
                    for e in &mut p.elements {
                        if let Kind::Pipe { a, b, .. } | Kind::Tray { a, b, .. } = &mut e.kind {
                            std::mem::swap(a,b);
                        }
                    }
                }
                p.elements[1..].reverse();
            }
            p.elements[1..].rotate_left(1);
        }
    }

    fn distinct05(pipe: bool, dy: f32, width: f32, height: f32) {
        let w = if pipe { 50. } else { 150. };
        let z = if pipe { 3600. } else { 3650. };
        for (rot, origin) in [(false, p2(3750.,7000.)), (true, p2(-2000.,3000.))] {
            let rows = [(0.,0.,w,z), (0.,dy,width,z-height)];
            // The first endpoint lies at the centre. A 100 mm offset is still
            // inside, but the lower or wider remote section must not win.
            check_box05(box05(pipe,rot,origin,&rows), 2, 1800.);
        }
    }

    #[test]
    fn contact05_pipe_height() { distinct05(true,100.,50.,50.); }
    #[test]
    fn contact05_pipe_width() { distinct05(true,100.,80.,0.); }
    #[test]
    fn contact05_pipe_equal() { distinct05(true,100.,50.,0.); }
    #[test]
    fn contact05_tray_height() { distinct05(false,100.,150.,50.); }
    #[test]
    fn contact05_tray_width() { distinct05(false,100.,300.,0.); }
    #[test]
    fn contact05_tray_equal() { distinct05(false,100.,150.,0.); }
    #[test]
    fn contact05_same_port_and_equidistant_ids() {
        for (pipe,w,z) in [(true,50.,3600.), (false,150.,3650.)] {
            distinct05(pipe,0.,w,0.);
            for y in [0.,50.] {
                check_box05(box05(pipe,false,p2(0.,0.),&[(0.,-y,w,z),(0.,y,w,z)]),2,1800.);
            }
        }
    }

    fn anchored05(pipe: bool, w: f32, z: f32) {
        // Each successive end is lower, but only the nearest point is
        // the anchor. The existing box junction test is strictly < 0.5 mm.
        for (dy,id,len) in [(0.499,3,1750.), (0.5,2,1800.), (0.501,2,1800.)] {
            let rows = [(0.,0.,w,z), (0.,dy,w,z-50.), (0.,0.95,w,z-100.)];
            check_box05(box05(pipe,false,p2(0.,0.),&rows),id,len);
        }
    }
    #[test]
    fn contact05_pipe_anchor() { anchored05(true,50.,3600.); }
    #[test]
    fn contact05_tray_anchor() { anchored05(false,150.,3650.); }

    #[test]
    fn contact05_outline_before_centre_and_real_move() {
        for (pipe,w,z) in [(true,50.,3600.), (false,150.,3650.)] {
            // (124,140) is inside, (126,0) is outside but nearer the centre.
            let mut p = box05(pipe,false,p2(0.,0.),&[(124.,140.,w,z),(126.,0.,w,z-50.)]);
            check_box05(p.clone(),2,1800.);
            match &mut p.elements[0].kind {
                Kind::Panel { p, .. } | Kind::Equip { p, .. } => p.x=126.,
                _ => unreachable!(),
            }
            check_box05(p,3,1750.);
        }
    }

    #[test]
    fn contact05_free_ends_and_separate_pipe_systems() {
        for (pipe,w,z) in [(true,50.,3600.), (false,150.,3650.)] {
            let rows = [(0.,0.,w,z), (0.,50.,w,z), (0.,-280.,w,z-50.)];
            check_box05(box05(pipe,false,p2(0.,0.),&rows),4,1750.);
        }
        let mut p = box05(true,false,p2(0.,0.),&[]);
        for sys in PipeSys::ALL {
            for x in [2500.,-2500.] {
                p.add(0, Kind::Pipe { a:p2(0.,if x>0. {0.} else {100.}), b:p2(x,0.), dia:50., z:3600., sys });
            }
        }
        for _ in 0..2 {
            let links = vertical_links(&p);
            assert_eq!(links.len(),PipeSys::ALL.len());
            for (i,sys) in PipeSys::ALL.iter().enumerate() {
                assert!(links.iter().any(|l| l.class==RunClass::Pipe(*sys) && l.run==2+2*i as u64 && l.fixture==Some(1)));
            }
            p.elements.reverse();
        }
    }

    // ---- 06a/06b: geometric ties, measured from the input coordinates ----

    /// Rotate a copy of `p` about the origin by `deg` and move it by `off`,
    /// computing in f64 and rounding the result back to f32 as a saved file would.
    fn moved06(p: &Project, deg: f64, off: (f64, f64)) -> Project {
        let (s, c) = deg.to_radians().sin_cos();
        let f = |q: &mut P2| {
            let (x, y) = (q.x as f64, q.y as f64);
            *q = p2((x * c - y * s + off.0) as f32, (x * s + y * c + off.1) as f32);
        };
        let mut m = p.clone();
        for e in &mut m.elements {
            match &mut e.kind {
                Kind::Pipe { a, b, .. } | Kind::Tray { a, b, .. } | Kind::Duct { a, b, .. } => { f(a); f(b); }
                Kind::Equip { p, rot, .. } | Kind::Panel { p, rot, .. } => { f(p); *rot += deg.to_radians() as f32; }
                Kind::Terminal { p, .. } => f(p),
                _ => {}
            }
        }
        m
    }

    fn fittings06(p: &Project) -> Vec<String> {
        let mut v: Vec<String> = crate::fabspool::analyze_fab_spools(p).pieces.iter()
            .filter(|x| x.tag.starts_with("F-")).map(|x| format!("{} {}", x.kind, x.spec)).collect();
        v.sort();
        v
    }

    /// Every ID assignment of the runs, both storage orders, both directions,
    /// and the given rotations and offsets must give the same drop (by section,
    /// since IDs move), the same length, the same fittings and the same bill.
    fn invariant06(base: &Project, size: (f32, f32), length: f32, fits: Option<&[&str]>) {
        let cost = |p: &Project| crate::kestimate::compute_korean_estimate(p, &Default::default()).summary.grand_total;
        let runs: Vec<usize> = (0..base.elements.len()).filter(|&i| run_of(&base.elements[i]).is_some()).collect();
        let ids: Vec<u64> = runs.iter().map(|&i| base.elements[i].id).collect();
        let mut perms = vec![ids.clone()];
        for k in 0..ids.len() {
            let mut v = ids.clone();
            v.rotate_left(k);
            perms.push(v.clone());
            v.reverse();
            perms.push(v);
        }
        // At one placement every ID assignment, order and direction must give
        // the identical bill. A rotated or moved copy has other f32 lengths
        // (a few hundredths of a millimetre), which may move a won rounding:
        // across placements the fittings must match and the bill within 3 won.
        let mut reference = None;
        let mut placed: Vec<Option<(f64, Vec<String>)>> = vec![None; 9];
        for perm in perms {
            let mut p = base.clone();
            for (&i, &id) in runs.iter().zip(&perm) {
                p.elements[i].id = id;
            }
            for (n, (deg, off)) in [(0., (0., 0.)), (15., (0., 0.)), (30., (0., 0.)), (45., (0., 0.)), (90., (0., 0.)),
                               (180., (0., 0.)), (7.3, (0., 0.)), (0., (123456.7, -98765.4)), (33., (250000., 180000.))].into_iter().enumerate() {
                let mut m = moved06(&p, deg, off);
                for _ in 0..2 {
                    for _ in 0..2 {
                        let links: Vec<_> = vertical_links(&m).into_iter().filter(|l| l.fixture.is_some()).collect();
                        assert_eq!(links.len(), 1, "{deg} {off:?} {perm:?}");
                        let l = &links[0];
                        assert_eq!((l.w, l.h), size, "{deg} {off:?} {perm:?}");
                        assert!((l.len_mm() - length).abs() < 0.01, "{} {deg} {off:?}", l.len_mm());
                        let got = (cost(&m), fittings06(&m));
                        if let Some(f) = fits {
                            assert_eq!(got.1, f, "{deg} {off:?} {perm:?}");
                        }
                        match &placed[n] {
                            None => placed[n] = Some(got.clone()),
                            Some(r) => assert_eq!(&got, r, "{deg} {off:?} {perm:?}"),
                        }
                        match &reference {
                            None => reference = Some(got),
                            Some(r) => {
                                assert_eq!(got.1, r.1, "{deg} {off:?} {perm:?}");
                                assert!((got.0 - r.0).abs() <= 3., "{} {} {deg} {off:?}", got.0, r.0);
                            }
                        }
                        for e in &mut m.elements {
                            if let Kind::Pipe { a, b, .. } | Kind::Tray { a, b, .. } | Kind::Duct { a, b, .. } = &mut e.kind {
                                std::mem::swap(a, b);
                            }
                        }
                    }
                    m.elements.reverse();
                }
            }
        }
    }

    /// The symmetric U of the 05 review: both junctions are 100 mm from the
    /// pump centre, flush with the outline and at one height. Only the section
    /// differs, so the DN80 junction drops: 3600 - 1800 = 1800 mm. Fittings by
    /// hand: a tee at the DN80 corner (DN80 through to the DN80 drop, DN65
    /// branch) and a reducing 90 degree elbow DN65 to DN50 at the other corner.
    #[test]
    fn contact06_u_pipe_takes_the_larger_section() {
        let mut p = proj();
        p.add(0, Kind::Equip { p: p2(1000., 2000.), w: 250., d: 600., h: 1800., rot: 0., et: EquipType::Pump, name: "pump".into() });
        for (a, b, dia) in [((-1000., 2100.), (1000., 2100.), 80.), ((1000., 2100.), (1000., 1900.), 65.), ((1000., 1900.), (-1000., 1900.), 50.)] {
            p.add(0, Kind::Pipe { a: p2(a.0, a.1), b: p2(b.0, b.1), dia, z: 3600., sys: PipeSys::ColdWater });
        }
        // 07a changes this expectation: the DN80/DN65 corner with the drop becomes a
        // reducing elbow DN80 x DN65 plus an equal drop tee DN80 (was one tee 80A x 65A).
        invariant06(&p, (80., 80.), 1800., Some(&["이경 엘보 90도 65A x 50A", "이경 엘보 90도 80A x 65A", "티(T) 80A"]));
    }

    /// The tray U (240/195/150 wide, 100 high, centre 3650): the 240 junction
    /// drops from 3600 to the 1800 panel top.
    #[test]
    fn contact06_u_tray_takes_the_larger_section() {
        let mut p = proj();
        p.add(0, Kind::Panel { p: p2(1000., 2000.), w: 250., d: 600., h: 1800., rot: 0., name: "EP".into() });
        for (a, b, w) in [((-1000., 2100.), (1000., 2100.), 240.), ((1000., 2100.), (1000., 1900.), 195.), ((1000., 1900.), (-1000., 1900.), 150.)] {
            p.add(0, Kind::Tray { a: p2(a.0, a.1), b: p2(b.0, b.1), w, h: 100., z: 3650., sys: crate::model::TraySys::Power });
        }
        invariant06(&p, (240., 100.), 1800., None);
    }

    /// Terminal #583 of the three-storey model. The 350x200 main ends at
    /// (1875,15800), 125 mm east of the terminal centre; the 200x200 stub runs
    /// from there to the centre. Both rectangles contain the centre and both
    /// soffits are 3200, so the stub, whose axis passes through the centre,
    /// drops 3200 - 2800 = 400 mm with the 250x250 neck. Fittings by hand: a
    /// reducing elbow 350x200 to 200x200 at the turn and a reducing elbow from
    /// the stub down to the neck.
    #[test]
    fn contact06_terminal_uses_the_duct_axis_through_its_centre() {
        let mut p = proj();
        p.add(0, Kind::Terminal { p: p2(1750., 15800.), size: 600., flow: 550., z: 2800., sys: DuctSys::Supply });
        p.add(0, Kind::Duct { a: p2(1875., 12866.667), b: p2(1875., 15800.), w: 350., h: 200., z: 3300., sys: DuctSys::Supply });
        p.add(0, Kind::Duct { a: p2(1875., 15800.), b: p2(1750., 15800.), w: 200., h: 200., z: 3300., sys: DuctSys::Supply });
        // 07b: the centre is inside the 350 main, so the 125 mm stub is part of the main
        // body for the fitting count and the neck drops from the main end: one reducing
        // elbow 350x200 x 250x250 (06 counted the two below).
        let fits = ["이경 엘보 90도 350x200 x 250x250"];
        invariant06(&p, (250., 250.), 400., Some(&fits));
        let links = vertical_links(&p);
        assert_eq!(links.iter().find(|l| l.fixture == Some(1)).unwrap().run, 3);
        // 07b: the same layout with the centre 200 mm outside the main (beyond 50 mm):
        // the 375 mm stub is a real duct and both reducing elbows stay.
        let mut p = proj();
        p.add(0, Kind::Terminal { p: p2(1500., 15800.), size: 600., flow: 550., z: 2800., sys: DuctSys::Supply });
        p.add(0, Kind::Duct { a: p2(1875., 12866.667), b: p2(1875., 15800.), w: 350., h: 200., z: 3300., sys: DuctSys::Supply });
        p.add(0, Kind::Duct { a: p2(1875., 15800.), b: p2(1500., 15800.), w: 200., h: 200., z: 3300., sys: DuctSys::Supply });
        let fits = ["이경 엘보 90도 250x250 x 200x200", "이경 엘보 90도 350x200 x 200x200"];
        invariant06(&p, (250., 250.), 400., Some(&fits));
        let links = vertical_links(&p);
        assert_eq!(links.iter().find(|l| l.fixture == Some(1)).unwrap().run, 3);
    }

    /// The equal-soffit junction ties of the box rule are compared within
    /// 0.1 mm of the nearest value; 0.2 mm is a real difference.
    #[test]
    fn contact06_box_tie_band_is_fixed_to_the_nearest_value() {
        for (dy, expected) in [(0.05, 80.), (0.2, 65.)] {
            let mut p = proj();
            p.add(0, Kind::Equip { p: p2(0., 0.), w: 250., d: 600., h: 1800., rot: 0., et: EquipType::Pump, name: "pump".into() });
            // DN65/DN50 corner 100 mm from the centre, DN80/DN65 corner 100 + dy away.
            for (a, b, dia) in [((-2000., 100. + dy), (0., 100. + dy), 80.), ((0., 100. + dy), (0., -100.), 65.), ((0., -100.), (-2000., -100.), 50.)] {
                p.add(0, Kind::Pipe { a: p2(a.0, a.1), b: p2(b.0, b.1), dia, z: 3600., sys: PipeSys::ColdWater });
            }
            for _ in 0..2 {
                let l: Vec<_> = vertical_links(&p).into_iter().filter(|l| l.fixture.is_some()).collect();
                assert_eq!(l[0].w, expected, "{dy}");
                p.elements.reverse();
            }
        }
    }

    fn cross06(kind: u8, legs: [(P2, f32); 4]) -> Project {
        let mut p = proj();
        for (b, w) in legs {
            let a = p2(0., 0.);
            p.add(0, match kind {
                0 => Kind::Duct { a, b, w, h: if w > 400. { 400. } else { 200. }, z: 3300., sys: DuctSys::Supply },
                1 => Kind::Pipe { a, b, dia: w, z: 3300., sys: PipeSys::ColdWater },
                _ => Kind::Tray { a, b, w, h: 100., z: 3300., sys: crate::model::TraySys::Power },
            });
        }
        p
    }

    fn cross_fittings06(p: &Project) -> Vec<String> {
        fittings06(p)
    }

    /// The main narrows on a straight line through the crossing at any angle;
    /// the two branches are straight too. Within the angle tolerance the larger
    /// through pair is the main, so the crossing and one main reducer remain.
    #[test]
    fn fit06_straight_crossings_keep_the_main_reducer_at_any_angle() {
        let expect = ["레듀서 850x400 x 700x400", "크로스 850x400 x 350x200"];
        // Oblique mains of the earlier review: (-1000,-50i) and (2000,100i), all 41
        // angles i = 1..=41 (i = 0 lays the main on the branches; no crossing).
        // 05 missed the reducer at 11, 12, 16, 18, 20, 21, 22, 27, 33, 34, 38 and 41.
        // At i <= 6 (main within 17 degrees of the branches) the 350 mm branches lie
        // inside the 850/700 mm main outlines and also join them mid-span: two or
        // one extra tees, the same in 05. Reported, not changed; kept as a guard.
        let overlap = |i: usize| -> Vec<&str> {
            let mut v = vec!["레듀서 850x400 x 700x400", "크로스 850x400 x 350x200"];
            if i <= 3 { v.push("티(T) 350x200 x 700x400") }
            v.push("티(T) 350x200 x 850x400");
            v
        };
        for i in 1..=41usize {
            let want = if i <= 6 { overlap(i) } else { expect.to_vec() };
            let i = i as f32;
            let p = cross06(0, [(p2(-1000., -50. * i), 850.), (p2(2000., 100. * i), 700.), (p2(-2500., 0.), 350.), (p2(2500., 0.), 350.)]);
            for (deg, off) in [(0., (0., 0.)), (0., (250000., 180000.))] {
                assert_eq!(cross_fittings06(&moved06(&p, deg, off)), want, "i={i} {off:?}");
            }
        }
        // The axis-aligned crossing rotated by every degree, also far away.
        let p = cross06(0, [(p2(0., -3000.), 850.), (p2(0., 2400.), 700.), (p2(-1600., 0.), 350.), (p2(2500., 0.), 350.)]);
        // Short pipe legs, 300 mm. (With 200 mm legs the two branches drop out
        // of the bill before and after this change; reported, not changed.)
        let short = cross06(1, [(p2(0., -300.), 100.), (p2(0., 300.), 80.), (p2(-300., 0.), 50.), (p2(300., 0.), 50.)]);
        for deg in 0..=90 {
            for off in [(0., 0.), (250000., 180000.)] {
                assert_eq!(cross_fittings06(&moved06(&p, deg as f64, off)), expect, "{deg} {off:?}");
                assert_eq!(cross_fittings06(&moved06(&short, deg as f64, off)), ["레듀서 100A x 80A", "크로스 100A x 50A"], "short {deg} {off:?}");
            }
        }
    }

    /// The same comparison serves pipes and trays.
    #[test]
    fn fit06_pipe_and_tray_crossings_share_the_tolerance() {
        let pipe = cross06(1, [(p2(0., -3000.), 100.), (p2(0., 2400.), 80.), (p2(-1600., 0.), 50.), (p2(2500., 0.), 50.)]);
        let tray = cross06(2, [(p2(0., -3000.), 600.), (p2(0., 2400.), 450.), (p2(-1600., 0.), 300.), (p2(2500., 0.), 300.)]);
        for deg in [0., 21., 25., 31., 35., 55., 59., 65., 69.] {
            assert_eq!(cross_fittings06(&moved06(&pipe, deg, (0., 0.))), ["레듀서 100A x 80A", "크로스 100A x 50A"], "{deg}");
            assert_eq!(cross_fittings06(&moved06(&tray, deg, (0., 0.))), ["레듀서 600x100 x 450x100", "크로스 600x100 x 300x100"], "{deg}");
        }
    }

    /// 07d changes this expectation. A main that bends by 1 degree is still
    /// straight, as `bend()` takes up to 10 degrees for the flow: the 850/700
    /// main is the through run over the exactly straight 350 branches, so the
    /// cross is 850x400 x 350x200 and the main reducer 850x400 x 700x400 is
    /// counted, at any rotation (06 counted one cross 350x200 x 700x400 x
    /// 850x400 and lost the reducer). Bends over 10 degrees: tests07/d.rs.
    #[test]
    fn fit06_a_one_degree_bend_is_not_merged() {
        let r = 1f32.to_radians();
        let p = cross06(0, [(p2(0., -3000.), 850.), (p2(2400. * r.sin(), 2400. * r.cos()), 700.), (p2(-1600., 0.), 350.), (p2(2500., 0.), 350.)]);
        for deg in [0., 21., 45., 59.] {
            let f = cross_fittings06(&moved06(&p, deg, (0., 0.)));
            assert_eq!(f, ["레듀서 850x400 x 700x400", "크로스 850x400 x 350x200"], "{deg}");
        }
    }

    /// 07a, tray-corner-drop of the 05 review: three 150x100 trays (1000,3500)
    /// -> (1000,2150) -> (1000,1900) -> (3000,1900) over a panel at (1000,2000).
    /// The drop is at the corner (1000,1900), 100 mm from the centre; the
    /// straight joint at (1000,2150) needs nothing. By hand: the corner needs a
    /// 90 degree elbow and a drop tee, two fittings, at any rotation.
    #[test]
    fn corner07a_drop_from_a_corner_is_an_elbow_and_a_tee() {
        let mut p = proj();
        p.add(0, Kind::Panel { p: p2(1000., 2000.), w: 250., d: 600., h: 1800., rot: 0., name: "EP".into() });
        for (a, b) in [((1000., 3500.), (1000., 2150.)), ((1000., 2150.), (1000., 1900.)), ((1000., 1900.), (3000., 1900.))] {
            p.add(0, Kind::Tray { a: p2(a.0, a.1), b: p2(b.0, b.1), w: 150., h: 100., z: 3650., sys: crate::model::TraySys::Power });
        }
        for deg in [0., 15., 30., 45., 90.] {
            assert_eq!(fittings06(&moved06(&p, deg, (0., 0.))), ["엘보 90도 150x100", "티(T) 150x100"], "{deg}");
        }
        // The pipe U: the DN80 corner is a reducing elbow DN80 x DN65 and an
        // equal drop tee DN80; the other corner keeps its reducing elbow.
        let mut u = proj();
        u.add(0, Kind::Equip { p: p2(1000., 2000.), w: 250., d: 600., h: 1800., rot: 0., et: EquipType::Pump, name: "pump".into() });
        for (a, b, dia) in [((-1000., 2100.), (1000., 2100.), 80.), ((1000., 2100.), (1000., 1900.), 65.), ((1000., 1900.), (-1000., 1900.), 50.)] {
            u.add(0, Kind::Pipe { a: p2(a.0, a.1), b: p2(b.0, b.1), dia, z: 3600., sys: PipeSys::ColdWater });
        }
        for deg in [0., 15., 45.] {
            assert_eq!(fittings06(&moved06(&u, deg, (0., 0.))), ["이경 엘보 90도 65A x 50A", "이경 엘보 90도 80A x 65A", "티(T) 80A"], "{deg}");
        }
    }

    /// 07a: AHU-101 of the three-storey model. The AHU (2000,2200), 2600x1250, drops into
    /// the corner where the 1000x400 main leaves east and the 400x300 branch leaves north.
    /// The node is inside the AHU: its discharge plenum, one fitting (the 06 tee), at any
    /// placement. A tray over the same AHU is split (the tray really turns and drops).
    #[test]
    fn corner07a_duct_corner_inside_a_box_keeps_one_fitting() {
        let mut p = proj();
        p.add(0, Kind::Equip { p: p2(2000., 2200.), w: 2600., d: 1250., h: 1600., rot: 0., et: EquipType::Ahu, name: "AHU-101".into() });
        p.add(0, Kind::Duct { a: p2(2000., 2200.), b: p2(5500., 2200.), w: 1000., h: 400., z: 3300., sys: DuctSys::Supply });
        p.add(0, Kind::Duct { a: p2(2000., 2200.), b: p2(2000., 6000.), w: 400., h: 300., z: 3300., sys: DuctSys::Supply });
        for deg in [0., 15., 45., 90.] {
            for off in [(0., 0.), (250000., 180000.)] {
                assert_eq!(fittings06(&moved06(&p, deg, off)), ["티(T) 1000x400 x 400x300"], "{deg} {off:?}");
            }
        }
        let mut t = proj();
        t.add(0, Kind::Equip { p: p2(2000., 2200.), w: 2600., d: 1250., h: 1600., rot: 0., et: EquipType::Ahu, name: "AHU-101".into() });
        t.add(0, Kind::Tray { a: p2(2000., 2200.), b: p2(5500., 2200.), w: 150., h: 100., z: 3650., sys: crate::model::TraySys::Power });
        t.add(0, Kind::Tray { a: p2(2000., 2200.), b: p2(2000., 6000.), w: 150., h: 100., z: 3650., sys: crate::model::TraySys::Power });
        for deg in [0., 15., 45., 90.] {
            assert_eq!(fittings06(&moved06(&t, deg, (0., 0.))), ["엘보 90도 150x100", "티(T) 150x100"], "tray {deg}");
        }
    }

    #[test]
    fn order4b_terminal_ties_keep_the_same_physical_connection() {
        let mut p = proj();
        let a = p2(5500., 7533.333);
        let f = p.add(0, Kind::Terminal { p: a, size: 600., flow: 550., z: 2800., sys: DuctSys::Supply });
        let mut duct = |b| p.add(0, Kind::Duct { a, b, w: 400., h: 300., z: 3300., sys: DuctSys::Supply });
        let first = duct(p2(a.x, 5333.));
        duct(p2(7400., a.y));
        for _ in 0..2 {
            for _ in 0..2 {
                let links = vertical_links(&p);
                let pair = links.iter().find(|l| l.fixture == Some(f)).unwrap();
                assert_eq!((pair.run, pair.len_mm()), (first, 350.));
                for e in &mut p.elements {
                    if let Kind::Duct { a, b, .. } = &mut e.kind { std::mem::swap(a,b); }
                }
            }
            p.elements.reverse();
        }
    }

    #[test]
    fn order4b_lower_soffit_is_limited_to_nearest_half_mm() {
        // Gaps 0, 0.5 and 1 must not form a sliding tie.
        for (offset, expected) in [(0.499, 1), (0.5, 1), (0.501, 0)] {
            let mut p = proj();
            let f = p.add(0, Kind::Terminal { p: p2(0., 0.), size: 300., flow: 500., z: 2300., sys: DuctSys::Supply });
            let ids = [0., offset, 1.].map(|x| p.add(0, Kind::Duct {
                a: p2(x, 0.), b: p2(1200., 0.), w: 200., h: 200., z: 3700. - 600.*x, sys: DuctSys::Supply,
            }));
            for _ in 0..3 {
                for _ in 0..2 {
                    let links = vertical_links(&p);
                    let pair = links.iter().find(|l| l.fixture == Some(f)).unwrap();
                    assert_eq!(pair.run, ids[expected], "{offset}");
                    p.elements[1..].reverse();
                }
                p.elements[1..].rotate_left(1);
            }
        }
    }

    #[test]
    fn order4b_coincident_panel_ends_identify_one_tray() {
        let mut p = proj();
        let a = p2(3750., 7000.);
        let f = p.add(0, Kind::Panel { p: a, w: 250., d: 600., h: 1800., rot: 0., name: "EP".into() });
        let [first, _] = [4500.,2750.].map(|x| p.add(0, Kind::Tray { a, b:p2(x,a.y), w:150., h:100., z:3650., sys: crate::model::TraySys::Power }));
        for _ in 0..2 {
            let links = vertical_links(&p);
            assert_eq!(links.len(), 1);
            assert_eq!((links[0].fixture, links[0].run, links[0].len_mm()), (Some(f),first,1800.));
            p.elements.reverse();
        }
    }

    fn split_above_ahu() -> (Project, u64, u64, u64, u64) {
        let mut p = proj();
        let centre = p2(2000., 2200.);
        let bend = p2(1875., 2200.);
        let ahu = p.add(0, Kind::Equip { p: centre, w: 2600., d: 1250., h: 1600., rot: 0., et: EquipType::Ahu, name: "AHU-101".into() });
        let mut duct = |a, b, w, h| p.add(0, Kind::Duct { a, b, w, h, z: 3300., sys: DuctSys::Supply });
        let neck = duct(centre, bend, 400., 300.);
        let trunk = duct(centre, p2(5500., 2200.), 1000., 400.);
        let branch = duct(bend, p2(1875., 10400.), 400., 300.);
        (p, ahu, neck, trunk, branch)
    }

    #[test]
    fn joined_duct_drop_is_independent_of_element_order_and_direction() {
        use crate::kestimate::{compute_korean_estimate, EstimateConfig};
        let (original, ahu, _, trunk, _) = split_above_ahu();
        let cost = |p: &Project| compute_korean_estimate(p, &EstimateConfig::default()).summary;
        let reference = cost(&original);
        let mut count = 0;
        for a in 0..4 {
            for b in 1..4 {
                for c in 2..4 {
                    let mut p = original.clone();
                    p.elements.swap(0, a);
                    p.elements.swap(1, b);
                    p.elements.swap(2, c);
                    for _ in 0..2 {
                        let drops = vertical_links(&p);
                        assert_eq!(drops.len(), 1);
                        let l = &drops[0];
                        assert_eq!((l.fixture, l.run, l.p), (Some(ahu), trunk, p2(2000., 2200.)));
                        assert_eq!((l.w, l.h, l.z_top, l.z_bot), (1000., 400., 3100., 1600.));
                        assert_eq!(cost(&p), reference);
                        for e in &mut p.elements {
                            if let Kind::Duct { a, b, .. } = &mut e.kind {
                                std::mem::swap(a, b);
                            }
                        }
                        count += 1;
                    }
                }
            }
        }
        assert_eq!(count, 48);
    }

    #[test]
    fn joined_duct_drop_tracks_the_equipment_and_the_local_section() {
        let (mut p, ahu, neck, trunk, branch) = split_above_ahu();
        let drop = |p: &Project| {
            let links = vertical_links(p);
            assert_eq!(links.len(), 1);
            let l = &links[0];
            (l.run, l.w, l.len_mm())
        };
        // At equal soffits the choice within the bend must still be stable.
        if let Kind::Equip { p, .. } = &mut p.get_mut(ahu).unwrap().kind {
            p.x = 1875.;
        }
        for _ in 0..2 {
            assert_eq!(drop(&p), (neck, 400., 1550.));
            p.elements.reverse();
        }
        if let Kind::Duct { w, h, .. } = &mut p.get_mut(branch).unwrap().kind {
            *w = 600.;
            *h = 500.;
        }
        assert_eq!(drop(&p), (branch, 600., 1450.));
        if let Kind::Equip { p, .. } = &mut p.get_mut(ahu).unwrap().kind {
            p.x = 2000.;
        }
        // The low branch 125 mm away is a different junction.
        assert_eq!(drop(&p), (trunk, 1000., 1500.));
        if let Kind::Duct { w, .. } = &mut p.get_mut(trunk).unwrap().kind {
            *w = 800.;
        }
        assert_eq!(drop(&p), (trunk, 800., 1500.));
        // Moving the branch alone leaves the bend free. Its real open end
        // still wins over any joined junction, regardless of array order.
        if let Kind::Duct { a, b, .. } = &mut p.get_mut(branch).unwrap().kind {
            a.x = 1999.75;
            b.x = a.x;
        }
        for _ in 0..2 {
            assert_eq!(drop(&p), (neck, 400., 1550.));
            p.elements.reverse();
        }
        // Keep the bend joined while varying the branch at the centre.
        p.add(0, Kind::Duct {
            a: p2(1875., 2200.), b: p2(-1000., 2200.), w: 400., h: 300.,
            z: 3300., sys: DuctSys::Supply,
        });
        // The old strict half-millimetre junction test uses a fixed anchor.
        for (offset, id) in [(0.25, branch), (0.5, trunk), (0.75, trunk)] {
            if let Kind::Duct { a, b, .. } = &mut p.get_mut(branch).unwrap().kind {
                a.x = 2000. - offset;
                b.x = a.x;
            }
            for _ in 0..2 {
                assert_eq!(drop(&p).0, id);
                p.elements.reverse();
            }
        }
    }

    /// 2.3: a box gets one link per free run end in its outline; when two trays leave a
    /// panel from one point (no free end), that point still drops to the panel once:
    /// the tray bottom (z 3600 - 50) to the 1800 mm panel top = 1.75 m.
    #[test]
    fn two_runs_leaving_a_box_from_one_point_drop_once() {
        let mut p = proj();
        p.add(0, Kind::Panel { p: p2(5000.0, 5000.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP-1".into() });
        p.add(0, Kind::Tray { a: p2(5000.0, 5000.0), b: p2(5000.0, 9000.0), w: 150.0, h: 100.0, z: 3600.0, sys: crate::model::TraySys::Power });
        p.add(0, Kind::Tray { a: p2(5000.0, 5000.0), b: p2(5000.0, 1000.0), w: 150.0, h: 100.0, z: 3600.0, sys: crate::model::TraySys::Power });
        let links: Vec<VerticalLink> = vertical_links(&p).into_iter().filter(|l| l.fixture.is_some()).collect();
        assert_eq!(links.len(), 1, "{links:?}");
        assert!((links[0].len_mm() - 1750.0).abs() < 0.5, "{}", links[0].len_mm());
        // one tray ending at the panel: one link from its free end, the same length
        p.elements.pop();
        let links: Vec<VerticalLink> = vertical_links(&p).into_iter().filter(|l| l.fixture.is_some()).collect();
        assert_eq!(links.len(), 1, "{links:?}");
    }

    /// 2.1: turned rectangles and slanted pieces measure their real gap.
    #[test]
    fn gaps_use_the_real_shapes() {
        // AHU 5000 x 2000 turned 90 degrees about (5000, 5000): x 4000..6000, y 2500..7500
        let a = rect_quad(p2(5000.0, 5000.0), 2500.0, 1000.0, std::f32::consts::FRAC_PI_2);
        assert!(point_gap(p2(5000.0, 7400.0), &a) < 0.01);
        assert!((point_gap(p2(7500.0, 5000.0), &a) - 1500.0).abs() < 0.5);
        // a 45 degree pipe 65 wide from (0,500) to (16000,12000) is 1345 mm from (3000,1000)
        // in centre-line distance; its rectangle is 32.5 mm nearer
        let q = run_quad(p2(0.0, 500.0), p2(16000.0, 12000.0), 65.0);
        let d = seg_dist(p2(3000.0, 1000.0), p2(0.0, 500.0), p2(16000.0, 12000.0));
        assert!((point_gap(p2(3000.0, 1000.0), &q) - (d - 32.5)).abs() < 0.5, "{d}");
        // a 1000 wide duct ending at x 6000 and a 600 diffuser at x 6900: gap 600 at the end
        let duct = run_quad(p2(0.0, 0.0), p2(6000.0, 0.0), 1000.0);
        let diff = rect_quad(p2(6900.0, 0.0), 300.0, 300.0, 0.0);
        assert!((quad_gap(&duct, &diff) - 600.0).abs() < 0.5);
    }

    /// 2.2, gates-10: the end of a wide duct does not reach a diffuser 600 mm past it.
    #[test]
    fn the_end_of_a_wide_duct_reaches_only_150_mm() {
        let mut p = proj();
        p.add(0, Kind::Equip { p: p2(0.0, 0.0), w: 2600.0, d: 1200.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: "AHU".into() });
        p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(6000.0, 0.0), w: 1000.0, h: 400.0, z: 3000.0, sys: DuctSys::Supply });
        let t = p.add(0, Kind::Terminal { p: p2(6900.0, 0.0), size: 600.0, flow: 500.0, z: 2700.0, sys: DuctSys::Supply });
        let c = connectivity(&p);
        assert!(c.unserved.iter().any(|u| u.3.contains(&t)), "{c:?}");
        // 450 mm past the end: gap 150, reached
        let mut p2_ = p.clone();
        if let Some(e) = p2_.get_mut(t) {
            if let Kind::Terminal { p: tp, .. } = &mut e.kind {
                *tp = p2(6450.0, 0.0);
            }
        }
        assert!(connectivity(&p2_).unserved.is_empty());
    }

    /// 2.2, gates-5: heights compare whole sections; an upright head 300 mm over its pipe
    /// is reached, 301 mm is not.
    #[test]
    fn heights_compare_the_whole_section() {
        let mut p = proj();
        p.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(200.0, 0.0), dia: 50.0, z: 3200.0, sys: PipeSys::Fire }).to_string();
        if let Some(e) = p.elements.last_mut() {
            e.note = "RISER L1->L1 FP OUT=0.0,0.0".into();
        }
        p.add(0, Kind::Pipe { a: p2(200.0, 0.0), b: p2(6000.0, 0.0), dia: 50.0, z: 3200.0, sys: PipeSys::Fire });
        let up = p.add(0, Kind::Sprinkler { p: p2(3000.0, 0.0), z: 3200.0 + 25.0 + 300.0 });
        let high = p.add(0, Kind::Sprinkler { p: p2(4000.0, 0.0), z: 3200.0 + 25.0 + 301.0 });
        let down = p.add(0, Kind::Sprinkler { p: p2(5000.0, 0.0), z: 2700.0 });
        let c = connectivity(&p);
        let bad: Vec<u64> = c.unserved.iter().flat_map(|u| u.3.clone()).collect();
        assert_eq!(bad, vec![high], "{c:?}");
        let _ = (up, down);
        // a 600 high duct at centre 2950 covers a diffuser at 2700 (bottom 2650)
        let mut q = proj();
        q.add(0, Kind::Equip { p: p2(0.0, 0.0), w: 2600.0, d: 1200.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: "AHU".into() });
        q.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(6000.0, 0.0), w: 600.0, h: 600.0, z: 2950.0, sys: DuctSys::Supply });
        q.add(0, Kind::Terminal { p: p2(6000.0, 0.0), size: 600.0, flow: 500.0, z: 2700.0, sys: DuctSys::Supply });
        assert!(connectivity(&q).unserved.is_empty());
        // a 800 x 550 main and a 300 x 200 branch at one centre height join
        q.add(0, Kind::Duct { a: p2(3000.0, 0.0), b: p2(3000.0, 4000.0), w: 300.0, h: 200.0, z: 2950.0, sys: DuctSys::Supply });
        let c = connectivity(&q);
        assert!(c.isolated.is_empty() && c.open_ends.iter().all(|o| o.2.y > 3000.0), "{c:?}");
    }

    /// 2.3, gates-8: three pieces at two heights meeting at one point make one link.
    #[test]
    fn one_link_per_pair_of_heights() {
        let mut p = proj();
        p.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(5000.0, 0.0), dia: 50.0, z: 3200.0, sys: PipeSys::ColdWater });
        p.add(0, Kind::Pipe { a: p2(5000.0, 0.0), b: p2(5000.0, 4000.0), dia: 50.0, z: 2700.0, sys: PipeSys::ColdWater });
        p.add(0, Kind::Pipe { a: p2(5000.0, 0.0), b: p2(5000.0, -4000.0), dia: 50.0, z: 2700.0, sys: PipeSys::ColdWater });
        let l = vertical_links(&p);
        assert_eq!(links_total(&l), (1, 0.5), "{l:?}");
        p.add(0, Kind::Pipe { a: p2(5000.0, 0.0), b: p2(9000.0, 0.0), dia: 50.0, z: 3200.0, sys: PipeSys::ColdWater });
        assert_eq!(links_total(&vertical_links(&p)), (1, 0.5));
        // an empty total is 0.0
        assert_eq!(links_summary(&[]), "수직 연결 0곳, 합계 0.0 m, 모델 요소 아님");
    }

    /// 2.3, gates-9 and code-10: one link per free end in a box; none for a run between
    /// the box's bottom and top.
    #[test]
    fn box_links_per_free_end_and_only_outside_the_body() {
        let mut p = proj();
        p.add(0, Kind::Equip { p: p2(5000.0, 0.0), w: 3000.0, d: 1500.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: "AHU".into() });
        p.add(0, Kind::Duct { a: p2(6400.0, 0.0), b: p2(9000.0, 0.0), w: 400.0, h: 300.0, z: 2950.0, sys: DuctSys::Supply });
        p.add(0, Kind::Duct { a: p2(3600.0, 0.0), b: p2(1000.0, 0.0), w: 400.0, h: 300.0, z: 2950.0, sys: DuctSys::Supply });
        let l = vertical_links(&p);
        assert_eq!(l.len(), 2, "{l:?}");
        assert!(l.iter().all(|x| (x.len_mm() - 1200.0).abs() < 0.5));
        // a tray across either drop is blocked
        for x in [6400.0, 3600.0] {
            let mut q = p.clone();
            q.add(0, Kind::Tray { a: p2(x, -3000.0), b: p2(x, 3000.0), w: 300.0, h: 100.0, z: 2200.0, sys: crate::model::TraySys::Power });
            let l = vertical_links(&q);
            assert_eq!(blocked_links(&q, &l, 1.0, &[]).len(), 1, "x {x}");
        }
        // pump h1000 and chiller h2000 joined by a pipe at 500: no link
        let mut q = proj();
        q.add(0, Kind::Equip { p: p2(0.0, 0.0), w: 1000.0, d: 1000.0, h: 1000.0, rot: 0.0, et: EquipType::Pump, name: "P".into() });
        q.add(0, Kind::Equip { p: p2(6000.0, 0.0), w: 2000.0, d: 1000.0, h: 2000.0, rot: 0.0, et: EquipType::Chiller, name: "C".into() });
        q.add(0, Kind::Pipe { a: p2(400.0, 0.0), b: p2(5100.0, 0.0), dia: 100.0, z: 500.0, sys: PipeSys::ColdWater });
        assert!(vertical_links(&q).is_empty());
    }

    /// 2.4, gates-3: a slanted pipe blocks only the drops it really crosses.
    #[test]
    fn a_slanted_pipe_blocks_only_where_it_passes() {
        let mut p = proj();
        p.add(0, Kind::Panel { p: p2(1000.0, 1000.0), w: 250.0, d: 600.0, h: 1800.0, rot: 0.0, name: "EP".into() });
        p.add(0, Kind::Tray { a: p2(1000.0, 1000.0), b: p2(15000.0, 1000.0), w: 300.0, h: 100.0, z: 3400.0, sys: crate::model::TraySys::Power });
        for k in 1..=6 {
            p.add(0, Kind::Light { p: p2(1000.0 + 2000.0 * k as f32, 1000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
        }
        p.add(0, Kind::Pipe { a: p2(0.0, 500.0), b: p2(16000.0, 12000.0), dia: 65.0, z: 3000.0, sys: PipeSys::Fire });
        let l = vertical_links(&p);
        let b = blocked_links(&p, &l, 1.0, &[]);
        assert!(b.iter().all(|x| x.link.p.x < 3000.0), "{b:?}");
    }

    /// 2.4, geometry-5: reference boxes, lights and diffuser bodies block drops.
    #[test]
    fn boxes_and_fixture_bodies_block_drops() {
        let mut p = proj();
        p.add(0, Kind::Equip { p: p2(0.0, 0.0), w: 2600.0, d: 1200.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: "AHU".into() });
        p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(6000.0, 0.0), w: 300.0, h: 300.0, z: 3300.0, sys: DuctSys::Supply });
        p.add(0, Kind::Terminal { p: p2(6000.0, 0.0), size: 600.0, flow: 550.0, z: 2600.0, sys: DuctSys::Supply });
        let l = vertical_links(&p);
        assert!(blocked_links(&p, &l, 1.0, &[]).is_empty());
        let ob = [([5800.0, -200.0, 2900.0], [6200.0, 200.0, 3000.0])];
        let b = blocked_links(&p, &l, 1.0, &ob);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].by, Blocker::Obstacle(0));
        // a chilled water pipe across the neck at 2900
        let mut q = p.clone();
        q.add(0, Kind::Pipe { a: p2(6000.0, -1000.0), b: p2(6000.0, 1000.0), dia: 50.0, z: 2900.0, sys: PipeSys::HwSupply });
        let l = vertical_links(&q);
        assert_eq!(blocked_links(&q, &l, 1.0, &[]).len(), 1);
        // 60 mm into the neck blocks, 3 mm does not (neck 250 at x 6000: edge 6125)
        for (x, want) in [(6125.0 + 30.25 - 60.0, 1usize), (6125.0 + 30.25 - 3.0, 0)] {
            let mut q = p.clone();
            q.add(0, Kind::Pipe { a: p2(x, -1000.0), b: p2(x, 1000.0), dia: 50.0, z: 2900.0, sys: PipeSys::HwSupply });
            let l = vertical_links(&q);
            assert_eq!(blocked_links(&q, &l, 1.0, &[]).len(), want, "x {x}");
        }
        // a light's body under a tray drop (the tray ends 50 mm off the light, so the drop is
        // the AHU's)
        let mut q = proj();
        q.add(0, Kind::Panel { p: p2(0.0, 0.0), w: 250.0, d: 600.0, h: 1800.0, rot: 0.0, name: "EP".into() });
        q.add(0, Kind::Tray { a: p2(0.0, 0.0), b: p2(3000.0, 0.0), w: 150.0, h: 100.0, z: 3300.0, sys: crate::model::TraySys::Power });
        q.add(0, Kind::Equip { p: p2(3000.0, 0.0), w: 1000.0, d: 1000.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: "AHU".into() });
        q.add(0, Kind::Light { p: p2(3000.0, 350.0), w: 600.0, d: 600.0, z: 2500.0, rot: 0.0 });
        let l = vertical_links(&q);
        let b = blocked_links(&q, &l, 1.0, &[]);
        assert!(b.iter().any(|x| matches!(x.by, Blocker::Fixture(_, FixKind::Light))), "{b:?}");
    }

    /// 2.5, gates-0 and gates-1: diffusers and heads with no run at all are unserved; with
    /// no fire riser only the group with the largest pipe is a source.
    #[test]
    fn sources_and_needed_systems() {
        let mut p = proj();
        let t = p.add(0, Kind::Terminal { p: p2(1000.0, 1000.0), size: 600.0, flow: 500.0, z: 2700.0, sys: DuctSys::Supply });
        let h = p.add(0, Kind::Sprinkler { p: p2(3000.0, 3000.0), z: 2700.0 });
        let c = connectivity(&p);
        assert_eq!(c.unserved.len(), 2, "{c:?}");
        assert_eq!(c.systems.get(&System::Duct), Some(&(1, 0)));
        let c = connectivity_with(&p, &ConnOpts { no_duct: true, no_pipe: true, no_tray: false, ..Default::default() });
        assert!(c.unserved.is_empty() && c.excluded == 2);
        let _ = (t, h);
        // a main DN100 with a head, and a separate DN25 piece with a head: the second is unserved
        let mut q = proj();
        q.add(0, Kind::Pipe { a: p2(0.0, 5000.0), b: p2(20000.0, 5000.0), dia: 100.0, z: 3000.0, sys: PipeSys::Fire });
        q.add(0, Kind::Sprinkler { p: p2(9000.0, 5000.0), z: 2700.0 });
        q.add(0, Kind::Pipe { a: p2(9000.0, 2000.0), b: p2(10000.0, 2000.0), dia: 25.0, z: 3000.0, sys: PipeSys::Fire });
        let far = q.add(0, Kind::Sprinkler { p: p2(9000.0, 2000.0), z: 2700.0 });
        let c = connectivity(&q);
        assert_eq!(c.fire_assumed, vec![0]);
        assert_eq!(c.unserved.iter().flat_map(|u| u.3.clone()).collect::<Vec<_>>(), vec![far]);
        // chilled water on an AHU with no riser or pump: no source, not unserved
        let mut q = proj();
        q.add(0, Kind::Equip { p: p2(0.0, 0.0), w: 1000.0, d: 1000.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: "AHU".into() });
        q.add(0, Kind::Pipe { a: p2(400.0, 0.0), b: p2(5000.0, 0.0), dia: 50.0, z: 2500.0, sys: PipeSys::HwSupply });
        let c = connectivity(&q);
        assert!(c.unserved.is_empty() && c.no_source == vec![(0, RunClass::Pipe(PipeSys::HwSupply))], "{c:?}");
        // with a chiller it is a source and the AHU is served
        q.add(0, Kind::Equip { p: p2(5500.0, 0.0), w: 1000.0, d: 1000.0, h: 1600.0, rot: 0.0, et: EquipType::Chiller, name: "C".into() });
        let c = connectivity(&q);
        assert!(c.no_source.is_empty() && c.unserved.is_empty(), "{c:?}");
        // one sanitary pipe in a toilet asks nothing of an AHU
        let mut q = proj();
        q.add(0, Kind::Equip { p: p2(0.0, 0.0), w: 1000.0, d: 1000.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: "AHU".into() });
        q.add(0, Kind::Pipe { a: p2(8000.0, 0.0), b: p2(9000.0, 0.0), dia: 100.0, z: 300.0, sys: PipeSys::Sanitary });
        assert!(connectivity(&q).unserved.is_empty());
    }

    /// 2.5, gates-6: duct and tray riser stubs are sources; 2e 2 (gates-0): only when
    /// the riser reaches an AHU, fan or panel on some storey.
    #[test]
    fn duct_and_tray_risers_are_sources() {
        let mut p = proj();
        p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(200.0, 0.0), w: 400.0, h: 300.0, z: 3000.0, sys: DuctSys::Supply });
        if let Some(e) = p.elements.last_mut() {
            e.note = "RISER L1->L2 SA OUT=0.0,0.0".into();
        }
        p.add(0, Kind::Duct { a: p2(200.0, 0.0), b: p2(5000.0, 0.0), w: 400.0, h: 300.0, z: 3000.0, sys: DuctSys::Supply });
        p.add(0, Kind::Terminal { p: p2(5000.0, 0.0), size: 600.0, flow: 500.0, z: 2700.0, sys: DuctSys::Supply });
        p.add(0, Kind::Tray { a: p2(0.0, 2000.0), b: p2(200.0, 2000.0), w: 300.0, h: 100.0, z: 3400.0, sys: crate::model::TraySys::Power });
        if let Some(e) = p.elements.last_mut() {
            e.note = "RISER L1->L2 T OUT=0.0,2000.0".into();
        }
        p.add(0, Kind::Tray { a: p2(200.0, 2000.0), b: p2(5000.0, 2000.0), w: 300.0, h: 100.0, z: 3400.0, sys: crate::model::TraySys::Power });
        let c = connectivity(&p);
        assert!(c.unserved.len() == 1 && c.tray_no_panel.len() == 1, "nothing feeds the risers: {c:?}");
        // their 2F stubs on an AHU and a panel
        for (k, note) in [(0, "RISER L1->L2 SA OUT=0.0,0.0"), (1, "RISER L1->L2 T OUT=0.0,2000.0")] {
            let y = if k == 0 { 0.0 } else { 2000.0 };
            let id = if k == 0 {
                p.add(1, Kind::Duct { a: p2(0.0, y), b: p2(200.0, y), w: 400.0, h: 300.0, z: 3000.0, sys: DuctSys::Supply })
            } else {
                p.add(1, Kind::Tray { a: p2(0.0, y), b: p2(200.0, y), w: 300.0, h: 100.0, z: 3400.0, sys: crate::model::TraySys::Power })
            };
            p.get_mut(id).unwrap().note = note.into();
        }
        p.add(1, Kind::Equip { p: p2(600.0, 0.0), w: 800.0, d: 600.0, h: 1500.0, rot: 0.0, et: EquipType::Ahu, name: "AHU".into() });
        p.add(1, Kind::Panel { p: p2(350.0, 2000.0), w: 250.0, d: 600.0, h: 1800.0, rot: 0.0, name: "EP".into() });
        let c = connectivity(&p);
        assert!(c.unserved.is_empty() && c.tray_no_panel.is_empty(), "{c:?}");
        assert!(c.open_ends.iter().all(|o| o.2.x > 4000.0), "{c:?}");
    }

    /// geometry-6: risers between levels are counted with their height.
    #[test]
    fn risers_between_levels_are_counted() {
        let mut p = proj();
        p.levels[1] = crate::model::Level { name: "2F".into(), elev: 3300.0, height: 3300.0 };
        p.levels[0].height = 3300.0;
        let spec = crate::mepeng::RiserSpec {
            kind: crate::mepeng::RiserKind::Pipe(PipeSys::Fire),
            x: 1000.0,
            y: 1000.0,
            z_by_level: vec![2600.0, 2600.0],
            size_by_level: vec![(150.0, 0.0), (100.0, 0.0)],
            dir: p2(-1.0, 0.0),
            levels: vec![0, 1],
            tag: vec![String::new(), String::new()],
        };
        crate::mepeng::create_riser_stubs(&mut p, &spec);
        let r = riser_links(&p);
        assert_eq!(r.len(), 1);
        assert!((r[0].len_mm - 3300.0).abs() < 0.5 && r[0].w == 100.0, "{r:?}");
        assert_eq!(riser_summary(&r), "층간 입상 1개, 합계 3.3 m");
    }
}

#[cfg(test)]
#[path = "tests4c/w2.rs"]
mod tests4c_w2;
#[cfg(test)]
#[path = "tests4c/w2b.rs"]
mod tests4c_w2b;
