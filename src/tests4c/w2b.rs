//! 4C W2b (W2 review): a power tray and a communication tray that overlap or touch are a
//! clash between two systems; `SET sys=` takes a tray; the AI BOM keeps the systems apart;
//! and tests for the review's surviving mutants 4, 8, 9, 10 (in `pdfplot`), 11, 12, 13, 20.
use crate::bimcheck::BimCheckConfig;
use crate::mepnet::connectivity;
use crate::model::{p2, Kind, Project, TraySys};

const LABELS: &[u8] = include_bytes!("power-comm-labels-0.planbom");

fn tray(a: (f32, f32), b: (f32, f32), z: f32, sys: TraySys) -> Kind {
    Kind::Tray { a: p2(a.0, a.1), b: p2(b.0, b.1), w: 150., h: 100., z, sys }
}

/// Engineering clashes between the trays, and the CLASH defect codes of the scorecard.
fn clashes(p: &Project) -> (usize, Vec<String>) {
    let n = crate::bimcheck::engineering_clashes(p, &BimCheckConfig::default()).len();
    let card = crate::autobim::score_with_table(p, &BimCheckConfig::default());
    let mut codes: Vec<String> = card.defects.iter().filter(|d| d.check == "CLASH").map(|d| d.code.clone()).collect();
    codes.sort();
    (n, codes)
}

/// The two trays of each scene, all 150x100: (name, first, second).
fn scenes() -> Vec<(&'static str, ((f32, f32), (f32, f32), f32), ((f32, f32), (f32, f32), f32))> {
    vec![
        // the review's repro: 2 m over each other at one height
        ("overlap", ((0., 0.), (4000., 0.), 3650.), ((2000., 0.), (6000., 0.), 3650.)),
        // an L: the ends meet at (4000,0); the corners overlap 75 x 75 mm
        ("L", ((0., 0.), (4000., 0.), 3650.), ((4000., 0.), (4000., 4000.), 3650.)),
        // a T: the branch ends on the main's centre line
        ("T", ((0., 0.), (4000., 0.), 3650.), ((2000., 0.), (2000., 4000.), 3650.)),
        // side by side, the sides touching (centres 150 mm apart)
        ("side", ((0., 0.), (4000., 0.), 3650.), ((0., 150.), (4000., 150.), 3650.)),
        // one over the other, 50 mm apart in height
        ("apart", ((0., 0.), (4000., 0.), 3650.), ((0., 0.), (4000., 0.), 3500.)),
    ]
}

fn scene(first: ((f32, f32), (f32, f32), f32), second: ((f32, f32), (f32, f32), f32), s1: TraySys, s2: TraySys) -> Project {
    let mut p = Project::blank();
    p.add(0, tray(first.0, first.1, first.2, s1));
    p.add(0, tray(second.0, second.1, second.2, s2));
    p
}

/// W2b: every scene with both trays power gives what it gave before (the review measured the
/// stacked repro as `MEP_STACKED_RUN`); this test also passes on W2 unchanged.
#[test]
fn w2b_power_scenes_unchanged() {
    let want: [(&str, (usize, Vec<&str>)); 5] = [
        ("overlap", (0, vec!["MEP_STACKED_RUN"])),
        ("L", (0, vec![])),
        ("T", (0, vec![])),
        ("side", (0, vec![])),
        ("apart", (0, vec![])),
    ];
    for ((name, f, s), (wname, (n, codes))) in scenes().into_iter().zip(want) {
        assert_eq!(name, wname);
        let p = scene(f, s, TraySys::Power, TraySys::Power);
        assert_eq!(clashes(&p), (n, codes.iter().map(|c| c.to_string()).collect::<Vec<_>>()), "{name}");
    }
}

