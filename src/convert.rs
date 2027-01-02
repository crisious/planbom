//! From a linked drawing to model elements: walls with doors and windows, duct, pipe and
//! tray runs from single or double lines, symbols to fixtures, room names to rooms.
//!
//! Everything here works on the flattened drawing and returns plain values, so it can be
//! tested without a window. Coordinates are millimetres in the drawing's own axes.

use crate::cad::{layer_role, walls, CadDrawing, LayerRole, Shape, NO_INS};
use crate::i18n::t;
use crate::model::*;
use crate::underlay::Underlay;

pub type V = [f64; 2];

pub fn dist(a: V, b: V) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

// ---------------------------------------------------------------------------
// what a thing in the drawing becomes
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Duct(DuctSys),
    Pipe(PipeSys),
    Tray,
    Wall,
    Terminal(DuctSys),
    Sprinkler,
    Light,
    Panel,
    Equip(EquipType),
    Column,
}

impl Target {
    pub const LINES: [Target; 11] = [
        Target::Duct(DuctSys::Supply),
        Target::Duct(DuctSys::Return),
        Target::Duct(DuctSys::Exhaust),
        Target::Pipe(PipeSys::HwSupply),
        Target::Pipe(PipeSys::HwReturn),
        Target::Pipe(PipeSys::ColdWater),
        Target::Pipe(PipeSys::HotWater),
        Target::Pipe(PipeSys::Sanitary),
        Target::Pipe(PipeSys::Fire),
        Target::Tray,
        Target::Wall,
    ];
    pub const PLACES: [Target; 12] = [
        Target::Terminal(DuctSys::Supply),
        Target::Terminal(DuctSys::Return),
        Target::Terminal(DuctSys::Exhaust),
        Target::Sprinkler,
        Target::Light,
        Target::Panel,
        Target::Equip(EquipType::Ahu),
        Target::Equip(EquipType::Fcu),
        Target::Equip(EquipType::Fan),
        Target::Equip(EquipType::Pump),
        Target::Equip(EquipType::Chiller),
        Target::Column,
    ];

    pub fn name(self) -> String {
        match self {
            Target::Duct(s) => format!("{} · {}", Cat::Duct.name(), s.name()),
            Target::Pipe(s) => format!("{} · {}", Cat::Pipe.name(), s.name()),
            Target::Tray => Cat::Tray.name().into(),
            Target::Wall => t("벽 (중심선)", "Wall (centre line)").into(),
            Target::Terminal(DuctSys::Supply) => t("디퓨저 (급기)", "Diffuser (supply)").into(),
            Target::Terminal(DuctSys::Return) => t("그릴 (환기)", "Grille (return)").into(),
            Target::Terminal(DuctSys::Exhaust) => t("그릴 (배기)", "Grille (exhaust)").into(),
            Target::Sprinkler => Cat::Sprinkler.name().into(),
            Target::Light => Cat::Light.name().into(),
            Target::Panel => t("분전반", "Panelboard").into(),
            Target::Equip(e) => e.name().into(),
            Target::Column => Cat::Column.name().into(),
        }
    }
    pub fn cat(self) -> Cat {
        match self {
            Target::Duct(_) => Cat::Duct,
            Target::Pipe(_) => Cat::Pipe,
            Target::Tray => Cat::Tray,
            Target::Wall => Cat::Wall,
            Target::Terminal(_) => Cat::Terminal,
            Target::Sprinkler => Cat::Sprinkler,
            Target::Light => Cat::Light,
            Target::Panel => Cat::Panel,
            Target::Equip(_) => Cat::Equip,
            Target::Column => Cat::Column,
        }
    }
}

/// Whole words and word parts of a layer or block name.
fn mentions(name: &str, words: &[&str], parts: &[&str]) -> bool {
    let up = name.to_uppercase();
    parts.iter().any(|p| up.contains(p)) || up.split(|c: char| !c.is_alphanumeric()).any(|w| words.contains(&w))
}

fn duct_sys(name: &str) -> DuctSys {
    if mentions(name, &["EA", "EXH", "EXHS", "EAG", "KEA", "TEA"], &["EXHAUST", "배기"]) {
        DuctSys::Exhaust
    } else if mentions(name, &["RA", "RET", "RETN", "RAG", "RAD"], &["RETURN", "환기", "리턴"]) {
        DuctSys::Return
    } else {
        DuctSys::Supply
    }
}

fn pipe_sys(name: &str) -> PipeSys {
    if mentions(name, &["FP", "FIRE", "SPRN", "SP", "SPKL", "FPRT"], &["FIRE", "SPRINK", "소화", "스프링"]) {
        PipeSys::Fire
    } else if mentions(name, &["SAN", "SANR", "SS", "SD", "WASTE", "SOIL"], &["SANIT", "DRAIN", "오수", "배수", "오배수"]) {
        PipeSys::Sanitary
    } else if mentions(name, &["CWR", "CHWR", "HWR", "HHWR", "CHR"], &["환수"]) {
        PipeSys::HwReturn
    } else if mentions(name, &["CHWS", "HHWS", "CHS", "HVAC"], &["냉온수", "냉수", "온수공급"]) {
        PipeSys::HwSupply
    } else if mentions(name, &["DHW", "HW", "HWS"], &["급탕", "HOTWATER", "HOT WATER"]) {
        PipeSys::HotWater
    } else if mentions(name, &["CW", "CWS", "DCW", "DOMW", "WATER"], &["급수", "COLD"]) {
        PipeSys::ColdWater
    } else {
        PipeSys::HwSupply
    }
}

