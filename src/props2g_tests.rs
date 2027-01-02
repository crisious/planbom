//! 2g 0: property tests with fixed seeds: 1 two buildings in one file give what two
//! files give, 2 storey names (tags unique, the list's order does not matter, no names
//! made from list numbers), 3 the riser network against a slow count written here
//! (no mepnet call for the expected values), 4 clashes between storeys.

use crate::autobim::{run_autonomous_bim_loop, AutoBimConfig};
use crate::bimcheck::{BimCheckConfig, BimScorecard, DefectSeverity};
use crate::model::{p2, EquipType, Kind, Level, PipeSys, Project, P2};
use std::collections::{BTreeMap, BTreeSet};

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

fn with_levels(spec: &[(&str, f32, f32)]) -> Project {
    let mut p = Project::blank();
    p.levels = spec.iter().map(|s| Level { name: s.0.into(), elev: s.1, height: s.2 }).collect();
    p.make_default_views();
    p
}

fn run_at(p: &Project, level: usize, levels: usize) -> crate::autobim::AutoBimResult {
    let json = format!(r#"{{"preset":"office","level":{level},"levels":{levels},"floor_height_mm":3900}}"#);
    let mut rb = crate::brief::parse_brief_bytes(json.as_bytes()).unwrap();
    rb.base = Some(crate::brief::BriefBase::Current);
    run_autonomous_bim_loop(p, &rb, &offline(), None)
}

fn index_of(p: &Project, name: &str) -> usize {
    p.levels.iter().position(|l| l.name == name).unwrap()
}

/// Move the elements of storeys `ls` by `dx` in plan (riser notes too).
fn shift(p: &mut Project, ls: &BTreeSet<usize>, dx: f32) {
    for e in p.elements.iter_mut().filter(|e| ls.contains(&e.level)) {
        e.translate(p2(dx, 0.0));
        if e.note.starts_with("RISER ") { continue; }
        if let Some(i) = e.note.find("OUT=") {
            let rest = &e.note[i + 4..];
            let end = rest.find(' ').unwrap_or(rest.len());
            if let Some((x, y)) = rest[..end].split_once(',') {
                let x: f32 = x.parse().unwrap_or(0.0);
                let new = format!("OUT={:.1},{}", x + dx, y);
                e.note = format!("{}{}{}", &e.note[..i], new, &rest[end..]);
            }
        }
    }
}

/// What a model says, by storey name: the storeys with elements, riser stubs, the
/// length between storeys and the critical and warning items (each counted by the
/// elements it names, so one line listing two buildings counts as two).
fn building_sig(p: &Project, card: &BimScorecard) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let made: BTreeSet<String> = p.elements.iter().filter(|e| !matches!(e.kind, Kind::Grid { .. } | Kind::Text { .. } | Kind::Dim { .. })).map(|e| p.level_name(e.level)).collect();
    out.extend(made.iter().map(|n| format!("층 {n}")));
    out.extend(p.levels.iter().map(|l| format!("목록 {} {:.0}", l.name, l.elev)));
    let mut stubs: Vec<String> = p.elements.iter().filter(|e| e.note.starts_with("RISER ")).map(|e| format!("스텁 {} {}", p.level_name(e.level), crate::bimcheck::body_word(&e.kind))).collect();
    stubs.sort();
    out.extend(stubs);
    let links = crate::mepnet::riser_links(p);
    out.push(format!("입상 {}개 {:.0} mm", links.len(), links.iter().map(|l| l.len_mm).sum::<f32>()));
    let mut items: BTreeMap<String, usize> = BTreeMap::new();
    for d in card.defects.iter().filter(|d| d.severity != DefectSeverity::Info) {
        // items of the whole building (one line per system or model) have no storey
        let whole = matches!(d.code.as_str(), "IFC_ROUNDTRIP_MISMATCH" | "RISER_NOT_SIZED");
        if whole {
            out.push(format!("{:?} {} 건물", d.severity, d.code));
            continue;
        }
        *items.entry(format!("{:?} {} {}", d.severity, d.code, p.level_name(d.level))).or_default() += d.element_ids.len().max(1);
    }
    out.extend(items.into_iter().map(|(k, n)| format!("{k} x{n}")));
    out.sort();
    // Retain the multiplicity of stubs at a common storey.
    out
}

fn diff(a: &[String], b: &[String]) -> String {
    let only_a: Vec<&String> = a.iter().filter(|x| !b.contains(x)).take(8).collect();
    let only_b: Vec<&String> = b.iter().filter(|x| !a.contains(x)).take(8).collect();
    format!("따로 만든 합에만 {only_a:?} / 한 파일에만 {only_b:?}")
}

/// 2g 0.1: two buildings (A동, B동) with the same floor heights or 300 mm apart, with
/// and without a shared basement: one file with both gives what the two files give,
/// added: storeys made (a third storey each, named on top of its own building), riser
/// stubs, the length between storeys, critical and warning items.
#[test]
fn two_buildings_in_one_file_are_two_files() {
    let cfg = BimCheckConfig::default();
    let dx = 60_000.0;
    for (off, basement) in [(0.0f32, false), (300.0, false), (0.0, true), (300.0, true)] {
        let a: Vec<(&str, f32, f32)> = vec![("A동 1F", 0.0, 3900.0), ("A동 2F", 3900.0, 3900.0)];
        let b: Vec<(&str, f32, f32)> = vec![("B동 1F", off, 3900.0), ("B동 2F", 3900.0 + off, 3900.0)];
        let bs: Vec<(&str, f32, f32)> = if basement { vec![("지하1층", -3900.0, 3900.0)] } else { vec![] };
        // the two files
        let sep_a = {
            let p = with_levels(&[bs.clone(), a.clone()].concat());
            let res = run_at(&p, index_of(&p, "A동 1F"), 3);
            assert!(res.built, "{off} {basement} A: {:?}", res.issues);
            let mut q = res.project;
            let all: BTreeSet<usize> = (0..q.levels.len()).collect();
            shift(&mut q, &all, -dx);
            q
        };
        let sep_b = {
            let p = with_levels(&[bs.clone(), b.clone()].concat());
            let res = run_at(&p, index_of(&p, "B동 1F"), 3);
            assert!(res.built, "{off} {basement} B: {:?}", res.issues);
            res.project
        };
        // one file: A, moved aside (two buildings stand apart), then B
        let p = with_levels(&[bs.clone(), a.clone(), b.clone()].concat());
        let res = run_at(&p, index_of(&p, "A동 1F"), 3);
        assert!(res.built, "{off} {basement} 한 파일 A: {:?}", res.issues);
        let mut q = res.project;
        let a_storeys: BTreeSet<usize> = (0..q.levels.len()).filter(|&l| q.levels[l].name.starts_with("A동")).collect();
        shift(&mut q, &a_storeys, -dx);
        let res = run_at(&q, index_of(&q, "B동 1F"), 3);
        assert!(res.built, "{off} {basement} 한 파일 B: {:?} {:?}", res.issues, res.project.levels.iter().map(|l| l.name.clone()).collect::<Vec<_>>());
        let one = res.project;
        let card_one = crate::bimcheck::evaluate_bim_gates(&one, &cfg);
        assert!(!crate::autobim::score_with_table(&one, &cfg).defects.iter().any(|d|d.code=="LEVEL_REACH"));
        // the sum of the two files: their storeys, stubs and items together
        let sa = building_sig(&sep_a, &crate::bimcheck::evaluate_bim_gates(&sep_a, &cfg));
        let sb = building_sig(&sep_b, &crate::bimcheck::evaluate_bim_gates(&sep_b, &cfg));
        let mut sum: BTreeMap<String, usize> = BTreeMap::new();
        let mut plain: BTreeSet<String> = BTreeSet::new();
        for s in sa.iter().chain(sb.iter()) {
            if let Some((k, n)) = s.rsplit_once(" x").and_then(|(k, n)| n.parse::<usize>().ok().map(|n| (k.to_string(), n))) {
                *sum.entry(k).or_default() += n;
            } else if let Some(rest) = s.strip_prefix("입상 ") {
                let (n, mm) = rest.split_once("개 ").unwrap();
                *sum.entry("입상개".into()).or_default() += n.parse::<usize>().unwrap();
                *sum.entry("입상mm".into()).or_default() += mm.trim_end_matches(" mm").parse::<usize>().unwrap();
            } else {
                plain.insert(s.clone());
            }
        }
        let mut want: Vec<String> = plain.into_iter().collect();
        let (n, mm) = (sum.remove("입상개").unwrap_or(0), sum.remove("입상mm").unwrap_or(0));
        want.push(format!("입상 {n}개 {mm} mm"));
        want.extend(sum.into_iter().map(|(k, n)| format!("{k} x{n}")));
        want.sort();
        // the stubs of the two files count twice when both have one on the basement
        let got = building_sig(&one, &card_one);
        let norm = |v: &[String]| -> Vec<String> {
            let mut c: BTreeMap<String, usize> = BTreeMap::new();
            for s in v {
                *c.entry(s.clone()).or_default() += 1;
            }
            c.into_iter().map(|(k, n)| if n > 1 && k.starts_with("스텁") { format!("{k} x{n}") } else { k }).collect()
        };
        let sa_sb: Vec<String> = {
            let mut v: Vec<String> = want.iter().filter(|s| !s.starts_with("스텁")).cloned().collect();
            let stubs: Vec<String> = sa.iter().chain(sb.iter()).filter(|s| s.starts_with("스텁")).cloned().collect();
            v.extend(norm(&stubs));
            v.sort();
            v
        };
        let got_n: Vec<String> = {
            let mut v: Vec<String> = got.iter().filter(|s| !s.starts_with("스텁")).cloned().collect();
            let stubs: Vec<String> = got.iter().filter(|s| s.starts_with("스텁")).cloned().collect();
            v.extend(norm(&stubs));
            v.sort();
            v
        };
        assert!(sa_sb == got_n, "높이 차 {off}, 지하 {basement}: {}", diff(&sa_sb, &got_n));
    }
}