/// W2b (the review's condition): with the second tray communication, the overlap, the L and
/// the T are clashes between two systems (`CLASH_HARD_3D`), not one system's joint; trays
/// that only touch side to side or are apart in height are no clash; two communication trays
/// in an L are joined as before.
#[test]
fn w2b_power_against_comm_is_a_clash() {
    let want = [("overlap", 1), ("L", 1), ("T", 1), ("side", 0), ("apart", 0)];
    for ((name, f, s), (wname, n)) in scenes().into_iter().zip(want) {
        assert_eq!(name, wname);
        for (s1, s2) in [(TraySys::Power, TraySys::Comm), (TraySys::Comm, TraySys::Power)] {
            let p = scene(f, s, s1, s2);
            let (got, codes) = clashes(&p);
            assert_eq!(got, n, "{name} {s1:?}/{s2:?} {codes:?}");
            assert_eq!(codes.iter().filter(|c| *c == "CLASH_HARD_3D").count(), n, "{name} {codes:?}");
            assert!(!codes.iter().any(|c| c == "MEP_STACKED_RUN"), "{name} {codes:?}");
        }
        // one system again (communication): as for power
        let p = scene(f, s, TraySys::Comm, TraySys::Comm);
        let (got, codes) = clashes(&p);
        assert_eq!(got, 0, "{name} comm/comm {codes:?}");
    }
}

/// W2b: `power-comm-labels-0` with #3 communication. #2 (power) runs x 3750..6750 at
/// y 7000, z 3600..3700; #3 (communication) x 750..3750 at y 7100, z 3550..3650. Their plan
/// outlines share y 7025..7075 and their heights 3600..3650, but in x they only meet at
/// 3750 (end to end), so no volume is shared: no clash, and the estimate stays 2,335,341 won.
#[test]
fn w2b_labels_comm_meets_end_to_end_without_a_clash() {
    let mut p = crate::model::read_project_report(LABELS).expect("fixture").0;
    let i = p.index_of(3).unwrap();
    if let Kind::Tray { sys, .. } = &mut p.elements[i].kind {
        *sys = TraySys::Comm;
    }
    assert_eq!(clashes(&p).0, 0);
    let e = crate::kestimate::compute_korean_estimate(&p, &Default::default());
    assert_eq!(e.summary.grand_total.round(), 2_335_341.0);
}

/// W2b: the other users of the service key. Two trays one over the other (130 mm apart in
/// height) through one wall: one sleeve while both are power, two when one is communication
/// (two systems never share a sleeve, as ducts and pipes of two systems do not).
#[test]
fn w2b_sleeves_by_system() {
    let build = |s2: TraySys| {
        let mut p = Project::blank();
        p.add(0, Kind::Wall { a: p2(2000., -2000.), b: p2(2000., 2000.), t: 200., h: 4000., wt: crate::model::WallType::Int200 });
        p.add(0, tray((0., 0.), (4000., 0.), 3650., TraySys::Power));
        p.add(0, tray((0., 0.), (4000., 0.), 3520., s2));
        p
    };
    let groups = |p: &Project| -> Vec<usize> { crate::mepeng::wall_sleeves(p, 50.0).iter().map(|g| g.services.len()).collect() };
    assert_eq!(groups(&build(TraySys::Power)), vec![2]);
    assert_eq!(groups(&build(TraySys::Comm)), vec![1, 1]);
}

fn run(p: &Project, script: &str) -> crate::planscript::ScriptPreview {
    crate::planscript::preview_script(p, 0, script)
}

/// W2b: `SET id=… sys=power|comm` on a tray, as on a duct or pipe; any other value is an
/// error and changes nothing.
#[test]
fn w2b_set_sys_on_a_tray() {
    let made = run(&Project::blank(), "TRAY from=(0,0,3400) to=(4000,0,3400) w=300 h=100");
    let id = made.proj.elements[0].id;
    let sys = |p: &Project| match p.get(id).unwrap().kind { Kind::Tray { sys, .. } => sys, _ => unreachable!() };
    let comm = run(&made.proj, &format!("SET id={id} sys=comm"));
    assert_eq!(comm.err_count, 0, "{:?}", comm.outcomes);
    assert_eq!(sys(&comm.proj), TraySys::Comm);
    let back = run(&comm.proj, &format!("SET id={id} sys=POWER"));
    assert_eq!(back.err_count, 0, "{:?}", back.outcomes);
    assert_eq!(sys(&back.proj), TraySys::Power);
    let bad = run(&comm.proj, &format!("SET id={id} sys=fire"));
    assert_eq!(bad.err_count, 1);
    assert_eq!(sys(&bad.proj), TraySys::Comm);
}