/// What a line layer (`lines`) or a symbol should become, judged by its names.
pub fn suggest(name: &str, layer: &str, lines: bool) -> Option<Target> {
    // the block name says more than the layer
    let both = [name, layer];
    let role = both.iter().map(|n| layer_role(n)).find(|r| *r != LayerRole::Other)?;
    let all = format!("{name} {layer}");
    if lines {
        return Some(match role {
            LayerRole::Duct => Target::Duct(duct_sys(&all)),
            LayerRole::Pipe => Target::Pipe(pipe_sys(&all)),
            LayerRole::Sprinkler => Target::Pipe(PipeSys::Fire),
            LayerRole::Tray => Target::Tray,
            _ => return None,
        });
    }
    Some(match role {
        LayerRole::Terminal => Target::Terminal(duct_sys(&all)),
        LayerRole::Sprinkler => Target::Sprinkler,
        LayerRole::Light => Target::Light,
        LayerRole::Panel => Target::Panel,
        LayerRole::Column => Target::Column,
        LayerRole::Equip => Target::Equip(if mentions(&all, &["FCU"], &["팬코일"]) {
            EquipType::Fcu
        } else if mentions(&all, &["PUMP", "CWP", "CHP"], &["펌프", "PUMP"]) {
            EquipType::Pump
        } else if mentions(&all, &["FAN", "EF", "SF"], &["송풍기", "FAN"]) {
            EquipType::Fan
        } else if mentions(&all, &["CH", "CHLR"], &["CHILLER", "냉동기"]) {
            EquipType::Chiller
        } else if mentions(&all, &["AHU"], &["공조기"]) {
            EquipType::Ahu
        } else {
            EquipType::Fcu
        }),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// which lines belong to symbols
// ---------------------------------------------------------------------------

/// Not part of any symbol.
pub const FREE: u32 = u32::MAX;
/// Part of a dimension or a table: never counted.
pub const SKIP: u32 = u32::MAX - 1;

pub fn is_frame_name(name: &str) -> bool {
    mentions(name, &["A0", "A1", "A2", "A3", "A4", "TB", "TTLB", "FORM", "SHEET", "TITLE", "BORDER", "FRAME", "LOGO"],&["TITLE", "RAHMEN", "PLANKOPF", "도곽", "표제", "BORDER"])
}

/// For every block reference: the symbol it is part of (its own index when it is one),
/// [`FREE`] when it only groups other things, [`SKIP`] for dimensions and tables.
pub fn owners(d: &CadDrawing) -> Vec<u32> {
    let n = d.inserts.len();
    let mut kids = vec![0usize; n];
    let mut own = vec![0usize; n];
    for e in &d.inserts {
        if e.parent != NO_INS {
            kids[e.parent as usize] += 1;
        }
    }
    for p in &d.prims {
        if p.ins != NO_INS {
            own[p.ins as usize] += 1;
        }
    }
    let size = d.size();
    let mut out = vec![FREE; n];
    for (i, e) in d.inserts.iter().enumerate() {
        // a reference comes after the one it sits in
        let up = if e.parent == NO_INS { FREE } else { out[e.parent as usize] };
        let nm = e.name.to_uppercase();
        let wide = [(e.hi[0] - e.lo[0]) / size[0].max(1e-9), (e.hi[1] - e.lo[1]) / size[1].max(1e-9)];
        let big = wide[0] > 0.35 || wide[1] > 0.35;
        let groups = if d.paper.is_some() {
            // a diagram on a sheet: a filter or a damper with a leader up to the data point
            // list is long but thin, and still one symbol
            let both = wide[0] > 0.35 && wide[1] > 0.35;
            let frame = wide[0] > 0.85 && wide[1] > 0.85 && is_frame_name(&e.name);
            kids[i] >= 12 || !frame && (both && (kids[i] >= 1 || own[i] >= 200) || big && kids[i] >= 4 && own[i] <= kids[i])
        } else {
            kids[i] >= 1 && big || kids[i] >= 12 || (own[i] >= 200 && big && !is_frame_name(&e.name))
        };
        out[i] = if up != FREE {
            up
        } else if nm.starts_with("*D") || nm.starts_with("*T") || nm.starts_with("*X") {
            SKIP
        } else if groups {
            FREE
        } else {
            i as u32
        };
    }
    out
}

/// The symbol a line belongs to ([`FREE`], [`SKIP`] or an insert index).
pub fn owner_of(own: &[u32], ins: u32) -> u32 {
    if ins == NO_INS {
        FREE
    } else {
        own[ins as usize]
    }
}

// ---------------------------------------------------------------------------
// sizes written beside a line
// ---------------------------------------------------------------------------

/// Nominal pipe size (mm) of a size in inches.
fn inch_dn(v: f64) -> Option<f64> {
    [(0.5, 15.0), (0.75, 20.0), (1.0, 25.0), (1.25, 32.0), (1.5, 40.0), (2.0, 50.0), (2.5, 65.0), (3.0, 80.0), (4.0, 100.0), (5.0, 125.0), (6.0, 150.0), (8.0, 200.0), (10.0, 250.0), (12.0, 300.0)]
        .iter()
        .find(|q| (q.0 - v).abs() < 0.01)
        .map(|q| q.1)
}

/// "400x300" → (400, 300); "50A", "DN50", "Ø200", "2\"" → (d, 0).
pub fn read_size(s: &str) -> Option<(f64, f64)> {
    let s = s.trim().replace(['×', '*', 'X', '✕'], "x").replace(['φ', 'Φ', '⌀', 'ø'], "Ø").replace("%%c", "Ø").replace(',', "");
    let num = |q: &str| q.trim().parse::<f64>().ok();
    // the piece that holds the size: "SA 400x300", "400x300 FL+2800"
    for w in s.split(|c: char| c.is_whitespace() || c == '(' || c == ')' || c == '/').filter(|w| !w.is_empty()) {
        if let Some((a, b)) = w.split_once('x') {
            let tail = |q: &str| q.chars().rev().take_while(|c| c.is_ascii_digit()).collect::<Vec<_>>().into_iter().rev().collect::<String>();
            let head = |q: &str| q.chars().take_while(|c| c.is_ascii_digit()).collect::<String>();
            if let (Some(a), Some(b)) = (num(&tail(a)), num(&head(b))) {
                if (50.0..=5000.0).contains(&a) && (50.0..=5000.0).contains(&b) {
                    return Some((a, b));
                }
            }
        }
        let bare = w.trim_start_matches("Ø").trim_end_matches("Ø");
        if bare.len() != w.len() {
            if let Some(v) = num(bare).filter(|v| (10.0..=3000.0).contains(v)) {
                return Some((v, 0.0));
            }
        }
        let up = w.to_uppercase();
        for v in [up.strip_prefix("DN"), up.strip_suffix('A')].into_iter().flatten() {
            // nominal sizes only: "ROOM 101A" is no pipe
            const DN: [f64; 21] = [10.0, 15.0, 20.0, 25.0, 32.0, 40.0, 50.0, 65.0, 80.0, 90.0, 100.0, 125.0, 150.0, 200.0, 250.0, 300.0, 350.0, 400.0, 450.0, 500.0, 600.0];
            if let Some(v) = num(v).filter(|v| DN.contains(v)) {
                return Some((v, 0.0));
            }
        }
    }
    // 2", 1-1/2", 1 1/2"
    let q = s.trim_end_matches(['"', '″', '”']);
    if q.len() != s.len() {
        let mut sum = 0.0;
        for p in q.split([' ', '-']).filter(|p| !p.is_empty()) {
            sum += match p.split_once('/') {
                Some((a, b)) => num(a)? / num(b)?.max(1.0),
                None => num(p)?,
            };
        }
        return inch_dn(sum).map(|d| (d, 0.0));
    }
    None
}

// ---------------------------------------------------------------------------
// runs: ducts, pipes, trays, walls drawn as lines
// ---------------------------------------------------------------------------

/// One straight run; `w`, `h` = 0 when the drawing does not say.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub a: V,
    pub b: V,
    pub w: f64,
    pub h: f64,
}

impl Run {
    fn len(&self) -> f64 {
        dist(self.a, self.b)
    }
}

/// More lines than this are not converted in one go (the model checks every pair).
pub const MAX_RUNS: usize = 6000;

fn unit_vec(a: V, b: V) -> V {
    let l = dist(a, b).max(1e-9);
    [(b[0] - a[0]) / l, (b[1] - a[1]) / l]
}

/// Where the lines through a-b and c-d cross.
fn cross_at(a: V, b: V, c: V, d: V) -> Option<V> {
    let (u, v) = (unit_vec(a, b), unit_vec(c, d));
    let den = u[0] * v[1] - u[1] * v[0];
    if den.abs() < 0.05 {
        return None;
    }
    let k = ((c[0] - a[0]) * v[1] - (c[1] - a[1]) * v[0]) / den;
    Some([a[0] + u[0] * k, a[1] + u[1] * k])
}

/// Distance from `p` to the segment, and how far along it (0..1).
fn to_seg(p: V, a: V, b: V) -> (f64, f64) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = (dx * dx + dy * dy).max(1e-9);
    let k = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0);
    (dist(p, [a[0] + dx * k, a[1] + dy * k]), k)
}

pub struct Runs {
    pub runs: Vec<Run>,
    /// drawn as two parallel lines (outlines), not as one centre line
    pub double: bool,
    /// too many lines to convert
    pub too_many: bool,
    /// runs whose size was read from a label or from the drawn width
    pub sized: usize,
}

/// Straight runs from the lines `prims`. `spots` are symbols that may interrupt a line.
pub fn runs(d: &CadDrawing, mm: f64, prims: &[u32], spots: &[(V, f64)], to: Target) -> Runs {
    // lines further apart than the thing can be wide are two of them
    let widest = match to {
        Target::Pipe(_) => 650.0,
        Target::Tray => 1300.0,
        Target::Duct(_) => 2600.0,
        _ => 0.0,
    };
    runs_as(d, mm, prims, spots, widest)
}

