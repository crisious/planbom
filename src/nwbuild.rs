//! Turning elements of a linked Navisworks model into the program's own, editable elements:
//! ducts, pipes, trays, fixtures, equipment, columns, and walls with their doors and windows.
//!
//! Every new element remembers in its note which element of the model it comes from. The link
//! no longer shows (and counts) what stands in the project already, so nothing is there twice,
//! and taking the step back brings the original back.

use crate::cadqty::Built;
use crate::i18n::t;
use crate::model::*;
use crate::nwd::PV;
use crate::nwlink::{duct_sys, pipe_sys, Item, Kind as NwKind, Loaded, Scene};
use crate::nwqty::{self, cross, dot, facing, level_of, storey_at, sub, triangles, D3};
use std::collections::{HashMap, HashSet};

/// Kinds that can be built, in the order they are offered.
pub const KINDS: [NwKind; 12] = [
    NwKind::Duct,
    NwKind::Pipe,
    NwKind::Tray,
    NwKind::Terminal,
    NwKind::Equip,
    NwKind::Sprinkler,
    NwKind::Light,
    NwKind::Panel,
    NwKind::Wall,
    NwKind::Door,
    NwKind::Window,
    NwKind::Column,
];

/// What a kind becomes.
pub fn becomes(k: NwKind) -> Option<Cat> {
    Some(match k {
        NwKind::Duct => Cat::Duct,
        NwKind::Pipe => Cat::Pipe,
        NwKind::Tray => Cat::Tray,
        NwKind::Terminal => Cat::Terminal,
        NwKind::Equip => Cat::Equip,
        NwKind::Sprinkler => Cat::Sprinkler,
        NwKind::Light => Cat::Light,
        NwKind::Panel => Cat::Panel,
        NwKind::Wall => Cat::Wall,
        NwKind::Door => Cat::Door,
        NwKind::Window => Cat::Window,
        NwKind::Column => Cat::Column,
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// where an element comes from
// ---------------------------------------------------------------------------

const FROM: &str = "NWD ";

/// "NWD plant.nwd #348211": the note of an element made from a model.
pub fn note(link: &str, it: &Item) -> String {
    if it.id != 0 { format!("{FROM}{link} #{}", it.id) } else { format!("{FROM}{link} @{}", it.node) }
}

/// Elements of a model that stand in the project already.
pub fn built(proj: &Project, link: &str, f: &Loaded) -> HashSet<u32> {
    let head = format!("{FROM}{link} ");
    let (mut ids, mut nodes) = (HashSet::new(), HashSet::new());
    for e in &proj.elements {
        let Some(r) = e.note.strip_prefix(&head) else { continue };
        if let Some(v) = r.strip_prefix('#').and_then(|r| r.parse::<i64>().ok()) {
            ids.insert(v);
        } else if let Some(v) = r.strip_prefix('@').and_then(|r| r.parse::<u32>().ok()) {
            nodes.insert(v);
        }
    }
    if ids.is_empty() && nodes.is_empty() {
        return HashSet::new();
    }
    f.info.items.iter().enumerate().filter(|(_, it)| if it.id != 0 { ids.contains(&it.id) } else { nodes.contains(&it.node) }).map(|(i, _)| i as u32).collect()
}

// ---------------------------------------------------------------------------
// reading values
// ---------------------------------------------------------------------------

/// The first size in a text, in mm: "600×400", "Ø50", "24\"×12\"".
fn size_of(s: &str) -> Option<(f64, f64)> {
    let s = s.split('-').next()?.trim();
    let num = |q: &str| {
        let q = q.trim().trim_start_matches('Ø').trim_end_matches('Ø').trim();
        let inch = q.ends_with('"');
        let q = q.trim_end_matches('"').trim();
        // "1 1/2" is one and a half
        let mut sum = 0.0;
        for p in q.split_whitespace() {
            sum += match p.split_once('/') {
                Some((a, b)) => a.parse::<f64>().ok()? / b.parse::<f64>().ok().filter(|b| *b > 0.0)?,
                None => p.replace(',', "").parse::<f64>().ok()?,
            };
        }
        (sum > 0.0).then_some(if inch { sum * 25.4 } else { sum })
    };
    match s.split_once('×') {
        Some((a, b)) => Some((num(a)?, num(b)?)),
        None if s.contains('Ø') => num(s).map(|d| (d, d)),
        None => None,
    }
}

/// Air per hour (m³/h) of a text such as "235.0 L/s" or "500 CFM".
fn flow_of(s: &str) -> Option<f32> {
    let s = s.trim().replace(',', "");
    let cut = s.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(s.len());
    let v: f64 = s[..cut].parse().ok()?;
    let u = s[cut..].trim().to_lowercase().replace('³', "3").replace(' ', "");
    let k = match u.as_str() {
        "l/s" | "lps" => 3.6,
        "cfm" | "ft3/min" | "cf/min" => 1.699,
        "m3/s" | "cms" => 3600.0,
        "m3/min" | "cmm" => 60.0,
        "m3/h" | "m3/hr" | "cmh" => 1.0,
        "l/min" => 0.06,
        _ => return None,
    };
    (v > 0.0).then_some((v * k) as f32)
}

/// Lengths under certain names in the properties of an element (units of the file).
struct Ask<'a> {
    f: &'a Loaded,
    keys: HashMap<u32, usize>,
}

const WIDTH: usize = 0;
const HEIGHT: usize = 1;

impl<'a> Ask<'a> {
    fn new(f: &'a Loaded) -> Ask<'a> {
        let names = [["-1001301", "-1010301", "-1001305"], ["-1001300", "-1010300", "-1001304"]];
        let mut keys = HashMap::new();
        for k in 0..f.m.book.key_count() as u32 {
            if let Some(n) = f.m.book.internal(k).strip_prefix("lcldrevit_parameter_") {
                if let Some(i) = names.iter().position(|v| v.contains(&n)) {
                    keys.insert(k, i);
                }
            }
        }
        Ask { f, keys }
    }
    fn get(&self, node: u32, what: usize) -> Option<f64> {
        let b = &self.f.m.book;
        self.f.m.node_tabs(node).iter().flat_map(|t| b.tab_props(*t)).find_map(|p| match p.v {
            PV::Len(v) if v > 0.0 && self.keys.get(&p.key) == Some(&what) => Some(v),
            _ => None,
        })
    }
}

/// Which way something stands in the plan, and its size along its own axes (mm, world).
struct Foot {
    p: P2,
    w: f32,
    d: f32,
    rot: f32,
    z0: f32,
    z1: f32,
}

fn foot(s: &Scene, i: usize) -> Foot {
    let (lo, hi) = s.boxes[i];
    let mut out = Foot { p: p2((lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5), w: hi[0] - lo[0], d: hi[1] - lo[1], rot: 0.0, z0: lo[2], z1: hi[2] };
    let Some(tris) = triangles(&s.file, i, 60_000) else { return out };
    let q = std::f64::consts::FRAC_PI_2;
    let Some(a) = nwqty::turn(&tris) else { return out };
    if a.abs() < 0.01 && s.link.rot_deg == 0.0 {
        return out;
    }
    let (x, y) = ([a.cos(), a.sin(), 0.0], [-a.sin(), a.cos(), 0.0]);
    let span = |d: D3| tris.iter().flatten().fold((f64::MAX, f64::MIN), |r, p| (r.0.min(dot(*p, d)), r.1.max(dot(*p, d))));
    let (u, v) = (span(x), span(y));
    let k = s.link.unit_mm;
    let (cu, cv) = ((u.0 + u.1) * 0.5, (v.0 + v.1) * 0.5);
    let m = &s.file.m;
    let c = [x[0] * cu + y[0] * cv + (m.lo[0] + m.hi[0]) * 0.5, x[1] * cu + y[1] * cv + (m.lo[1] + m.hi[1]) * 0.5, 0.0];
    let w = s.link.to_world(c);
    out.p = p2(w[0] as f32, w[1] as f32);
    (out.w, out.d) = (((u.1 - u.0) * k) as f32, ((v.1 - v.0) * k) as f32);
    let mut r = a + s.link.rot_deg.to_radians();
    // turned by a quarter: swap the sides instead
    let turns = (r / q).round();
    r -= turns * q;
    if turns.rem_euclid(2.0) == 1.0 {
        std::mem::swap(&mut out.w, &mut out.d);
    }
    out.rot = r as f32;
    out
}

/// A straight wall (units of the file, from the middle of the model).
struct Flat {
    a: D3,
    b: D3,
    t: f64,
}

/// The two large sides of a wall. None when it is curved.
fn flat(tris: &[[D3; 3]], tol: f64) -> Option<Flat> {
    let n = facing(tris);
    let d = [-n[1], n[0], 0.0];
    let (mut l, mut o) = ((f64::MAX, f64::MIN), (f64::MAX, f64::MIN));
    for p in tris.iter().flatten() {
        l = (l.0.min(dot(*p, d)), l.1.max(dot(*p, d)));
        o = (o.0.min(dot(*p, n)), o.1.max(dot(*p, n)));
    }
    let (mut odd, mut all) = (0.0, 0.0);
    // surface by distance along the normal, for either side
    let mut side: [HashMap<i64, f64>; 2] = Default::default();
    for t in tris {
        let x = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let k = dot(x, x).sqrt();
        if k <= 0.0 || x[2].abs() > 0.3 * k {
            continue;
        }
        all += k;
        let (c, e) = (dot(x, n) / k, dot(x, d) / k);
        if c.abs() > 0.985 {
            *side[(c < 0.0) as usize].entry((dot(t[0], n) / tol).round() as i64).or_default() += k;
        } else if e.abs() < 0.985 {
            odd += k;
        }
    }
    if all <= 0.0 || odd > 0.25 * all || l.1 <= l.0 {
        return None;
    }
    let most = |m: &HashMap<i64, f64>| m.iter().max_by(|a, b| a.1.total_cmp(b.1)).map(|x| *x.0 as f64 * tol);
    let (p, q) = match (most(&side[0]), most(&side[1])) {
        (Some(p), Some(q)) if (p - q).abs() > tol * 10.0 => (p.min(q), p.max(q)),
        _ => o,
    };
    let c = (p + q) * 0.5;
    let at = |s: f64| nwqty::add(nwqty::mul(d, s), nwqty::mul(n, c));
    Some(Flat { a: at(l.0), b: at(l.1), t: q - p })
}

/// The storeys something standing passes through: level and height above its floor. Empty when
/// it hangs in the air or ends below the floor.
fn storeys(levels: &[Level], z0: f32, z1: f32) -> Vec<(usize, f32)> {
    let mut i = storey_at(levels, z0);
    let mut out = vec![];
    loop {
        let Some(l) = levels.get(i) else { break };
        if out.is_empty() && z0 > l.elev + 800.0 {
            break;
        }
        let next = (0..levels.len()).filter(|k| levels[*k].elev >= l.elev + 2000.0).min_by(|a, b| levels[*a].elev.total_cmp(&levels[*b].elev));
        match next.filter(|k| z1 > levels[*k].elev + 800.0) {
            Some(k) => {
                out.push((i, levels[k].elev - l.elev));
                i = k;
            }
            None => {
                if z1 > l.elev + 200.0 {
                    out.push((i, z1 - l.elev));
                }
                break;
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// runs and the fittings between them
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct Run {
    pub item: usize,
    pub cat: Cat,
    pub a: P2,
    pub b: P2,
    /// World height of the middle
    pub z: f32,
    pub w: f32,
    pub h: f32,
}

impl Run {
    fn end(&self, k: usize) -> P2 {
        if k == 0 { self.a } else { self.b }
    }
    /// Out of the run at an end.
    fn out(&self, k: usize) -> P2 {
        if k == 0 { (self.a - self.b).norm() } else { (self.b - self.a).norm() }
    }
}

/// A box around one or several fittings that touch each other.
#[derive(Clone, Copy, Debug)]
pub struct Knot {
    pub cat: Cat,
    pub lo: [f32; 3],
    pub hi: [f32; 3],
}

/// The point where lines that leave some ends meet.
fn meet(e: &[(P2, P2)]) -> Option<P2> {
    let mut best: Option<(f32, P2)> = None;
    for i in 0..e.len() {
        for j in 0..i {
            let ((p, d), (q, f)) = (e[i], e[j]);
            let c = d.cross(f);
            if c.abs() > best.map_or(0.17, |b| b.0) {
                best = Some((c.abs(), p + d * ((q - p).cross(f) / c)));
            }
        }
    }
    if let Some(b) = best {
        return Some(b.1);
    }
    // all in line: half way between the two that look at each other
    for i in 0..e.len() {
        for j in 0..i {
            let ((p, d), (q, f)) = (e[i], e[j]);
            if d.dot(f) < -0.95 && (q - p).cross(d).abs() < 10.0 {
                return Some(p.lerp(q, 0.5));
            }
        }
    }
    None
}

/// In models the fittings lie between ducts; here ducts meet in a point. Lengthens the runs up
/// to that point. Returns how many ends were joined.
pub fn join(runs: &mut [Run], knots: &[Knot]) -> usize {
    const CELL: f32 = 1000.0;
    let was = runs.to_vec();
    let mut near: HashMap<(i32, i32), Vec<(usize, usize)>> = HashMap::new();
    for (i, r) in was.iter().enumerate() {
        for k in 0..2 {
            let p = r.end(k);
            near.entry(((p.x / CELL).floor() as i32, (p.y / CELL).floor() as i32)).or_default().push((i, k));
        }
    }
    // fittings one after the other act as one
    let mut group: Vec<usize> = (0..knots.len()).collect();
    fn root(g: &mut [usize], mut i: usize) -> usize {
        while g[i] != i {
            g[i] = g[g[i]];
            i = g[i];
        }
        i
    }
    let mut order: Vec<usize> = (0..knots.len()).collect();
    order.sort_by(|a, b| knots[*a].lo[0].total_cmp(&knots[*b].lo[0]));
    for (n, &i) in order.iter().enumerate() {
        for &j in &order[n + 1..] {
            if knots[j].lo[0] > knots[i].hi[0] + 5.0 {
                break;
            }
            if knots[i].cat == knots[j].cat && (1..3).all(|k| knots[i].lo[k] <= knots[j].hi[k] + 5.0 && knots[j].lo[k] <= knots[i].hi[k] + 5.0) {
                let (a, b) = (root(&mut group, i), root(&mut group, j));
                group[a] = b;
            }
        }
    }
    let mut sets: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..knots.len() {
        let r = root(&mut group, i);
        sets.entry(r).or_default().push(i);
    }
    let mut sets: Vec<Vec<usize>> = sets.into_values().collect();
    sets.sort();

    let mut n = 0;
    for set in sets {
        let cat = knots[set[0]].cat;
        let mut ends: Vec<(usize, usize)> = vec![];
        let (mut lo, mut hi) = (p2(f32::MAX, f32::MAX), p2(f32::MIN, f32::MIN));
        for &i in &set {
            let k = &knots[i];
            const M: f32 = 30.0;
            let (x0, x1, y0, y1) = (k.lo[0] - M, k.hi[0] + M, k.lo[1] - M, k.hi[1] + M);
            lo = p2(lo.x.min(k.lo[0]), lo.y.min(k.lo[1]));
            hi = p2(hi.x.max(k.hi[0]), hi.y.max(k.hi[1]));
            let c = |v: f32| (v / CELL).floor() as i32;
            if c(x1) - c(x0) > 40 || c(y1) - c(y0) > 40 {
                continue;
            }
            for x in c(x0)..=c(x1) {
                for y in c(y0)..=c(y1) {
                    for &(r, e) in near.get(&(x, y)).map_or(&[][..], |v| v) {
                        let (q, p) = (&was[r], was[r].end(e));
                        if q.cat == cat && (x0..=x1).contains(&p.x) && (y0..=y1).contains(&p.y) && q.z > k.lo[2] - M && q.z < k.hi[2] + M && !ends.contains(&(r, e)) {
                            ends.push((r, e));
                        }
                    }
                }
            }
        }
        let reach = lo.dist(hi) + 100.0;
        let move_to = |runs: &mut [Run], (r, e): (usize, usize), x: P2| {
            let (p, d) = (was[r].end(e), was[r].out(e));
            let ahead = (x - p).dot(d);
            let len = was[r].a.dist(was[r].b);
            if (x - p).cross(d).abs() > 12.0 || ahead > reach || ahead < -(len * 0.5).min(reach) {
                return false;
            }
            if e == 0 { runs[r].a = x } else { runs[r].b = x }
            true
        };
        if ends.len() >= 2 {
            let list: Vec<(P2, P2)> = ends.iter().map(|&(r, e)| (was[r].end(e), was[r].out(e))).collect();
            if let Some(x) = meet(&list) {
                for e in &ends {
                    n += move_to(runs, *e, x) as usize;
                }
            }
        } else if let Some(&(r, e)) = ends.first() {
            // a branch that starts on the side of another duct
            let (p, d) = (was[r].end(e), was[r].out(e));
            let mut best: Option<(f32, P2)> = None;
            for (i, q) in was.iter().enumerate() {
                if i == r || q.cat != cat || (q.z - was[r].z).abs() > (q.h + was[r].h) * 0.5 + 30.0 {
                    continue;
                }
                let f = q.b - q.a;
                let c = d.cross(f.norm());
                if c.abs() < 0.17 {
                    continue;
                }
                let at = (q.a - p).cross(f.norm()) / c;
                let along = (p + d * at - q.a).dot(f.norm());
                if at > -(q.w * 0.5 + 30.0) && at < reach + q.w * 0.5 && along > 0.0 && along < f.len() && best.map_or(true, |b| at.abs() < b.0) {
                    best = Some((at.abs(), p + d * at));
                }
            }
            if let Some((_, x)) = best {
                if e == 0 { runs[r].a = x } else { runs[r].b = x }
                n += 1;
            }
        }
    }
    // what turned round or vanished stays as it was
    for (r, w) in runs.iter_mut().zip(&was) {
        if r.a.dist(r.b) < 20.0 || (r.b - r.a).dot(w.b - w.a) <= 0.0 {
            (r.a, r.b) = (w.a, w.b);
        }
    }
    n
}

// ---------------------------------------------------------------------------
// building
// ---------------------------------------------------------------------------

/// Kind of equipment by its name, else by where it hangs.
fn equip_type(name: &str, high: bool) -> EquipType {
    let l = name.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| l.contains(w));
    if has(&["chiller", "냉동기", "cooling tower", "냉각탑", "boiler", "보일러"]) {
        EquipType::Chiller
    } else if has(&["pump", "펌프"]) {
        EquipType::Pump
    } else if has(&["fcu", "fan coil", "fan-coil", "팬코일", "vav", "heat pump", "cassette", "카세트", "indoor", "실내기"]) || high {
        EquipType::Fcu
    } else if has(&["ahu", "air handl", "air-handl", "공조기", "공기조화", "rooftop"]) {
        EquipType::Ahu
    } else if has(&["fan", "송풍", "blower", "배풍"]) {
        EquipType::Fan
    } else {
        EquipType::Ahu
    }
}

fn wall_type(t: f32) -> WallType {
    if t >= 250.0 {
        WallType::Ext300
    } else if t >= 130.0 {
        WallType::Int200
    } else {
        WallType::Part100
    }
}

/// A sentence with a number in it, when the number is not 0.
fn count(out: &mut Vec<String>, n: usize, ko: &str, en: &str) {
    if n > 0 {
        out.push(if crate::i18n::is_english() { en } else { ko }.replace("{}", &n.to_string()));
    }
}

/// Build the chosen elements. `want` gets the number of the element in the file.
pub fn build(proj: &mut Project, s: &Scene, want: &dyn Fn(usize) -> bool, dflt: &crate::app::Defaults) -> Built {
    let mut out = Built::default();
    let f = &s.file;
    let link = &s.link.name;
    let done = built(proj, link, f);
    let levels = proj.levels.clone();
    let elev = |l: usize| levels.get(l).map_or(0.0, |l| l.elev);
    let ask = Ask::new(f);
    let u = s.link.unit_mm;
    let mid = [0, 1, 2].map(|k| (f.m.lo[k] + f.m.hi[k]) * 0.5);
    let world = |p: D3| {
        let q = s.link.to_world(nwqty::add(p, mid));
        p2(q[0] as f32, q[1] as f32)
    };
    let (mut risers, mut bent, mut round, mut curved, mut floating, mut lonely) = (0, 0, 0, 0, 0, 0);
    let put = |proj: &mut Project, out: &mut Built, i: usize, level: usize, kind: Kind| -> u64 {
        let it = &f.info.items[i];
        let id = proj.add(level, kind);
        if let Some(e) = proj.elements.last_mut() {
            e.note = note(link, it);
            e.mark = f.text(it.mark).to_string();
            out.count(e.cat(), 1);
        }
        id
    };

    let mut todo: Vec<usize> = vec![];
    for (i, it) in f.info.items.iter().enumerate() {
        let Some(c) = becomes(it.kind).filter(|_| want(i)) else { continue };
        if !out.cats.contains(&c) {
            out.cats.push(c);
        }
        if done.contains(&(i as u32)) {
            out.skipped += 1;
        } else {
            todo.push(i);
        }
    }

    // ducts, pipes and trays: the straight ones, joined where fittings lie between them
    let mut runs: Vec<Run> = vec![];
    for &i in &todo {
        let it = &f.info.items[i];
        let Some(cat) = becomes(it.kind).filter(|c| c.is_linear_mep()) else { continue };
        let Some(a) = nwqty::axis(s, i) else {
            bent += 1;
            continue;
        };
        if !a.runs() {
            risers += 1;
            continue;
        }
        let (mut w, mut h) = (a.w, a.h);
        // the size as it is written, when it is about what the model shows (pipes are named
        // after what is inside)
        if let Some((x, y)) = size_of(f.text(it.size)) {
            let fits = |x: f64, m: f32| (0.55..1.12).contains(&(x / m.max(1.0) as f64));
            if fits(x, w) && fits(y, h) {
                (w, h) = (x as f32, y as f32);
            } else if fits(x, h) && fits(y, w) {
                (w, h) = (y as f32, x as f32);
            }
        } else {
            let five = |v: f32| if v >= 100.0 { (v / 5.0).round() * 5.0 } else { v.round() };
            (w, h) = (five(w), five(h));
        }
        if a.round {
            h = w;
            round += (cat != Cat::Pipe) as usize;
        }
        runs.push(Run { item: i, cat, a: p2(a.a.x, a.a.y), b: p2(a.b.x, a.b.y), z: (a.a.z + a.b.z) * 0.5, w: w.max(1.0), h: h.max(1.0) });
    }
    if !runs.is_empty() {
        let knots: Vec<Knot> = f
            .info
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| {
                let cat = match it.kind {
                    NwKind::DuctFitting | NwKind::DuctAccessory => Cat::Duct,
                    NwKind::PipeFitting | NwKind::PipeAccessory => Cat::Pipe,
                    NwKind::TrayFitting => Cat::Tray,
                    _ => return None,
                };
                let (lo, hi) = s.boxes[i];
                (lo[0] <= hi[0]).then_some(Knot { cat, lo, hi })
            })
            .collect();
        join(&mut runs, &knots);
    }
    let mut unknown = 0;
    for r in &runs {
        let it = &f.info.items[r.item];
        let l = level_of(&levels, s, r.item);
        let z = r.z - elev(l);
        let sys = f.text(it.system);
        // the layer or the type may say what the system does not
        let more = [sys, f.text(it.category), f.text(it.typ)];
        let (a, b, w, h) = (r.a, r.b, r.w, r.h);
        let kind = match r.cat {
            Cat::Duct => {
                let sys = more.iter().find_map(|s| duct_sys(s));
                unknown += sys.is_none() as usize;
                Kind::Duct { a, b, w, h, z, sys: sys.unwrap_or(DuctSys::Supply) }
            }
            Cat::Pipe => {
                let sys = more.iter().find_map(|s| pipe_sys(s));
                unknown += sys.is_none() as usize;
                Kind::Pipe { a, b, dia: w, z, sys: sys.unwrap_or(PipeSys::ColdWater) }
            }
            _ => Kind::Tray { a, b, w, h, z, sys: crate::model::TraySys::Power },
        };
        put(proj, &mut out, r.item, l, kind);
    }

    // walls first: doors and windows need them
    for &i in todo.iter().filter(|i| f.info.items[**i].kind == NwKind::Wall) {
        let Some(x) = triangles(f, i, 100_000).and_then(|t| flat(&t, 1.0 / u)) else {
            curved += 1;
            continue;
        };
        let (lo, hi) = s.boxes[i];
        let (a, b, t) = (world(x.a), world(x.b), (x.t * u) as f32);
        // a level of the file that stands a little higher or lower than the wall
        let parts = storeys(&levels, lo[2], hi[2]);
        if parts.is_empty() || a.dist(b) < 50.0 || t < 1.0 || t > 2000.0 {
            floating += 1;
            continue;
        }
        for (l, h) in parts {
            put(proj, &mut out, i, l, Kind::Wall { a, b, t, h, wt: wall_type(t) });
        }
    }
    let hosts: Vec<(usize, u64, P2, P2, f32, f32)> = proj
        .elements
        .iter()
        .filter_map(|e| match &e.kind {
            Kind::Wall { a, b, t, h, .. } => Some((e.level, e.id, *a, *b, *t, *h)),
            _ => None,
        })
        .collect();
    for &i in &todo {
        let it = &f.info.items[i];
        if !matches!(it.kind, NwKind::Door | NwKind::Window) {
            continue;
        }
        let (lo, hi) = s.boxes[i];
        let c = p2((lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5);
        let at = lo[2] + ((hi[2] - lo[2]) * 0.3).min(400.0);
        let best = hosts
            .iter()
            .filter(|w| elev(w.0) <= at && elev(w.0) + w.5 >= at)
            .map(|w| (w, seg_dist(c, w.2, w.3)))
            .filter(|(w, d)| *d <= w.4 * 0.5 + 300.0)
            .min_by(|x, y| x.1.total_cmp(&y.1));
        let Some((&(level, host, a, b, _, wall_h), _)) = best else {
            lonely += 1;
            continue;
        };
        let dir = (b - a).norm();
        let (len, d) = (a.dist(b), (c - a).dot(dir));
        let get = |k: usize| ask.get(it.node, k).map(|v| (v * u) as f32).filter(|v| (150.0..12_000.0).contains(v));
        // the box of a turned element is too wide: only for want of something better
        let w = get(WIDTH).unwrap_or((hi[0] - lo[0]) * dir.x.abs() + (hi[1] - lo[1]) * dir.y.abs()).min(len);
        let h = get(HEIGHT).unwrap_or(hi[2] - lo[2]);
        let d = d.clamp(w * 0.5, (len - w * 0.5).max(w * 0.5));
        let base = lo[2] - elev(level);
        if it.kind == NwKind::Door {
            put(proj, &mut out, i, level, Kind::Door { host, d, w, h: h.min(wall_h), flip: false });
        } else {
            let sill = base.max(0.0);
            put(proj, &mut out, i, level, Kind::Window { host, d, w, h: h.min((wall_h - sill).max(100.0)), sill });
        }
    }

    // things that stand in one place
    let mut number: HashMap<Cat, usize> = HashMap::new();
    for e in &proj.elements {
        *number.entry(e.cat()).or_default() += 1;
    }
    for &i in &todo {
        let it = &f.info.items[i];
        let kind = it.kind;
        if !matches!(kind, NwKind::Terminal | NwKind::Equip | NwKind::Sprinkler | NwKind::Light | NwKind::Panel | NwKind::Column) {
            continue;
        }
        let q = foot(s, i);
        let p = q.p;
        if kind == NwKind::Column {
            let (mut w, mut d) = (q.w, q.d);
            if let Some(a) = nwqty::axis(s, i).filter(|a| !a.runs()) {
                (w, d) = (a.w, a.h);
                round += a.round as usize;
                if s.link.rot_deg.rem_euclid(180.0).round() == 90.0 {
                    std::mem::swap(&mut w, &mut d);
                }
            }
            let parts = storeys(&levels, q.z0, q.z1);
            if parts.is_empty() {
                floating += 1;
            }
            for (l, h) in parts {
                put(proj, &mut out, i, l, Kind::Column { p, w: w.round().max(10.0), d: d.round().max(10.0), h });
            }
            continue;
        }
        let l = level_of(&levels, s, i);
        let z = q.z0 - elev(l);
        let n = number.entry(becomes(kind).unwrap_or(Cat::Equip)).or_default();
        *n += 1;
        let mark = f.text(it.mark).trim();
        let label = f.label(i);
        let named = |prefix: &str| if mark.is_empty() { format!("{prefix}-{n}") } else { mark.to_string() };
        let made = match kind {
            NwKind::Terminal => {
                let size = (q.w.max(q.d) / 5.0).round() * 5.0;
                let size = size.clamp(75.0, 3000.0);
                let guess = (dflt.term_flow * (size / dflt.term_size.max(1.0)).powi(2) / 10.0).round() * 10.0;
                let flow = flow_of(f.text(it.flow)).map_or(guess, |v| v.round());
                let sys = [f.text(it.system), &label, f.text(it.category)].iter().find_map(|s| duct_sys(s)).unwrap_or(DuctSys::Supply);
                Kind::Terminal { p, size, flow, z, sys }
            }
            NwKind::Sprinkler => Kind::Sprinkler { p, z },
            NwKind::Light => Kind::Light { p, w: q.w.round().max(20.0), d: q.d.round().max(20.0), z: z + 70.0, rot: q.rot },
            NwKind::Panel => Kind::Panel { p, w: q.w.round().max(50.0), d: q.d.round().max(50.0), h: (q.z1 - q.z0).round().max(50.0), rot: q.rot, name: named("EP") },
            _ => {
                let et = equip_type(&label, z > 1500.0);
                Kind::Equip { p, w: q.w.round().max(50.0), d: q.d.round().max(50.0), h: (q.z1 - q.z0).round().max(50.0), rot: q.rot, et, name: named(et.prefix()) }
            }
        };
        put(proj, &mut out, i, l, made);
    }

    let n = &mut out.notes;
    count(n, risers, "수직으로 선 {}개는 평면 요소로 만들 수 없어 링크에 남겨 두었습니다.", "{} risers stay in the link: elements here run level.");
    count(n, bent, "휘었거나 모양이 복잡한 {}개는 링크에 남겨 두었습니다.", "{} bent pieces stay in the link.");
    count(n, curved, "곡선이거나 모양이 복잡한 벽 {}개는 링크에 남겨 두었습니다.", "{} curved walls stay in the link.");
    count(n, floating, "바닥에서 떨어져 있는 벽·기둥 {}개는 링크에 남겨 두었습니다.", "{} walls or columns that do not stand on a floor stay in the link.");
    count(n, lonely, "벽 모델이 없는 문·창 {}개는 링크에 남겨 두었습니다.", "{} doors or windows without a wall stay in the link.");
    count(n, round, "원형 {}개는 같은 치수의 사각으로 만들어 표면적이 약 27% 크게 잡힙니다 (원형 물량은 NWD 물량에서 세세요).", "{} round ones became square ones of the same size, with about 27% more surface (count round ones under NWD quantities).");
    count(n, unknown, "시스템을 알 수 없는 {}개는 기본 시스템으로 넣었습니다.", "{} without a known system got the usual one.");
    out
}

/// What there is to build in a model: kinds, how many of them are shown, and how many of those
/// stand in the project already.
pub fn offer(s: &Scene, chosen: Option<&HashSet<u32>>) -> Vec<(NwKind, usize, usize)> {
    let mut n: HashMap<NwKind, (usize, usize)> = HashMap::new();
    for (i, it) in s.file.info.items.iter().enumerate() {
        let done = s.built.contains(&(i as u32));
        if becomes(it.kind).is_some() && chosen.map_or(true, |c| c.contains(&(i as u32))) {
            let e = n.entry(it.kind).or_default();
            e.0 += 1;
            e.1 += done as usize;
        }
    }
    KINDS.into_iter().filter_map(|k| n.get(&k).map(|v| (k, v.0, v.1))).collect()
}

/// Title for the number of elements that were built.
pub fn summary(b: &Built) -> String {
    let made: usize = b.made.iter().map(|a| a.1).sum();
    let list = b.made.iter().filter(|a| a.1 > 0).map(|a| format!("{} {}", a.0.name(), a.1)).collect::<Vec<_>>().join(" · ");
    let mut msg = if made > 0 { format!("{} {}.", t("모델로 만들었습니다:", "Built in the model:"), list) } else { t("새로 만들 것이 없습니다.", "Nothing new to build.").to_string() };
    if b.skipped > 0 {
        msg += &format!(" ({} {})", t("이미 있어 건너뜀", "already there, skipped:"), b.skipped);
    }
    for n in &b.notes {
        msg += &format!(" {n}");
    }
    if made > 0 {
        msg += t(" Ctrl+Z로 되돌릴 수 있습니다.", " Ctrl+Z undoes this.");
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nwqty::tests::block;

    #[test]
    fn sizes_and_flows_are_read() {
        assert_eq!(size_of("600×400"), Some((600.0, 400.0)));
        assert_eq!(size_of("Ø300-Ø250"), Some((300.0, 300.0)));
        assert_eq!(size_of("24\"×12\""), Some((24.0 * 25.4, 12.0 * 25.4)));
        assert!(size_of("Ø1 1/2\"").is_some_and(|s| (s.0 - 38.1).abs() < 1e-9 && s.0 == s.1));
        assert_eq!(size_of("Standard"), None);
        assert_eq!(size_of(""), None);
        assert_eq!(flow_of("235.0 L/s"), Some(846.0));
        assert_eq!(flow_of("1,200 m³/h"), Some(1200.0));
        assert_eq!(flow_of("0.0 L/s"), None);
        assert_eq!(flow_of("fast"), None);
    }

    fn run(a: (f32, f32), b: (f32, f32)) -> Run {
        Run { item: 0, cat: Cat::Duct, a: p2(a.0, a.1), b: p2(b.0, b.1), z: 3000.0, w: 400.0, h: 300.0 }
    }
    fn knot(x0: f32, y0: f32, x1: f32, y1: f32) -> Knot {
        Knot { cat: Cat::Duct, lo: [x0, y0, 2850.0], hi: [x1, y1, 3150.0] }
    }

    #[test]
    fn runs_meet_where_the_fitting_was() {
        // an elbow between two ducts
        let mut r = [run((0.0, 0.0), (4400.0, 0.0)), run((5000.0, 600.0), (5000.0, 3000.0))];
        assert_eq!(join(&mut r, &[knot(4400.0, -200.0, 5200.0, 600.0)]), 2);
        assert!(r[0].b.dist(p2(5000.0, 0.0)) < 0.1 && r[1].a.dist(p2(5000.0, 0.0)) < 0.1, "{r:?}");
        assert!(r[0].a.dist(p2(0.0, 0.0)) < 0.1 && r[1].b.dist(p2(5000.0, 3000.0)) < 0.1);
        // a tee of three
        let mut r = [run((0.0, 0.0), (1000.0, 0.0)), run((1800.0, 0.0), (3000.0, 0.0)), run((1400.0, 500.0), (1400.0, 2000.0))];
        assert_eq!(join(&mut r, &[knot(1000.0, -200.0, 1800.0, 500.0)]), 3);
        assert!(r[0].b == r[1].a && r[1].a.dist(r[2].a) < 0.1 && r[0].b.dist(p2(1400.0, 0.0)) < 0.1, "{r:?}");
        // a transition and an elbow in a row
        let mut r = [run((0.0, 0.0), (1000.0, 0.0)), run((2000.0, 700.0), (2000.0, 3000.0))];
        assert_eq!(join(&mut r, &[knot(1000.0, -200.0, 1300.0, 200.0), knot(1302.0, -200.0, 2200.0, 700.0)]), 2);
        assert!(r[0].b.dist(p2(2000.0, 0.0)) < 0.1, "{r:?}");
        // a take-off on the side of a duct
        let mut r = [run((0.0, 0.0), (6000.0, 0.0)), run((2000.0, 300.0), (2000.0, 1500.0))];
        assert_eq!(join(&mut r, &[knot(1850.0, 200.0, 2150.0, 300.0)]), 1);
        assert!(r[1].a.dist(p2(2000.0, 0.0)) < 0.1 && r[0].b.dist(p2(6000.0, 0.0)) < 0.1, "{r:?}");
        // a pipe that passes by is left alone
        let mut r = [run((0.0, 0.0), (1000.0, 0.0)), Run { cat: Cat::Pipe, ..run((1000.0, 0.0), (1000.0, 900.0)) }];
        assert_eq!(join(&mut r, &[knot(1000.0, -200.0, 1200.0, 200.0)]), 0);
    }

    #[test]
    fn a_wall_is_found_between_its_large_sides() {
        let d = nwqty::unit([1.0, 2.0, 0.0]);
        let side = [-d[1], d[0], 0.0];
        let mut t = block([500.0, 700.0, 1500.0], d, side, 6000.0, 200.0, 3000.0, true);
        // a thin ledge on one side does not make it thicker
        t.extend(block(nwqty::add([500.0, 700.0, 300.0], nwqty::mul(side, 120.0)), d, side, 6000.0, 40.0, 60.0, true));
        let w = flat(&t, 1.0).unwrap();
        assert!((w.t - 200.0).abs() < 1.1, "{}", w.t);
        let len = sub(w.b, w.a);
        assert!((dot(len, len).sqrt() - 6000.0).abs() < 1.0);
        assert!([w.a, w.b].iter().any(|p| (p[0] - 500.0).abs() < 1.5 && (p[1] - 700.0).abs() < 1.5), "{:?} {:?}", w.a, w.b);
        // a quarter of a circle is no straight wall
        let mut t = vec![];
        for k in 0..12 {
            let p = |i: usize, r: f64, z: f64| {
                let a = i as f64 / 12.0 * std::f64::consts::FRAC_PI_2;
                [a.cos() * r, a.sin() * r, z]
            };
            for r in [5000.0, 5200.0] {
                t.extend([[p(k, r, 0.0), p(k + 1, r, 0.0), p(k + 1, r, 3000.0)], [p(k, r, 0.0), p(k + 1, r, 3000.0), p(k, r, 3000.0)]]);
            }
        }
        assert!(flat(&t, 1.0).is_none());
    }

    #[test]
    fn tall_things_are_split_at_the_floors() {
        let l = |e: f32| Level { name: String::new(), elev: e, height: 4000.0 };
        let ls = [l(0.0), l(4000.0), l(8000.0)];
        assert_eq!(storeys(&ls, 0.0, 3000.0), vec![(0, 3000.0)]);
        // up to the parapet: 600 above the next floor stay with the storey below
        assert_eq!(storeys(&ls, -200.0, 8600.0), vec![(0, 4000.0), (1, 4600.0)]);
        assert_eq!(storeys(&ls, 4000.0, 12_000.0), vec![(1, 4000.0), (2, 4000.0)]);
        // over a door, or below the ground
        assert_eq!(storeys(&ls, 2100.0, 4000.0), vec![]);
        assert_eq!(storeys(&ls, -3000.0, -100.0), vec![]);
        assert_eq!(storeys(&[], 0.0, 3000.0), vec![]);
    }

    #[test]
    fn equipment_is_known_by_its_name() {
        assert_eq!(equip_type("M_AHU - Rooftop", false), EquipType::Ahu);
        assert_eq!(equip_type("Pump - Base Mounted", false), EquipType::Pump);
        assert_eq!(equip_type("M_VAV Unit - Parallel Fan Powered", true), EquipType::Fcu);
        assert_eq!(equip_type("배기 송풍기", false), EquipType::Fan);
        assert_eq!(equip_type("Something", true), EquipType::Fcu);
    }
}
