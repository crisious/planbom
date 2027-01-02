//! 4C W2: power and communication trays are two systems (`Kind::Tray { sys }`).
//! Design A of the 4C plan: they never join, a communication tray only takes a panel,
//! needs no panel, has its fill judged only from `A=`, stays out of the feeder trace and
//! the KEC split, and its system is only ever what was written (never read from a name).
use crate::kestimate::{compute_korean_estimate, EstimateConfig, KoreanEstimate};
use crate::mepnet::{connectivity, vertical_links, RunClass};
use crate::model::{p2, Kind, Project, TraySys};

const LABELS: &[u8] = include_bytes!("power-comm-labels-0.planbom");

fn labels() -> Project {
    crate::model::read_project_report(LABELS).expect("fixture").0
}

fn set_sys(p: &mut Project, id: u64, s: TraySys) {
    let i = p.index_of(id).unwrap();
    match &mut p.elements[i].kind {
        Kind::Tray { sys, .. } => *sys = s,
        k => panic!("#{id} is {k:?}"),
    }
}

fn est(p: &Project) -> KoreanEstimate {
    compute_korean_estimate(p, &EstimateConfig::default())
}

fn line_qty(e: &KoreanEstimate, code: &str) -> Option<f64> {
    let q: Vec<f64> = e.lines.iter().filter(|l| l.code == code).map(|l| l.qty).collect();
    assert!(q.len() <= 1, "{code} twice");
    q.first().copied()
}

/// Tray vertical links as (class, length mm rounded).
fn tray_links(p: &Project) -> Vec<(RunClass, i64)> {
    let mut v: Vec<(RunClass, i64)> = vertical_links(p).into_iter().filter(|l| matches!(l.class, RunClass::Tray(_))).map(|l| (l.class, l.len_mm().round() as i64)).collect();
    v.sort();
    v
}

/// Measured on the base (orig-r4 + 07 + W1d) with the release build: 2,166,032 won as
/// drawn (both trays power, 1 link 1.8 m, 1 fitting), the same as the plan's pre-07
/// figure. With #3 communication: see `W2_LABELS_COMM_TOTAL`.
const BASE_LABELS_TOTAL: f64 = 2_166_032.0;
/// `power-comm-labels-0` with #3 made communication (4C W2, measured after the change):
/// two links (1.8 m power to EP-101, 1.75 m communication to EP-101), one power and one
/// communication tray fitting, the communication tray on its own `E-T-002` line.
/// The same as `power-comm-bare-0` (2,335,341 won, two links 3.55 m, two fittings):
/// the quantities split by system but every rate is the power tray's.
const W2_LABELS_COMM_TOTAL: f64 = 2_335_341.0;

#[test]
fn w2_labels_unchanged_while_both_trays_are_power() {
    let p = labels();
    assert_eq!(tray_links(&p), vec![(RunClass::Tray(TraySys::Power), 1800)]);
    let e = est(&p);
    assert_eq!(e.summary.grand_total.round(), BASE_LABELS_TOTAL);
    assert_eq!(line_qty(&e, "M-FB-T"), Some(1.0));
    for code in ["M-FB-TC", "E-T-002", "E-T-VL-C-150x100"] {
        assert_eq!(line_qty(&e, code), None, "{code}");
    }
}

#[test]
fn w2_labels_comm_tray_gets_its_own_link_fitting_and_lines() {
    let mut p = labels();
    set_sys(&mut p, 3, TraySys::Comm);
    assert_eq!(tray_links(&p), vec![(RunClass::Tray(TraySys::Power), 1800), (RunClass::Tray(TraySys::Comm), 1750)]);
    let e = est(&p);
    assert_eq!(line_qty(&e, "E-T-VL-150x100").map(|q| (q * 1000.).round()), Some(1800.0));
    assert_eq!(line_qty(&e, "E-T-VL-C-150x100").map(|q| (q * 1000.).round()), Some(1750.0));
    assert_eq!(line_qty(&e, "M-FB-T"), Some(1.0));
    assert_eq!(line_qty(&e, "M-FB-TC"), Some(1.0));
    assert_eq!(line_qty(&e, "E-T-001"), Some(3.0));
    assert_eq!(line_qty(&e, "E-T-002"), Some(3.0));
    assert_eq!(e.summary.grand_total.round(), W2_LABELS_COMM_TOTAL);
}