/// Two lines side by side, up to `widest` mm apart, may be the outline of one run.
fn runs_as(d: &CadDrawing, mm: f64, prims: &[u32], spots: &[(V, f64)], widest: f64) -> Runs {
    let mut out = Runs { runs: vec![], double: false, too_many: false, sized: 0 };
    let mut segs: Vec<Run> = vec![];
    let mut bends: Vec<(V, V)> = vec![];
    for &i in prims {
        let p = &d.prims[i as usize];
        let at = |k: usize| [p.pts[k][0] * mm, p.pts[k][1] * mm];
        let n = p.pts.len();
        match p.shape {
            Shape::Aux | Shape::Circle => continue,
            Shape::Arc | Shape::Curve => {
                if p.len * mm < 2400.0 && !p.closed {
                    bends.push((at(0), at(n - 1)));
                } else {
                    // a long curve: a few straight pieces
                    let step = (n / 8).max(1);
                    let mut k = 0;
                    while k + 1 < n {
                        let e = (k + step).min(n - 1);
                        segs.push(Run { a: at(k), b: at(e), w: 0.0, h: 0.0 });
                        k = e;
                    }
                }
            }
            Shape::Line | Shape::Poly => {
                walls::straight(p, mm, |a, b| segs.push(Run { a, b, w: 0.0, h: 0.0 }));
                if let Some(c) = &p.corners {
                    for q in c.windows(2).filter(|q| q[1] > q[0] + 1) {
                        bends.push((at(q[0] as usize), at(q[1] as usize)));
                    }
                }
            }
        }
        if segs.len() > MAX_RUNS * 4 {
            out.too_many = true;
            return out;
        }
    }
    segs.retain(|s| s.len() > 5.0);
    if segs.is_empty() {
        return out;
    }
    // two parallel lines all along: outlines of ducts, not centre lines
    let total: f64 = segs.iter().map(Run::len).sum();
    let set: std::collections::HashSet<u32> = prims.iter().copied().collect();
    let pairs = if widest > 0.0 { walls::find_runs(d, mm, &|i| set.contains(&(i as u32)), 40.0, widest) } else { Default::default() };
    let paired: f64 = pairs.walls.iter().map(|w| w.len() - w.t).filter(|l| *l > 0.0).sum::<f64>() * 2.0;
    // a label on another run's own layer ("M-DUCT-RETN") speaks about that run
    let mine: std::collections::HashSet<u32> = prims.iter().map(|i| d.prims[*i as usize].layer).collect();
    let run_layer: Vec<bool> = d.layers.iter().map(|l| matches!(layer_role(&l.name), LayerRole::Duct | LayerRole::Pipe | LayerRole::Tray)).collect();
    let labels: Vec<Label> = d
        .texts
        .iter()
        .filter(|x| mine.contains(&x.layer) || !run_layer[x.layer as usize])
        .filter_map(|x| {
            let size = read_size(&x.s)?;
            let n = x.s.chars().count() as f64;
            // from the insertion point to the middle of the writing
            let along = n * x.h * 0.4 * [1.0, 0.0, -1.0][x.ha.min(2) as usize];
            let up = x.h * [0.5, 0.5, 0.0, -0.5][x.va.min(3) as usize];
            let (s, k) = x.rot.sin_cos();
            let c = [(x.p[0] + k * along - s * up) * mm, (x.p[1] + s * along + k * up) * mm];
            Some(Label { c, h: x.h * mm, half: n * x.h * 0.33 * mm, rot: x.rot, size })
        })
        .collect();
    let mut v: Vec<Run> = pairs.walls.iter().map(|w| Run { a: w.a, b: w.b, w: (w.t / 5.0).round() * 5.0, h: 0.0 }).collect();
    // sizes written inside the pairs must fit them, else these are centre lines side by side
    let (mut fit, mut miss) = (0, 0);
    for l in &labels {
        if let Some(i) = nearest(&v, l, false, |r| r.w * 0.5 + 1.0) {
            let near = |a: f64| a > 0.0 && (v[i].w - a).abs() <= a * 0.1 + 10.0;
            if near(l.size.0) || near(l.size.1) {
                fit += 1;
            } else {
                miss += 1;
            }
        }
    }
    if paired > total * 0.55 && miss <= fit {
        out.double = true;
        for l in &labels {
            if let Some(i) = nearest(&v, l, false, |r| r.w * 0.5 + (l.h * 4.0).clamp(200.0, 1200.0)) {
                if l.size.1 > 0.0 {
                    // the drawn width tells which number is the width
                    let (a, b) = l.size;
                    v[i].h = if (v[i].w - a).abs() <= (v[i].w - b).abs() { b } else { a };
                }
            }
        }
        out.sized = v.len();
        out.runs = v;
        out.too_many = out.runs.len() > MAX_RUNS;
        return out;
    }

    // sizes from labels, on the lines as drawn
    for l in &labels {
        if let Some(i) = nearest(&segs, l, true, |_| (l.h * 4.0).clamp(200.0, 1500.0)) {
            (segs[i].w, segs[i].h) = l.size;
        }
    }
    // bends: run both lines on to their crossing
    for (p, q) in bends {
        let end = |segs: &[Run], p: V| segs.iter().position(|s| dist(s.a, p) < 30.0 || dist(s.b, p) < 30.0);
        if let (Some(i), Some(j)) = (end(&segs, p), end(&segs, q)) {
            if i != j {
                if let Some(x) = cross_at(segs[i].a, segs[i].b, segs[j].a, segs[j].b) {
                    if dist(x, p) < 2500.0 && dist(x, q) < 2500.0 {
                        for (k, e) in [(i, p), (j, q)] {
                            if dist(segs[k].a, e) < 30.0 {
                                segs[k].a = x;
                            } else {
                                segs[k].b = x;
                            }
                        }
                        continue;
                    }
                }
            }
        }
        if dist(p, q) > 30.0 {
            segs.push(Run { a: p, b: q, w: 0.0, h: 0.0 });
        }
    }
    let mut v = merge(segs, spots);
    if v.len() > MAX_RUNS {
        out.too_many = true;
        return out;
    }
    connect(&mut v);
    out.sized = spread_sizes(&mut v);
    out.runs = v;
    out
}

/// A size written in the drawing: middle, letter height, half its width, direction.
struct Label {
    c: V,
    h: f64,
    half: f64,
    rot: f64,
    size: (f64, f64),
}

/// The run a size belongs to. `drawn`: the runs are lines in the drawing, not the middle of outlines.
fn nearest(v: &[Run], l: &Label, drawn: bool, reach: impl Fn(&Run) -> f64) -> Option<usize> {
    let mut best: Option<(f64, usize)> = None;
    for (i, r) in v.iter().enumerate() {
        let (q, _) = to_seg(l.c, r.a, r.b);
        if q > reach(r) {
            continue;
        }
        let u = unit_vec(r.a, r.b);
        // writing runs along its own line
        let turn = (u[0] * l.rot.sin() - u[1] * l.rot.cos()).abs();
        let q = if turn < 0.1 {
            q
        } else if !drawn {
            q * 2.0 + 100.0
        } else {
            // beside the writing it may be the one; a line right through it is another one
            let gap = q - l.half * turn - l.h * 0.5 * (1.0 - turn * turn).max(0.0).sqrt();
            if gap < -l.h * 0.25 {
                reach(r) + q
            } else {
                gap.max(0.0) * 1.5 + l.h
            }
        };
        if best.map_or(true, |b| q < b.0) {
            best = Some((q, i));
        }
    }
    best.map(|b| b.1)
}

/// Join pieces of one line: touching ones, and those a symbol sits between.
fn merge(segs: Vec<Run>, spots: &[(V, f64)]) -> Vec<Run> {
    const PI: f64 = std::f64::consts::PI;
    // angle, offset, from, to, size
    let mut l: Vec<(f64, f64, f64, f64, (f64, f64))> = segs
        .iter()
        .map(|s| {
            let mut g = (s.b[1] - s.a[1]).atan2(s.b[0] - s.a[0]).rem_euclid(PI);
            if g > PI - 0.004 {
                g -= PI;
            }
            // one exact direction for lines that are only drawn a little off
            for k in 0..4 {
                let q = k as f64 * PI / 4.0;
                if (g - q).abs() < 0.004 {
                    g = q;
                }
            }
            let (u, n) = ([g.cos(), g.sin()], [-g.sin(), g.cos()]);
            let dot = |p: V, v: V| p[0] * v[0] + p[1] * v[1];
            let (s0, s1) = (dot(s.a, u), dot(s.b, u));
            (g, (dot(s.a, n) + dot(s.b, n)) * 0.5, s0.min(s1), s0.max(s1), (s.w, s.h))
        })
        .collect();
    l.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.total_cmp(&b.2)));
    let mut out = vec![];
    let mut k = 0;
    while k < l.len() {
        let mut e = k + 1;
        while e < l.len() && l[e].0 - l[k].0 < 0.006 && (l[e].1 - l[e - 1].1).abs() < 6.0 && (l[e].1 - l[k].1).abs() < 15.0 {
            e += 1;
        }
        let mut g = l[k..e].to_vec();
        g.sort_by(|a, b| a.2.total_cmp(&b.2));
        let (ang, len) = (g[0].0, g.iter().map(|q| q.3 - q.2).sum::<f64>().max(1e-9));
        let c = g.iter().map(|q| q.1 * (q.3 - q.2)).sum::<f64>() / len;
        let (u, n) = ([ang.cos(), ang.sin()], [-ang.sin(), ang.cos()]);
        let mut push = |s0: f64, s1: f64, z: (f64, f64)| {
            let at = |s: f64| [u[0] * s + n[0] * c, u[1] * s + n[1] * c];
            out.push(Run { a: at(s0), b: at(s1), w: z.0, h: z.1 });
        };
        let mut cur = g[0];
        for q in &g[1..] {
            let gap = q.2 - cur.3;
            let same = cur.4 == q.4 || cur.4 .0 == 0.0 || q.4 .0 == 0.0;
            let held = gap > 0.0
                && spots.iter().any(|(p, r)| {
                    let (s, a) = (p[0] * u[0] + p[1] * u[1], p[0] * n[0] + p[1] * n[1]);
                    (a - c).abs() < r.max(60.0) && s > cur.3 - r - 20.0 && s < q.2 + r + 20.0 && gap < r * 2.6 + 40.0
                });
            if same && (gap <= 30.0 || held) {
                cur.3 = cur.3.max(q.3);
                if cur.4 .0 == 0.0 {
                    cur.4 = q.4;
                }
            } else {
                push(cur.2, cur.3, cur.4);
                cur = *q;
            }
        }
        push(cur.2, cur.3, cur.4);
        k = e;
    }
    out.retain(|r| r.len() > 40.0);
    out
}

/// Close small gaps where runs meet: end to end, and an end on the side of another run.
fn connect(v: &mut [Run]) {
    for i in 0..v.len() {
        for end in 0..2 {
            let me = v[i];
            let p = if end == 0 { me.a } else { me.b };
            let mut best: Option<(f64, V)> = None;
            for (j, o) in v.iter().enumerate() {
                if j == i {
                    continue;
                }
                let q = if dist(p, o.a) < dist(p, o.b) { o.a } else { o.b };
                let x = cross_at(me.a, me.b, o.a, o.b);
                let hit = if dist(p, q) < 60.0 {
                    // a corner: the crossing of both lines keeps them straight
                    Some(x.filter(|x| dist(*x, p) < 90.0 && dist(*x, q) < 90.0).unwrap_or(q))
                } else if to_seg(p, o.a, o.b).0 < 120.0 {
                    x.filter(|x| dist(*x, p) < 150.0 && to_seg(*x, o.a, o.b).0 < 1.0)
                } else {
                    None
                };
                if let Some(h) = hit {
                    let l = dist(h, p);
                    if best.map_or(true, |b| l < b.0) {
                        best = Some((l, h));
                    }
                }
            }
            if let Some((_, h)) = best {
                if end == 0 {
                    v[i].a = h;
                } else {
                    v[i].b = h;
                }
            }
        }
    }
}