/// 2g 0.2: storey names of a mixed list (spacing, basements and roofs, building names,
/// English, names with no number): the room and equipment tags of the storeys differ
/// from each other; the order of the list does not change what a run gives (reply,
/// report, notes, trace, the tables in the ZIP); no `L<number>` made from a list number.
#[test]
fn storey_names_give_unique_tags_in_any_order() {
    let lists: Vec<Vec<(&str, f32, f32)>> = vec![
        vec![("지하 2층", -7800.0, 3900.0), ("지하 1층", -3900.0, 3900.0), ("1층", 0.0, 3900.0), ("2층", 3900.0, 3900.0), ("옥탑 1층", 7800.0, 3900.0)],
        vec![("B 1F", -3900.0, 3900.0), ("1F", 0.0, 3900.0), ("중층", 3900.0, 3900.0), ("2F", 7800.0, 3900.0)],
        vec![("A-1F", 0.0, 3900.0), ("B-1F", 4200.0, 3900.0)],
        vec![("1F", 0.0, 3900.0), ("2F", 3900.0, 3900.0), ("3F", 7800.0, 3900.0), ("5F", 11_700.0, 3900.0), ("옥탑층", 15_600.0, 3900.0)],
        vec![("G01", 0.0, 3900.0), ("Mezz", 3900.0, 3900.0), ("Level 3", 7800.0, 3900.0), ("로비 상부", 11_700.0, 3900.0)],
        vec![("A동 지하 1층", -3900.0, 3900.0), ("A동 1층", 0.0, 3900.0), ("A동 2층", 3900.0, 3900.0)],
    ];
    let mut rng = Rng(0x2026_1229_0002);
    for spec in &lists {
        let p = with_levels(spec);
        let tags: Vec<String> = (0..p.levels.len()).map(|l| p.storey_tag(l)).collect();
        let uniq: BTreeSet<&String> = tags.iter().collect();
        assert_eq!(uniq.len(), tags.len(), "{:?}: {tags:?}", spec.iter().map(|s| s.0).collect::<Vec<_>>());
        // one run over the two lowest storeys, in the list as given and shuffled
        let lo = spec.iter().enumerate().min_by(|a, b| a.1 .1.total_cmp(&b.1 .1)).unwrap().0;
        let outputs = |p: &Project| -> Vec<String> {
            let l = (0..p.levels.len()).min_by(|&a, &b| p.levels[a].elev.total_cmp(&p.levels[b].elev)).unwrap();
            let res = run_at(p, l, 2);
            let mut v: Vec<String> = Vec::new();
            v.push(res.summary.clone());
            v.extend(res.notes.iter().cloned());
            v.extend(res.issues.iter().map(|i| i.line(&res.project)));
            // an item with no element and no place is the building's (its level field is 0)
            v.extend(res.scorecard.defects.iter().map(|d| format!("{} {} {}", d.code, if (d.element_ids.is_empty() && d.position_mm.is_none()) || d.code == "IFC_ROUNDTRIP_MISMATCH" { "-".to_string() } else { res.project.level_name(d.level) }, d.message)));
            v.extend(res.scorecard.verdict_reasons.iter().cloned());
            v.extend(res.project.elements.iter().filter_map(|e| match &e.kind {
                Kind::Room { name, .. } | Kind::Equip { name, .. } | Kind::Panel { name, .. } => Some(format!("{} {name}", res.project.level_name(e.level))),
                _ => None,
            }));
            let md = crate::bimcheck::format_run_report_md("t", &res.scorecard, &res.issues, None, &res.project);
            v.extend(md.lines().map(|s| s.to_string()));
            v.extend(crate::kestimate::export_4d_schedule_csv(&crate::kestimate::build_project_4d_schedule(&res.project)).lines().map(|s| s.to_string()));
            v.extend(res.trace_events.iter().map(|t| t.summary.clone()));
            v.extend(crate::fabspool::export_spool_schedule_csv(&res.project).lines().map(|s| s.to_string()));
            // the brief's `level` is a place in the list: the input itself differs by order
            let v: Vec<String> = v
                .into_iter()
                .map(|s| match s.find("(level ") {
                    Some(i) => match s[i..].find(", ") {
                        Some(j) => format!("{}({}", &s[..i], &s[i + j + 2..]),
                        None => s,
                    },
                    None => s,
                })
                .collect();
            let mut v = v;
            v.sort();
            v
        };
        let base = outputs(&p);
        let _ = lo;
        // no `L<n>` made from a list number
        for s in &base {
            let b = s.as_bytes();
            for i in 0..b.len().saturating_sub(1) {
                let starts = i == 0 || !(b[i - 1] as char).is_ascii_alphanumeric();
                assert!(!(starts && b[i] == b'L' && (b[i + 1] as char).is_ascii_digit() && !s.contains("Level ")), "목록 번호 이름: {s}");
            }
        }
        for _ in 0..2 {
            let mut order: Vec<usize> = (0..spec.len()).collect();
            rng.shuffle(&mut order);
            let shuffled: Vec<(&str, f32, f32)> = order.iter().map(|&i| spec[i]).collect();
            let got = outputs(&with_levels(&shuffled));
            let cut = |x: &String| x.chars().take(160).collect::<String>();
            let only_a: Vec<String> = base.iter().filter(|x| !got.contains(x)).take(6).map(cut).collect();
            let only_b: Vec<String> = got.iter().filter(|x| !base.contains(x)).take(6).map(cut).collect();
            assert!(base == got, "{:?} 순서 {order:?}: 처음에만 {only_a:?} / 바꾼 순서에만 {only_b:?}", spec.iter().map(|s| s.0).collect::<Vec<_>>());
        }
    }
}

/// One storey's riser network scene for 2g 0.3.
struct RiserScene {
    p: Project,
    /// Per storey: the stubs (id, spot).
    stubs: Vec<Vec<(u64, P2)>>,
    heads: Vec<usize>,
    pumps: BTreeSet<usize>,
    /// (storey, kind, blocker id or 0 for a reference box)
    blockers: Vec<(usize, usize, u64)>,
    boxes: Vec<([f32; 3], [f32; 3])>,
    h: f32,
}