fn hangers(p: &Project) -> Vec<(String, f64)> {
    let joins = crate::model::compute_joins(p);
    let tk = crate::aibom::takeoff(p, &joins, None, false, true);
    crate::aibom::rule_draft(&tk).lines.iter().filter(|l| l.item.contains("트레이 행거") || l.item.contains("Tray hanger")).map(|l| (l.spec.clone(), l.qty)).collect()
}

/// W2b: the AI BOM draft has one hanger row per system and size when a communication tray is
/// there; with power only the rows are what they were (one row, the old spec text).
#[test]
fn w2b_ai_bom_hangers_by_system() {
    let mut p = Project::blank();
    p.add(0, tray((0., 0.), (3000., 0.), 3650., TraySys::Power));
    p.add(0, tray((0., 1000.), (3000., 1000.), 3650., TraySys::Power));
    let power = hangers(&p);
    assert_eq!(power.len(), 1, "{power:?}");
    assert!(power[0].0.starts_with("150x100 · "), "{power:?}");
    assert_eq!(power[0].1, 4.0);
    let i = p.elements.len() - 1;
    if let Kind::Tray { sys, .. } = &mut p.elements[i].kind {
        *sys = TraySys::Comm;
    }
    let split = hangers(&p);
    assert_eq!(split.len(), 2, "{split:?}");
    assert_eq!(split[0], power.iter().map(|(s, _)| (s.clone(), 2.0)).next().unwrap());
    assert!(split[1].0.starts_with(&format!("150x100 {} · ", TraySys::Comm.name())), "{split:?}");
    assert_eq!(split[1].1, 2.0);
}

fn two_trays() -> Project {
    let mut p = Project::blank();
    p.add(0, tray((0., 0.), (4000., 0.), 3650., TraySys::Power));
    p.add(0, tray((0., 2000.), (4000., 2000.), 3650., TraySys::Comm));
    p
}

/// Mutant 9: the tray report JSON of a model without communication trays has no `sys`, so
/// its MCP output is what it was; a communication row says `"sys":"Comm"`.
#[test]
fn w2b_tray_report_json_names_only_comm() {
    let mut p = two_trays();
    let rep = crate::mepeng::analyze_cable_trays(&p, &Default::default());
    let json = serde_json::to_string(&rep).unwrap();
    assert_eq!(json.matches("\"sys\"").count(), 1, "{json}");
    assert!(json.contains("\"sys\":\"Comm\""), "{json}");
    p.elements.pop();
    let json = serde_json::to_string(&crate::mepeng::analyze_cable_trays(&p, &Default::default())).unwrap();
    assert!(!json.contains("\"sys\""), "{json}");
}

/// Mutant 4: the revision comparison shows a tray changed from power to communication.
#[test]
fn w2b_revision_diff_shows_a_system_change() {
    let old = two_trays();
    let mut new = old.clone();
    if let Kind::Tray { sys, .. } = &mut new.elements[0].kind {
        *sys = TraySys::Comm;
    }
    let rep = crate::revdiff::compare_projects(&old, &new);
    assert_eq!(rep.modified, 1);
    let d = rep.diffs.iter().find(|d| d.id == new.elements[0].id).unwrap();
    assert!(d.detail.contains(&format!("{} -> {}", TraySys::Power.name(), TraySys::Comm.name())), "{}", d.detail);
    assert_eq!(crate::revdiff::compare_projects(&old, &old.clone()).modified, 0);
}