#[test]
fn w2_old_file_is_written_back_byte_for_byte() {
    let p = labels();
    let once = serde_json::to_string_pretty(&p).unwrap();
    assert!(!once.contains("\"sys\""), "a power tray writes no system");
    let back: Project = serde_json::from_str(&once).unwrap();
    assert_eq!(serde_json::to_string_pretty(&back).unwrap(), once);
    // a communication tray is written and read back
    let mut q = p.clone();
    set_sys(&mut q, 3, TraySys::Comm);
    let s = serde_json::to_string_pretty(&q).unwrap();
    assert_eq!(s.matches("\"sys\": \"Comm\"").count(), 1);
    let without: Vec<&str> = s.lines().filter(|l| !l.contains("\"sys\": \"Comm\"")).collect();
    assert_eq!(without.join("\n").replacen("\"z\": 3600.0,", "\"z\": 3600.0", 1), once, "only the one line is added");
    let back: Project = serde_json::from_str(&s).unwrap();
    assert!(matches!(back.get(3).unwrap().kind, Kind::Tray { sys: TraySys::Comm, .. }));
    assert!(matches!(back.get(2).unwrap().kind, Kind::Tray { sys: TraySys::Power, .. }));
}

/// Two trays, power and communication, on one level for the round trips; the power one
/// is marked "통신" and the communication one "전력" so a name could only mislead.
fn two_systems() -> Project {
    let mut p = Project::blank();
    let a = p.add(0, Kind::Tray { a: p2(0., 0.), b: p2(4000., 0.), w: 300., h: 100., z: 3400., sys: TraySys::Power });
    let b = p.add(0, Kind::Tray { a: p2(0., 2000.), b: p2(4000., 2000.), w: 200., h: 100., z: 3200., sys: TraySys::Comm });
    let (ia, ib) = (p.index_of(a).unwrap(), p.index_of(b).unwrap());
    p.elements[ia].mark = "통신".into();
    p.elements[ib].mark = "전력".into();
    p
}

fn tray_systems(p: &Project) -> Vec<(i64, TraySys)> {
    let mut v: Vec<(i64, TraySys)> = p.elements.iter().filter_map(|e| match &e.kind {
        Kind::Tray { a, b, sys, .. } => Some((((a.y + b.y) * 0.5).round() as i64, *sys)),
        _ => None,
    }).collect();
    v.sort();
    v
}

#[test]
fn w2_ifc_round_trip_keeps_the_system_and_never_reads_names() {
    let p = two_systems();
    let ifc = crate::openbim::export_ifc4(&p, "w2");
    // stage 5 O4: the code is also the system group's Name and ObjectType
    assert_eq!(ifc.matches("'SystemCode',$,IFCLABEL('TrayComm')").count(), 1, "one communication SystemCode");
    assert_eq!(ifc.matches("'TrayComm'").count(), 3, "and one communication system");
    let back = crate::openbim::import_ifc(&ifc).unwrap();
    assert_eq!(tray_systems(&back), vec![(0, TraySys::Power), (2000, TraySys::Comm)]);
    // only power: the export has no communication code (unchanged from before W2)
    let mut q = p.clone();
    let id = q.elements[1].id;
    set_sys(&mut q, id, TraySys::Power);
    let ifc = crate::openbim::export_ifc4(&q, "w2");
    assert!(!ifc.contains("TrayComm"));
    let back = crate::openbim::import_ifc(&ifc).unwrap();
    assert_eq!(tray_systems(&back), vec![(0, TraySys::Power), (2000, TraySys::Power)]);
}

#[test]
fn w2_cobie_describes_only_the_communication_tray() {
    let p = two_systems();
    let power = crate::openbim::cobie_description(&p.elements[0]);
    let comm = crate::openbim::cobie_description(&p.elements[1]);
    assert!(!power.contains("Comm"), "{power}");
    assert!(comm.contains(" Comm"), "{comm}");
}