/// 2-5 storeys of one fire riser: straight with up to 45 mm moved per storey, moved
/// aside on one storey (both spots joined by that storey's main), two in parallel, or
/// with one storey left out; 0-2 pumps; 0-2 things at a riser spot (fan, panel,
/// column, a cold water pipe, a reference box).
fn riser_scene(rng: &mut Rng) -> RiserScene {
    let n = 2 + rng.below(4);
    let h = 3900.0;
    let mut p = Project::blank();
    p.levels = (0..n).map(|i| Level { name: format!("{}F", i + 1), elev: i as f32 * h, height: h }).collect();
    p.make_default_views();
    let shape = rng.below(4);
    let moved = if n >= 3 { 1 + rng.below(n - 2) } else { 1 };
    let missing = if shape == 3 && n >= 3 { Some(1 + rng.below(n - 2)) } else { None };
    let mut drift = 0.0f32;
    let mut spots: Vec<Vec<P2>> = Vec::new();
    for i in 0..n {
        if i > 0 && shape == 0 {
            drift += (rng.below(10) as f32) * 4.5;
        }
        spots.push(match shape {
            1 => {
                let mut v = Vec::new();
                if i <= moved {
                    v.push(p2(0.0, 0.0));
                }
                if i >= moved {
                    v.push(p2(6000.0, 0.0));
                }
                v
            }
            2 => vec![p2(0.0, 0.0), p2(0.0, 3000.0)],
            _ if missing == Some(i) => vec![],
            _ => vec![p2(drift, 0.0)],
        });
    }
    let heads: Vec<usize> = (0..n).map(|_| rng.below(26)).collect();
    let npumps = rng.below(3);
    let mut pumps = BTreeSet::new();
    while pumps.len() < npumps.min(n) {
        pumps.insert(rng.below(n));
    }
    let fire = |a: P2, b: P2, dia: f32| Kind::Pipe { a, b, dia, z: h * 0.5, sys: PipeSys::Fire };
    let mut stubs: Vec<Vec<(u64, P2)>> = vec![Vec::new(); n];
    for i in 0..n {
        for &s in &spots[i] {
            let id = p.add(i, fire(s, p2(s.x + 200.0, s.y), 100.0));
            p.get_mut(id).unwrap().note = format!("RISER {}F fire OUT={:.1},{:.1}", i + 1, s.x, s.y);
            stubs[i].push((id, s));
        }
        if spots[i].is_empty() {
            continue;
        }
        let s0 = spots[i][0];
        // the main and its heads, the pump at its far end
        let end = match shape {
            1 if spots[i].len() == 2 => p2(6000.0, 0.0),
            _ => p2(s0.x + 4000.0, s0.y),
        };
        p.add(i, fire(p2(s0.x + 200.0, s0.y), end, 150.0));
        if shape == 2 {
            p.add(i, fire(p2(200.0, 3000.0), p2(4000.0, 3000.0), 150.0));
            p.add(i, fire(p2(4000.0, 0.0), p2(4000.0, 3000.0), 150.0));
        }
        for j in 0..heads[i] {
            p.add(i, Kind::Sprinkler { p: p2(s0.x + 600.0 + j as f32 * 120.0, s0.y), z: h * 0.5 });
        }
        if pumps.contains(&i) {
            let at = if shape == 1 && spots[i].len() == 2 { p2(6000.0 + 200.0, 600.0) } else { p2(end.x + 300.0, end.y) };
            if shape == 1 && spots[i].len() == 2 {
                p.add(i, fire(p2(6100.0, 0.0), p2(6100.0, 300.0), 150.0));
            }
            p.add(i, Kind::Equip { p: at, w: 600.0, d: 600.0, h: 1000.0, rot: 0.0, et: EquipType::Pump, name: String::new() });
        }
    }
    // things at a riser spot, one storey each
    let mut blockers = Vec::new();
    let mut boxes = Vec::new();
    let mut used = BTreeSet::new();
    for _ in 0..rng.below(3) {
        let i = rng.below(n);
        if !used.insert(i) {
            continue;
        }
        let s = spots[i].first().copied().or_else(|| (0..i).rev().find_map(|k| spots[k].first().copied())).unwrap_or(p2(0.0, 0.0));
        let kind = rng.below(5);
        let id = match kind {
            0 => p.add(i, Kind::Equip { p: s, w: 600.0, d: 600.0, h: 1500.0, rot: 0.0, et: EquipType::Fan, name: String::new() }),
            1 => p.add(i, Kind::Panel { p: s, w: 400.0, d: 250.0, h: 1800.0, rot: 0.0, name: String::new() }),
            2 => p.add(i, Kind::Column { p: s, w: 300.0, d: 300.0, h }),
            3 => p.add(i, Kind::Pipe { a: p2(s.x, s.y - 1000.0), b: p2(s.x, s.y + 1000.0), dia: 100.0, z: 1000.0, sys: PipeSys::ColdWater }),
            _ => {
                let e = i as f32 * h;
                boxes.push(([s.x - 200.0, s.y - 200.0, e + 2500.0], [s.x + 200.0, s.y + 200.0, e + 3200.0]));
                0
            }
        };
        blockers.push((i, kind, id));
    }
    RiserScene { p, stubs, heads, pumps, blockers, boxes, h }
}

/// 2g 0.3: the riser network against a slow count written here: what passes through
/// each section (networks with one source or none), the sections something blocks and
/// the storeys a riser must still be carried through. No mepnet call gives the
/// expected values.
#[test]
fn riser_networks_match_a_slow_count() {
    let mut rng = Rng(0x2026_1229_0003);
    let cfg = BimCheckConfig::default();
    let mut checked = [0usize; 3];
    let mut multi = (0,0);
    for scene_no in 0..300 {
        let sc = riser_scene(&mut rng);
        let n = sc.stubs.len();
        // the networks: storey runs lo..=hi with stubs on every storey (a storey with no
        // stub cuts the riser)
        let mut nets: Vec<(usize, usize)> = Vec::new();
        let mut i = 0;
        while i < n {
            if sc.stubs[i].is_empty() {
                i += 1;
                continue;
            }
            let lo = i;
            while i + 1 < n && !sc.stubs[i + 1].is_empty() {
                i += 1;
            }
            nets.push((lo, i));
            i += 1;
        }
        let partner = |_i: usize, s: P2, j: usize| sc.stubs.get(j).is_some_and(|v| v.iter().any(|&(_, t)| t.dist(s) <= 50.0));
        let mult = |a: usize, b: usize| sc.stubs[a].iter().filter(|&&(_, s)| partner(a, s, b)).count().max(1) as f32;
        let mut want_load: BTreeMap<u64, f32> = BTreeMap::new();
        let mut want_blocked: BTreeSet<(usize, u64)> = BTreeSet::new();
        let mut want_broken: BTreeSet<usize> = BTreeSet::new();
        for &(lo, hi) in &nets {
            let pumps: Vec<usize> = (lo..=hi).filter(|k| sc.pumps.contains(k)).collect();
            let up = pumps.is_empty();
            let k = |a: usize, b: usize| -> f32 { (a..b).map(|x| sc.heads[x] as f32).sum() };
            let total = k(lo, hi + 1);
            // A source can feed either side of the landing. For multiple
            // pumps independently size for each single-source outage case.
            if pumps.len() > 1 { multi.0 += 1; }
            for i in lo..=hi {
                for &(id, s) in &sc.stubs[i] {
                    let down = i > lo && partner(i, s, i - 1);
                    let upe = i < hi && partner(i, s, i + 1);
                    let from = |r: usize| {
                        let mut incoming = 0.0_f32;
                        let mut outgoing = 0.0_f32;
                        if i == r && up { incoming = total / sc.stubs[lo].len() as f32; }
                        if down {
                            if i > r { incoming = k(i,hi+1)/mult(i-1,i); }
                            else { outgoing += k(lo,i)/mult(i-1,i); }
                        }
                        if upe {
                            if i < r { incoming = k(lo,i+1)/mult(i,i+1); }
                            else { outgoing += k(i+1,hi+1)/mult(i,i+1); }
                        }
                        incoming.max(outgoing)
                    };
                    let load = if up { from(lo) } else { pumps.iter().copied().map(from).fold(0.0,f32::max) };
                    if pumps.len() > 1 { multi.1 += 1; }
                    want_load.insert(id,load);
                }
            }
            // the storeys checked: from the lowest storey when fed from below; 2h 1 (risers-3):
            // else from above the top of a network lower down at one of its spots
            let spots: Vec<P2> = (lo..=hi).flat_map(|i| sc.stubs[i].iter().map(|x| x.1)).collect();
            let under = nets.iter().filter(|&&(_, h2)| h2 < lo).filter(|&&(l2, h2)| (l2..=h2).any(|i| sc.stubs[i].iter().any(|&(_, t)| spots.iter().any(|s| s.dist(t) <= 50.0)))).map(|&(_, h2)| h2 + 1).max();
            let bottom = if up { 0 } else { under.unwrap_or(lo) };
            for i in bottom..lo {
                if !sc.stubs[i].iter().any(|&(_, s)| sc.stubs[lo].iter().any(|&(_, t)| t.dist(s) <= 50.0)) {
                    want_broken.insert(i);
                }
            }
            // what is in the way: per storey, the heights the riser passes at each spot
            for &(bi, kind, id) in &sc.blockers {
                if bi < bottom || bi > hi {
                    continue;
                }
                let (z0, z1) = match kind {
                    0 => (0.0f32, 1500.0f32),
                    1 => (0.0, 1800.0),
                    2 => (0.0, sc.h),
                    3 => (950.0, 1050.0),
                    _ => (2500.0, 3200.0),
                };
                let s_at = sc.stubs[bi].first().map(|x| x.1);
                let passes = match s_at {
                    None => true,
                    Some(s) => {
                        let down = bi > lo && partner(bi, s, bi - 1);
                        let upe = bi < hi && partner(bi, s, bi + 1);
                        let mut ranges: Vec<(f32, f32)> = Vec::new();
                        if upe {
                            ranges.push((sc.h * 0.5, sc.h));
                        }
                        if down || (bi == lo && up) {
                            ranges.push((0.0, sc.h * 0.5));
                        }
                        ranges.iter().any(|&(a, b)| z1.min(b) - z0.max(a) > 1.0)
                    }
                };
                if passes {
                    want_blocked.insert((bi, id));
                }
            }
        }
        // a storey to pass that something blocks is said as blocked, not as one to carry on
        want_broken.retain(|l| !want_blocked.iter().any(|b| b.0 == *l));
        let card = crate::bimcheck::evaluate_bim_gates_with_obstacles(&sc.p, &cfg, &sc.boxes);
        let groups = crate::mepnet::riser_groups(&sc.p);
        // the heads are joined as drawn
        for &(lo, hi) in &nets {
            let ids: BTreeSet<u64> = (lo..=hi).flat_map(|i| sc.stubs[i].iter().map(|x| x.0)).collect();
            let own: f32 = groups.iter().flat_map(|g| g.stubs.iter()).filter(|s| ids.contains(&s.id)).map(|s| s.own).sum();
            assert!((own - (lo..=hi).map(|x| sc.heads[x] as f32).sum::<f32>()).abs() < 0.01, "장면 {scene_no}: 헤드 {own} {:?}", sc.heads);
        }
        let got_load: BTreeMap<u64, f32> = groups.iter().flat_map(|g| g.stubs.iter().enumerate().map(move |(i,s)|
            (s.id, if g.flow == crate::mepnet::Flow::Many { g.carried_max[i] } else { s.carried }))).collect();
        assert_eq!(got_load.len(),want_load.len());
        let stub_ids: BTreeSet<u64> = sc.stubs.iter().flatten().map(|x| x.0).collect();
        let got_blocked: BTreeSet<(usize, u64)> = card
            .defects
            .iter()
            .filter(|d| d.code == "RISER_BLOCKED")
            .map(|d| (d.level, d.element_ids.iter().copied().find(|id| !stub_ids.contains(id)).unwrap_or(0)))
            .filter(|b| sc.blockers.iter().any(|x| (x.0, x.2) == *b))
            .collect();
        let got_broken: BTreeSet<usize> = card.defects.iter().filter(|d| d.code == "RISER_NOT_CONTINUED").map(|d| d.level).collect();
        let what = format!("장면 {scene_no}: 층 {n}, 스텁 {:?}, 헤드 {:?}, 펌프 {:?}, 막는 것 {:?}", sc.stubs.iter().map(|v| v.iter().map(|x| (x.0, x.1.x, x.1.y)).collect::<Vec<_>>()).collect::<Vec<_>>(), sc.heads, sc.pumps, sc.blockers);
        for (id, w) in &want_load {
            let g = got_load.get(id).copied().unwrap_or(-1.0);
            assert!((g - w).abs() < 0.01, "{what}: 스텁 #{id} 지나는 부하 {g}, 손계산 {w}");
        }
        assert_eq!(got_blocked, want_blocked, "{what}: 막힌 구간");
        assert_eq!(got_broken, want_broken, "{what}: 이어야 할 층");
        checked[0] += want_load.len();
        checked[1] += want_blocked.len();
        checked[2] += want_broken.len();
    }
    // the scenes have each kind
    assert!(checked.iter().all(|&c| c >= 5), "{checked:?}");
    assert_eq!(multi,(96,411));
    eprintln!("2j risers: {checked:?}, multi {multi:?}");
}