/// Mutant 8: the tray basis counts the communication tray apart, not as an assumed power row.
#[test]
fn w2b_tray_basis_counts_comm_apart() {
    let p = two_trays();
    let rep = crate::mepeng::analyze_cable_trays(&p, &Default::default());
    let s = crate::mepeng::tray_basis(&rep, 6000.0);
    // 4C W6 rule E13: was "... 통신 트레이 1건 (통신 케이블 단면 미입력 1건)"; the communication
    // part now says the drop is not applicable, then the fill rule and the KEC circuits
    use crate::mepeng::{COMM_AREA_MISSING, TRAY_DROP_NOT_APPLICABLE, TRAY_NO_CIRCUIT, TRAY_SINGLE_LAYER_UNCHECKED};
    assert_eq!(s, format!("A 태그 0건, 6000 mm2 가정 1건, 분전반 미연결 1건, 통신 트레이 1건 ({COMM_AREA_MISSING} 1건, {TRAY_DROP_NOT_APPLICABLE}), 채움은 60% 단면적 기준({TRAY_SINGLE_LAYER_UNCHECKED}), 전압강하는 KEC 회로 값: 모든 전력 트레이 {TRAY_NO_CIRCUIT}"));
}

/// Mutant 20: `describe()` names a communication tray's system and not a power tray's.
#[test]
fn w2b_describe_names_only_comm() {
    let p = two_trays();
    let (power, comm) = (p.elements[0].describe(), p.elements[1].describe());
    assert!(comm.contains(&format!("({})", TraySys::Comm.name())), "{comm}");
    assert!(!power.contains('('), "{power}");
}

/// Mutant 13 (the review's S5b): a light touched only by a communication tray. No power tray
/// touches a light anywhere, so lights are not expected on trays and none is unserved.
#[test]
fn w2b_light_on_comm_only_needs_no_tray() {
    let mut p = Project::blank();
    p.add(0, tray((0., 0.), (4000., 0.), 3650., TraySys::Comm));
    p.add(0, Kind::Light { p: p2(4000., 0.), w: 600., d: 600., z: 3000., rot: 0. });
    p.add(0, Kind::Light { p: p2(8000., 5000.), w: 600., d: 600., z: 3000., rot: 0. });
    let unserved: Vec<u64> = connectivity(&p).unserved.iter().flat_map(|(_, _, _, ids)| ids.clone()).collect();
    assert!(unserved.is_empty(), "{unserved:?}");
}

fn floors(n: usize) -> Project {
    let mut p = Project::blank();
    let first = p.levels[0].clone();
    p.levels.clear();
    for k in 0..n {
        let mut l = first.clone();
        l.name = format!("{}F", k + 1);
        l.elev = 3900. * k as f32;
        l.height = 3900.;
        p.levels.push(l);
    }
    p
}

/// A tray riser from 3F down to 1F with its 2F stub removed: the scorecard offers the RISER
/// command that carries a power tray riser on, and none for a communication one (RISER makes
/// power trays only).
fn riser_gap(sys: TraySys) -> String {
    let p = floors(3);
    let p = crate::planscript::preview_script(&p, 2, "TRAY from=(0,0) to=(4000,0) w=300 h=100 z=2600\nRISER at=(0,0) kind=TRAY to=0").proj;
    let mut p = p;
    p.elements.retain(|e| !(e.level == 1 && e.note.starts_with("RISER ")));
    for e in &mut p.elements {
        if let Kind::Tray { sys: s, .. } = &mut e.kind {
            *s = sys;
        }
    }
    let card = crate::autobim::score_with_table(&p, &BimCheckConfig::default());
    serde_json::to_string(&card.defects).unwrap()
}

/// Mutant 11.
#[test]
fn w2b_no_riser_command_for_a_comm_tray() {
    let power = riser_gap(TraySys::Power);
    assert!(power.contains("kind=TRAY"), "{power}");
    let comm = riser_gap(TraySys::Comm);
    assert!(!comm.contains("kind=TRAY"), "{comm}");
}