/// Runs without a label take the size of the run they join. Returns how many know their size.
fn spread_sizes(v: &mut [Run]) -> usize {
    for _ in 0..40 {
        let mut set: Vec<(usize, (f64, f64))> = vec![];
        for i in 0..v.len() {
            if v[i].w > 0.0 {
                continue;
            }
            let u = unit_vec(v[i].a, v[i].b);
            let mut best: Option<(f64, (f64, f64))> = None;
            for (j, o) in v.iter().enumerate() {
                if j == i || o.w <= 0.0 {
                    continue;
                }
                let touch = [v[i].a, v[i].b].iter().any(|p| to_seg(*p, o.a, o.b).0 < 5.0) || [o.a, o.b].iter().any(|p| to_seg(*p, v[i].a, v[i].b).0 < 5.0);
                if touch {
                    let w = unit_vec(o.a, o.b);
                    let straight = (u[0] * w[0] + u[1] * w[1]).abs();
                    if best.map_or(true, |b| straight > b.0) {
                        best = Some((straight, (o.w, o.h)));
                    }
                }
            }
            if let Some(b) = best {
                set.push((i, b.1));
            }
        }
        if set.is_empty() {
            break;
        }
        for (i, z) in set {
            (v[i].w, v[i].h) = z;
        }
    }
    v.iter().filter(|r| r.w > 0.0).count()
}

// ---------------------------------------------------------------------------
// walls and room names
// ---------------------------------------------------------------------------

/// Layers the walls are drawn on: by name, or (then `true`) by how their lines pair up.
pub fn wall_layers(d: &CadDrawing, mm: f64, own: &[u32]) -> (Vec<bool>, bool) {
    let mut on: Vec<bool> = d.layers.iter().map(|l| l.on && layer_role(&l.name) == LayerRole::Wall).collect();
    let used = |on: &[bool]| d.prims.iter().any(|p| on[p.layer as usize] && owner_of(own, p.ins) == FREE);
    if used(&on) {
        return (on, false);
    }
    // unnamed layers: walls are the layer whose lines run in pairs
    let mut line = vec![0.0f64; d.layers.len()];
    let mut n = vec![0usize; d.layers.len()];
    for p in &d.prims {
        if matches!(p.shape, Shape::Line | Shape::Poly) && owner_of(own, p.ins) == FREE {
            line[p.layer as usize] += p.len * mm;
            n[p.layer as usize] += p.pts.len();
        }
    }
    let mut best: Option<(f64, usize)> = None;
    for k in 0..d.layers.len() {
        let fits = matches!(layer_role(&d.layers[k].name), LayerRole::Other);
        if !fits || !d.layers[k].on || n[k] < 8 || n[k] > 30_000 {
            continue;
        }
        let f = walls::find(d, mm, &|i| d.prims[i].layer as usize == k && owner_of(own, d.prims[i].ins) == FREE, &|_| false);
        let len: f64 = f.walls.iter().map(|w| w.len()).sum();
        if len > 8000.0 && len * 2.0 > line[k] * 0.45 && best.map_or(true, |b| len > b.0) {
            best = Some((len, k));
        }
    }
    if let Some((_, k)) = best {
        on[k] = true;
    }
    (on, true)
}

/// Walls, doors and windows drawn on the chosen layers. Walls drawn as one line
/// (sketches, room scanners) get the thickness `single`.
pub fn find_walls(d: &CadDrawing, mm: f64, own: &[u32], layers: &[bool], single: f64) -> walls::Found {
    let roles: Vec<LayerRole> = d.layers.iter().map(|l| layer_role(&l.name)).collect();
    let is_wall = |i: usize| {
        let p = &d.prims[i];
        layers.get(p.layer as usize).copied().unwrap_or(false) && owner_of(own, p.ins) == FREE
    };
    let f = walls::find(d, mm, &is_wall, &|i| {
        let p = &d.prims[i];
        d.layers[p.layer as usize].on && roles[p.layer as usize] != LayerRole::Note && owner_of(own, p.ins) != SKIP
    });
    let prims: Vec<u32> = (0..d.prims.len()).filter(|i| is_wall(*i)).map(|i| i as u32).collect();
    let mut drawn = 0.0;
    for i in &prims {
        walls::straight(&d.prims[*i as usize], mm, |a, b| drawn += dist(a, b));
    }
    let paired = f.walls.iter().map(|w| w.len()).sum::<f64>() * 2.0;
    if drawn < 1000.0 || paired > drawn * 0.3 {
        return f;
    }
    single_walls(d, mm, own, &roles, &prims, single).unwrap_or(f)
}

/// Walls drawn as one line, with the openings drawn on top of (or between) them.
fn single_walls(d: &CadDrawing, mm: f64, own: &[u32], roles: &[LayerRole], prims: &[u32], t: f64) -> Option<walls::Found> {
    use walls::{Hole, Opening, WallLine};
    let mut marks: Vec<(V, V, Opening)> = vec![];
    let mut swings: Vec<walls::Swing> = vec![];
    for p in &d.prims {
        let role = roles[p.layer as usize];
        if !d.layers[p.layer as usize].on || role == LayerRole::Note || owner_of(own, p.ins) == SKIP {
            continue;
        }
        swings.extend(walls::door_swing(p, mm));
        let kind = match role {
            LayerRole::Door => Opening::Door,
            LayerRole::Window => Opening::Window,
            _ => continue,
        };
        walls::straight(p, mm, |a, b| {
            if (300.0..=8000.0).contains(&dist(a, b)) {
                marks.push((a, b, kind));
            }
        });
    }
    let half = |a: V, b: V| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
    let mut spots: Vec<(V, f64)> = marks.iter().map(|(a, b, _)| (half(*a, *b), dist(*a, *b) * 0.5)).collect();
    // an arc sits beside its gap: the closed leaf fills it
    spots.extend(swings.iter().flat_map(|s| s.ends.iter().map(|e| (half(s.hinge, *e), s.r * 0.5))));
    let r = runs_as(d, mm, prims, &spots, 0.0);
    if r.too_many || r.runs.is_empty() {
        return None;
    }
    let ws: Vec<WallLine> = r.runs.iter().map(|q| WallLine { a: q.a, b: q.b, t }).collect();
    // along the wall, and across it (left of its direction is positive)
    let on = |w: &WallLine, p: V| {
        let u = unit_vec(w.a, w.b);
        let v = [p[0] - w.a[0], p[1] - w.a[1]];
        (v[0] * u[0] + v[1] * u[1], v[1] * u[0] - v[0] * u[1])
    };
    let mut holes: Vec<Hole> = vec![];
    let mut put = |wall: usize, kind: Opening, s0: f64, s1: f64, flip: Option<bool>| {
        let (d, w) = ((s0 + s1) * 0.5, (s1 - s0).abs());
        match holes.iter_mut().find(|h| h.wall == wall && (h.d - d).abs() < (h.w + w) * 0.4) {
            Some(h) => {
                if let Some(f) = flip {
                    (h.flip, h.kind) = (f, Opening::Door);
                }
            }
            None => holes.push(Hole { wall, kind, d, w, flip: flip.unwrap_or(false) }),
        }
    };
    for (a, b, kind) in &marks {
        let best = ws
            .iter()
            .enumerate()
            .filter_map(|(i, w)| {
                let ((s0, c0), (s1, c1)) = (on(w, *a), on(w, *b));
                let flat = (c0 - c1).abs() < 20.0 && c0.abs().max(c1.abs()) < 130.0;
                (flat && s0.min(s1) > -30.0 && s0.max(s1) < w.len() + 30.0).then_some((c0.abs(), i, s0, s1))
            })
            .min_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((_, i, s0, s1)) = best {
            put(i, *kind, s0, s1, None);
        }
    }
    for s in &swings {
        for (i, w) in ws.iter().enumerate() {
            let (h, c) = on(w, s.hinge);
            if c.abs() > 100.0 || h < -60.0 || h > w.len() + 60.0 {
                continue;
            }
            for e in s.ends {
                let (q, k) = on(w, e);
                if k.abs() < 100.0 && q > -60.0 && q < w.len() + 60.0 {
                    put(i, Opening::Door, h, q, Some(on(w, s.mid).1 < 0.0));
                }
            }
        }
    }
    Some(walls::Found { walls: ws, holes, single: true })
}