#[test]
fn w2_planscript_round_trip_and_bad_system() {
    use crate::planscript::{export_planscript, preview_script};
    let script = "TRAY from=(0,0,3400) to=(4000,0,3400) w=300 h=100\nTRAY from=(0,2000,3200) to=(4000,2000,3200) w=200 h=100 sys=comm\nTRAY from=(0,4000,3200) to=(4000,4000,3200) w=200 h=100 sys=power\n";
    let built = preview_script(&Project::blank(), 0, script);
    assert_eq!(built.err_count, 0, "{:?}", built.outcomes);
    assert_eq!(tray_systems(&built.proj), vec![(0, TraySys::Power), (2000, TraySys::Comm), (4000, TraySys::Power)]);
    let out = export_planscript(&built.proj, None);
    assert_eq!(out.matches("sys=comm").count(), 1, "{out}");
    assert!(!out.contains("sys=power"), "power is not written: {out}");
    let again = preview_script(&Project::blank(), 0, &out);
    assert_eq!(again.err_count, 0, "{:?}", again.outcomes);
    assert_eq!(tray_systems(&again.proj), tray_systems(&built.proj));
    let bad = preview_script(&Project::blank(), 0, "TRAY from=(0,0,3400) to=(4000,0,3400) sys=data");
    assert_eq!(bad.err_count, 1);
    assert!(bad.proj.elements.is_empty());
}

#[test]
fn w2_comm_only_floor_has_no_tray_no_panel() {
    let mut p = Project::blank();
    p.add(0, Kind::Tray { a: p2(0., 0.), b: p2(4000., 0.), w: 200., h: 100., z: 3200., sys: TraySys::Comm });
    assert!(connectivity(&p).tray_no_panel.is_empty());
    let rep = crate::mepeng::analyze_cable_trays(&p, &Default::default());
    assert_eq!(rep.rows.len(), 1);
    let r = &rep.rows[0];
    // 4C W6: no voltage drop of its own (was voltage_drop_pct 0.0): not applicable
    assert_eq!((r.panel_id, r.feeder_len_m, r.worst_circuit.is_none(), r.fill_judged()), (None, 0.0, true, false));
    assert_eq!(r.drop_text(), crate::mepeng::TRAY_DROP_NOT_APPLICABLE);
    assert_eq!(r.feeder_note(), crate::mepeng::COMM_AREA_MISSING);
    // the same tray as power is the old defect
    let mut q = p.clone();
    let id = q.elements[0].id;
    set_sys(&mut q, id, TraySys::Power);
    assert_eq!(connectivity(&q).tray_no_panel.len(), 1);
}

#[test]
fn w2_comm_fill_only_from_its_a_tag() {
    let mut p = Project::blank();
    let id = p.add(0, Kind::Tray { a: p2(0., 0.), b: p2(4000., 0.), w: 150., h: 100., z: 3200., sys: TraySys::Comm });
    let rep = crate::mepeng::analyze_cable_trays(&p, &Default::default());
    assert_eq!((rep.rows[0].fill_pct, rep.over_count, rep.warn_count), (0.0, 0, 0));
    let i = p.index_of(id).unwrap();
    p.elements[i].note = "A=12000".into();
    let rep = crate::mepeng::analyze_cable_trays(&p, &Default::default());
    let r = &rep.rows[0];
    assert!(r.fill_judged() && r.area_from_tag);
    assert_eq!(r.fill_pct.round(), 80.0);
    assert_eq!(rep.over_count, 1);
    assert_eq!(r.feeder_note(), "");
}