// ---------------------------------------------------------------------------
// 2g evidence inputs
// ---------------------------------------------------------------------------

fn script(p: &Project, level: usize, s: &str) -> (Project, Vec<String>) {
    let r = crate::planscript::preview_script(p, level, s);
    let msgs = r.outcomes.iter().map(|o| o.message.clone()).collect();
    (r.proj, msgs)
}

fn stub_storeys(p: &Project) -> Vec<String> {
    let mut v: Vec<String> = p.elements.iter().filter(|e| e.note.starts_with("RISER ")).map(|e| p.level_name(e.level)).collect();
    v.sort();
    v
}

/// 2g 1.3 (risers-0): the six inputs of two buildings, and 101동/102동.
#[test]
fn two_buildings_evidence_inputs() {
    let ab = [("A동 1F", 0.0, 3900.0), ("A동 2F", 3900.0, 3900.0), ("B동 1F", 0.0, 3900.0), ("B동 2F", 3900.0, 3900.0)];
    // (1) a run from B동 1F, two storeys: B동 1F and 2F
    let res = run_at(&with_levels(&ab), 2, 2);
    assert!(res.built, "{:?}", res.issues);
    let made: BTreeSet<String> = res.project.elements.iter().filter(|e| matches!(e.kind, Kind::Wall { .. })).map(|e| res.project.level_name(e.level)).collect();
    assert_eq!(made, BTreeSet::from(["B동 1F".to_string(), "B동 2F".to_string()]));
    // (2) RISER from B동 1F goes up in B동
    let (q, m) = script(&with_levels(&ab), 0, "LEVEL \"B동 1F\"\nRISER at=(0,0) kind=PIPE sys=fire");
    assert_eq!(stub_storeys(&q), ["B동 1F", "B동 2F"], "{m:?}");
    // (3) to= a storey of the same building
    let ab3 = [("A동 1F", 0.0, 3900.0), ("A동 2F", 3900.0, 3900.0), ("A동 3F", 7800.0, 3900.0), ("B동 1F", 0.0, 3900.0), ("B동 2F", 3900.0, 3900.0), ("B동 3F", 7800.0, 3900.0)];
    let (q, m) = script(&with_levels(&ab3), 3, "RISER at=(0,0) kind=PIPE sys=fire to=5");
    assert_eq!(stub_storeys(&q), ["B동 1F", "B동 2F", "B동 3F"], "{m:?}");
    // (4) SHAFT from B동 1F
    let (q, m) = script(&with_levels(&ab), 2, "SHAFT levels=2");
    let shaft: BTreeSet<String> = q.elements.iter().map(|e| q.level_name(e.level)).collect();
    assert!(shaft.iter().all(|n| n.starts_with("B동")) && shaft.len() == 2, "{shaft:?} {m:?}");
    // (5), (6) a fire riser in each building, B 0 or 300 mm higher: 4 sections, 15.6 m;
    // a cold water pipe across A동 2F's riser is critical
    for off in [0.0f32, 300.0] {
        let lv = [("A동 1F", 0.0, 3900.0), ("A동 2F", 3900.0, 3900.0), ("A동 3F", 7800.0, 3900.0), ("B동 1F", off, 3900.0), ("B동 2F", 3900.0 + off, 3900.0), ("B동 3F", 7800.0 + off, 3900.0)];
        let (q, _) = script(&with_levels(&lv), 0, "RISER at=(0,0) kind=PIPE sys=fire to=2\nLEVEL \"B동 1F\"\nRISER at=(60000,0) kind=PIPE sys=fire to=5");
        assert_eq!(crate::mepnet::riser_summary(&crate::mepnet::riser_links(&q)), "층간 입상 4개, 합계 15.6 m", "{off}");
        let card = crate::bimcheck::evaluate_bim_gates(&q, &BimCheckConfig::default());
        assert!(!card.defects.iter().any(|d| d.code == "RISER_NOT_CONTINUED"), "{off}: {:?}", card.defects.iter().map(|d| &d.message).collect::<Vec<_>>());
        let (q, _) = script(&q, 1, "PIPE from=(0,-1000) to=(0,1000) z=1500 dn=100 sys=cw");
        let card = crate::bimcheck::evaluate_bim_gates(&q, &BimCheckConfig::default());
        assert!(card.defects.iter().any(|d| d.code == "RISER_BLOCKED" && d.severity == DefectSeverity::Critical && q.level_name(d.level) == "A동 2F"), "{off}");
    }
    // 101동 / 102동: the building's number is not the storey's
    let p = with_levels(&[("101동 1F", 0.0, 3900.0), ("101동 2F", 3900.0, 3900.0), ("102동 1F", 0.0, 3900.0), ("102동 2F", 3900.0, 3900.0)]);
    assert_eq!(p.storeys_next(0, true), vec![1]);
    assert_eq!(p.storeys_next(2, true), vec![3]);
    let tags: BTreeSet<String> = (0..4).map(|l| p.storey_tag(l)).collect();
    assert_eq!(tags.len(), 4, "{tags:?}");
    // an ambiguous storey above: commands make nothing and say why
    let p = with_levels(&[("지하1층", -3900.0, 3900.0), ("A동 1F", 0.0, 3900.0), ("B동 1F", 0.0, 3900.0)]);
    let (q, m) = script(&p, 0, "RISER at=(0,0) kind=PIPE sys=fire");
    assert!(stub_storeys(&q).is_empty() && m.iter().any(|x| x.contains("지하1층 위층이 A동 1F와 B동 1F로 둘입니다. 동마다 따로 실행하세요")), "{m:?}");
    let (q, m) = script(&p, 0, "RISER at=(0,0) kind=PIPE sys=fire to=2");
    assert_eq!(stub_storeys(&q), ["B동 1F", "지하1층"], "{m:?}");
}

