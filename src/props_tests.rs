//! 2e 0: property tests with fixed seeds. Each looks at one property over many inputs
//! instead of one case at a time: 1 the order of the storey list, 2 the order storeys
//! were built in, 3 what is scored (a record or not, one storey or the building) against
//! a slow count of the pairs that really overlap.

use crate::autobim::{run_autonomous_bim_loop, AutoBimConfig, RunRecord};
use crate::bimcheck::{BimCheckConfig, BimScorecard, DefectSeverity, GateInput};
use crate::model::{p2, DuctSys, EquipType, Kind, Level, PipeSys, Project, P2};
use std::collections::BTreeMap;

/// xorshift64*, fixed seeds.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn f(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (self.next() % 10_000) as f32 / 10_000.0 * (hi - lo)
    }
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = self.below(i + 1);
            v.swap(i, j);
        }
    }
}

fn offline() -> AutoBimConfig {
    AutoBimConfig { offline_mode: true, ..AutoBimConfig::default() }
}

/// An empty model with these storeys `(name, floor, height)` listed in `order`.
fn storeys(spec: &[(&str, f32, f32)], order: &[usize]) -> Project {
    let mut p = Project::blank();
    p.levels = order.iter().map(|&i| Level { name: spec[i].0.into(), elev: spec[i].1, height: spec[i].2 }).collect();
    p.make_default_views();
    p
}

fn run(p: &Project, json: &str, current: bool) -> crate::autobim::AutoBimResult {
    let mut rb = crate::brief::parse_brief_bytes(json.as_bytes()).unwrap();
    if current {
        rb.base = Some(crate::brief::BriefBase::Current);
    }
    run_autonomous_bim_loop(p, &rb, &offline(), None)
}

fn lowest(p: &Project) -> usize {
    p.levels_by_height()[0]
}

/// The riser stubs of a model: (storey key, system, out point, DN).
fn risers(p: &Project, key: &dyn Fn(usize) -> String) -> Vec<String> {
    let mut v: Vec<String> = p
        .elements
        .iter()
        .filter(|e| e.note.starts_with("RISER "))
        .filter_map(|e| match &e.kind {
            Kind::Pipe { dia, sys, .. } => {
                let out = e.note.split_whitespace().find_map(|t| t.strip_prefix("OUT=")).unwrap_or("");
                Some(format!("{} {:?} {} DN{:.0}", key(e.level), sys, out, dia))
            }
            _ => None,
        })
        .collect();
    v.sort();
    v
}

/// What a scored model says, storeys written by `key`.
fn sig(p: &Project, card: &BimScorecard, key: &dyn Fn(usize) -> String, names: bool) -> Vec<String> {
    let mut out = vec![format!("판정 {:?}", card.verdict), format!("점수 {:.1}", card.total_score)];
    let mut crit: Vec<String> = card.defects.iter().filter(|d| d.severity == DefectSeverity::Critical).map(|d| format!("심각 {} {}", d.code, key(d.level))).collect();
    crit.sort();
    out.extend(crit);
    out.extend(risers(p, key));
    if names {
        let mut n: Vec<String> = p
            .elements
            .iter()
            .filter_map(|e| match &e.kind {
                Kind::Equip { name, .. } | Kind::Panel { name, .. } => Some(format!("이름 {} {name}", key(e.level))),
                Kind::Room { name, .. } => Some(format!("실 {} {name}", key(e.level))),
                _ => None,
            })
            .collect();
        n.sort();
        out.extend(n);
        let est=crate::kestimate::compute_korean_estimate(p,&Default::default());
        out.push(format!("견적 {:.0}",est.summary.grand_total));
        let mut lines=est.lines.iter().map(|l|format!("{} {} {:.3} {:.0}",l.code,l.spec,l.qty,l.total_amt)).collect::<Vec<_>>();
        lines.sort();
        out.extend(lines);
        let schedule=crate::kestimate::build_project_4d_schedule(p);
        assert!(!schedule.tasks.is_empty());
        for t in schedule.tasks {
            out.push(format!("공정 {} {} {} {:.1}",key(t.level),t.order,t.trade_code,t.start_day));
        }
        let pdf=crate::pdfplot::export_project_pdf(p,&Default::default());
        let pdf=String::from_utf8_lossy(&pdf);
        let diagram=pdf.split("MEP VERTICAL RISER DIAGRAM").nth(1).unwrap();
        let mut datums=Vec::new();
        for l in 0..p.levels.len() {
            let name=key(l);
            let pos=diagram.find(&format!("({name}) Tj")).expect("storey on diagram");
            datums.push((pos,name));
        }
        datums.sort();
        out.extend(datums.into_iter().map(|(_,n)|format!("계통도 {n}")));
    }
    out
}

fn diff(a: &[String], b: &[String]) -> String {
    let only_a: Vec<&String> = a.iter().filter(|x| !b.contains(x)).take(6).collect();
    let only_b: Vec<&String> = b.iter().filter(|x| !a.contains(x)).take(6).collect();
    format!("기준에만 {only_a:?} / 이쪽에만 {only_b:?}")
}