/// Texts that name a room: (name, place).
pub fn room_names(d: &CadDrawing, mm: f64) -> Vec<(String, V)> {
    const KO: [&str; 24] =
        ["실", "방", "홀", "복도", "로비", "거실", "침실", "주방", "욕실", "화장실", "현관", "창고", "사무", "회의", "계단", "발코니", "드레스", "다용도", "전실", "주차", "탕비", "서재", "식당", "테라스"];
    const EN: [&str; 51] = [
        "ROOM", "BEDROOM", "BATH", "BATHROOM", "KITCHEN", "LIVING", "DINING", "HALL", "HALLWAY", "OFFICE", "STORAGE", "STORE", "LOBBY", "CLOSET", "GARAGE", "ENTRY", "FOYER", "LAUNDRY", "PANTRY", "STUDY", "LOUNGE", "CORRIDOR", "WC",
        "TOILET", "ENSUITE", "BED", "FAMILY", "GREAT", "MUDROOM", "UTILITY", "MEETING", "MECHANICAL", "ELECTRICAL", "STAIR", "STAIRS", "SUITE", "WORKSHOP", "MECH", // German plans
        "WOHNZIMMER", "SCHLAFZIMMER", "KINDERZIMMER", "ZIMMER", "KÜCHE", "KUECHE", "FLUR", "DIELE", "BAD", "BÜRO", "BUERO", "KELLER", "ABSTELLRAUM",
    ];
    let mut out: Vec<(String, V)> = vec![];
    for x in &d.texts {
        let s = x.s.trim();
        let n = s.chars().count();
        if !(1..=28).contains(&n) || s.chars().filter(|c| c.is_ascii_digit()).count() * 2 > n || s.contains(['=', ':', '@']) {
            continue;
        }
        let role = layer_role(&d.layers[x.layer as usize].name);
        let up = s.to_uppercase();
        let ko = s.chars().any(|c| ('가'..='힣').contains(&c)) && KO.iter().any(|k| s.contains(k));
        let words = || up.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty());
        let en = words().any(|w| EN.contains(&w));
        // on a room layer any name will do ("A-AREA-IDEN")
        let own = role == LayerRole::Room && words().any(|w| w.chars().count() >= 3) && !s.contains(['㎡', '²']);
        // a title block names the sheet, not a room
        if !(ko || en || own) || matches!(role, LayerRole::Equip | LayerRole::Pipe | LayerRole::Duct) || is_frame_name(&d.layers[x.layer as usize].name) {
            continue;
        }
        let wide = n as f64 * x.h * if ko { 0.5 } else { 0.32 };
        let k = [1.0, 0.0, -1.0][x.ha.min(2) as usize];
        out.push((s.to_string(), [(x.p[0] + x.rot.cos() * wide * k) * mm, (x.p[1] + x.rot.sin() * wide * k) * mm]));
    }
    out
}

fn project_walls(proj: &Project, level: usize) -> impl Iterator<Item = (V, V, f64)> + '_ {
    proj.elements.iter().filter(move |e| e.level == level).filter_map(|e| match &e.kind {
        Kind::Wall { a, b, t, .. } => Some(([a.x as f64, a.y as f64], [b.x as f64, b.y as f64], *t as f64)),
        _ => None,
    })
}

/// Rectangle enclosed by walls around a point (straight walls along the axes only).
pub fn room_at(proj: &Project, level: usize, p: P2) -> Option<(P2, P2)> {
    let (lo, hi) = Sides::new(project_walls(proj, level), false).around([p.x as f64, p.y as f64])?;
    Some((p2(lo[0] as f32, lo[1] as f32), p2(hi[0] as f32, hi[1] as f32)))
}

/// A straight wall along an axis: across, from, to, and half its thickness.
struct Side {
    c: f64,
    s0: f64,
    s1: f64,
    h: f64,
}

/// The walls of a floor by direction, to find the rectangles between them.
struct Sides {
    /// walls along y, walls along x
    by: [Vec<Side>; 2],
}

impl Sides {
    /// `to_lines`: rooms reach the centre lines of the walls, not their faces.
    fn new(walls: impl Iterator<Item = (V, V, f64)>, to_lines: bool) -> Sides {
        let mut by = [vec![], vec![]];
        for (a, b, t) in walls {
            let h = if to_lines { 0.0 } else { t * 0.5 };
            for k in 0..2 {
                if (a[k] - b[k]).abs() < 1.0 && (a[1 - k] - b[1 - k]).abs() > 1.0 {
                    by[k].push(Side { c: (a[k] + b[k]) * 0.5, s0: a[1 - k].min(b[1 - k]) - h, s1: a[1 - k].max(b[1 - k]) + h, h });
                }
            }
        }
        Sides { by }
    }

    /// The rectangle around a point that no wall sticks into.
    fn around(&self, p: V) -> Option<(V, V)> {
        // up to the nearest walls beside the point
        let (mut lo, mut hi) = ([f64::MIN; 2], [f64::MAX; 2]);
        for k in 0..2 {
            for w in self.by[k].iter().filter(|w| p[1 - k] >= w.s0 && p[1 - k] <= w.s1) {
                if w.c < p[k] {
                    lo[k] = lo[k].max(w.c + w.h);
                } else {
                    hi[k] = hi[k].min(w.c - w.h);
                }
            }
        }
        if (0..2).any(|k| lo[k] == f64::MIN || hi[k] == f64::MAX) {
            return None;
        }
        // other walls in there: give up the smaller part
        for _ in 0..40 {
            let mut cut: Option<(V, V)> = None;
            'walls: for k in 0..2 {
                let o = 1 - k;
                for w in &self.by[k] {
                    let (c0, c1, s0, s1) = (w.c - w.h, w.c + w.h, w.s0 + w.h, w.s1 - w.h);
                    if c1 <= lo[k] + 1.0 || c0 >= hi[k] - 1.0 || s1 <= lo[o] + 1.0 || s0 >= hi[o] - 1.0 {
                        continue;
                    }
                    let mut best = -1.0;
                    let mut keep = |axis: usize, low: bool, at: f64| {
                        let (mut a, mut b) = (lo, hi);
                        if low {
                            a[axis] = at;
                        } else {
                            b[axis] = at;
                        }
                        let area = (b[0] - a[0]).max(0.0) * (b[1] - a[1]).max(0.0);
                        if area > best {
                            best = area;
                            cut = Some((a, b));
                        }
                    };
                    if p[k] >= c1 {
                        keep(k, true, c1);
                    } else if p[k] <= c0 {
                        keep(k, false, c0);
                    }
                    if p[o] >= s1 {
                        keep(o, true, s1);
                    } else if p[o] <= s0 {
                        keep(o, false, s0);
                    }
                    break 'walls;
                }
            }
            match cut {
                Some((a, b)) => (lo, hi) = (a, b),
                None => break,
            }
        }
        (0..2).all(|k| hi[k] - lo[k] > 300.0).then_some((lo, hi))
    }

    /// Does a wall run along each of the four sides (part of it may stand a little further out)?
    fn closed(&self, lo: V, hi: V) -> bool {
        (0..2).all(|k| {
            let (s0, s1) = (lo[1 - k], hi[1 - k]);
            [(lo[k], 1.0), (hi[k], -1.0)].iter().all(|(at, out)| {
                let mut v: Vec<(f64, f64)> = self.by[k].iter().filter(|w| (-3.0..400.0).contains(&((at - w.c - w.h * out) * out))).map(|w| (w.s0, w.s1)).collect();
                v.sort_by(|a, b| a.0.total_cmp(&b.0));
                let (mut to, mut open) = (s0, 0.0);
                for (a, b) in v {
                    if a > to {
                        open += a.min(s1) - to;
                    }
                    to = to.max(b).min(s1);
                    if to >= s1 {
                        break;
                    }
                }
                open + (s1 - to) < 60.0
            })
        })
    }

    /// Every rectangle with walls on all four sides.
    fn enclosed(&self) -> Vec<(V, V)> {
        let mut out: Vec<(V, V)> = vec![];
        for k in 0..2 {
            for w in &self.by[k] {
                // look beside the wall, between the walls that meet it
                let mut cut: Vec<f64> = self.by[1 - k].iter().filter(|o| o.c > w.s0 - 5.0 && o.c < w.s1 + 5.0 && o.s0 < w.c + 200.0 && o.s1 > w.c - 200.0).map(|o| o.c).collect();
                cut.extend([w.s0, w.s1]);
                cut.sort_by(|a, b| a.total_cmp(b));
                for q in cut.windows(2).filter(|q| q[1] - q[0] > 300.0) {
                    for side in [-1.0, 1.0] {
                        let mut p = [0.0; 2];
                        p[k] = w.c + side * (w.h + 100.0);
                        p[1 - k] = (q[0] + q[1]) * 0.5;
                        let Some((lo, hi)) = self.around(p) else { continue };
                        // shafts and gaps between double walls are no rooms
                        if hi[0] - lo[0] < 600.0 || hi[1] - lo[1] < 600.0 || (hi[0] - lo[0]) * (hi[1] - lo[1]) < 1.0e6 {
                            continue;
                        }
                        let same = |o: &(V, V)| dist(o.0, lo) < 5.0 && dist(o.1, hi) < 5.0;
                        if !out.iter().any(same) && self.closed(lo, hi) {
                            out.push((lo, hi));
                        }
                    }
                }
            }
        }
        out
    }
}