/// 2g 3 (risers-4, 11, 12, 13): moved, misaligned and unloaded risers.
#[test]
fn riser_network_evidence_inputs() {
    let fire = |a: P2, b: P2, dia: f32| Kind::Pipe { a, b, dia, z: 1950.0, sys: PipeSys::Fire };
    // risers-4: B1 pump, riser A B1-1F at x=0, 1F main with 20 heads to riser B at
    // x=20000 (1F-4F), 30 heads on each of 2F-4F
    let mut p = with_levels(&[("B1", -3900.0, 3900.0), ("1F", 0.0, 3900.0), ("2F", 3900.0, 3900.0), ("3F", 7800.0, 3900.0), ("4F", 11_700.0, 3900.0)]);
    p.add(0, fire(p2(200.0, 0.0), p2(1000.0, 0.0), 150.0));
    p.add(0, Kind::Equip { p: p2(1300.0, 0.0), w: 600.0, d: 600.0, h: 1000.0, rot: 0.0, et: EquipType::Pump, name: String::new() });
    p.add(1, fire(p2(200.0, 0.0), p2(20_000.0, 0.0), 150.0));
    for j in 0..20 {
        p.add(1, Kind::Sprinkler { p: p2(1000.0 + j as f32 * 500.0, 0.0), z: 1950.0 });
    }
    for l in 1..5 {
        let id = p.add(l, fire(p2(20_000.0, 0.0), p2(20_200.0, 0.0), 65.0));
        p.get_mut(id).unwrap().note = "RISER 1F->4F fire OUT=20000.0,0.0".into();
        if l >= 2 {
            p.add(l, fire(p2(20_200.0, 0.0), p2(24_000.0, 0.0), 150.0));
            for j in 0..30 {
                p.add(l, Kind::Sprinkler { p: p2(20_400.0 + j as f32 * 100.0, 0.0), z: 1950.0 });
            }
        }
    }
    let (q, m) = script(&p, 0, "RISER at=(0,0) kind=PIPE sys=fire to=1");
    assert!(m.iter().any(|x| x.contains("B1 DN125, 1F DN125")), "{m:?}");
    let g = crate::mepnet::riser_groups(&q).into_iter().find(|g| g.stubs.iter().any(|s| s.at.x > 10_000.0)).unwrap();
    assert_eq!(g.flow, crate::mepnet::Flow::From(0));
    assert_eq!(g.stubs.iter().find(|s| s.level == 1 && s.at.x > 10_000.0).unwrap().carried, 90.0);
    let card = crate::bimcheck::evaluate_bim_gates(&q, &BimCheckConfig::default());
    assert!(!card.defects.iter().any(|d| d.code == "RISER_NOT_CONTINUED") && !card.checks.iter().any(|c| c.reason.contains("공급원을 아래로 가정")), "{:?}", card.defects.iter().map(|d| &d.message).collect::<Vec<_>>());
    // risers-13: stubs moved 40 mm a storey are one riser: 1F carries 80 heads
    let mut p = with_levels(&[("1F", 0.0, 3900.0), ("2F", 3900.0, 3900.0), ("3F", 7800.0, 3900.0), ("4F", 11_700.0, 3900.0)]);
    for l in 0..4 {
        let x = l as f32 * 40.0;
        let id = p.add(l, fire(p2(x, 0.0), p2(x + 200.0, 0.0), 65.0));
        p.get_mut(id).unwrap().note = format!("RISER 1F->4F fire OUT={x:.1},0.0");
        p.add(l, fire(p2(x + 200.0, 0.0), p2(x + 4000.0, 0.0), 150.0));
        for j in 0..20 {
            p.add(l, Kind::Sprinkler { p: p2(x + 600.0 + j as f32 * 150.0, 0.0), z: 1950.0 });
        }
    }
    let card = crate::bimcheck::evaluate_bim_gates(&p, &BimCheckConfig::default());
    assert!(card.defects.iter().any(|d| d.code == "RISER_UNDERSIZED" && d.level == 0 && d.message.contains("필요 DN100 (헤드 80개")), "{:?}", card.defects.iter().map(|d| &d.message).collect::<Vec<_>>());
    assert!(!card.defects.iter().any(|d| d.code == "RISER_NOT_CONTINUED"));
    // risers-11, 12: an unloaded section is DN100 and says so; carrying on names supply
    // and return and gives the command
    let p = with_levels(&[("1F", 0.0, 3900.0), ("2F", 3900.0, 3900.0)]);
    let res = run_at(&p, 1, 1);
    let carry: Vec<&String> = res.scorecard.defects.iter().filter(|d| d.code == "RISER_NOT_CONTINUED").map(|d| &d.message).collect();
    assert!(carry.iter().any(|m| m.contains("냉온수 공급 (900,6400): RISER at=(900,6400) kind=PIPE sys=hws") && m.contains("냉온수 환수 (1200,6400): RISER at=(1200,6400) kind=PIPE sys=hwr")), "{carry:?}");
    let mut q = res.project;
    q.push_level_at("RF".into(), 7800.0, 3900.0);
    let rf = q.levels.len() - 1;
    let (q2, m) = script(&q, rf, "RISER at=(900,6400) kind=PIPE sys=hws");
    assert!(m.iter().any(|x| x.contains("RF 이 구간을 지나는 부하가 없어 기본 DN100")), "{m:?}");
    assert!(q2.elements.iter().filter(|e| e.level == rf && e.note.starts_with("RISER ")).all(|e| matches!(e.kind, Kind::Pipe { dia, .. } if dia == 100.0)));
}

/// 2h 1 (risers-3 (1)): the 2F column in the way of the chilled water risers stays two
/// critical RISER_BLOCKED with a roof chiller, and with a B1 pump on stubs at the same
/// spots too (each network is fed: B1 and RF).
#[test]
fn two_sources_keep_the_blocked_storey() {
    let p = with_levels(&[("1F", 0.0, 3900.0), ("2F", 3900.0, 3900.0), ("3F", 7800.0, 3900.0), ("B1", -3900.0, 3900.0), ("RF", 11_700.0, 3900.0)]);
    let p = run_at(&p, 0, 1).project;
    let p = run_at(&p, 2, 1).project;
    let (p, _) = script(&p, 1, "COLUMN p=(1050,6400) w=600 d=600 h=3900");
    let blocked = |q: &Project| -> Vec<String> {
        crate::autobim::score_with_table(q, &BimCheckConfig::default()).defects.iter().filter(|d| d.code == "RISER_BLOCKED" && d.severity == DefectSeverity::Critical).map(|d| d.message.clone()).collect()
    };
    // RF: chilled water stubs and a chiller joined to them
    let (rf, m) = script(&p, 4, "RISER at=(900,6400) kind=PIPE sys=hws\nRISER at=(1200,6400) kind=PIPE sys=hwr\nEQUIP pos=(1250,8500) type=chiller w=1000 d=1000 h=1500\nPIPE from=(1100,6400) to=(1100,8200) z=1950 dn=100 sys=hws\nPIPE from=(1400,6400) to=(1400,8200) z=1950 dn=100 sys=hwr");
    let b = blocked(&rf);
    assert!(b.len() == 2 && b.iter().all(|x| x.starts_with("2F 기둥 #729가")), "{b:?} {m:?}");
    // B1: a pump on stubs at the same spots
    let (both, m) = script(&rf, 3, "RISER at=(900,6400) kind=PIPE sys=hws\nRISER at=(1200,6400) kind=PIPE sys=hwr\nEQUIP pos=(1250,8500) type=pump w=1000 d=1000 h=1200\nPIPE from=(1100,6400) to=(1100,8200) z=1950 dn=100 sys=hws\nPIPE from=(1400,6400) to=(1400,8200) z=1950 dn=100 sys=hwr");
    let flows: BTreeSet<String> = crate::mepnet::riser_groups(&both).iter().filter(|g| matches!(g.class, crate::mepnet::RunClass::Pipe(PipeSys::HwSupply))).map(|g| format!("{:?}", g.flow)).collect();
    assert_eq!(flows, BTreeSet::from(["From(3)".to_string(), "From(4)".to_string()]), "{m:?}");
    let b = blocked(&both);
    assert!(b.len() == 2 && b.iter().any(|x| x.contains("냉온수 공급")) && b.iter().any(|x| x.contains("냉온수 환수")), "{b:?}");
}