/// A power tray feeds a light; a light touching only a communication tray is unserved.
#[test]
fn w2_light_on_a_comm_tray_is_not_served() {
    let build = |sys: TraySys| {
        let mut p = Project::blank();
        p.add(0, Kind::Panel { p: p2(0., 0.), w: 250., d: 600., h: 1800., rot: 0., name: "EP-1".into() });
        p.add(0, Kind::Tray { a: p2(0., 0.), b: p2(4000., 0.), w: 150., h: 100., z: 3650., sys: TraySys::Power });
        p.add(0, Kind::Light { p: p2(4000., 0.), w: 600., d: 600., z: 3000., rot: 0. });
        p.add(0, Kind::Tray { a: p2(0., 5000.), b: p2(4000., 5000.), w: 150., h: 100., z: 3650., sys });
        let lone = p.add(0, Kind::Light { p: p2(4000., 5000.), w: 600., d: 600., z: 3000., rot: 0. });
        (p, lone)
    };
    let unserved = |p: &Project| -> Vec<u64> { connectivity(p).unserved.iter().flat_map(|(_, _, _, ids)| ids.clone()).collect() };
    let (p, lone) = build(TraySys::Comm);
    assert_eq!(unserved(&p), vec![lone]);
    // nor does the communication tray drop a vertical link to it (rule 1)
    let to_lone = |p: &Project| vertical_links(p).iter().filter(|l| l.fixture == Some(lone)).count();
    assert_eq!(to_lone(&p), 0);
    // the second tray as power and joined to the first: both lights are served
    let (mut q, _) = build(TraySys::Power);
    q.add(0, Kind::Tray { a: p2(0., 0.), b: p2(0., 5000.), w: 150., h: 100., z: 3650., sys: TraySys::Power });
    assert!(unserved(&q).is_empty(), "{:?}", unserved(&q));
    assert_eq!(to_lone(&q), 1);
}

/// Summary of everything that could join two trays: fittings, comm fittings, tray links,
/// open ends and the estimate.
fn joins(p: &Project) -> (usize, usize, Vec<(RunClass, i64)>, usize, i64) {
    let fab = crate::fabspool::analyze_fab_spools(p);
    let c = connectivity(p);
    (fab.fittings_count, fab.comm_tray_fittings, tray_links(p), c.open_ends.len() + 2 * c.isolated.len(), est(p).summary.grand_total.round() as i64)
}

/// Rebuild with the elements stored in reverse and renumbered from 100.
fn reversed(p: &Project) -> Project {
    let mut q = Project::blank();
    q.next_id = 100;
    for e in p.elements.iter().rev() {
        let id = q.add(e.level, e.kind.clone());
        let i = q.index_of(id).unwrap();
        q.elements[i].mark = e.mark.clone();
        q.elements[i].note = e.note.clone();
    }
    q
}

