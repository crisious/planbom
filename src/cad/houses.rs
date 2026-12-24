//! Test only: the floor plans of a public house-plan library, compared with the library's own
//! description of every house (walls, openings, sizes in metres).
//!
//! PLANBOM_HOUSES = the folder with one sub-folder per plan; PLANBOM_PART = "0/8" for one of eight parts.

use super::*;
use walls::{Found, Opening, WallLine};

type V = [f64; 2];

fn num(v: &serde_json::Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// Is `p` on the wall's centre line?
fn on_line(p: V, w: &WallLine, u: V, side: f64, end: f64) -> bool {
    let l = w.len();
    let v = [(w.b[0] - w.a[0]) / l, (w.b[1] - w.a[1]) / l];
    if (u[0] * v[1] - u[1] * v[0]).abs() > 0.02 {
        return false;
    }
    let q = [p[0] - w.a[0], p[1] - w.a[1]];
    let (s, c) = (q[0] * v[0] + q[1] * v[1], q[0] * v[1] - q[1] * v[0]);
    c.abs() <= side && s >= -end && s <= l + end
}

/// Points every 25 mm along `w` that are not inside a crossing wall of `all`.
fn samples_along(w: &WallLine, all: &[WallLine]) -> Vec<V> {
    let l = w.len();
    let u = [(w.b[0] - w.a[0]) / l, (w.b[1] - w.a[1]) / l];
    let n = (l / 25.0).floor() as usize;
    (0..n)
        .map(|k| {
            let s = (k as f64 + 0.5) * 25.0;
            [w.a[0] + u[0] * s, w.a[1] + u[1] * s]
        })
        .filter(|p| {
            !all.iter().any(|o| {
                let ol = o.len();
                let v = [(o.b[0] - o.a[0]) / ol, (o.b[1] - o.a[1]) / ol];
                (u[0] * v[1] - u[1] * v[0]).abs() > 0.1 && on_line(*p, o, v, o.t * 0.5 + 30.0, 30.0)
            })
        })
        .collect()
}

#[derive(Default)]
struct Sum {
    plans: usize,
    unit: usize,
    size: usize,
    /// metres: described, found of those, drawn by us, right of those
    want: f64,
    hit: f64,
    got: f64,
    right: f64,
    /// openings: described, found at the right place and width, right kind, and extra ones
    door: [usize; 3],
    glass: [usize; 3],
    extra: usize,
    perfect: usize,
    /// rooms with walls all around: described, found with the right size, with the right name, made up
    room: [usize; 4],
}

#[test]
fn house_plans_match_their_descriptions() {
    let Some(dir) = std::env::var_os("PLANBOM_HOUSES") else {
        eprintln!("PLANBOM_HOUSES not set; skipping");
        return;
    };
    let part: Option<(usize, usize)> = std::env::var("PLANBOM_PART").ok().and_then(|s| s.split_once('/').map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap())));
    let only = std::env::var("PLANBOM_ONLY").unwrap_or_default();
    let verbose = std::env::var_os("PLANBOM_DEBUG").is_some();
    let mut dirs: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    let mut sum = Sum::default();
    for (k, p) in dirs.iter().enumerate() {
        if part.map_or(false, |(a, b)| k % b != a) || !p.to_string_lossy().contains(&only) {
            continue;
        }
        let Ok(js) = std::fs::read_to_string(p.join("building.json")) else { continue };
        let b: serde_json::Value = serde_json::from_str(&js).unwrap();
        for lvl in 0..b["levels"].as_u64().unwrap_or(1) {
            let Ok(d) = load(&p.join(format!("plan-level{}.dxf", lvl + 1))) else { continue };
            let name = format!("{} L{}", p.file_name().unwrap().to_string_lossy(), lvl + 1);
            one_plan(&name, &d, &b, lvl, verbose, &mut sum);
        }
    }
    eprintln!(
        "HOUSES plans {} unit {} size {} | wall want {:.1} hit {:.1} got {:.1} right {:.1} | door {} {} {} | glass {} {} {} | extra {} | perfect {} | room {} {} {} {}",
        sum.plans, sum.unit, sum.size, sum.want, sum.hit, sum.got, sum.right, sum.door[0], sum.door[1], sum.door[2], sum.glass[0], sum.glass[1], sum.glass[2], sum.extra, sum.perfect, sum.room[0], sum.room[1], sum.room[2], sum.room[3]
    );
}