/// A room of the plan: low corner, high corner, and the name written for it.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomSpot {
    pub lo: V,
    pub hi: V,
    pub name: Option<String>,
}

/// Rooms between the walls (ends, thickness): where a room name stands, and every other
/// rectangle with walls on all sides. Lengths in millimetres.
pub fn plan_rooms(walls: &[(V, V, f64)], names: &[(String, V)], to_lines: bool) -> Vec<RoomSpot> {
    let sides = Sides::new(walls.iter().copied(), to_lines);
    let inside = |p: V, r: &RoomSpot| p[0] > r.lo[0] && p[0] < r.hi[0] && p[1] > r.lo[1] && p[1] < r.hi[1];
    // is a part of this already a room?
    let taken = |out: &[RoomSpot], lo: V, hi: V| {
        let area = (hi[0] - lo[0]) * (hi[1] - lo[1]);
        out.iter().any(|r| (hi[0].min(r.hi[0]) - lo[0].max(r.lo[0])).max(0.0) * (hi[1].min(r.hi[1]) - lo[1].max(r.lo[1])).max(0.0) > area * 0.1)
    };
    let mut out: Vec<RoomSpot> = vec![];
    let mut used = vec![false; names.len()];
    let spots: Vec<Option<(V, V, bool)>> = names.iter().map(|n| sides.around(n.1).map(|(lo, hi)| (lo, hi, sides.closed(lo, hi)))).collect();
    // rooms with walls all around first; spaces open to the next one may reach over them
    for shut in [true, false] {
        for (i, (name, p)) in names.iter().enumerate() {
            let Some((lo, hi, _)) = spots[i].filter(|s| s.2 == shut) else { continue };
            if let Some(r) = out.iter_mut().find(|r| inside(*p, r)) {
                // one open space with several names
                if let Some(n) = r.name.as_mut().filter(|n| !n.contains(name.as_str()) && n.chars().count() + name.chars().count() < 40) {
                    *n += " / ";
                    *n += name;
                }
                used[i] = true;
            } else if !taken(&out, lo, hi) {
                used[i] = true;
                out.push(RoomSpot { lo, hi, name: Some(name.clone()) });
            }
        }
        if !shut {
            break;
        }
        let mut more = sides.enclosed();
        // in reading order: from the top, left to right
        let place = |r: &(V, V)| (-(r.1[1] / 500.0).round(), r.0[0]);
        more.sort_by(|a, b| place(a).partial_cmp(&place(b)).unwrap());
        for (lo, hi) in more {
            if taken(&out, lo, hi) {
                continue;
            }
            // a name written just outside, under the plan of a single room
            let gap = |p: V| (lo[0] - p[0]).max(p[0] - hi[0]).max(0.0).hypot((lo[1] - p[1]).max(p[1] - hi[1]).max(0.0));
            let near = (0..names.len()).filter(|i| !used[*i] && spots[*i].is_none() && gap(names[*i].1) < 1200.0).min_by(|a, b| gap(names[*a].1).total_cmp(&gap(names[*b].1)));
            if let Some(i) = near {
                used[i] = true;
            }
            out.push(RoomSpot { lo, hi, name: near.map(|i| names[i].0.clone()) });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// into the project
// ---------------------------------------------------------------------------

/// What a conversion added, and what was already there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Added {
    pub walls: usize,
    pub doors: usize,
    pub windows: usize,
    pub rooms: usize,
    pub other: usize,
    pub skipped: usize,
}

/// Drawing millimetres to the project.
fn placed(u: &Underlay, q: V) -> P2 {
    let p = u.to_world([q[0] / u.unit_mm, q[1] / u.unit_mm]);
    p2(p.x.round(), p.y.round())
}

fn wall_type(t: f64) -> WallType {
    if t >= 250.0 {
        WallType::Ext300
    } else if t >= 130.0 {
        WallType::Int200
    } else {
        WallType::Part100
    }
}

/// Is there already a line element of this category along a-b?
fn line_exists(els: &[Element], level: usize, cat: Cat, a: P2, b: P2) -> bool {
    let u = (b - a).norm();
    let at = [a.lerp(b, 0.1), a.lerp(b, 0.5), a.lerp(b, 0.9)];
    els.iter().filter(|e| e.level == level && e.cat() == cat).any(|e| {
        e.ends().map_or(false, |(c, d)| (d - c).norm().cross(u).abs() < 0.03 && at.iter().filter(|p| seg_dist(**p, c, d) < 60.0).count() >= 2)
    })
}

/// Put the found walls, doors and windows into the project.
pub fn add_walls(proj: &mut Project, level: usize, u: &Underlay, f: &walls::Found, openings: bool) -> Added {
    let mut n = Added::default();
    let h = proj.levels.get(level).map_or(4000.0, |l| l.height);
    let before = proj.elements.len();
    let mut ids: Vec<Option<u64>> = vec![];
    for w in &f.walls {
        let (a, b) = (placed(u, w.a), placed(u, w.b));
        if a.dist(b) < 50.0 {
            ids.push(None);
            continue;
        }
        if line_exists(&proj.elements[..before], level, Cat::Wall, a, b) {
            n.skipped += 1;
            ids.push(None);
            continue;
        }
        n.walls += 1;
        ids.push(Some(proj.add(level, Kind::Wall { a, b, t: w.t.round() as f32, h, wt: wall_type(w.t) })));
    }
    if openings {
        for o in &f.holes {
            let Some(host) = ids[o.wall] else { continue };
            let (d, w) = (o.d as f32, (o.w as f32).round());
            match o.kind {
                walls::Opening::Door => {
                    n.doors += 1;
                    // wide openings are gates
                    let dh = if w > 2000.0 { 2400.0f32 } else { 2100.0 };
                    proj.add(level, Kind::Door { host, d, w, h: dh.min(h), flip: o.flip });
                }
                walls::Opening::Window => {
                    n.windows += 1;
                    proj.add(level, Kind::Window { host, d, w, h: 1200.0f32.min(h), sill: 900.0 });
                }
            }
        }
    }
    n
}

/// Rooms between found walls.
pub fn found_rooms(f: &walls::Found, names: &[(String, V)]) -> Vec<RoomSpot> {
    let walls: Vec<(V, V, f64)> = f.walls.iter().map(|w| (w.a, w.b, w.t)).collect();
    plan_rooms(&walls, names, f.single)
}

/// Rooms between the walls of a level. `to_lines`: the walls were drawn as one line, so the
/// rooms are measured to those lines and not to half a thickness inside them. `unnamed`: also
/// where no name is written.
pub fn add_rooms(proj: &mut Project, level: usize, u: &Underlay, names: &[(String, V)], to_lines: bool, unnamed: bool) -> Added {
    let mut n = Added::default();
    let mut num = (level as i64 + 1) * 100;
    for e in proj.elements.iter().filter(|e| e.level == level) {
        if let Kind::Room { num: s, .. } = &e.kind {
            num = num.max(s.parse::<i64>().unwrap_or(0));
        }
    }
    let names: Vec<(String, V)> = names
        .iter()
        .map(|(s, at)| {
            let p = placed(u, *at);
            (s.clone(), [p.x as f64, p.y as f64])
        })
        .collect();
    let walls: Vec<(V, V, f64)> = project_walls(proj, level).collect();
    for r in plan_rooms(&walls, &names, to_lines).into_iter().filter(|r| unnamed || r.name.is_some()) {
        let c = p2(((r.lo[0] + r.hi[0]) * 0.5) as f32, ((r.lo[1] + r.hi[1]) * 0.5) as f32);
        let taken = proj.elements.iter().any(|e| {
            e.level == level
                && match &e.kind {
                    Kind::Room { a, b, .. } => c.x > a.x.min(b.x) && c.x < a.x.max(b.x) && c.y > a.y.min(b.y) && c.y < a.y.max(b.y),
                    _ => false,
                }
        });
        if taken {
            n.skipped += 1;
            continue;
        }
        num += 1;
        n.rooms += 1;
        let (a, b) = (p2(r.lo[0] as f32, r.lo[1] as f32), p2(r.hi[0] as f32, r.hi[1] as f32));
        proj.add(level, Kind::Room { a, b, name: r.name.unwrap_or_else(|| t("방", "Room").into()), num: num.to_string() });
    }
    n
}

/// Sizes used where the drawing does not say.
#[derive(Clone, Copy, Debug)]
pub struct Sizes {
    pub w: f32,
    pub h: f32,
    pub z: f32,
}

pub fn add_runs(proj: &mut Project, level: usize, u: &Underlay, r: &[Run], to: Target, s: Sizes) -> Added {
    let mut n = Added::default();
    let wall_h = proj.levels.get(level).map_or(4000.0, |l| l.height);
    let before = proj.elements.len();
    for q in r {
        let (a, b) = (placed(u, q.a), placed(u, q.b));
        if a.dist(b) < 20.0 {
            continue;
        }
        if line_exists(&proj.elements[..before], level, to.cat(), a, b) {
            n.skipped += 1;
            continue;
        }
        let w = if q.w > 0.0 { q.w as f32 } else { s.w };
        let h = if q.h > 0.0 { q.h as f32 } else { s.h };
        let kind = match to {
            // a round duct: the square duct of the same size
            Target::Duct(sys) => Kind::Duct { a, b, w, h: if q.w > 0.0 && q.h <= 0.0 && s.h > w { w } else { h }, z: s.z, sys },
            Target::Pipe(sys) => Kind::Pipe { a, b, dia: w, z: s.z, sys },
            Target::Tray => Kind::Tray { a, b, w, h, z: s.z, sys: crate::model::TraySys::Power },
            _ => Kind::Wall { a, b, t: w, h: wall_h, wt: wall_type(w as f64) },
        };
        n.other += 1;
        proj.add(level, kind);
    }
    n
}

/// A place where a symbol or circle stands: centre, direction, size along its own axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub p: V,
    pub rot: f64,
    pub w: f64,
    pub h: f64,
}

/// Names written beside equipment: "AHU-1", "LP-2A".
fn tag_near(d: &CadDrawing, mm: f64, s: &Spot, prefix: &str) -> Option<String> {
    let reach = s.w.max(s.h) * 0.5 + 900.0;
    let mut best: Option<(f64, String)> = None;
    for x in &d.texts {
        let q = [x.p[0] * mm, x.p[1] * mm];
        let l = dist(q, s.p);
        let txt = x.s.trim();
        let n = txt.chars().count();
        if l > reach || !(2..=12).contains(&n) || !txt.chars().any(|c| c.is_ascii_digit()) || !txt.starts_with(|c: char| c.is_ascii_uppercase()) || read_size(txt).is_some() {
            continue;
        }
        // its own prefix first, then any code with a dash
        let fit = txt.to_uppercase().starts_with(prefix);
        if !fit && !txt.contains('-') {
            continue;
        }
        let l = if fit { l * 0.3 } else { l };
        if best.as_ref().map_or(true, |b| l < b.0) {
            best = Some((l, txt.to_string()));
        }
    }
    best.map(|b| b.1)
}

pub fn add_spots(proj: &mut Project, level: usize, u: &Underlay, d: &CadDrawing, spots: &[Spot], to: Target, dflt: &crate::app::Defaults) -> Added {
    let mut n = Added::default();
    let wall_h = proj.levels.get(level).map_or(4000.0, |l| l.height);
    let turn = u.rot_deg.to_radians();
    let before = proj.elements.len();
    let mut count = proj.elements.iter().filter(|e| e.cat() == to.cat()).count();
    for s in spots {
        let p = placed(u, s.p);
        let near = proj.elements[..before].iter().any(|e| e.level == level && e.cat() == to.cat() && e.point().map_or(false, |q| q.dist(p) < 100.0));
        if near {
            n.skipped += 1;
            continue;
        }
        let rot = (s.rot + turn) as f32;
        // the drawn size when it is a real one, else the usual size
        let size = |lo: f64, hi: f64, step: f64, w: f32, h: f32| {
            let ok = |v: f64| (lo..=hi).contains(&v);
            if ok(s.w) && ok(s.h) {
                (((s.w / step).round() * step) as f32, ((s.h / step).round() * step) as f32)
            } else {
                (w, h)
            }
        };
        count += 1;
        let kind = match to {
            Target::Terminal(sys) => {
                let (w, h) = size(150.0, 1300.0, 25.0, dflt.term_size, dflt.term_size);
                let size = w.max(h);
                // airflow goes with the face area
                let flow = (dflt.term_flow * (size / dflt.term_size.max(1.0)).powi(2) / 10.0).round() * 10.0;
                Kind::Terminal { p, size, flow, z: 2700.0, sys }
            }
            Target::Sprinkler => Kind::Sprinkler { p, z: 2700.0 },
            Target::Light => {
                let (w, h) = size(80.0, 3200.0, 10.0, dflt.light_w, dflt.light_d);
                Kind::Light { p, w, d: h, z: 2700.0, rot }
            }
            Target::Panel => {
                let (w, h) = size(120.0, 2000.0, 10.0, 800.0, 250.0);
                Kind::Panel { p, w, d: h, h: 1800.0, rot, name: tag_near(d, u.unit_mm, s, "LP").unwrap_or_else(|| format!("EP-{count}")) }
            }
            Target::Equip(et) => {
                let z = et.size();
                let (w, h) = size(250.0, 12_000.0, 10.0, z.0, z.1);
                Kind::Equip { p, w, d: h, h: z.2, rot, et, name: tag_near(d, u.unit_mm, s, et.prefix()).unwrap_or_else(|| format!("{}-{count}", et.prefix())) }
            }
            Target::Column => {
                let (w, h) = size(150.0, 3000.0, 10.0, dflt.col_w, dflt.col_d);
                Kind::Column { p, w, d: h, h: wall_h }
            }
            _ => continue,
        };
        n.other += 1;
        proj.add(level, kind);
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_read_the_way_people_write_them() {
        for (s, want) in [
            ("400x300", Some((400.0, 300.0))),
            ("SA 600×400", Some((600.0, 400.0))),
            ("1,200*500 (FL+2,800)", Some((1200.0, 500.0))),
            ("DN50", Some((50.0, 0.0))),
            ("25A", Some((25.0, 0.0))),
            ("Ø200", Some((200.0, 0.0))),
            ("150φ", Some((150.0, 0.0))),
            ("2\"", Some((50.0, 0.0))),
            ("1-1/2\"", Some((40.0, 0.0))),
            ("AHU-1", None),
            ("3600", None),
            ("A", None),
            ("ROOM 101A", None),
        ] {
            assert_eq!(read_size(s), want, "{s}");
        }
    }

    #[test]
    fn names_suggest_what_things_become() {
        use DuctSys::*;
        for (block, layer, lines, want) in [
            ("", "M-DUCT-SUPP", true, Some(Target::Duct(Supply))),
            ("", "급기덕트", true, Some(Target::Duct(Supply))),
            ("", "M-DUCT-RETN", true, Some(Target::Duct(Return))),
            ("", "배기덕트", true, Some(Target::Duct(Exhaust))),
            ("", "F-PIPE-SPRN", true, Some(Target::Pipe(PipeSys::Fire))),
            ("", "급수배관", true, Some(Target::Pipe(PipeSys::ColdWater))),
            ("", "P-SANR-PIPE", true, Some(Target::Pipe(PipeSys::Sanitary))),
            ("SPRINKLER_HEAD", "0", false, Some(Target::Sprinkler)),
            ("DIFF_600", "M-DIFF", false, Some(Target::Terminal(Supply))),
            ("RA_GRILLE", "0", false, Some(Target::Terminal(Return))),
            ("LED_1200", "E-LITE", false, Some(Target::Light)),
            ("AHU", "M-EQPM", false, Some(Target::Equip(EquipType::Ahu))),
            ("CHAIR", "A-FURN", false, None),
            ("X", "0", false, None),
        ] {
            assert_eq!(suggest(block, layer, lines), want, "{block} {layer}");
        }
    }

    fn drawing(ents: &str) -> CadDrawing {
        crate::cad::load_bytes(format!("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{ents}0\nENDSEC\n0\nEOF\n").as_bytes()).unwrap()
    }
    fn line(l: &str, a: V, b: V) -> String {
        format!("0\nLINE\n8\n{l}\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n", a[0], a[1], b[0], b[1])
    }
    fn text(l: &str, p: V, h: f64, s: &str) -> String {
        format!("0\nTEXT\n8\n{l}\n10\n{}\n20\n{}\n40\n{h}\n1\n{s}\n", p[0], p[1])
    }

    #[test]
    fn a_pipe_run_is_joined_through_symbols_and_bends_and_takes_its_size() {
        // main 0..10000 broken by a valve at 5000, a bend of radius 200 at its end, a branch that stops 20 mm short
        let s = line("P", [0.0, 0.0], [4850.0, 0.0])
            + &line("P", [5150.0, 0.0], [9800.0, 0.0])
            + "0\nARC\n8\nP\n10\n9800\n20\n200\n40\n200\n50\n270\n51\n0\n"
            + &line("P", [10000.0, 200.0], [10000.0, 3000.0])
            + &line("P", [2500.0, 20.0], [2500.0, 2000.0])
            + &text("T", [1000.0, 100.0], 200.0, "50A")
            + &text("T", [2600.0, 1500.0], 150.0, "25A");
        let d = drawing(&s);
        let prims: Vec<u32> = (0..d.prims.len() as u32).collect();
        let r = runs(&d, 1.0, &prims, &[([5000.0, 0.0], 150.0)], Target::Pipe(PipeSys::HwSupply));
        assert!(!r.double);
        let mut v: Vec<(i64, i64, i64, i64, i64)> = r.runs.iter().map(|q| (q.a[0].round() as i64, q.a[1].round() as i64, q.b[0].round() as i64, q.b[1].round() as i64, q.w as i64)).collect();
        v.sort();
        assert_eq!(v, vec![(0, 0, 10000, 0, 50), (2500, 0, 2500, 2000, 25), (10000, 0, 10000, 3000, 50)]);
    }

    #[test]
    fn a_duct_drawn_with_two_lines_gets_its_width() {
        let s = line("D", [0.0, 0.0], [8000.0, 0.0])
            + &line("D", [0.0, 500.0], [3000.0, 500.0])
            + &line("D", [3300.0, 500.0], [8000.0, 500.0])
            + &line("D", [3000.0, 500.0], [3000.0, 4000.0])
            + &line("D", [3300.0, 500.0], [3300.0, 4000.0])
            + &text("T", [5000.0, 200.0], 150.0, "500x350");
        let d = drawing(&s);
        let prims: Vec<u32> = (0..d.prims.len() as u32).collect();
        let r = runs(&d, 1.0, &prims, &[], Target::Duct(DuctSys::Supply));
        assert!(r.double);
        assert_eq!(ends(&r), vec![(0, 250, 8000, 250, 500, 350), (3150, 250, 3150, 4000, 300, 0)]);
    }

    /// Both ends and the size of every run, sorted.
    fn ends(r: &Runs) -> Vec<(i64, i64, i64, i64, i64, i64)> {
        let mut v: Vec<_> = r.runs.iter().map(|q| (q.a[0].round() as i64, q.a[1].round() as i64, q.b[0].round() as i64, q.b[1].round() as i64, q.w as i64, q.h as i64)).collect();
        v.sort();
        v
    }

    #[test]
    fn the_gap_between_two_ducts_is_not_a_duct() {
        // 500 and 400 wide, 1.2 m apart
        let mut s = String::new();
        for y in [0.0, 500.0, 1700.0, 2100.0] {
            s += &line("D", [0.0, y], [12000.0, y]);
        }
        s += &text("T", [5000.0, 200.0], 150.0, "500x350");
        s += &text("T", [5000.0, 1850.0], 150.0, "400x300");
        let d = drawing(&s);
        let prims: Vec<u32> = (0..d.prims.len() as u32).collect();
        let r = runs(&d, 1.0, &prims, &[], Target::Duct(DuctSys::Supply));
        assert!(r.double);
        assert_eq!(ends(&r), vec![(0, 250, 12000, 250, 500, 350), (0, 1900, 12000, 1900, 400, 300)]);
    }

    #[test]
    fn pipes_side_by_side_stay_separate_pipes() {
        let mut s = String::new();
        for (y, dn) in [(0.0, "80A"), (300.0, "65A"), (600.0, "50A")] {
            s += &line("P", [0.0, y], [12000.0, y]);
            s += &text("T", [5000.0, y + 50.0], 120.0, dn);
        }
        let d = drawing(&s);
        let prims: Vec<u32> = (0..d.prims.len() as u32).collect();
        let r = runs(&d, 1.0, &prims, &[], Target::Pipe(PipeSys::Fire));
        assert!(!r.double);
        assert_eq!(ends(&r), vec![(0, 0, 12000, 0, 80, 0), (0, 300, 12000, 300, 65, 0), (0, 600, 12000, 600, 50, 0)]);
    }

    #[test]
    fn a_branch_through_the_writing_does_not_take_its_size() {
        // "100A" above the main; a branch goes right through it and has its own size further up
        let s = line("P", [0.0, 0.0], [10000.0, 0.0]) + &line("P", [5000.0, 0.0], [5000.0, 6000.0]) + &text("T", [4800.0, 80.0], 200.0, "100A") + &text("T", [5080.0, 4000.0], 200.0, "25A");
        let d = drawing(&s);
        let prims: Vec<u32> = (0..d.prims.len() as u32).collect();
        let r = runs(&d, 1.0, &prims, &[], Target::Pipe(PipeSys::Fire));
        assert_eq!(ends(&r), vec![(0, 0, 10000, 0, 100, 0), (5000, 0, 5000, 6000, 25, 0)]);
    }

    /// Four walls 200 thick around a clear space.
    fn four(lo: V, hi: V) -> Vec<(V, V, f64)> {
        let (a, b) = ([lo[0] - 100.0, lo[1] - 100.0], [hi[0] + 100.0, hi[1] + 100.0]);
        vec![(a, [b[0], a[1]], 200.0), ([b[0], a[1]], b, 200.0), (b, [a[0], b[1]], 200.0), ([a[0], b[1]], a, 200.0)]
    }
    fn said(v: &[RoomSpot]) -> Vec<(String, i64, i64)> {
        v.iter().map(|r| (r.name.clone().unwrap_or_default(), (r.hi[0] - r.lo[0]).round() as i64, (r.hi[1] - r.lo[1]).round() as i64)).collect()
    }

    #[test]
    fn rooms_are_measured_between_the_walls() {
        // two rooms with a wall in between; one of them has no name
        let mut w = four([0.0, 0.0], [9200.0, 4000.0]);
        w.push(([5100.0, 0.0], [5100.0, 4000.0], 200.0));
        let r = plan_rooms(&w, &[("회의실".into(), [2000.0, 2000.0])], false);
        assert_eq!(said(&r), vec![("회의실".into(), 5000, 4000), (String::new(), 4000, 4000)]);
        // the name of a single room written under its plan
        let r = plan_rooms(&four([0.0, 0.0], [6000.0, 5000.0]), &[("Bedroom".into(), [3000.0, -800.0])], false);
        assert_eq!(said(&r), vec![("Bedroom".into(), 6000, 5000)]);
        // nothing is enclosed by three walls
        let r = plan_rooms(&four([0.0, 0.0], [6000.0, 5000.0])[..3], &[], false);
        assert!(r.is_empty(), "{:?}", said(&r));
        // one space, two names
        let r = plan_rooms(&four([0.0, 0.0], [9000.0, 5000.0]), &[("거실".into(), [2000.0, 2000.0]), ("주방".into(), [7000.0, 2000.0])], false);
        assert_eq!(said(&r), vec![("거실 / 주방".into(), 9000, 5000)]);
    }

    #[test]
    fn a_wall_with_a_step_still_closes_a_room() {
        // the right wall is 240 mm further out along the upper half
        let w = vec![
            ([-100.0, -100.0], [6100.0, -100.0], 200.0),
            ([6100.0, -100.0], [6100.0, 2500.0], 200.0),
            ([6340.0, 2500.0], [6340.0, 5100.0], 200.0),
            ([6340.0, 5100.0], [-100.0, 5100.0], 200.0),
            ([-100.0, 5100.0], [-100.0, -100.0], 200.0),
        ];
        let r = plan_rooms(&w, &[("침실".into(), [3000.0, 1500.0])], false);
        assert_eq!(said(&r), vec![("침실".into(), 6000, 5000)]);
    }

    #[test]
    fn a_symbol_with_a_long_leader_on_a_sheet_is_one_symbol() {
        // an A2 frame, and a filter: a box with a leader over most of the sheet and a mark in it
        let blk = |name: &str, ents: &str| format!("0\nBLOCK\n8\n0\n2\n{name}\n70\n0\n10\n0\n20\n0\n{ents}0\nENDBLK\n8\n0\n");
        let ins = |name: &str, p: V| format!("0\nINSERT\n8\n0\n2\n{name}\n10\n{}\n20\n{}\n", p[0], p[1]);
        let boxed = |w: f64, h: f64| line("0", [0.0, 0.0], [w, 0.0]) + &line("0", [w, 0.0], [w, h]) + &line("0", [w, h], [0.0, h]) + &line("0", [0.0, h], [0.0, 0.0]);
        let s = "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nBLOCKS\n".to_string()
            + &blk("A2_BLATTRAHMEN", &(boxed(594.0, 420.0) + &ins("MARK", [5.0, 5.0])))
            + &blk("MARK", &line("0", [0.0, 0.0], [4.0, 4.0]))
            + &blk("FILTER", &(boxed(12.0, 20.0) + &line("0", [6.0, 20.0], [6.0, 230.0]) + &ins("MARK", [2.0, 2.0])))
            + "0\nENDSEC\n0\nSECTION\n2\nENTITIES\n"
            + &ins("A2_BLATTRAHMEN", [0.0, 0.0])
            + &ins("FILTER", [100.0, 100.0])
            + &ins("FILTER", [300.0, 100.0])
            + "0\nENDSEC\n0\nEOF\n";
        let d = crate::cad::load_bytes(s.as_bytes()).unwrap();
        assert_eq!(d.paper, Some("A2"));
        let own = owners(&d);
        let of = |name: &str| d.inserts.iter().enumerate().filter(|(i, e)| e.name == name && own[*i] == *i as u32).count();
        assert_eq!((of("A2_BLATTRAHMEN"), of("FILTER"), of("MARK")), (1, 2, 0));
    }
}