/// 2h 1 (risers-3 (2)): storeys [3F, 1F, 2F]; a panel and 100 m of tray on 1F and 2F to a
/// tray riser, 140 m of tray on 3F: the 3F end is 244.1 m from the 2F panel (with one 0.2 m
/// stub). 4C W6: this used to be 8.05 % by a hand value (63 A, 1.15 ohm/km, 380 V, three
/// phase), TRAY_VDROP_OVER on 3F and "합격 200.6 m / 340.6 m"; the tray has no drop of its
/// own now (no circuit passes it), so no TRAY_VDROP_OVER and the 140 m are recovered.
#[test]
fn tray_drop_from_the_nearest_panel_over_a_riser() {
    let p = with_levels(&[("3F", 7800.0, 3900.0), ("1F", 0.0, 3900.0), ("2F", 3900.0, 3900.0)]);
    let (p, _) = script(&p, 1, "PANEL pos=(0,0) w=800 d=300\nTRAY from=(400,0) to=(100400,0) z=1950\nRISER at=(100400,0) kind=TRAY to=0");
    let (p, _) = script(&p, 2, "PANEL pos=(0,0) w=800 d=300\nTRAY from=(400,0) to=(100400,0) z=1950");
    let (p, m) = script(&p, 0, "TRAY from=(100600,0) to=(240600,0) z=1950");
    let card = crate::autobim::score_with_table(&p, &BimCheckConfig::default());
    assert!(!card.defects.iter().any(|d| d.code == "TRAY_VDROP_OVER"), "{m:?} {:?}", card.defects.iter().map(|d| &d.message).collect::<Vec<_>>());
    let report=crate::mepeng::analyze_cable_trays(&p,&Default::default());
    let row=report.rows.iter().find(|r|r.level==0 && r.length_m>100.0).unwrap();
    assert!((row.feeder_len_m-244.1).abs()<0.001 && row.worst_circuit.is_none(),"{} {:?}",row.feeder_len_m,row.worst_circuit);
    // 4C W6b: the tray is fed over the riser from the 2F panel (100 m + 3.9 m up is nearer
    // than the 1F panel's 100 m + 7.8 m); no circuit passes, and it says so
    assert_eq!(row.drop_text(), "다른 층 분전반 EP-1(2F)에서 입상으로 이어진 경로 244.1 m, 전압강하 미검토");
    let tray = card.checks.iter().find(|c| c.code == "TRAY").unwrap();
    assert!(tray.reason.starts_with("합격 340.6 m / 340.6 m"), "{}", tray.reason);
    // 5B-2 (w6b review later-2, g9): with a panel of its own on 3F, far from the tray,
    // every 3F load is on that panel's circuits and none goes over the tray: the tray
    // has no load beyond, so no drop is left unchecked and the summary counts it with
    // the trays no circuit passes
    let (q, m) = script(&p, 0, "PANEL pos=(0,20000) w=800 d=300");
    let report = crate::mepeng::analyze_cable_trays(&q, &Default::default());
    let row = report.rows.iter().find(|r| r.level == 0 && r.length_m > 100.0).unwrap();
    assert_eq!(row.drop_text(), format!("다른 층 분전반 EP-1(2F)에서 입상으로 이어진 경로 244.1 m, {}", crate::mepeng::TRAY_NO_LOAD_BEYOND), "{m:?}");
    let card = crate::autobim::score_with_table(&q, &BimCheckConfig::default());
    let tray = card.checks.iter().find(|c| c.code == "TRAY").unwrap();
    assert!(!tray.reason.contains(crate::mepeng::TRAY_DROP_UNREVIEWED), "{}", tray.reason);
}

/// 2h 1 (risers-5 (1)): storeys 1F-3F and RF, a supply duct riser 1F to RF, an AHU on
/// RF; diffusers 3,000, 2,400 and 3,600 CMH: the 3F section carries 9,000 CMH, at
/// 400x300 20.83 m/s and 12.44 Pa/m by hand and in the app; AUTOSIZE puts every
/// section in its limits, and a smaller 3F section is a fault again.
#[test]
fn duct_risers_carry_what_passes() {
    let p = with_levels(&[("1F", 0.0, 3900.0), ("2F", 3900.0, 3900.0), ("3F", 7800.0, 3900.0), ("RF", 11_700.0, 3900.0)]);
    let (p, _) = script(&p, 0, "RISER at=(0,0) kind=DUCT to=3");
    for flows in [[3000, 3000, 3000], [3000, 2400, 3600]] {
    let mut p = p.clone();
    for (l, q) in flows.into_iter().enumerate() {
        p = script(&p, l, &format!("DUCT from=(200,0) to=(4000,0) w=400 h=300\nTERMINAL pos=(4000,0) flow={q}")).0;
    }
    let (p, _) = script(&p, 3, "EQUIP pos=(200,1500) type=ahu w=1000 d=1000 h=1500\nDUCT from=(200,0) to=(200,1000) w=400 h=300");
    let stub = |p: &Project, l: usize| p.elements.iter().find(|e| e.level == l && e.note.starts_with("RISER ")).unwrap().id;
    let row = |p: &Project, id: u64| crate::airflow::compute(p, &crate::airflow::Limits::default()).ducts.into_iter().find(|d| d.id == id).unwrap();
    let s3 = row(&p, stub(&p, 2));
    let (v, a) = (9000.0 / 3600.0 / (0.4 * 0.3), 0.4 * 0.3);
    assert!((v - 20.83f64).abs() < 0.01 && a > 0.0);
    assert!((s3.flow - 9000.0).abs() < 1.0 && (s3.v - v).abs() < 0.01 && (s3.r - 12.44).abs() < 0.01, "{s3:?}");
    assert!(matches!(s3.state, crate::airflow::State::Fast), "{s3:?}");
    // AUTOSIZE: every riser section in its limits
    let (q, m) = script(&p, 0, "AUTOSIZE level=all");
    let af = crate::airflow::compute(&q, &crate::airflow::Limits::default());
    let stubs: Vec<&crate::airflow::DuctFlow> = af.ducts.iter().filter(|d| q.get(d.id).is_some_and(|e| e.note.starts_with("RISER "))).collect();
    assert_eq!(stubs.len(), 4);
    assert!(stubs.iter().all(|d| matches!(d.state, crate::airflow::State::Ok)), "{m:?} {stubs:?}");
    let card = crate::autobim::score_with_table(&q, &BimCheckConfig::default());
    assert!(!card.defects.iter().any(|d| d.code == "DUCT_OVER_LIMIT"));
    // the 3F section back to what one storey needs: a fault again
    let (r, _) = script(&q, 2, &format!("SET id={} w=500 h=300", stub(&q, 2)));
    let card = crate::autobim::score_with_table(&r, &BimCheckConfig::default());
    assert!(card.defects.iter().any(|d| d.code == "DUCT_OVER_LIMIT" && d.element_ids.contains(&stub(&r, 2))), "{:?}", card.defects.iter().map(|d| &d.message).collect::<Vec<_>>());
    }
}