/// Mutant 12: the brief's tray system is the power trays. A one-storey office run with every
/// tray made communication has no tray system (`트레이 없음`).
#[test]
fn w2b_brief_tray_system_is_power() {
    use crate::autobim::{run_autonomous_bim_loop, AutoBimConfig, BimProgramBrief, BriefPreset};
    let mut brief = BimProgramBrief::from_preset(BriefPreset::OfficeStandard);
    brief.levels = 1;
    let rb = crate::brief::ResolvedBrief { brief, ..Default::default() };
    let res = run_autonomous_bim_loop(&Project::blank(), &rb, &AutoBimConfig { offline_mode: true, ..AutoBimConfig::default() }, None);
    let msgs = |p: &Project| -> Vec<String> {
        crate::autobim::score_with_table(p, &BimCheckConfig::default()).defects.into_iter().filter(|d| d.code == "BRIEF_MISMATCH").map(|d| d.message).collect()
    };
    let power = msgs(&res.project);
    assert!(!power.iter().any(|m| m.contains("트레이 없음")), "{power:?}");
    let mut p = res.project.clone();
    let mut n = 0;
    for e in &mut p.elements {
        if let Kind::Tray { sys, .. } = &mut e.kind {
            *sys = TraySys::Comm;
            n += 1;
        }
    }
    assert!(n > 0);
    let comm = msgs(&p);
    assert!(comm.iter().any(|m| m.contains("트레이 없음")), "{comm:?}");
}

/// W2b review (mutant 39): two trays crossing mid-span at one height. Two power trays (or
/// two communication trays) are one system without a joint there: the clash says to join
/// them ("이음이 없음"). A power tray and a communication tray are two systems: a clash
/// only, with no advice to join them.
#[test]
fn w2b_crossing_two_systems_has_no_join_hint() {
    let hint = "이음이 없음";
    for (s1, s2, joins) in [
        (TraySys::Power, TraySys::Power, true),
        (TraySys::Comm, TraySys::Comm, true),
        (TraySys::Power, TraySys::Comm, false),
        (TraySys::Comm, TraySys::Power, false),
    ] {
        let p = scene(((0., 0.), (4000., 0.), 3650.), ((2000., -2000.), (2000., 2000.), 3650.), s1, s2);
        let card = crate::autobim::score_with_table(&p, &BimCheckConfig::default());
        let hard: Vec<&String> = card.defects.iter().filter(|d| d.code == "CLASH_HARD_3D").map(|d| &d.message).collect();
        assert_eq!(hard.len(), 1, "{s1:?}/{s2:?} {hard:?}");
        assert_eq!(hard[0].contains(hint), joins, "{s1:?}/{s2:?} {hard:?}");
    }
}

/// W2b review (section 2): trays along a wall ((0,0)-(6000,0), 200 thick, so a run up to
/// 200 + 300 = 500 mm is a crossing) count as one run per system. Two 300 mm pieces end to
/// end on the wall's centre line: both power are one 600 mm run, `RUN_IN_WALL` on each
/// piece (2); power and communication are two 300 mm runs, none. Two 1,000 mm pieces are
/// over the limit either way: 2.
#[test]
fn w2b_run_along_a_wall_is_counted_per_system() {
    for (len, s2, want) in [
        (300., TraySys::Power, 2),
        (300., TraySys::Comm, 0),
        (1000., TraySys::Power, 2),
        (1000., TraySys::Comm, 2),
    ] {
        let mut p = Project::blank();
        p.add(0, Kind::Wall { a: p2(0., 0.), b: p2(6000., 0.), t: 200., h: 4000., wt: crate::model::WallType::Int200 });
        p.add(0, tray((1000., 0.), (1000. + len, 0.), 3650., TraySys::Power));
        p.add(0, tray((1000. + len, 0.), (1000. + 2. * len, 0.), 3650., s2));
        let card = crate::autobim::score_with_table(&p, &BimCheckConfig::default());
        let n = card.defects.iter().filter(|d| d.code == "RUN_IN_WALL").count();
        assert_eq!(n, want, "{len} mm power + {s2:?}");
    }
}