/// Power and communication trays meeting at one point (an L, a T and a cross), lying over
/// each other, or touching end to end never join; the same pairs of one system do.
#[test]
fn w2_power_and_comm_never_join() {
    let tray = |a: (f32, f32), b: (f32, f32), sys| Kind::Tray { a: p2(a.0, a.1), b: p2(b.0, b.1), w: 150., h: 100., z: 3650., sys };
    type Case = (&'static str, Vec<((f32, f32), (f32, f32))>);
    let cases: Vec<Case> = vec![
        ("L", vec![((0., 0.), (3000., 0.)), ((3000., 0.), (3000., 3000.))]),
        ("T", vec![((0., 0.), (6000., 0.)), ((3000., 0.), (3000., 3000.))]),
        ("end", vec![((0., 0.), (3000., 0.)), ((3000., 0.), (6000., 0.))]),
        ("over", vec![((0., 0.), (4000., 0.)), ((2000., 0.), (6000., 0.))]),
        // west, south, east, north: power runs west-east, communication south-north
        ("cross", vec![((0., 0.), (3000., 0.)), ((3000., -3000.), (3000., 0.)), ((3000., 0.), (6000., 0.)), ((3000., 0.), (3000., 3000.))]),
    ];
    for (name, segs) in cases {
        let mut same = Project::blank();
        let mut mixed = Project::blank();
        for (i, (a, b)) in segs.iter().enumerate() {
            same.add(0, tray(*a, *b, TraySys::Power));
            mixed.add(0, tray(*a, *b, if i % 2 == 1 { TraySys::Comm } else { TraySys::Power }));
        }
        let (sf, _, _, s_open, _) = joins(&same);
        let (mf, mc, ml, m_open, _) = joins(&mixed);
        assert!(ml.is_empty(), "{name}: no vertical link between systems");
        if name != "over" && name != "end" {
            assert!(sf >= 1, "{name}: one system has a fitting");
        }
        // across systems: no fitting where only one tray of a system passes
        match name {
            "L" | "end" | "over" => assert_eq!((mf, mc), (0, 0), "{name}"),
            "T" => assert_eq!((mf, mc), (0, 0), "{name}"),
            // the two power arms are a straight run, the two comm arms too: no fitting
            "cross" => assert_eq!((mf, mc), (0, 0), "{name}"),
            _ => unreachable!(),
        }
        // the cross splits into two straight runs: still the four far ends
        if name == "cross" {
            assert_eq!((s_open, m_open), (4, 4));
        } else {
            assert!(m_open > s_open, "{name}: more open ends when split ({s_open} -> {m_open})");
        }
        // storage order and ids change nothing
        for p in [&same, &mixed] {
            assert_eq!(joins(&reversed(p)), joins(p), "{name}");
        }
    }
}

/// Same system, different height, ends meeting: one vertical link; across systems none.
#[test]
fn w2_vertical_link_only_within_a_system() {
    let build = |sys| {
        let mut p = Project::blank();
        p.add(0, Kind::Tray { a: p2(0., 0.), b: p2(3000., 0.), w: 150., h: 100., z: 3650., sys: TraySys::Power });
        p.add(0, Kind::Tray { a: p2(3000., 0.), b: p2(3000., 3000.), w: 150., h: 100., z: 3150., sys });
        p
    };
    assert_eq!(tray_links(&build(TraySys::Power)).len(), 1);
    assert!(tray_links(&build(TraySys::Comm)).is_empty());
    for sys in TraySys::ALL {
        let p = build(sys);
        assert_eq!(joins(&reversed(&p)), joins(&p));
    }
}

/// Rule 4: the KEC panel split ignores communication trays.
#[test]
fn w2_kec_ignores_comm_trays() {
    let base = {
        let mut p = Project::blank();
        p.add(0, Kind::Panel { p: p2(0., 0.), w: 250., d: 600., h: 1800., rot: 0., name: "EP-1".into() });
        p.add(0, Kind::Panel { p: p2(8000., 0.), w: 250., d: 600., h: 1800., rot: 0., name: "EP-2".into() });
        p.add(0, Kind::Tray { a: p2(0., 0.), b: p2(3000., 0.), w: 150., h: 100., z: 3650., sys: TraySys::Power });
        p.add(0, Kind::Light { p: p2(3000., 0.), w: 600., d: 600., z: 3000., rot: 0. });
        p
    };
    let mut with = base.clone();
    // a communication tray from EP-2 to the light would make the light shared
    with.add(0, Kind::Tray { a: p2(8000., 0.), b: p2(3000., 0.), w: 150., h: 100., z: 3600., sys: TraySys::Comm });
    let k = |p: &Project| format!("{:?}", crate::kecpanel::evaluate_kec_panels(p, crate::kecpanel::KecSupplyMode::LowVoltage));
    assert_eq!(k(&with), k(&base));
}

/// Review 1: `TIE_IN tray` takes only a power tray as its main. A communication tray
/// nearer the connection point is passed over; with no power tray it starts at a fixture
/// or fails, and says why.
#[test]
fn w2_tie_in_tray_taps_only_power_trays() {
    use crate::planscript::preview_script;
    let base = |with_power: bool, with_panel: bool| {
        let mut p = Project::blank();
        if with_panel {
            p.add(0, Kind::Panel { p: p2(0., 0.), w: 250., d: 600., h: 1800., rot: 0., name: "EP-1".into() });
        }
        let power = with_power.then(|| p.add(0, Kind::Tray { a: p2(0., 0.), b: p2(4000., 0.), w: 150., h: 100., z: 3650., sys: TraySys::Power }));
        let comm = p.add(0, Kind::Tray { a: p2(0., 3000.), b: p2(4000., 3000.), w: 150., h: 100., z: 3600., sys: TraySys::Comm });
        (p, power, comm)
    };
    let tie = "TIE_IN tray pos=(4000,3500,3650) name=EX-T";
    // a power main exists: it is tapped although the communication tray is nearer
    let (p, power, comm) = base(true, true);
    let r = preview_script(&p, 0, tie);
    assert_eq!(r.err_count, 0, "{:?}", r.outcomes);
    let msg = &r.outcomes[0].message;
    assert!(msg.contains(&format!("붙은 조각 #{} (트레이)", power.unwrap())), "{msg}");
    // the new power tray crosses the communication tray on its way: a real clash, said
    assert!(!msg.contains(&format!("붙은 조각 #{comm}")), "{msg}");
    let made: Vec<u64> = r.proj.elements.iter().filter(|e| e.mark == "EX-T").map(|e| e.id).collect();
    assert!(!made.is_empty());
    let no_panel: Vec<u64> = connectivity(&r.proj).tray_no_panel.iter().flat_map(|(_, ids)| ids.clone()).collect();
    assert!(made.iter().all(|id| !no_panel.contains(id)), "made {made:?} not fed: {no_panel:?}");
    // only a communication tray and a panel: starts at the panel and says why
    let (p, _, _) = base(false, true);
    let r = preview_script(&p, 0, tie);
    assert_eq!(r.err_count, 0, "{:?}", r.outcomes);
    let msg = &r.outcomes[0].message;
    assert!(msg.contains("붙을 조각이 없어 기구에서 시작") && msg.contains("통신 트레이 1개"), "{msg}");
    // nothing but a communication tray: an error that names it
    let (p, _, _) = base(false, false);
    let r = preview_script(&p, 0, tie);
    assert_eq!(r.err_count, 1);
    assert!(r.outcomes[0].message.contains("통신 트레이"), "{:?}", r.outcomes);
    // without communication trays the message is as before
    let mut q = Project::blank();
    let t = q.add(0, Kind::Tray { a: p2(0., 0.), b: p2(4000., 0.), w: 150., h: 100., z: 3650., sys: TraySys::Power });
    let r = preview_script(&q, 0, tie);
    assert!(r.outcomes[0].message.starts_with(&format!("TIE_IN EX-T: 1 segs, 높이 3650 mm, 붙은 조각 #{t} (트레이)")), "{:?}", r.outcomes);
}

/// Review 2: schedules list a communication tray on its own row (BOM, electrical), and
/// the plan joins never make a fitting between the two systems.
#[test]
fn w2_schedules_split_by_system_only_with_comm() {
    use crate::schedule::{build, Sched};
    let build_p = |sys| {
        let mut p = Project::blank();
        p.add(0, Kind::Tray { a: p2(0., 0.), b: p2(3000., 0.), w: 150., h: 100., z: 3650., sys: TraySys::Power });
        p.add(0, Kind::Tray { a: p2(3000., 0.), b: p2(3000., 2000.), w: 150., h: 100., z: 3650., sys });
        p
    };
    let rows = |p: &Project, s| -> Vec<Vec<String>> { build(s, p, &crate::model::compute_joins(p), None).rows.iter().map(|r| r.cells.clone()).collect() };
    let power = build_p(TraySys::Power);
    let comm = build_p(TraySys::Comm);
    // one system: one tray row of 5 m and an elbow
    let bom = rows(&power, Sched::Bom);
    let tray_rows: Vec<&Vec<String>> = bom.iter().filter(|r| r.iter().any(|c| c.contains("사다리형 트레이"))).collect();
    assert_eq!(tray_rows.len(), 1, "{bom:?}");
    assert!(bom.iter().any(|r| r.iter().any(|c| c.contains("(전기)"))), "the power elbow: {bom:?}");
    // two systems: two tray rows of 3 m and 2 m, and no fitting between them
    let bom = rows(&comm, Sched::Bom);
    let tray_rows: Vec<&Vec<String>> = bom.iter().filter(|r| r.iter().any(|c| c.contains("사다리형 트레이"))).collect();
    assert_eq!(tray_rows.len(), 2, "{bom:?}");
    assert!(tray_rows.iter().any(|r| r.iter().any(|c| c.contains("(통신)"))), "{bom:?}");
    assert!(!bom.iter().any(|r| r.iter().any(|c| c.contains("피팅") || c.contains("fittings"))), "no fitting across systems: {bom:?}");
    assert!(crate::model::compute_joins(&comm).fittings.is_empty());
    let el = rows(&comm, Sched::Electrical);
    assert_eq!(el.iter().filter(|r| r[0].contains("트레이") || r[0].contains("Tray")).count(), 2, "{el:?}");
    assert!(el.iter().any(|r| r[0].contains("(통신)")), "{el:?}");
    let el = rows(&power, Sched::Electrical);
    assert_eq!(el.iter().filter(|r| r[0].contains("트레이") || r[0].contains("Tray")).count(), 1, "{el:?}");
}