fn one_plan(name: &str, d: &CadDrawing, b: &serde_json::Value, lvl: u64, verbose: bool, sum: &mut Sum) {
    let mm = d.unit.mm;
    let raw = |i: usize| d.layers[d.prims[i].layer as usize].name.as_str();
    let on = |v: &&serde_json::Value| v["level"].as_u64() == Some(lvl);
    let mut ids: HashMap<String, usize> = HashMap::new();
    let mut truth: Vec<WallLine> = vec![];
    for w in b["walls"].as_array().unwrap().iter().filter(on) {
        let m = |k: &str| num(&w[k]) * 1000.0;
        ids.insert(w["id"].as_str().unwrap_or("").to_string(), truth.len());
        truth.push(WallLine { a: [m("x1"), m("y1")], b: [m("x2"), m("y2")], t: m("thickness") });
    }
    truth.iter().for_each(|w| assert!(w.len() > 1.0, "{name}: empty wall"));
    // outer size
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for w in &truth {
        let l = w.len();
        let h = [(w.b[1] - w.a[1]).abs() / l * w.t * 0.5, (w.b[0] - w.a[0]).abs() / l * w.t * 0.5];
        for q in [w.a, w.b] {
            for x in 0..2 {
                lo[x] = f64::min(lo[x], q[x] - h[x]);
                hi[x] = f64::max(hi[x], q[x] + h[x]);
            }
        }
    }
    let pts: Vec<V> = d.prims.iter().enumerate().filter(|(i, _)| raw(*i) == "A-WALL").flat_map(|(_, q)| q.pts.iter().map(|p| [p[0] * mm, p[1] * mm])).collect();
    let (glo, ghi) = bounds(&pts);
    sum.plans += 1;
    sum.unit += d.unit.from_file as usize;
    let size_ok = (0..2).all(|x| (glo[x] - lo[x]).abs() < 15.0 && (ghi[x] - hi[x]).abs() < 15.0);
    sum.size += size_ok as usize;

    let found: Found = walls::find(d, mm, &|i| raw(i) == "A-WALL", &|i| layer_role(raw(i)) != LayerRole::Note);
    let dir = |w: &WallLine| [(w.b[0] - w.a[0]) / w.len(), (w.b[1] - w.a[1]) / w.len()];
    let mut miss: Vec<String> = vec![];
    let (mut want, mut hit, mut got, mut right) = (0usize, 0usize, 0usize, 0usize);
    for (k, w) in truth.iter().enumerate() {
        let u = dir(w);
        let q = samples_along(w, &truth);
        let ok = q.iter().filter(|p| found.walls.iter().any(|f| (f.t - w.t).abs() < 30.0 && on_line(**p, f, u, 30.0, 15.0))).count();
        want += q.len();
        hit += ok;
        if ok < q.len() {
            let first = q.iter().find(|p| !found.walls.iter().any(|f| (f.t - w.t).abs() < 30.0 && on_line(**p, f, u, 30.0, 15.0))).unwrap();
            miss.push(format!("wall {k} t{:.0} {:.0},{:.0}-{:.0},{:.0} lacks {} mm from {:.0},{:.0}", w.t, w.a[0], w.a[1], w.b[0], w.b[1], (q.len() - ok) * 25, first[0], first[1]));
        }
    }
    for f in found.walls.iter().filter(|f| f.len() > 1.0) {
        let u = dir(f);
        let q = samples_along(f, &truth);
        // centre lines run on into corners, up to half a wall further than the description's
        let ok = q.iter().filter(|p| truth.iter().any(|w| (f.t - w.t).abs() < 30.0 && on_line(**p, w, u, 30.0, 165.0))).count();
        got += q.len();
        right += ok;
        if ok < q.len() {
            miss.push(format!("extra wall t{:.0} {:.0},{:.0}-{:.0},{:.0}: {} mm", f.t, f.a[0], f.a[1], f.b[0], f.b[1], (q.len() - ok) * 25));
        }
    }
    // openings: centre and width
    let holes: Vec<(V, f64, Opening)> = found
        .holes
        .iter()
        .map(|h| {
            let w = &found.walls[h.wall];
            let u = dir(w);
            ([w.a[0] + u[0] * h.d, w.a[1] + u[1] * h.d], h.w, h.kind)
        })
        .collect();
    let mut taken = vec![false; holes.len()];
    let (mut n, mut placed) = (0, 0);
    for o in b["openings"].as_array().unwrap().iter().filter(on) {
        let Some(&wi) = o["wall"].as_str().and_then(|w| ids.get(w)) else { continue };
        let w = &truth[wi];
        let u = dir(w);
        let (off, wide) = (num(&o["offset"]) * 1000.0, num(&o["width"]) * 1000.0);
        let c = [w.a[0] + u[0] * off, w.a[1] + u[1] * off];
        let kind = o["kind"].as_str().unwrap_or("");
        if !kind.contains("door") && kind != "window" {
            miss.push(format!("(other opening {kind} {wide:.0} at {:.0},{:.0})", c[0], c[1]));
            continue;
        }
        // sliding glass doors are drawn exactly like windows
        let glass = matches!(kind, "window" | "patio_door");
        let cnt = if glass { &mut sum.glass } else { &mut sum.door };
        cnt[0] += 1;
        n += 1;
        let m = (0..holes.len()).find(|i| !taken[*i] && (holes[*i].0[0] - c[0]).hypot(holes[*i].0[1] - c[1]) < 60.0 && (holes[*i].1 - wide).abs() < 60.0);
        match m {
            Some(i) => {
                taken[i] = true;
                cnt[1] += 1;
                if (holes[i].2 == Opening::Window) == glass {
                    cnt[2] += 1;
                    placed += 1;
                } else {
                    miss.push(format!("{kind} {wide:.0} at {:.0},{:.0} read as {:?}", c[0], c[1], holes[i].2));
                }
            }
            None => {
                let near = holes.iter().map(|h| ((h.0[0] - c[0]).hypot(h.0[1] - c[1]), h)).min_by(|a, b| a.0.total_cmp(&b.0));
                miss.push(format!(
                    "{kind} {wide:.0} at {:.0},{:.0} not found{}",
                    c[0],
                    c[1],
                    near.filter(|x| x.0 < 1500.0).map_or(String::new(), |x| format!(" (nearest {:?} {:.0} at {:.0},{:.0})", x.1 .2, x.1 .1, x.1 .0[0], x.1 .0[1]))
                ));
            }
        }
    }
    let extra = taken.iter().filter(|t| !**t).count();
    for (i, _) in taken.iter().enumerate().filter(|(_, t)| !**t) {
        miss.push(format!("extra {:?} {:.0} at {:.0},{:.0}", holes[i].2, holes[i].1, holes[i].0[0], holes[i].0[1]));
    }
    // rooms: those the description itself lists walls for on every side
    let walls: Vec<(V, V, f64)> = found.walls.iter().map(|w| (w.a, w.b, w.t)).collect();
    let rooms = crate::convert::plan_rooms(&walls, &crate::convert::room_names(d, mm), false);
    for r in b["rooms"].as_array().unwrap().iter().filter(on).filter(|r| r["outdoor"].as_bool() != Some(true)) {
        let around: f64 = b["walls"].as_array().unwrap().iter().filter(on).filter(|w| w["rooms"].as_array().map_or(false, |v| v.contains(&r["id"]))).filter_map(|w| ids.get(w["id"].as_str()?)).map(|i| truth[*i].len()).sum();
        let m = |q: &str, k: &str| num(&r[q][k]) * 1000.0;
        if around < 2.0 * (m("cell", "w") + m("cell", "h")) * 0.97 {
            continue;
        }
        sum.room[0] += 1;
        let (lo, hi) = ([m("net", "x"), m("net", "y")], [m("net", "x") + m("net", "w"), m("net", "y") + m("net", "h")]);
        let near = |a: V, b: V| (a[0] - b[0]).hypot(a[1] - b[1]) < 40.0;
        let name = r["name"].as_str().unwrap_or("");
        match rooms.iter().find(|q| near(q.lo, lo) && near(q.hi, hi)) {
            Some(q) => {
                sum.room[1] += 1;
                let said = q.name.clone().unwrap_or_default();
                if said.eq_ignore_ascii_case(name) {
                    sum.room[2] += 1;
                } else {
                    miss.push(format!("room {name}: named {said:?}"));
                }
            }
            None => {
                let c = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
                let got = rooms.iter().find(|q| c[0] > q.lo[0] && c[0] < q.hi[0] && c[1] > q.lo[1] && c[1] < q.hi[1]);
                let got = got.map_or("nothing".into(), |q| format!("{:?} {:.0}x{:.0}, sides off by {:.0} {:.0} {:.0} {:.0}", q.name, q.hi[0] - q.lo[0], q.hi[1] - q.lo[1], q.lo[0] - lo[0], q.lo[1] - lo[1], q.hi[0] - hi[0], q.hi[1] - hi[1]));
                miss.push(format!("room {name} {:.0}x{:.0} at {:.0},{:.0} not found: {got}", hi[0] - lo[0], hi[1] - lo[1], lo[0], lo[1]));
            }
        }
    }
    // rooms made up by us: neither a described room nor an open space with a name in it
    let all: Vec<(V, V)> = b["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .filter(on)
        .map(|r| {
            let m = |k: &str| num(&r["net"][k]) * 1000.0;
            ([m("x"), m("y")], [m("x") + m("w"), m("y") + m("h")])
        })
        .collect();
    for q in rooms.iter().filter(|q| q.name.is_none()) {
        let c = [(q.lo[0] + q.hi[0]) * 0.5, (q.lo[1] + q.hi[1]) * 0.5];
        if !all.iter().any(|r| c[0] > r.0[0] && c[0] < r.1[0] && c[1] > r.0[1] && c[1] < r.1[1]) {
            sum.room[3] += 1;
            miss.push(format!("made up a room {:.0}x{:.0} at {:.0},{:.0}", q.hi[0] - q.lo[0], q.hi[1] - q.lo[1], q.lo[0], q.lo[1]));
        }
    }
    sum.extra += extra;
    sum.want += want as f64 * 0.025;
    sum.hit += hit as f64 * 0.025;
    sum.got += got as f64 * 0.025;
    sum.right += right as f64 * 0.025;
    let perfect = size_ok && want - hit <= 4 && got - right <= 4 && placed == n && extra == 0;
    sum.perfect += perfect as usize;
    if verbose && !(perfect && miss.is_empty()) {
        eprintln!("PLAN {name}: size {size_ok}, walls {hit}/{want} found, {right}/{got} right, openings {placed}/{n}");
        for m in miss {
            eprintln!("   {m}");
        }
    }
}