/// 2e 0.1: the order of the storey list does not change what a run, `RISER`, `SHAFT`,
/// the next storey's name or `BIMCHECK` gives, written by storey name.
#[test]
fn storey_list_order_does_not_matter() {
    let mut rng = Rng(0x2e01);
    let specs: [&[(&str, f32, f32)]; 2] = [&[("1F", 0.0, 3900.0), ("2F", 3900.0, 3900.0), ("3F", 7800.0, 3900.0)], &[("B1", -3900.0, 3900.0), ("1F", 0.0, 3900.0), ("2F", 3900.0, 3900.0), ("3F", 7800.0, 3900.0)]];
    let mut bad: Vec<String> = Vec::new();
    for spec in specs {
        let n = spec.len();
        let mut orders: Vec<Vec<usize>> = Vec::new();
        for _ in 0..4 {
            let mut o: Vec<usize> = (0..n).collect();
            rng.shuffle(&mut o);
            orders.push(o);
        }
        let mut base: Option<(Vec<String>, Vec<usize>)> = None;
        for order in std::iter::once((0..n).collect::<Vec<usize>>()).chain(orders) {
            let p = storeys(spec, &order);
            let name = |l: usize| p.levels.get(l).map_or(format!("#{l}"), |x| x.name.clone());
            let mut s: Vec<String> = Vec::new();
            // a run of every storey from the lowest
            let res = run(&p, &format!(r#"{{"level":{},"levels":{n},"floor_height_mm":3900}}"#, lowest(&p)), true);
            let q = &res.project;
            let qname = |l: usize| q.levels.get(l).map_or(format!("#{l}"), |x| x.name.clone());
            s.extend(sig(q, &res.scorecard, &qname, true));
            // RISER from the lowest storey with no `to`, and to the top one
            let top = *p.levels_by_height().last().unwrap();
            for (what, script) in [("RISER", "RISER at=(1000,1000) kind=PIPE sys=fire".to_string()), ("RISER to=맨 위층", format!("RISER at=(2000,1000) kind=PIPE sys=fire to={top}")), ("SHAFT", "SHAFT pos=(3000,1000)".to_string())] {
                let pv = crate::planscript::preview_script_with(&p, lowest(&p), &script, None);
                let mut on: Vec<String> = pv.proj.elements.iter().map(|e| format!("{what}: {} {}", name(e.level), e.note)).collect();
                on.extend(pv.outcomes.iter().map(|o| format!("{what}: {}", o.message)));
                on.sort();
                on.dedup();
                s.extend(on);
            }
            s.push(format!("다음 층 {} {}", p.next_level_name(), p.next_level_elev()));
            let new=crate::planscript::preview_script(&p,lowest(&p),"LEVEL \"RF\" h=3900").proj;
            assert_eq!(new.levels.len(),p.levels.len()+1);
            for i in new.levels_by_height() {
                s.push(format!("LEVEL {} {:.0}",new.level_name(i),new.levels[i].elev));
            }
            match &base {
                None => base = Some((s, order.clone())),
                Some((b, bo)) => {
                    if *b != s {
                        bad.push(format!("{:?} vs {:?}: {}", order.iter().map(|&i| spec[i].0).collect::<Vec<_>>(), bo.iter().map(|&i| spec[i].0).collect::<Vec<_>>(), diff(b, &s)));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "층 목록 순서에 따라 다름 {}건:\n{}", bad.len(), bad.join("\n"));
}

/// The riser loads of a model by storey rank: what the riser function counted.
fn riser_loads(p: &Project) -> Vec<String> {
    let order = p.levels_by_height();
    let rank = |l: usize| order.iter().position(|&x| x == l).unwrap_or(99);
    let mut v: Vec<String> = crate::mepnet::riser_groups(p)
        .iter()
        .flat_map(|g| g.stubs.iter().map(move |s| (g, s)))
        .map(|(g, s)| format!("{} {} ({:.0},{:.0}) 부하 {:.1} 지나는 부하 {:.1} {:?}", rank(s.level), g.class.label(), g.at.x, g.at.y, s.own, s.carried, g.flow))
        .collect();
    v.sort();
    v
}

/// 2e 0.2: a building made at once, storey by storey, with one storey cleared and made
/// again, or with its lowest storey added later gives the same riser sizes, loads,
/// criticals and verdict (storeys by their place from the bottom).
#[test]
fn build_order_does_not_matter() {
    let rank_of = |p: &Project| {
        let o = p.levels_by_height();
        move |l: usize| format!("{}번째 층", o.iter().position(|&x| x == l).map_or(99, |i| i + 1))
    };
    // Compare the score separately: the placement of a drain can block a riser.
    let made = |p: &Project, card: &BimScorecard| {
        // 2f 2.2: RISER_BLOCKED left by placement where a drain riser now goes up is 3차 3.9
        let mut s: Vec<String> = sig(p, card, &rank_of(p), false).into_iter().filter(|x| !x.starts_with("점수 ") && !x.contains("RISER_BLOCKED")).collect();
        if card.defects.iter().any(|d| d.code == "RISER_BLOCKED") {
            s.retain(|x| !x.starts_with("판정 "));
        }
        s.extend(riser_loads(p).into_iter().map(|x| x.replace(" Up", " 아래에서").replace(" Down", " 아래로")));
        s
    };
    let three = r#"{"levels":3,"floor_height_mm":3900}"#;
    let one = |l: usize| format!(r#"{{"level":{l},"floor_height_mm":3900}}"#);
    let blank = storeys(&[("1F", 0.0, 3900.0)], &[0]);
    // at once
    let at_once = run(&blank, three, false);
    let base = made(&at_once.project, &at_once.scorecard);
    let mut cases: Vec<(&str, Project, BimScorecard)> = Vec::new();
    // storey by storey, from the top down: a storey made later under one there carries
    // it (from the bottom up the storeys there before are too small: real, and not
    // changed by a later run; see the riser load table of the report)
    let mut p = blank.clone();
    let mut rec: Option<RunRecord> = None;
    for (k, l) in [2usize, 1, 0].into_iter().enumerate() {
        let r = run(&p, &one(l), k > 0);
        rec = Some(RunRecord::of(&r, None, &BimCheckConfig::default()).finish());
        p = r.project;
    }
    cases.push(("한 층씩", p.clone(), rec.clone().unwrap().scorecard));
    // 2f 2.2: from the bottom up, the risers made before grow with each storey
    let mut p = blank.clone();
    let mut rec: Option<RunRecord> = None;
    for (k, l) in [0usize, 1, 2].into_iter().enumerate() {
        let r = run(&p, &one(l), k > 0);
        rec = Some(RunRecord::of(&r, None, &BimCheckConfig::default()).finish());
        p = r.project;
    }
    cases.push(("아래에서 위로", p.clone(), rec.clone().unwrap().scorecard));
    // the middle storey cleared and made again
    let mut p = at_once.project.clone();
    p.elements.retain(|e| e.level != 1);
    let r = run(&p, &one(1), true);
    let rec2 = RunRecord::of(&r, None, &BimCheckConfig::default()).finish();
    cases.push(("2층 다시", r.project.clone(), rec2.scorecard));
    // the lowest storey later: two storeys, then a basement under them
    let two = run(&blank, r#"{"levels":2,"floor_height_mm":3900}"#, false);
    let mut p = two.project.clone();
    p.levels.push(Level { name: "B1".into(), elev: -3900.0, height: 3900.0 });
    p.make_default_views();
    let r = run(&p, &one(2), true);
    let rec3 = RunRecord::of(&r, None, &BimCheckConfig::default()).finish();
    cases.push(("지하층 나중", r.project.clone(), rec3.scorecard));
    let mut bad = Vec::new();
    for (what, p, card) in &cases {
        let s = made(p, card);
        assert_eq!(card.check("IFC_RT").unwrap().score, 5.);
        let expected=100.;
        assert!((card.total_score-expected).abs()<0.01 && (at_once.scorecard.total_score-100.).abs()<0.01,"{what} {}",card.total_score);
        let mut base = base.clone();
        if !s.iter().any(|x| x.starts_with("판정 ")) {
            base.retain(|x| !x.starts_with("판정 "));
        }
        if s != base {
            bad.push(format!("{what}: {}", diff(&base, &s)));
        }
    }
    let once=run(&blank,r#"{"preset":"ward","levels":3,"floor_height_mm":3900}"#,false);
    assert!(once.built);
    for order in [[0,1,2],[2,1,0]] {
        let mut p=blank.clone();
        for (i,l) in order.into_iter().enumerate() {
            let r=run(&p,&format!(r#"{{"preset":"ward","level":{l},"floor_height_mm":3900}}"#),i>0);
            assert!(r.built);
            if i==2 {
                let problems=|c:&BimScorecard| {
                    let mut v=c.defects.iter().filter(|d|d.severity==DefectSeverity::Critical && d.code!="RISER_BLOCKED").map(|d|(d.code.clone(),d.level)).collect::<Vec<_>>();
                    v.sort(); v
                };
                assert_eq!(problems(&r.scorecard),problems(&once.scorecard));
                assert_eq!(riser_loads(&r.project),riser_loads(&once.project));
                let expected=100.;
                assert!((r.scorecard.total_score-expected).abs()<0.01 && (once.scorecard.total_score-100.).abs()<0.01,"{order:?} {} {}", r.scorecard.total_score, once.scorecard.total_score);
            }
            p=r.project;
        }
    }
    assert!(bad.is_empty(), "만든 순서에 따라 다름 {}건:\n{}", bad.len(), bad.join("\n"));
}

/// A body for the slow count: plan corners, absolute heights, its kind.
#[derive(Clone, Debug)]
struct Slow {
    id: u64,
    level: usize,
    corners: [P2; 4],
    z: (f32, f32),
    cat: u8, // 0 piece, 1 fixture, 2 equipment or panel, 3 column
    sys: String,
    ends: Option<(P2, P2)>,
}

fn rect(c: P2, w: f32, d: f32, rot: f32) -> [P2; 4] {
    let (s, k) = rot.sin_cos();
    let ax = p2(k, s) * (w * 0.5);
    let ay = p2(-s, k) * (d * 0.5);
    [c - ax - ay, c + ax - ay, c + ax + ay, c - ax + ay]
}

fn band(a: P2, b: P2, w: f32) -> [P2; 4] {
    let n = (b - a).norm().perp() * (w * 0.5);
    [a - n, b - n, b + n, a + n]
}

fn slow_of(p: &Project, e: &crate::model::Element) -> Option<Slow> {
    let elev = p.levels.get(e.level).map_or(0.0, |l| l.elev);
    let s = |corners, z0: f32, z1: f32, cat, sys: String, ends| Some(Slow { id: e.id, level: e.level, corners, z: (elev + z0, elev + z1), cat, sys, ends });
    match &e.kind {
        Kind::Duct { a, b, w, h, z, sys } => s(band(*a, *b, *w), z - h * 0.5, z + h * 0.5, 0, format!("duct {sys:?}"), Some((*a, *b))),
        Kind::Tray { a, b, w, h, z, .. } => s(band(*a, *b, *w), z - h * 0.5, z + h * 0.5, 0, "tray".into(), Some((*a, *b))),
        Kind::Pipe { a, b, dia, z, sys } => {
            let od = crate::mepdim::steel_width(*dia);
            s(band(*a, *b, od), z - od * 0.5, z + od * 0.5, 0, format!("pipe {sys:?}"), Some((*a, *b)))
        }
        Kind::Column { p: c, w, d, h } => s(rect(*c, *w, *d, 0.0), 0.0, *h, 3, String::new(), None),
        Kind::Equip { p: c, w, d, h, rot, et, .. } => s(rect(*c, *w, *d, *rot), et.base(), et.base() + h, 2, format!("{et:?}"), None),
        Kind::Panel { p: c, w, d, h, rot, .. } => s(rect(*c, *w, *d, *rot), 200.0, 200.0 + h, 2, "panel".into(), None),
        Kind::Terminal { p: c, size, z, .. } => s(rect(*c, *size, *size, 0.0), *z, z + 60.0, 1, String::new(), None),
        Kind::Light { p: c, w, d, z, rot } => s(rect(*c, *w, *d, *rot), z - 70.0, *z, 1, String::new(), None),
        Kind::Sprinkler { p: c, z } => s(rect(*c, 90.0, 90.0, 0.0), *z, z + 120.0, 1, String::new(), None),
        _ => None,
    }
}

/// Overlap depth of two convex quads along the separating axes (negative: apart).
fn sat(a: &[P2; 4], b: &[P2; 4]) -> f32 {
    let mut depth = f32::INFINITY;
    for q in [a, b] {
        for i in 0..2 {
            let ax = (q[i + 1] - q[i]).norm();
            let span = |c: &[P2; 4]| c.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| (lo.min(p.dot(ax)), hi.max(p.dot(ax))));
            let ((a0, a1), (b0, b1)) = (span(a), span(b));
            depth = depth.min(a1.min(b1) - a0.max(b0));
        }
    }
    depth
}

/// Is this pair one the 2e 3.1 table counts: `Some(true)` must be found, `Some(false)`
/// must not, `None` either way (joined pieces of one system, a piece ending in the
/// equipment it serves, a touch within the tolerance band).
fn slow_pair(x: &Slow, y: &Slow) -> Option<bool> {
    let dz = x.z.1.min(y.z.1) - x.z.0.max(y.z.0);
    let dp = sat(&x.corners, &y.corners);
    let depth = dz.min(dp);
    if depth < 5.0 {
        return Some(false);
    }
    if depth < 15.0 {
        return None;
    }
    let (a, b) = if x.cat <= y.cat { (x, y) } else { (y, x) };
    match (a.cat, b.cat) {
        (0, 0) if a.sys == b.sys => None,
        (0, 0) => Some(true),
        (0, 1) => (a.level != b.level).then_some(true).or(None),
        (0, 2) => {
            // a piece of its storey and of a service it takes that ends inside the
            // equipment may be its own connection (a duct only at an air handler or fan)
            let (e0, e1) = a.ends.unwrap();
            let inside = |p: P2| sat(&rect(p, 1.0, 1.0, 0.0), &b.corners) > -10.0;
            let takes = match (a.sys.split(' ').next(), b.sys.as_str()) {
                (Some("duct"), "panel") | (Some("pipe"), "panel") => false,
                (Some("duct"), et) => matches!(et, "Ahu" | "Fcu" | "Fan") || et.starts_with("Custom"),
                _ => true,
            };
            if a.level == b.level && takes && (inside(e0) || inside(e1)) {
                None
            } else {
                Some(true)
            }
        }
        (0, 3) | (1, 2) | (1, 3) | (2, 2) | (2, 3) => Some(true),
        _ => Some(false),
    }
}

/// A scene of random pieces, fixtures, equipment and columns on two storeys, some tall
/// enough or low enough to reach the other storey.
fn scene(rng: &mut Rng, arch_only: bool) -> Project {
    let mut p = storeys(&[("1F", 0.0, 3900.0), ("2F", 3900.0, 3900.0)], &[0, 1]);
    let pt = |rng: &mut Rng| p2(rng.f(0.0, 9000.0), rng.f(0.0, 7000.0));
    for _ in 0..14 {
        let l = rng.below(2);
        let a = pt(rng);
        let len = rng.f(800.0, 4000.0);
        let b = if rng.below(2) == 0 { p2(a.x + len, a.y) } else { p2(a.x, a.y + len) };
        let z = if rng.below(4) == 0 { rng.f(-150.0, 300.0) } else { rng.f(2500.0, 3800.0) };
        let k = match rng.below(6) {
            0 => Kind::Duct { a, b, w: 500.0, h: 300.0, z, sys: DuctSys::Supply },
            1 => Kind::Duct { a, b, w: 400.0, h: 300.0, z, sys: DuctSys::Return },
            2 => Kind::Tray { a, b, w: 300.0, h: 100.0, z, sys: crate::model::TraySys::Power },
            3 => Kind::Pipe { a, b, dia: 100.0, z, sys: PipeSys::Fire },
            4 => Kind::Pipe { a, b, dia: 80.0, z, sys: PipeSys::HwSupply },
            _ => Kind::Pipe { a, b, dia: 50.0, z, sys: PipeSys::ColdWater },
        };
        p.add(l, k);
    }
    for _ in 0..9 {
        let l = rng.below(2);
        let c = pt(rng);
        let k = match rng.below(6) {
            0 => Kind::Column { p: c, w: 600.0, d: 600.0, h: if rng.below(3) == 0 { 4500.0 } else { 3900.0 } },
            1 => Kind::Equip { p: c, w: 1200.0, d: 800.0, h: rng.f(1500.0, 4300.0), rot: rng.f(0.0, 1.5), et: EquipType::Ahu, name: "AHU".into() },
            2 => Kind::Panel { p: c, w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP".into() },
            3 => Kind::Terminal { p: c, size: 450.0, flow: 300.0, z: rng.f(2600.0, 3000.0), sys: DuctSys::Supply },
            4 => Kind::Light { p: c, w: 600.0, d: 600.0, z: rng.f(2700.0, 3000.0), rot: 0.0 },
            _ => Kind::Sprinkler { p: c, z: rng.f(2700.0, 3100.0) },
        };
        p.add(l, k);
    }
    // 2e 3 (checks-14): walls along some pieces (on their storey or rising from the one
    // below), some across, one at 45 degrees
    let pieces: Vec<(usize, P2, P2)> = p.elements.iter().filter_map(|e| match &e.kind {
        Kind::Duct { a, b, .. } | Kind::Tray { a, b, .. } | Kind::Pipe { a, b, .. } => Some((e.level, *a, *b)),
        _ => None,
    }).collect();
    for k in 0..4 {
        let (l, a, b) = pieces[rng.below(pieces.len())];
        let t = [150.0, 200.0, 250.0][rng.below(3)];
        let h = [2000.0, 3900.0, 7800.0][rng.below(3)];
        let wl = if h > 7000.0 { 0 } else { l };
        let off = rng.f(-350.0, 350.0);
        let along_x = (b.y - a.y).abs() < 1.0;
        let (wa, wb) = match (k % 2 == 0, along_x) {
            // along the piece, shifted across it
            (true, true) => (p2(a.x.min(b.x) + rng.f(-500.0, 500.0), a.y + off), p2(a.x.max(b.x) + rng.f(-500.0, 500.0), a.y + off)),
            (true, false) => (p2(a.x + off, a.y.min(b.y) + rng.f(-500.0, 500.0)), p2(a.x + off, a.y.max(b.y) + rng.f(-500.0, 500.0))),
            // square across its middle
            (false, true) => (p2((a.x + b.x) * 0.5, a.y - 2000.0), p2((a.x + b.x) * 0.5, a.y + 2000.0)),
            (false, false) => (p2(a.x - 2000.0, (a.y + b.y) * 0.5), p2(a.x + 2000.0, (a.y + b.y) * 0.5)),
        };
        p.add(wl, Kind::Wall { a: wa, b: wb, t, h, wt: crate::model::WallType::Int200 });
    }
    let c = pt(rng);
    p.add(0, Kind::Wall { a: c, b: c + p2(3000.0, 3000.0), t: 200.0, h: 7800.0, wt: crate::model::WallType::Int200 });
    // Independent stations beyond the random area. Split half the scenes so
    // the lower storey contains architecture alone.
    if arch_only {
        p.elements.retain(|e| e.level == 1 || matches!(e.kind, Kind::Wall { .. } | Kind::Column { .. }));
    }
    let at = |i: i32| p2(16000.0 + i as f32 * 5000.0, 0.0);
    let duct = |c: P2, z| Kind::Duct { a: c - p2(1000.0, 0.0), b: c + p2(1000.0, 0.0), w: 400.0, h: 300.0, z, sys: DuctSys::Supply };
    let equip = |c| Kind::Equip { p: c, w: 800.0, d: 800.0, h: 7800.0, rot: 0.0, et: EquipType::Pump, name: "P".into() };
    for i in 0..3 {
        p.add(0, Kind::Column { p: at(i), w: 600.0, d: 600.0, h: 7000.0 });
        if !arch_only {
            p.add(0, equip(at(i + 3)));
        }
    }
    for i in if arch_only { vec![0] } else { vec![0, 3] } {
        p.add(1, duct(at(i), 150.0));
        p.add(1, Kind::Sprinkler { p: at(i + 1), z: 100.0 });
        p.add(1, equip(at(i + 2)));
    }
    if !arch_only {
        // Equal system, ends meet in plan. Only the pair marked as stubs joins.
        for i in [6, 7] {
            let x = p.add(0, duct(at(i), 3890.0));
            let y = p.add(1, duct(at(i) + p2(1800.0, 0.0), 50.0));
            if i == 7 {
                for e in p.elements.iter_mut().filter(|e| e.id == x || e.id == y) {
                    e.note = "RISER ".into();
                }
            }
        }
        p.add(0, Kind::Pipe { a: at(8) - p2(500.0,0.0), b: at(8) + p2(500.0,0.0), dia: 100.0, z: 3890.0, sys: PipeSys::Fire });
        p.add(1, Kind::Sprinkler { p: at(8), z: 0.0 });
    }
    p
}

/// A run going along inside a wall as the 2e table counts it, by hand: pieces and walls
/// are along x or y here (or the wall at 45 degrees: a crossing). `None` near a limit.
fn slow_in_wall(p: &Project, run: &crate::model::Element, wall: &crate::model::Element) -> Option<bool> {
    let (Kind::Wall { a: wa, b: wb, t, h, .. }, Some(x)) = (&wall.kind, slow_of(p, run)) else { return Some(false) };
    let (ra, rb) = x.ends.unwrap();
    let w_elev = p.levels[wall.level].elev;
    let dz = x.z.1.min(w_elev + h) - x.z.0.max(w_elev);
    let wall_x = (wb.y - wa.y).abs() < 1.0;
    let wall_y = (wb.x - wa.x).abs() < 1.0;
    let run_x = (rb.y - ra.y).abs() < 1.0;
    if !(wall_x || wall_y) || run_x != wall_x {
        return Some(false);
    }
    // across and along, by the axes
    let (xs, ys): (Vec<f32>, Vec<f32>) = x.corners.iter().map(|c| (c.x, c.y)).unzip();
    let span = |v: &[f32]| (v.iter().copied().fold(f32::MAX, f32::min), v.iter().copied().fold(f32::MIN, f32::max));
    let ((rx0, rx1), (ry0, ry1)) = (span(&xs), span(&ys));
    let (wx0, wx1, wy0, wy1) = if wall_x { (wa.x.min(wb.x), wa.x.max(wb.x), wa.y - t * 0.5, wa.y + t * 0.5) } else { (wa.x - t * 0.5, wa.x + t * 0.5, wa.y.min(wb.y), wa.y.max(wb.y)) };
    let (across, along) = if wall_x { (ry1.min(wy1) - ry0.max(wy0), rx1.min(wx1) - rx0.max(wx0)) } else { (rx1.min(wx1) - rx0.max(wx0), ry1.min(wy1) - ry0.max(wy0)) };
    let limit = t + 300.0;
    if dz < 0.0 || across < 0.0 || along < limit - 5.0 {
        return Some(false);
    }
    if dz < 10.0 || across < 10.0 || along < limit + 5.0 {
        return None;
    }
    Some(true)
}

/// The pairs a scorecard calls hard clashes.
fn found_pairs(c: &BimScorecard) -> Vec<(u64, u64)> {
    let mut v: Vec<(u64, u64)> = c
        .defects
        .iter()
        .filter(|d| d.severity == DefectSeverity::Critical && d.code == "CLASH_HARD_3D" && d.element_ids.len() == 2)
        .map(|d| (d.element_ids[0].min(d.element_ids[1]), d.element_ids[0].max(d.element_ids[1])))
        .collect();
    v.sort();
    v.dedup();
    v
}

/// 2e 0.3: with a record or without, one storey or the building scored, two elements
/// that really overlap are the same pair counted the same way, as a slow count of every
/// pair says.
#[test]
fn every_scope_counts_the_real_overlaps() {
    let mut rng = Rng(0x2e03);
    let cfg = BimCheckConfig::default();
    let rb = crate::brief::parse_brief_bytes(br#"{"floor_height_mm":3900}"#).unwrap();
    let mut bad: Vec<String> = Vec::new();
    let mut real = 0usize;
    let mut walls = 0usize;
    let mut across = BTreeMap::new();
    for k in 0..30 {
        let p = scene(&mut rng, k % 2 == 0);
        let bodies: Vec<Slow> = p.elements.iter().filter_map(|e| slow_of(&p, e)).collect();
        let mut must: BTreeMap<(u64, u64), bool> = BTreeMap::new();
        for i in 0..bodies.len() {
            for j in i + 1..bodies.len() {
                let (a, b) = (&bodies[i], &bodies[j]);
                let expected = if a.cat == 0 && b.cat == 0 && a.sys == b.sys && a.level != b.level && a.corners[0].x >= 32000.0 && sat(&a.corners, &b.corners) > 15.0 {
                    Some(!p.get(a.id).unwrap().note.starts_with("RISER "))
                } else { slow_pair(a, b) };
                if let Some(v) = expected {
                    if v && a.level != b.level {
                        *across.entry((a.cat.min(b.cat), a.cat.max(b.cat))).or_insert(0usize) += 1;
                    }
                    must.insert((bodies[i].id.min(bodies[j].id), bodies[i].id.max(bodies[j].id)), v);
                }
            }
        }
        assert!(must.values().filter(|v| **v).count() <= 20);
        let mut in_wall: BTreeMap<(u64, u64), bool> = BTreeMap::new();
        for r in p.elements.iter().filter(|e| matches!(e.kind, Kind::Duct { .. } | Kind::Tray { .. } | Kind::Pipe { .. })) {
            for w in p.elements.iter().filter(|e| matches!(e.kind, Kind::Wall { .. })) {
                if let Some(v) = slow_in_wall(&p, r, w) {
                    in_wall.insert((r.id, w.id), v);
                }
            }
        }
        walls += in_wall.values().filter(|v| **v).count();
        real += must.values().filter(|v| **v).count();
        let scopes: Vec<(&str, BimScorecard)> = vec![
            ("기록 없음", crate::bimcheck::evaluate_gates(&GateInput::plain(&p, &cfg))),
            ("1F 실행 기록", crate::bimcheck::evaluate_gates(&GateInput { levels: Some((0..1).into()), brief: Some(&rb), ..GateInput::plain(&p, &cfg) })),
            ("2F 실행 기록", crate::bimcheck::evaluate_gates(&GateInput { levels: Some((1..2).into()), brief: Some(&rb), ..GateInput::plain(&p, &cfg) })),
        ];
        for (what, card) in &scopes {
            let got = found_pairs(card);
            assert_eq!(got, found_pairs(&scopes[0].1), "scene {k}, {what}");
            let got_wall: Vec<(u64, u64)> = card.defects.iter().filter(|d| d.code == "RUN_IN_WALL").map(|d| (d.element_ids[0], d.element_ids[1])).collect();
            for (pair, v) in &in_wall {
                if *v != got_wall.contains(pair) {
                    bad.push(format!("장면 {k} {what}: 벽 속 {pair:?} 느린 계산 {v}, 검사 {}", !v));
                }
            }
            let missed: Vec<String> = must.iter().filter(|(pair, v)| **v && !got.contains(pair)).map(|(pair, _)| format!("{pair:?}")).collect();
            let extra: Vec<String> = got.iter().filter(|pair| must.get(pair) == Some(&false)).map(|pair| format!("{pair:?}")).collect();
            if !missed.is_empty() || !extra.is_empty() {
                let label = |id: u64| p.get(id).map_or(String::new(), |e| format!("#{id} {} {:?}", p.level_name(e.level), std::mem::discriminant(&e.kind)));
                let first = missed.first().or(extra.first()).cloned().unwrap_or_default();
                let ids: Vec<u64> = first.trim_matches(|c| c == '(' || c == ')').split(", ").filter_map(|s| s.parse().ok()).collect();
                bad.push(format!("장면 {k} {what}: 빠짐 {missed:?}, 더 셈 {extra:?} (예: {})", ids.iter().map(|&i| label(i)).collect::<Vec<_>>().join(" / ")));
            }
        }
    }
    eprintln!("cross-storey {across:?}, total {real}, walls {walls}");
    for pair in [(0,0),(0,1),(0,2),(0,3),(1,2),(1,3),(2,2),(2,3)] {
        assert!(across.get(&pair).copied().unwrap_or(0) >= 10, "{pair:?}: {across:?}");
    }
    assert!(real > 20, "겹친 쌍이 너무 적음: {real}");
    assert!(walls >= 5, "벽 속 런이 너무 적음: {walls}");
    assert!(bad.is_empty(), "채점 범위에 따라 다르거나 실제와 다름 {}건:\n{}", bad.len(), bad.join("\n"));
}

// ---------------------------------------------------------------------------------
// 2f 0: the run record's properties.

/// A model and its record, changed the way the App changes them.
#[derive(Clone)]
struct Step {
    p: Project,
    rec: Option<RunRecord>,
}

impl Step {
    fn new(p: Project) -> Self {
        Step { p, rec: None }
    }
    /// A run: on the current model when there is a record, else a new model.
    fn run(&mut self, json: &str) -> crate::autobim::AutoBimResult {
        let r = run(&self.p, json, self.rec.is_some());
        assert!(r.built, "{json}: {:?}", r.issues);
        self.rec = Some(RunRecord::of(&r, None, &BimCheckConfig::default()).finish());
        self.p = r.project.clone();
        r
    }
    /// Delete storey `i` as the App does.
    fn delete(&mut self, i: usize) {
        self.p.remove_level(i);
        self.rec = self.rec.as_ref().and_then(|r| r.without_level(i));
    }
    fn clear(&mut self, l: usize) {
        self.p.elements.retain(|e| e.level != l);
    }
    /// The card the answer shows right after the last step.
    fn shown(&self) -> BimScorecard {
        match &self.rec {
            Some(r) if r.same_model(&self.p) => r.scorecard.clone(),
            r => crate::autobim::score_current(&self.p, r.as_ref()),
        }
    }
    fn now(&self) -> BimScorecard {
        crate::autobim::score_current(&self.p, self.rec.as_ref())
    }
}

/// Verdict, score and the criticals by storey.
fn verdict_sig(card: &BimScorecard) -> Vec<String> {
    let mut out = vec![format!("판정 {:?}", card.verdict), format!("점수 {:.1}", card.total_score)];
    let mut crit: Vec<String> = card.defects.iter().filter(|d| d.severity == DefectSeverity::Critical).map(|d| format!("심각 {} {}층", d.code, d.level + 1)).collect();
    crit.sort();
    out.extend(crit);
    out
}

/// 2f 0.1 (records-1, tests-1): right after a run, or a storey delete, the card
/// is the one after a grid line no item looks at, and after saving and opening again.
#[test]
fn the_card_right_after_is_the_card_later() {
    let briefs = [r#"{"budget_krw":90000000}"#, r#"{"include_tray":false}"#, r#"{"include_duct":false,"include_pipe":false}"#, r#"{"fire_supply_mpa":0.1}"#, r#"{"include_duct":false,"include_pipe":false,"ref_obstacles":[[[0,2000,2500],[24000,6000,7700]]]}"#, "{}", r#"{"budget_krw":160000000,"include_tray":false}"#];
    let mut rng = Rng(0x2f01);
    let mut bad: Vec<String> = Vec::new();
    let mut seen = [0usize; 5];
    for case in 0..8 {
        let mut s = Step::new(storeys(&[("1F", 0.0, 4000.0)], &[0]));
        let first = match case {
            0 => briefs[4],
            1 => r#"{"target_score":99}"#,
            2 => r#"{"preset":"ward"}"#,
            3 => briefs[3],
            _ => briefs[rng.below(briefs.len())],
        };
        let first = format!("{{\"levels\":2,{}", &first[1..]).replace(",}", "}");
        s.run(&first);
        let mut log = vec![first.clone()];
        for step in 0..3 {
            let n = s.p.levels.len();
            match (step, rng.below(4)) {
                (0, _) => {}
                (_, 0) if n > 1 => {
                    let i = rng.below(n);
                    s.delete(i);
                    log.push(format!("DEL {i}"));
                }
                (_, k) => {
                    let l = if k == 2 { n } else { rng.below(n) };
                    s.clear(l);
                    let b = briefs[rng.below(briefs.len())];
                    let j = format!("{{\"level\":{l},{}", &b[1..]).replace(",}", "}");
                    s.run(&j);
                    log.push(j);
                }
            }
            seen[0] += 1;
            seen[1] += usize::from(!s.p.run_table.building.ref_boxes.is_empty());
            seen[2] += usize::from(s.p.run_table.target().is_some_and(|x| x.given));
            seen[3] += usize::from(s.p.run_table.rows.iter().any(|x| x.preset.is_some()));
            seen[4] += usize::from(s.p.run_table.pressure().is_some_and(|x| x.given));
            let right = verdict_sig(&s.shown());
            let mut g = s.p.clone();
            let id = g.next_id;
            g.next_id += 1;
            g.elements.push(crate::model::Element { id, level: 0, kind: Kind::Grid { a: p2(-9000.0, -9000.0), b: p2(-9000.0, 30000.0), label: "Z".into() }, mark: String::new(), note: String::new() });
            let grid = verdict_sig(&crate::autobim::score_current(&g, s.rec.as_ref()));
            let text = serde_json::to_string(&s.p).unwrap();
            let back: Project = serde_json::from_str(&text).unwrap();
            let opened = verdict_sig(&crate::autobim::score_current(&back, None));
            if grid != right {
                bad.push(format!("경우 {case} {log:?}: 그리드 선 뒤 {}", diff(&right, &grid)));
            }
            if opened != right {
                bad.push(format!("경우 {case} {log:?}: 다시 연 뒤 {}", diff(&right, &opened)));
            }
        }
    }
    assert!(seen[0] >= 24 && seen[1..].iter().all(|&n| n>=1), "{seen:?}");
    assert!(bad.is_empty(), "{}건:\n{}", bad.len(), bad.join("\n"));
}

/// The MEP items as (code, basis, ratio).
fn mep_items(card: &BimScorecard, skip: &[&str]) -> Vec<String> {
    card.checks.iter().filter(|c| !skip.contains(&c.code.as_str())).map(|c| format!("{} {:?} {:.3}", c.code, c.basis, c.ratio)).collect()
}

/// 2f 0.2 (records-0, records-2, records-7, checks-3): an empty storey, one with walls
/// and a room only, or one drawn by hand does not change the other storeys' items or
/// criticals; a system a run left out changes only its storey.
#[test]
fn other_storeys_do_not_change_the_items() {
    let briefs = [r#"{"floor_height_mm":4000,"include_tray":false}"#, r#"{"floor_height_mm":4000,"include_duct":false}"#, r#"{"floor_height_mm":4000,"include_pipe":false}"#, r#"{"floor_height_mm":4000,"include_sleeves":false}"#, r#"{"preset":"remodel","floor_height_mm":4000}"#, r#"{"preset":"office","floor_height_mm":4000}"#];
    let crit_1f = |c: &BimScorecard| c.defects.iter().filter(|d| d.severity == DefectSeverity::Critical && d.level == 0).count();
    let mut bad: Vec<String> = Vec::new();
    let mut comparisons = 0;
    let mut mixed = 0;
    for b in briefs {
        let one = run(&storeys(&[("1F", 0.0, 4000.0)], &[0]), b, true);
        let base = one.scorecard.clone();
        // the verdict too, but not for a storey drawn by hand (its own faults count)
        let mut add = |what: &str, fill: &dyn Fn(&mut Project), skip: &[&str], same_verdict: bool| {
            let mut p = one.project.clone();
            p.levels.push(Level { name: "2F".into(), elev: 4000.0, height: 4000.0 });
            p.make_default_views();
            fill(&mut p);
            // the storey there before the run, and the storey added after it
            let before = run(&{
                let mut q = storeys(&[("1F", 0.0, 4000.0)], &[0]);
                q.levels.push(Level { name: "2F".into(), elev: 4000.0, height: 4000.0 });
                q.make_default_views();
                fill(&mut q);
                q
            }, b, true);
            let rec = RunRecord::of(&one, None, &BimCheckConfig::default());
            for (when, card) in [("실행 전에 있음", before.scorecard.clone()), ("실행 뒤 더함", rec.card_for(&p))] {
                comparisons += 1;
                let (x, y) = (mep_items(&base, skip), mep_items(&card, skip));
                if x != y || (same_verdict && base.verdict != card.verdict) || crit_1f(&base) != crit_1f(&card) {
                    bad.push(format!("{b} {what} ({when}): 판정 {:?} -> {:?}, 1층 심각 {} -> {}, {}", base.verdict, card.verdict, crit_1f(&base), crit_1f(&card), diff(&x, &y)));
                }
            }
        };
        add("빈 2층", &|_| {}, &[], true);
        add("건축만 있는 2층", &|p| hand_storey(p, 1, false), &["ARCH_GEOM", "BUDGET", "IFC_RT", "KEC"], true);
        add("손으로 그린 2층 (소화만)", &|p| hand_storey(p, 1, true), &["ARCH_GEOM", "BUDGET", "IFC_RT", "KEC", "NFPC", "COVERAGE", "CONN", "CLASH", "BWO"], false);
        let two = run(&one.project, r#"{"level":1,"floor_height_mm":4000,"include_tray":false,"include_pipe":false}"#, true);
        assert!(two.built);
        let t = &two.project.run_table;
        // Growing the risers updates only their saved geometry.
        let mut row=t.row(0).unwrap().clone();
        row.risers=one.project.run_table.row(0).unwrap().risers.clone();
        assert_eq!(&row,one.project.run_table.row(0).unwrap());
        assert!(t.row(0).unwrap().risers.iter().all(|r|r.unchanged(two.project.get(r.id).unwrap())));
        assert!(!t.row(1).unwrap().include_pipe && !t.row(1).unwrap().include_tray);
        mixed += 1;
    }
    assert!(mixed >= 6 && comparisons >= 36);
    assert!(bad.is_empty(), "{}건:\n{}", bad.len(), bad.join("\n"));
}

/// Walls and a parking room on storey `l`, with a fire pipe and three heads if `fire`.
fn hand_storey(p: &mut Project, l: usize, fire: bool) {
    let put = |p: &mut Project, kind: Kind| {
        p.add(l, kind);
    };
    for (a, b) in [((0.0, 0.0), (6000.0, 0.0)), ((6000.0, 0.0), (6000.0, 3000.0)), ((6000.0, 3000.0), (0.0, 3000.0)), ((0.0, 3000.0), (0.0, 0.0))] {
        put(p, Kind::Wall { a: p2(a.0, a.1), b: p2(b.0, b.1), t: 200.0, h: 4000.0, wt: crate::model::WallType::Int200 });
    }
    put(p, Kind::Room { a: p2(0.0, 0.0), b: p2(6000.0, 3000.0), name: "주차장".into(), num: String::new() });
    if fire {
        put(p, Kind::Pipe { a: p2(500.0, 1500.0), b: p2(5500.0, 1500.0), dia: 50.0, z: 3500.0, sys: PipeSys::Fire });
        for x in [1000.0, 3000.0, 5000.0] {
            put(p, Kind::Sprinkler { p: p2(x, 1500.0), z: 3400.0 });
        }
    }
}

/// 2f 0.3 (records-4, records-5, records-6): a storey run again with the same brief
/// without the budget, target, supply pressure or reference boxes keeps the building's.
#[test]
fn a_storey_run_again_keeps_the_buildings_conditions() {
    let cases = [
        (r#"{"levels":2,"budget_krw":160000000}"#, "{}"),
        (r#"{"levels":2,"target_score":99}"#, "{}"),
        (r#"{"levels":2,"fire_supply_mpa":0.1}"#, "{}"),
        (r#"{"levels":2,"include_duct":false,"include_pipe":false,"ref_obstacles":[[[0,2000,2500],[24000,6000,7700]]]}"#, r#"{"include_duct":false,"include_pipe":false}"#),
    ];
    let building = |c: &BimScorecard| {
        let item = |code: &str| c.check(code).map_or("없음".to_string(), |x| format!("{code} {:?} {:.3}", x.basis, x.ratio));
        // the listed faults stop at a cap, so the clash item and the critical count
        // say whether a box was lost
        vec![format!("판정 {:?}", c.verdict), item("BUDGET"), item("NFPC"), item("CLASH"), format!("심각 {}", c.critical_defects())]
    };
    let mut bad: Vec<String> = Vec::new();
    let (mut reruns, mut additions) = (0,0);
    for (first, again) in cases {
        let mut s = Step::new(storeys(&[("1F", 0.0, 3900.0)], &[0]));
        s.run(first);
        let base = s.shown();
        for l in 0..2 {
            let mut t = s.clone();
            t.clear(l);
            let j = format!("{{\"level\":{l},{}", &again[1..]).replace(",}", "}");
            t.run(&j);
            reruns += 1;
            let (x, y) = (building(&base), building(&t.shown()));
            if x != y {
                bad.push(format!("{first} 뒤 {j}: {}", diff(&x, &y)));
            }
        }
        let old = &s.p.run_table;
        let mut next = s.clone();
        next.run(r#"{"level":2,"preset":"office"}"#);
        let new = &next.p.run_table;
        for (before,after) in [(old.target(),new.target()), (old.pressure(),new.pressure())] {
            if let Some(share)=before.filter(|v|v.given) { assert_eq!(Some(share),after); }
        }
        assert_eq!(new.building.ref_boxes,old.building.ref_boxes);
        assert!(new.building.budgets.starts_with(&old.building.budgets));
        additions += 1;
    }
    assert!(reruns>=8 && additions>=4);
    assert!(bad.is_empty(), "{}건:\n{}", bad.len(), bad.join("\n"));
}

/// 2f 0.4: two models with the same storey conditions built in a different order give
/// one verdict and critical count, and every output of the record says the same.
#[test]
fn build_order_gives_one_verdict_everywhere() {
    let extras = ["", r#","budget_krw":90000000"#, r#","include_tray":false"#, r#","fire_supply_mpa":0.1"#];
    // 2f 2.2: RISER_BLOCKED left by placement is 3차 3.9; with it the verdict is not compared
    let count = |c: &BimScorecard| c.defects.iter().filter(|d| d.severity == DefectSeverity::Critical && d.code != "RISER_BLOCKED").count() + c.critical_hidden;
    let blocked = |c: &BimScorecard| c.defects.iter().any(|d| d.code == "RISER_BLOCKED");
    let mut bad: Vec<String> = Vec::new();
    let (mut compared,mut clear,mut zipped) = (0,0,0);
    for x in extras {
        // a building value is written once (later runs keep it, 2f 1.2); a storey value
        // is written by every run
        let y = if x.contains("include_") { x } else { "" };
        let blank = storeys(&[("1F", 0.0, 3900.0)], &[0]);
        let mut a = Step::new(blank.clone());
        a.run(&format!(r#"{{"levels":2{x}}}"#));
        let mut b = Step::new(blank.clone());
        b.run(&format!(r#"{{"level":0{x}}}"#));
        b.run(&format!(r#"{{"level":1{y}}}"#));
        let mut c = Step::new(blank);
        c.run(&format!(r#"{{"levels":2{x}}}"#));
        c.clear(1);
        c.run(&format!(r#"{{"level":1{y}}}"#));
        let base = a.shown();
        for (what, s) in [("아래에서 위로", &b), ("2층 다시", &c)] {
            let card = s.shown();
            compared += 1;
            clear += usize::from(!blocked(&card) && !blocked(&base));
            let faults = |c:&BimScorecard| {
                let mut v = c.defects.iter().filter(|d| d.severity==DefectSeverity::Critical && d.code!="RISER_BLOCKED").map(|d| (d.code.clone(),d.level)).collect::<Vec<_>>();
                v.sort(); v
            };
            let (once,staged) = match x {
                x if x.contains("budget") => (95.,95.),
                x if x.contains("include_tray") => (100.,100.),
                x if x.contains("fire_supply") => (93.68421,94.),
                _ => (100.,100.),
            };
            let expected = if what=="아래에서 위로" {staged} else {once};
            if (card.total_score-expected).abs()>0.01 || (base.total_score-once).abs()>0.01 || (!blocked(&card) && card.verdict != base.verdict) || count(&card) != count(&base) || faults(&card)!=faults(&base) {
                bad.push(format!("{x} {what}: 점수 {:.5} -> {:.5}, 판정 {:?} {} -> {:?} {} ({})", base.total_score, card.total_score, base.verdict, count(&base), card.verdict, count(&card), diff(&verdict_sig(&base), &verdict_sig(&card))));
            }
        }
        for (what, s) in [("한 번에", &a), ("아래에서 위로", &b), ("2층 다시", &c)] {
            let rec = s.rec.as_ref().unwrap();
            let head = s.now().headline();
            let pkg = crate::autobim::package_current(&s.p, None, Some(rec), "t");
            let file = |n: &str| pkg.files.iter().find(|f| f.0 == n).map(|f| String::from_utf8_lossy(&f.1).to_string()).unwrap_or_default();
            let rep = file("bim-verification-report.md");
            let entries = crate::ziputil::extract_zip_entries(&crate::autobim::build_delivery_zip(&pkg).unwrap()).unwrap();
            let zipped_report = entries.iter().find(|e|e.0=="bim-verification-report.md").unwrap();
            assert_eq!(zipped_report.1, rep.as_bytes());
            zipped += 1;
            let run_summary = rep.split("## Run Summary").nth(1).unwrap_or_default().to_string();
            let last = file("agent-trace.jsonl").lines().last().unwrap_or_default().to_string();
            let check = crate::planscript::preview_script_with(&s.p, 0, "BIMCHECK", Some(rec)).outcomes.iter().map(|o| o.message.clone()).collect::<Vec<_>>().join(" ");
            let v = format!("판정 {}", s.now().verdict.label());
            let short = format!("{:.1}", s.now().total_score);
            for (out, text) in [("응답", rec.summary.clone()), ("보고서", rep.clone()), ("Run Summary", run_summary), ("trace 마지막 줄", last), ("BIMCHECK", check)] {
                if !(text.contains(&v) || text.contains(&format!("verdict={}", s.now().verdict.label())) || text.contains(&format!("\"verdict\":\"{}\"", s.now().verdict.label()))) || !text.contains(&short) {
                    bad.push(format!("{x} {what} {out}: `{head}`와 다름: {}", text.chars().take(300).collect::<String>()));
                }
            }
        }
    }
    assert!(compared>=8 && clear>=1 && zipped>=12);
    assert!(bad.is_empty(), "{}건:\n{}", bad.len(), bad.join("\n"));
}