/// 2h 1 (risers-6): office 3 storeys, an empty B1 and RF, a drain riser on RF: with the
/// drain joined to a chiller it still goes down to B1 (4 risers to carry on there), and
/// a duct in its way on B1 is a fault.
#[test]
fn drains_go_down_whatever_they_join() {
    let rb = crate::brief::parse_brief_bytes(br#"{"preset":"office","levels":3}"#).unwrap();
    let mut p = run_autonomous_bim_loop(&Project::blank(), &rb, &offline(), None).project;
    p.push_level_at("B1".into(), -3900.0, 3900.0);
    p.push_level_at("RF".into(), 11_700.0, 3900.0);
    let (b1, rf) = (index_of(&p, "B1"), index_of(&p, "RF"));
    let (p, _) = script(&p, rf, "RISER at=(1500,6400) kind=PIPE sys=san");
    let carry = |q: &Project| -> String {
        crate::autobim::score_with_table(q, &BimCheckConfig::default()).defects.iter().filter(|d| d.code == "RISER_NOT_CONTINUED" && d.level == b1).map(|d| d.message.clone()).collect()
    };
    let before = carry(&p);
    assert!(before.starts_with("B1에 입상 4개를 이어야 함") && before.contains("오수 (1500,6400)"), "{before}");
    let (q, m) = script(&p, rf, "PIPE from=(1500,6400) to=(1500,9000) z=1950 dn=100 sys=san\nEQUIP pos=(1500,9900) type=chiller w=1000 d=1800 h=1500");
    let g = crate::mepnet::riser_groups(&q).into_iter().find(|g| g.class == crate::mepnet::RunClass::Pipe(PipeSys::Sanitary)).unwrap();
    assert_eq!(g.flow, crate::mepnet::Flow::Down, "{m:?}");
    assert_eq!(carry(&q), before);
    // a duct in the way of the drain on B1
    let (r, _) = script(&q, b1, "DUCT from=(1000,6400) to=(2500,6400) z=2000 w=400 h=300");
    let card = crate::autobim::score_with_table(&r, &BimCheckConfig::default());
    assert!(card.defects.iter().any(|d| d.code == "RISER_BLOCKED" && d.level == b1 && d.message.contains("오수")), "{:?}", card.defects.iter().map(|d| &d.message).collect::<Vec<_>>());
}

/// 2g 3.2 (risers-2): what stands in a riser's way on a storey with a stub is critical;
/// a 1F RISER does not hide it; the office as designed has none.
#[test]
fn riser_spots_on_storeys_with_stubs() {
    let p = with_levels(&[("1F", 0.0, 3900.0), ("2F", 3900.0, 3900.0), ("3F", 7800.0, 3900.0)]);
    let res = run_at(&p, 0, 3);
    let base = res.project;
    let blocked = |q: &Project| crate::autobim::score_with_table(q, &BimCheckConfig::default()).defects.iter().filter(|d| d.code == "RISER_BLOCKED" && d.severity == DefectSeverity::Critical).count();
    assert_eq!(blocked(&base), 0);
    for (lvl, s) in [
        (1, "EQUIP pos=(300,6000) type=fan w=600 d=600 h=1500"),
        (1, "COLUMN p=(100,6300) w=300 d=300 h=2500"),
        (1, "PANEL pos=(300,6250) w=400 d=250 h=1800"),
        (0, "PIPE from=(100,6200) to=(1000,6200) z=1000 dn=50 sys=cw"),
        (0, "EQUIP pos=(300,6000) type=fan w=600 d=600 h=1500"),
    ] {
        let (q, m) = script(&base, lvl, s);
        assert!(blocked(&q) >= 1, "{s}: {m:?}");
    }
    // a 1F AHU in the way of the 2F riser stays a fault with a 1F RISER
    let p = with_levels(&[("1F", 0.0, 3900.0), ("2F", 3900.0, 3900.0)]);
    let (p, _) = script(&p, 0, "EQUIP pos=(300,6200) type=ahu w=800 d=800 h=1500");
    let res = run_at(&p, 1, 1);
    assert!(blocked(&res.project) >= 1);
    let (q, m) = script(&res.project, 0, "RISER at=(300,6200) kind=PIPE sys=fire");
    assert!(blocked(&q) >= 1, "{m:?}");
}

fn run_json(p: &Project, json: &str) -> crate::autobim::AutoBimResult {
    let mut rb = crate::brief::parse_brief_bytes(json.as_bytes()).unwrap();
    rb.base = Some(crate::brief::BriefBase::Current);
    run_autonomous_bim_loop(p, &rb, &offline(), None)
}

fn no_room(p: &Project) -> usize {
    crate::autobim::score_with_table(p, &BimCheckConfig::default()).defects.iter().filter(|d| d.code == "FIXTURE_NO_ROOM" && d.severity == DefectSeverity::Critical).map(|d| d.measured.trim_end_matches('개').parse::<usize>().unwrap_or(1)).sum()
}

/// 2g 5.1, 5.2 (rest-1, rest-2): the diffuser places a run left empty stay with their
/// storey's row: other storeys' runs leave them, a storey deleted takes its own, they
/// are saved; only a supply diffuser in the cell (as the layout drew it) fills one.
#[test]
fn empty_places_stay_with_their_storeys() {
    let five = [("B1", -3900.0, 3900.0), ("1F", 0.0, 3900.0), ("2F", 3900.0, 3900.0), ("3F", 7800.0, 3900.0)];
    let tight = |l: usize, n: usize| format!(r#"{{"preset":"office","corridor_mm":1200,"level":{l},"levels":{n},"floor_height_mm":3900}}"#);
    // 1) 1F tight, then 2F with no services: 1F's stays
    let p = with_levels(&five);
    let a = run_json(&p, &tight(1, 1)).project;
    let one = no_room(&a);
    assert!(one >= 1, "1F에 놓지 못한 자리 없음");
    let b = run_json(&a, r#"{"preset":"office","level":2,"levels":1,"floor_height_mm":3900,"include_duct":false,"include_pipe":false,"include_tray":false}"#).project;
    assert_eq!(no_room(&b), one);
    // 2) 1F and 2F at once, then a plain 3F
    let c = run_json(&p, &tight(1, 2)).project;
    let two = no_room(&c);
    assert_eq!(two, 2 * one);
    assert_eq!(no_room(&run_json(&c, r#"{"preset":"office","level":3,"levels":1,"floor_height_mm":3900}"#).project), two);
    // 3) B1-2F tight, then 3F tight: the sum
    let d = run_json(&p, &tight(0, 3)).project;
    let three = no_room(&d);
    let e = run_json(&d, &tight(3, 1)).project;
    assert_eq!(no_room(&e), three + one);
    // saved and opened again
    let back: Project = serde_json::from_str(&serde_json::to_string(&e).unwrap()).unwrap();
    assert_eq!(no_room(&back), three + one);
    // 4) 1F, 2F, then 2F deleted
    let mut f = run_json(&a, &tight(2, 1)).project;
    f.remove_level(2);
    assert_eq!(no_room(&f), one);
    // 5.2: a supply diffuser inside the cell as drawn fills it; a grille with no air does not
    let row = a.run_table.rows.iter().find(|r| r.level == 1).unwrap();
    let cell = row.empty_cells[0].clone();
    assert!(cell.hx > 0.0 && cell.hy > 0.0 && (cell.hx - cell.hy).abs() > 1.0, "{cell:?}");
    let (wide, at) = if cell.hx > cell.hy { (cell.hx, p2(cell.at[0] + cell.hx * 0.9, cell.at[1])) } else { (cell.hy, p2(cell.at[0], cell.at[1] + cell.hy * 0.9)) };
    assert!(wide > cell.half);
    let mut g = a.clone();
    g.add(2, Kind::Terminal { p: at, size: 600.0, flow: 300.0, z: 2700.0, sys: crate::model::DuctSys::Supply });
    assert_eq!(no_room(&g),one);
    g.add(1, Kind::Terminal { p: p2(cell.at[0], cell.at[1]), size: 100.0, flow: 0.0, z: 2700.0, sys: crate::model::DuctSys::Exhaust });
    assert_eq!(no_room(&g), one);
    g.add(1, Kind::Terminal { p: at, size: 600.0, flow: 300.0, z: 2700.0, sys: crate::model::DuctSys::Supply });
    assert_eq!(no_room(&g), one - 1);
    // a run with no ducts has no diffuser places
    let h = run_json(&p, r#"{"preset":"office","corridor_mm":1200,"level":1,"levels":1,"floor_height_mm":3900,"include_duct":false}"#);
    assert!(!h.issues.iter().any(|i| i.message.contains("FIXTURE_NO_ROOM")) && h.project.run_table.rows.iter().all(|r| r.empty_cells.is_empty()), "{:?}", h.issues);
}

/// 2g 5.3 (rest-3): obstacles and tie-ins are checked with the storeys the run uses.
#[test]
fn brief_storeys_are_the_runs() {
    let p = with_levels(&[("1F", 0.0, 3900.0), ("B1", -3900.0, 3900.0), ("2F", 3900.0, 3900.0)]);
    let check = |json: &str| {
        let mut rb = crate::brief::parse_brief_bytes(json.as_bytes()).unwrap();
        rb.base = Some(crate::brief::BriefBase::Current);
        crate::brief::finish_references(&mut rb, None, Some(&p)).map_err(|e| e.problems.join(" "))
    };
    let base = r#""preset":"office","level":0,"levels":2"#;
    assert!(check(&format!(r#"{{{base},"external_obstacles":[{{"level":2,"cx":6000,"cy":4000,"hw":600,"hd":600}}]}}"#)).is_ok());
    let e = check(&format!(r#"{{{base},"external_obstacles":[{{"level":1,"cx":6000,"cy":4000,"hw":600,"hd":600}}]}}"#)).unwrap_err();
    assert!(e.contains("B1이 이번 실행의 층(1F, 2F)에 없음"), "{e}");
    let e = check(&format!(r#"{{{base},"tie_ins":[{{"name":"T","kind":"Pipe","level":1,"x_mm":0,"y_mm":1000,"elev_mm":2800,"size_mm":100}}]}}"#)).unwrap_err();
    assert!(e.contains("tie_ins[0] T: B1이"), "{e}");
    assert!(check(&format!(r#"{{{base},"ref_obstacles":[[[5000,3000,3300],[5600,3400,3600]]]}}"#)).is_ok());
}

/// 2g 2.4 (rest-6) and 5.4 (rest-5): a storey name with brackets stays whole in the run
/// table; a deleted tie-in's note is marked as the run's.
#[test]
fn storey_table_and_tie_in_notes() {
    let p = with_levels(&[("1F (로비)", 0.0, 3900.0), ("2F|상부", 3900.0, 3900.0)]);
    let a = run_at(&p, 0, 1).project;
    let b = run_at(&a, 1, 1);
    let md = crate::autobim::storey_sources(&b.project);
    assert!(md.contains("| 1F (로비) | 1F (로비) 실행 |") && md.contains("| 2F\\|상부 |"), "{md}");
    let brief = r#"{"preset":"office","tie_ins":[{"name":"T1","kind":"Pipe","level":0,"x_mm":-1500,"y_mm":8000,"elev_mm":2800,"size_mm":100}]}"#;
    let res = run_json(&with_levels(&[("1F", 0.0, 3900.0)]), brief);
    let rec = crate::autobim::RunRecord::of(&res, None, &BimCheckConfig::default());
    let mut q = res.project.clone();
    q.elements.retain(|e| !e.note.contains("TIE_IN") && !e.note.contains("T1"));
    let pkg = crate::autobim::package_current(&q, None, Some(&rec), "");
    let text: String = pkg.files.iter().filter(|(k, _)| k.ends_with(".md")).map(|(_, v)| String::from_utf8_lossy(v).to_string()).collect();
    let lines: Vec<&str> = text.lines().filter(|l| l.contains("TIE_IN T1")).collect();
    assert!(!lines.is_empty() && lines.iter().all(|l| l.contains("실행 직후")), "{lines:?}");
}
#[test]
fn clearance_lines_match_actual_overlaps() {
    for (json, id) in [(r#"{"preset":"cleanroom","corridor_mm":1400,"cmh_per_terminal":200}"#,1129), (r#"{"preset":"datacenter","cmh_per_terminal":280}"#,737)] {
        let rb = crate::brief::parse_brief_bytes(json.as_bytes()).unwrap();
        let r = run_autonomous_bim_loop(&Project::blank(), &rb, &offline(), None);
        let d = &r.scorecard.defects;
        let overlap: BTreeSet<_> = d.iter().filter(|v| matches!(v.code.as_str(), "MEP_STACKED_RUN" | "RUN_IN_WALL")).flat_map(|v| v.element_ids.iter()).collect();
        let lines: Vec<_> = d.iter().filter(|v| v.code == "ROUTE_CLEARANCE" && overlap.contains(&v.element_ids[0])).collect();
        let bad: Vec<_> = lines.iter().filter(|v| v.message.contains("겹치지 않음")).collect();
        assert!(bad.is_empty() && lines.iter().any(|v| v.element_ids.contains(&id) && (v.message.contains("와 겹침") || v.message.contains("벽 #"))), "{json}: {} of {}, {:?}", bad.len(), lines.len(), lines.first());
    }
}

#[test]
fn storey_limits_and_tags() {
    let p=with_levels(&[("A",0.0,3900.0),("B",0.5,3900.0),("2F",3900.0,3900.0)]);
    assert_eq!(p.level_below(1),None);
    let p=with_levels(&[("A 1F",0.0,3900.0),("A 2F",3900.0,3900.0),("B 2F",3900.0,3900.0)]);
    assert_eq!(p.storeys_between(0,2).iter().collect::<Vec<_>>(),[0,2]);
    let p=with_levels(&[("1F",0.0,3900.0),("B1",-3900.0,3900.0)]);
    let v=crate::model::Storeys::from(0..1).with(&(1..2).into(),&p);
    assert_eq!(v.iter().collect::<Vec<_>>(),[1,0]);
    let p=with_levels(&[("Zone3F",0.0,3900.0),("3FL",3900.0,3900.0),("옥탑1층",7800.0,3900.0)]);
    assert_eq!(p.storey_tags(),["1","3","옥탑1"]);
    let p=with_levels(&[("본관 1F",0.0,3900.0),("본관 2F",3900.0,3900.0)]);
    let (p,_)=script(&p,0,"RISER at=(0,0) kind=PIPE sys=fire to=1");
    assert_eq!(p.elements.iter().filter(|e|e.note.starts_with("RISER 본관_1F->본관_2F ")).count(),2);
}

#[test]
fn riser_link_limits_and_feeds() {
    use crate::mepnet::{Connectivity,Flow,riser_groups,riser_links};
    let c=Connectivity {runs:1,..Default::default()};
    assert!((c.ratio_with(8,1)-0.9).abs()<1e-6);
    let p=with_levels(&[("1F",0.0,3900.0),("2F",3900.0,3900.0),("3F",7800.0,3900.0)]);
    let stub=|p:&mut Project,l,x:f32,sys| {
        let i=p.add(l,Kind::Pipe {a:p2(x+200.0,0.0),b:p2(x,0.0),dia:100.0,z:1950.0,sys});
        p.get_mut(i).unwrap().note=format!("RISER 1F->3F fire OUT={x:.1},0.0 HEADS=80");
    };
    for (dx,sys,n) in [(0.0,PipeSys::Fire,1),(30.0,PipeSys::Fire,1),(300.0,PipeSys::Fire,2),(0.0,PipeSys::ColdWater,2)] {
        let mut q=p.clone();
        stub(&mut q,0,0.0,PipeSys::Fire);
        stub(&mut q,1,dx,sys);
        assert_eq!(riser_groups(&q).len(),n);
        assert_eq!(riser_links(&q).len(),2-n);
    }
    let pump=|p:&mut Project,l,et| {
        p.add(l,Kind::Equip { p:p2(500.0,0.0), w:600.0,d:600.0,h:1000.0,rot:0.0,et,name:String::new() });
    };
    let mut water=p.clone();
    for l in 0..3 {stub(&mut water,l,0.0,PipeSys::HwSupply);}
    pump(&mut water,1,EquipType::Chiller);
    assert_eq!(riser_groups(&water)[0].flow,Flow::From(1));
    let mut q=p.clone();
    for l in 0..3 {stub(&mut q,l,0.0,PipeSys::Fire);}
    pump(&mut q,0,EquipType::Pump);
    pump(&mut q,2,EquipType::Pump);
    q.add(1,Kind::Sprinkler {p:p2(100.0,0.0),z:1950.0});
    assert_eq!(riser_groups(&q)[0].flow,Flow::Many);
    let card=|q:&Project|crate::bimcheck::evaluate_bim_gates(q,&BimCheckConfig::default());
    assert!(card(&q).defects.iter().any(|d|d.code=="RISER_NOT_SIZED" && d.message.contains("공급원이 2개 이상") && d.severity==DefectSeverity::Warning));
    let mut q=p.clone();
    for x in [0.0,5000.0] {stub(&mut q,0,x,PipeSys::Fire);}
    assert_eq!(riser_groups(&q).len(),2);
    assert!(riser_groups(&q).iter().all(|g|g.stubs[0].own==0.0));
    assert!(!card(&q).defects.iter().any(|d|d.code=="RISER_UNDERSIZED"));
    q.add(0,Kind::Pipe {a:p2(200.0,0.0),b:p2(5200.0,0.0),dia:100.0,z:1950.0,sys:PipeSys::Fire});
    for j in 0..20 {q.add(0,Kind::Sprinkler {p:p2(500.0+j as f32*200.0,0.0),z:1950.0});}
    let groups=riser_groups(&q);
    assert_eq!(groups.len(),1);
    assert_eq!(groups[0].stubs.iter().map(|s|s.own).collect::<Vec<_>>(),[10.0,10.0]);
    let mut q=p.clone();
    stub(&mut q,0,0.0,PipeSys::Fire);
    stub(&mut q,2,0.0,PipeSys::Fire);
    q.add(1,Kind::Pipe {a:p2(200.0,0.0),b:p2(5200.0,0.0),dia:100.0,z:1950.0,sys:PipeSys::Fire});
    q.add(1,Kind::Sprinkler {p:p2(3000.0,0.0),z:1950.0});
    let missing=card(&q);
    assert!(missing.defects.iter().any(|d|d.level==1 && (d.code=="MEP_NO_SOURCE" || d.code=="MEP_UNSERVED")));
    stub(&mut q,1,0.0,PipeSys::Fire);
    assert!(card(&q).check("CONN").unwrap().ratio-missing.check("CONN").unwrap().ratio>0.05);
}

#[test]
fn same_and_other_storey_pairs() {
    use crate::model::DuctSys;
    let card=|q:&Project|crate::bimcheck::evaluate_bim_gates(q,&BimCheckConfig::default());
    for (case,expected) in [("tee",[0,1]),("riser",[0,0]),("head",[0,1]),("crossing",[1,1]),("column",[1,1])] {
        for (l,want) in expected.into_iter().enumerate() {
            let mut p=with_levels(&[("1F",0.0,3900.0),("2F",3900.0,3900.0)]);
            let dz=3900.0*l as f32;
            let pipe=|z|Kind::Pipe{a:p2(0.0,0.0),b:p2(2000.0,0.0),dia:150.0,z,sys:PipeSys::Fire};
            let duct=|a,b,z|Kind::Duct{a,b,w:400.0,h:400.0,z,sys:DuctSys::Supply};
            match case {
                "head"=> {
                    p.add(0,pipe(6650.0));
                    p.add(l,Kind::Sprinkler{p:p2(1000.0,0.0),z:6600.0-dz});
                }
                "riser"=> {
                    for (k,z) in [(0,3850.0),(l,3850.0-dz)] {
                        let id=p.add(k,pipe(z));
                        p.get_mut(id).unwrap().note="RISER 1F->2F fire OUT=0.0,0.0".into();
                    }
                }
                "column"=> {
                    p.add(0,Kind::Column{p:p2(1000.0,0.0),w:500.0,d:500.0,h:4500.0});
                    p.add(l,pipe(4100.0-dz));
                }
                _=> {
                    p.add(0,duct(p2(0.0,0.0),p2(2000.0,0.0),3800.0));
                    p.add(l,duct(p2(1000.0,if case=="tee" {0.0} else {-1000.0}),p2(1000.0,1000.0),3900.0-dz));
                }
            }
            let c=card(&p);
            assert_eq!(c.defects.iter().filter(|d|d.code=="CLASH_HARD_3D").count(),want,"{case} {l} {:?}",c.defects);
        }
    }
    let mut p=Project::blank();
    p.add(0,Kind::Column{p:p2(0.0,0.0),w:1500.0,d:1500.0,h:3500.0});
    p.add(0,Kind::Equip{p:p2(0.0,0.0),w:600.0,d:600.0,h:1200.0,rot:0.0,et:EquipType::Pump,name:String::new()});
    p.add(0,Kind::Duct{a:p2(5000.0,0.0),b:p2(10000.0,0.0),w:400.0,h:300.0,z:3000.0,sys:DuctSys::Supply});
    assert!(card(&p).check("CLASH").unwrap().ratio<1.0);
    let mut q=with_levels(&[("1F",0.0,3900.0),("2F",3900.0,3900.0),("3F",7800.0,3900.0)]);
    q.add(2,Kind::Pipe{a:p2(0.0,0.0),b:p2(2000.0,0.0),dia:100.0,z:-500.0,sys:PipeSys::Sanitary});
    let reach=crate::autobim::reaching_elements(&q,&(0..2).into());
    // DN100 has a 114.3 mm outside diameter, so 500 + 57.15 reaches the floor below.
    assert_eq!(reach.len(),1);
    assert!(!reach[0].below && (reach[0].depth-557.15).abs()<0.01);
}
