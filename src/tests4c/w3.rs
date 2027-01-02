//! 4C W3: circuit data and panel assignment (rules E1, E6, with the W1 sizing).
//!
//! Fixture `o28x20-1f.planbom`: the automatic 28 x 20 m office, one storey (preset
//! OfficeStandard, rooms_x 4, no budget), made by the W3 base. EP-101 (#48, ZONE=1) and
//! EP-102 (#50, ZONE=2) each feed their own tray tree; trays at z 3650, h 100 (bottom
//! 3,600), panel tops 1,800, light faces 2,800, AHU tops 1,600.
//!
//! Endpoint rules of the traced lengths (plan 2.2, tolerance 0.005 %p on the drops):
//! - panel: the tray end inside the panel box (every such end starts the trace),
//! - light: the tray point nearest the light centre (its vertical link),
//! - equipment: the tray end inside its box (its vertical link),
//! - length = trace + the vertical at the panel (tray bottom - panel top, 1.8 m) + the
//!   vertical at the load (light 0.8 m, AHU 2.0 m).
use crate::kecpanel::*;
use crate::model::{p2, Element, Kind, Project, TraySys};

const O28: &[u8] = include_bytes!("o28x20-1f.planbom");

fn o28() -> Project {
    crate::model::read_project_report(O28).expect("fixture").0
}

fn rep(p: &Project) -> KecProjectReport {
    evaluate_kec_panels(p, KecSupplyMode::LowVoltage)
}

fn panel<'a>(r: &'a KecProjectReport, tag: &str) -> &'a KecPanelSchedule {
    r.panels.iter().find(|p| p.panel_tag == tag).unwrap_or_else(|| panic!("{tag} not in {:?}", r.panels.iter().map(|p| &p.panel_tag).collect::<Vec<_>>()))
}

fn lights_of(p: &KecPanelSchedule) -> usize {
    p.branches.iter().filter(|b| b.category == KecLoadCategory::Lighting).map(|b| b.connected_w as usize / 40).sum()
}

fn close(got: f64, want: f64, tol: f64, what: &str) {
    assert!((got - want).abs() <= tol, "{what}: got {got:.4}, want {want:.4} +- {tol}");
}

/// The panel each light and equipment item is fed from, by tray trace.
fn owners(p: &Project) -> std::collections::BTreeMap<u64, u64> {
    crate::mepnet::tray_feeds(p, None).loads.into_iter().map(|(id, f)| (id, f.panel)).collect()
}

fn add_tray(p: &mut Project, a: (f32, f32), b: (f32, f32), sys: TraySys) -> u64 {
    p.add(0, Kind::Tray { a: p2(a.0, a.1), b: p2(b.0, b.1), w: 150., h: 100., z: 3650., sys })
}

// ---------------------------------------------------------------------------
// Plan 2.3 T4: trace first
// ---------------------------------------------------------------------------

/// Plan 2.3 T4: these ZONE=1 lights reach EP-101 (#48) along the trays although EP-102
/// (#50) is nearer by |dx|+|dy|. Trace (m) from the panel's tray end to the light's
/// tray point. The plan's 2.3 table (236 7.05, 238 6.8, ...) came from another run; as the
/// plan asks, the ids were taken again with `trace.cjs` on this fixture: these six are
/// every light whose nearest panel by |dx|+|dy| (`manhattanWouldMove`) is not its traced
/// panel. Hand check #254 (11500, 7583.333): 404 2.7 + 406 0.75 + 409 0.7 + 410 1.4 + 415 2.9
/// + 418 1.2 + 422 0.8 + 427 down to y 7583.333 2.1167 = 12.567 m.
/// `trace.cjs` links a light to every tray within 150 mm of its box and keeps the shorter;
/// the product links it to the tray nearest its centre (the plan's 2.2 endpoint rule), so
/// six lights that touch two trays differ (#236 7.15 here, 6.80 there; #259, #261, #281,
/// #283, #285 by 0.1 to 0.5 m). None of them is in this table or sets a far light.
const T4: &[(u64, f64)] = &[(311, 19.533), (252, 18.433), (310, 16.6), (253, 15.5), (309, 13.667), (254, 12.567)];

#[test]
fn w3_t4_lights_follow_the_trays_not_the_nearest_panel() {
    let p = o28();
    let feeds = crate::mepnet::tray_feeds(&p, None);
    let at = |id: u64| p.elements[p.index_of(id).unwrap()].point().unwrap();
    let (ep101, ep102) = (at(48), at(50));
    let manhattan = |a: crate::model::P2, b: crate::model::P2| (a.x - b.x).abs() + (a.y - b.y).abs();
    for &(id, trace) in T4 {
        let f = &feeds.loads[&id];
        assert_eq!(f.panel, 48, "#{id}");
        close(f.trace_m, trace, 0.001, &format!("#{id} trace"));
        close(f.panel_drop_m, 1.8, 1e-6, "panel vertical");
        close(f.load_drop_m, 0.8, 1e-6, "light vertical");
        // the nearest-panel rule would move it (manhattanWouldMove)
        assert!(manhattan(at(id), ep102) < manhattan(at(id), ep101), "#{id}");
    }
    let r = rep(&p);
    assert_eq!((lights_of(panel(&r, "EP-101")), lights_of(panel(&r, "EP-102"))), (25, 26));
    assert!(r.panels[0].branches.iter().filter(|b| b.category == KecLoadCategory::Lighting).all(|b| b.length_basis == LENGTH_TRAY_TRACED));
}

// ---------------------------------------------------------------------------
// Plan 2.2 / 2.3 T2, T3, T14: hand values of the 28 x 20 office
// ---------------------------------------------------------------------------

/// T2 (EP-101) and T3 (EP-102). Hand calculation (report 3):
/// - lights 40 W, 220 V, pf 0.95: 9 lights 1.7225 A, 8 lights 1.5311 A; demand x 0.70.
/// - outlet 2,400 W, 220 V, pf 0.90: 12.1212 A, demand x 0.50 = 6.0606 A; 22 m.
/// - AHU 5.5 kW, 380 V 3P, pf 0.85: 9.8314 A, demand x 0.80 = 7.8651 A per phase.
/// - EP-101 (panel index 0, first phase L1): outlet L1, 9-light L2, 8-light L3,
///   8-light L3 -> 13.926 / 9.071 / 10.009 A. EP-102 (index 1, first phase L2 by plan
///   1.3-1): outlet L2, 9-light L3, 9-light L1, 8-light L3 -> 9.071 / 13.926 / 10.142.
///   (The plan's 2.2 row lists EP-102 as 13.925 / 10.142 / 9.071: the same currents
///   computed with the first phase L1; the feeder drop is the same either way.)
/// - feeder 10 m (no MDB: 10 m + elevation 0), 2.5 mm2, drop
///   17.8 L (2 Imax - (Ib + Ic) / 2) / (1000 A) / 220.
/// - main 15AT (largest phase 13.93 A, largest branch 15AT; plan 1.3-4).
/// - MAIN demand factor 6,300 / 8,900 = 0.7079 -> 0.71 (T14).
#[test]
fn w3_t2_t3_office_hand_values() {
    let r = rep(&o28());
    assert_eq!(r.violation_count, 0, "{:?}", r.panels);
    let feeds = crate::mepnet::tray_feeds(&o28(), None);
    // far light and AHU traces (plan 2.2)
    let far = |pid: u64| feeds.loads.iter().filter(|(id, f)| f.panel == pid && **id != 47 && **id != 49).map(|(_, f)| f.trace_m).fold(0.0, f64::max);
    close(far(48), 19.533, 0.001, "EP-101 far light trace");
    close(far(50), 19.383, 0.001, "EP-102 far light trace");
    close(feeds.loads[&47].trace_m, 10.325, 0.001, "AHU-101 trace");
    close(feeds.loads[&49].trace_m, 7.800, 0.001, "AHU-102 trace");
    close(feeds.loads[&47].load_drop_m, 2.0, 1e-6, "AHU vertical");
    // (tag, phases, feeder %, lighting max %, outlet %, AHU %)
    let want: [(&str, [f64; 3], f64, f64, f64, f64); 2] = [
        ("EP-101", [13.926, 9.071, 10.009], 0.593, 0.839, 2.319, 1.043),
        ("EP-102", [9.071, 13.926, 10.142], 0.590, 0.836, 2.317, 0.960),
    ];
    for (tag, phases, feeder, light, outlet, ahu) in want {
        let p = panel(&r, tag);
        let lc: Vec<usize> = p.branches.iter().filter(|b| b.category == KecLoadCategory::Lighting).map(|b| b.connected_w as usize / 40).collect();
        assert_eq!(lc, if tag == "EP-101" { vec![9, 8, 8] } else { vec![9, 9, 8] }, "{tag} lighting split");
        assert_eq!((p.main_breaker.at_a, p.main_breaker.cable_mm2, p.main_breaker.cable_runs), (15, 2.5, 1), "{tag} main");
        assert_eq!((p.feeder_length_m, p.feeder_length_basis.as_str()), (10.0, FEEDER_ASSUMED_10M), "{tag}");
        close(p.feeder_drop_pct as f64, feeder, 0.005, &format!("{tag} feeder"));
        let mut ph = [0.0f64; 3];
        for b in &p.branches {
            let d = b.selection.design_current_a as f64 * b.demand_factor as f64;
            match b.selection.phase.as_str() {
                "L1" => ph[0] += d,
                "L2" => ph[1] += d,
                "L3" => ph[2] += d,
                _ => ph.iter_mut().for_each(|x| *x += d),
            }
        }
        for i in 0..3 {
            close(ph[i], phases[i], 0.002, &format!("{tag} L{}", i + 1));
        }
        let lmax = p.branches.iter().filter(|b| b.category == KecLoadCategory::Lighting).map(|b| b.selection.voltage_drop_pct as f64).fold(0.0, f64::max);
        close(lmax, light, 0.005, &format!("{tag} lighting"));
        let by = |n: &str| p.branches.iter().find(|b| b.circuit_name.starts_with(n)).unwrap_or_else(|| panic!("{tag} {n}"));
        close(by("Power Outlets").selection.voltage_drop_pct as f64, outlet, 0.005, &format!("{tag} outlet"));
        close(by("AHU").selection.voltage_drop_pct as f64, ahu, 0.005, &format!("{tag} AHU"));
        assert_eq!(by("AHU").length_basis, LENGTH_TRAY_TRACED);
        assert_eq!(by("Power Outlets").length_basis, "ASSUMED_FIXED_22M");
        // E5: Kt at the assumed 40 C, Kg of the lighting + AHU cables on the first tray
        // piece out of the panel (3 or 3 lighting + 1 AHU = 4 -> 0.77)
        assert_eq!((by("AHU").selection.install_method.as_str(), by("AHU").selection.ambient_c), ("E", 40.0));
        close(by("AHU").selection.kg as f64, 0.77, 1e-6, &format!("{tag} AHU Kg"));
        close(by("Power Outlets").selection.kg as f64, 1.0, 1e-6, "outlet not on a tray");
        assert_eq!(p.main_demand_factor.map(|f| format!("{f:.2}")), Some("0.71".into()), "{tag} T14");
    }
    let csv = export_kec_panel_schedule_csv(&r);
    assert!(csv.lines().any(|l| l.starts_with("EP-101,1F,0,MAIN,Main Feeder,8900.0,0.71,6300.0,")), "{csv}");
    // 2 MAIN rows + (3 + 1 + 1) + (3 + 1 + 1) circuits (plan 4.3: 7 -> 12), + the 4C W4
    // INCOMER row (12 -> 13)
    assert_eq!(csv.lines().count() - 1, 13);
}

// ---------------------------------------------------------------------------
// Bridge, mixed floors, communication trays, floors without panels
// ---------------------------------------------------------------------------

/// `o28x1-bridge`: one tray joins the two trees (11,500 / 9,700 to 18,700 / 9,700).
/// Before W3 the floor fell back to EP-101 alone (`Lighting 51EA`, KEC 1 / 1). Now
/// both panels keep a schedule and every light goes to the nearer panel along the
/// trays (the bridge is longer than either tree, so nothing moves).
#[test]
fn w3_bridge_tray_keeps_both_panels() {
    let mut p = o28();
    let before = owners(&p);
    add_tray(&mut p, (11500., 9700.), (18700., 9700.), TraySys::Power);
    let after = owners(&p);
    assert_eq!(before, after);
    let r = rep(&p);
    assert_eq!(r.panels.len(), 2);
    assert_eq!((lights_of(panel(&r, "EP-101")), lights_of(panel(&r, "EP-102"))), (25, 26));
    assert!(r.assumptions.iter().all(|a| !a.contains("not scheduled") && !a.contains("first panel")), "{:?}", r.assumptions);
    // a light at the bridge's middle: equal trace from both sides only by chance, so it
    // goes to the nearer end
    let card = crate::bimcheck::evaluate_bim_gates(&p, &Default::default());
    let kec = card.check("KEC").unwrap();
    assert!(kec.reason.contains("합격한 분전반 2 / (모델 분전반 + 분전반 없는 부하 층) 2"), "{}", kec.reason);
    assert!(!kec.reason.contains("1면만") && !kec.reason.contains("가장 작은"), "{}", kec.reason);
}

/// A panel with no tray on a floor whose other panels have trays: before W3 the whole
/// floor went to the first panel. Now the traced loads stay, the tray-less panel gets
/// its outlet circuit, an untraced light goes by ZONE= and then by |dx|+|dy|.
#[test]
fn w3_panel_without_a_tray_does_not_take_the_floor() {
    let mut p = o28();
    let ep103 = p.add(0, Kind::Panel { p: p2(14000., 19000.), w: 250., d: 600., h: 1800., rot: 0., name: "EP-103".into() });
    let i = p.index_of(ep103).unwrap();
    p.elements[i].note = "ZONE=3".into();
    // a light far from every tray, nearest EP-103
    let near = p.add(0, Kind::Light { p: p2(14000., 17500.), w: 600., d: 600., z: 2800., rot: 0. });
    // a light with no tray link, ZONE=1, nearer EP-103 than EP-101
    let zoned = p.add(0, Kind::Light { p: p2(13000., 17000.), w: 600., d: 600., z: 2800., rot: 0. });
    let zi = p.index_of(zoned).unwrap();
    p.elements[zi].note = "ZONE=1".into();
    let r = rep(&p);
    assert_eq!(r.panels.len(), 3);
    assert_eq!(r.panels.iter().filter(|x| !x.virtual_panel).count(), 3);
    assert_eq!(lights_of(panel(&r, "EP-102")), 26);
    assert_eq!(lights_of(panel(&r, "EP-101")), 26, "25 traced + the ZONE=1 light");
    let e3 = panel(&r, "EP-103");
    assert_eq!(lights_of(e3), 1);
    assert!(e3.branches.iter().any(|b| b.circuit_name == "Power Outlets"));
    let l3 = e3.branches.iter().find(|b| b.category == KecLoadCategory::Lighting).unwrap();
    assert_eq!(l3.length_basis, LENGTH_MANHATTAN);
    // |dx|+|dy| 1,500 + up to the highest tray bottom 3,600 from the panel top 1,800 and
    // down to the light face 2,800
    close(l3.length_m as f64, 1.5 + 1.8 + 0.8, 1e-4, "manhattan length");
    let z1 = panel(&r, "EP-101").branches.iter().find(|b| b.length_basis == LENGTH_MANHATTAN).expect("the ZONE=1 light");
    assert_eq!(z1.category, KecLoadCategory::Lighting);
    let _ = near;
}

/// Communication trays carry no circuit (W2 rule 4): a communication tray bridging the
/// two trees changes nothing, and lights reached only by one are estimated.
#[test]
fn w3_communication_trays_are_not_traced() {
    let base = o28();
    let mut p = base.clone();
    add_tray(&mut p, (11500., 9700.), (18700., 9700.), TraySys::Comm);
    assert_eq!(owners(&p), owners(&base));
    assert_eq!(format!("{:?}", rep(&p).panels), format!("{:?}", rep(&base).panels));
    // EP-101's whole tray tree (#404 to #437) made communication: the comm trays still
    // join each other and touch EP-101 and its lights, but the feed trace must not use them
    // (review mutation 14 of W2: "급전 추적에 통신 포함")
    let mut q = base.clone();
    for e in &mut q.elements {
        if let Kind::Tray { sys, .. } = &mut e.kind {
            if (404..=437).contains(&e.id) {
                *sys = TraySys::Comm;
            }
        }
    }
    let o = owners(&q);
    assert!(T4.iter().all(|(id, _)| !o.contains_key(id)), "{o:?}");
    // no comm tray is in the power trace, so none gets a feeder or a panel
    let trays = crate::mepnet::tray_feeds(&q, None).trays;
    assert!(trays.keys().all(|id| !(404..=437).contains(id)), "{:?}", trays.keys().filter(|id| (404..=437).contains(*id)).collect::<Vec<_>>());
    assert!(crate::mepnet::tray_feeds(&p, None).trays.keys().all(|&id| id != p.elements.last().unwrap().id), "the added comm tray");
    let r = rep(&q);
    let e1 = panel(&r, "EP-101");
    // ZONE=1 lights stay with EP-101 by their zone, estimated
    assert_eq!(lights_of(e1), 25);
    assert!(e1.branches.iter().filter(|b| b.category == KecLoadCategory::Lighting).all(|b| b.length_basis == LENGTH_MANHATTAN));
}

/// A level with loads and no panel gets one virtual panel whose id is `None`: real
/// panels numbered 10,000 and 10,001 (the old virtual numbers `10_000 + level`) are
/// never confused with it.
#[test]
fn w3_virtual_panel_id_never_collides() {
    let mut p = Project::blank();
    p.levels = vec![
        crate::model::Level { name: "1F".into(), elev: 0., height: 3900. },
        crate::model::Level { name: "2F".into(), elev: 3900., height: 3900. },
    ];
    let add = |p: &mut Project, id: u64, level: usize, kind: Kind| {
        p.elements.push(Element { id, level, kind, mark: String::new(), note: String::new() });
        p.next_id = p.next_id.max(id + 1);
    };
    add(&mut p, 10_000, 0, Kind::Panel { p: p2(0., 0.), w: 250., d: 600., h: 1800., rot: 0., name: "EP-101".into() });
    add(&mut p, 10_001, 0, Kind::Panel { p: p2(9000., 0.), w: 250., d: 600., h: 1800., rot: 0., name: "EP-102".into() });
    add(&mut p, 5, 1, Kind::Light { p: p2(2000., 2000.), w: 600., d: 600., z: 2800., rot: 0. });
    add(&mut p, 6, 1, Kind::Light { p: p2(4000., 2000.), w: 600., d: 600., z: 2800., rot: 0. });
    let r = rep(&p);
    let ids: Vec<Option<u64>> = r.panels.iter().map(|x| x.panel_id).collect();
    assert_eq!(ids, vec![Some(10_000), Some(10_001), None]);
    let v = &r.panels[2];
    assert!(v.virtual_panel && v.panel_tag == "LP-2F" && v.level == 1);
    assert_eq!(lights_of(v), 2);
    // placed at the centre of its loads (3,000 / 2,000): 1,000 + verticals 1.0 m
    let l = v.branches.iter().find(|b| b.category == KecLoadCategory::Lighting).unwrap();
    close(l.length_m as f64, 1.0 + 1.0, 1e-4, "virtual length");
    assert_eq!(l.length_basis, LENGTH_MANHATTAN);
    assert!(r.assumptions.iter().any(|a| a.contains("LP-2F") && a.contains("assumed")));
    // KEC score: 2 real panels + 1 level without a panel
    let item = crate::bimcheck::evaluate_bim_gates(&p, &Default::default());
    assert!(item.check("KEC").unwrap().reason.contains("2 / (모델 분전반 + 분전반 없는 부하 층) 3"), "{}", item.check("KEC").unwrap().reason);
}

/// Plan 1.3-7: `NO_LOAD` only when the outlet circuit is 0 W.
#[test]
fn w3_no_load_only_without_the_outlet() {
    let mut p = Project::blank();
    p.add(0, Kind::Panel { p: p2(0., 0.), w: 250., d: 600., h: 1800., rot: 0., name: "EP-101".into() });
    let with = rep(&p);
    assert!(!with.panels[0].no_load && with.panels[0].branches.len() == 1);
    let r = evaluate_kec_panels_with(&p, KecSupplyMode::LowVoltage, &KecInputs { outlet_w: 0.0, ..KecInputs::default() });
    assert_eq!(r.panels.len(), 1);
    assert!(r.panels[0].no_load && r.panels[0].branches.is_empty());
    assert_eq!(r.panels[0].kec_status, KecCheckStatus::NotApplicable);
    assert_eq!(r.violation_count, 0);
    let csv = export_kec_panel_schedule_csv(&r);
    let row = csv.lines().nth(1).unwrap();
    assert!(row.starts_with("EP-101,1층,0,MAIN,") && row.contains(",NO_LOAD,"), "{row}");
    assert_eq!(row.split(',').count(), csv.lines().next().unwrap().split(',').count());
}

// ---------------------------------------------------------------------------
// E6: ROLE=MDB feeders
// ---------------------------------------------------------------------------

/// Copy level 0 to levels 1..n (new ids; `EP-1xx` -> `EP-(k+1)xx`), like the plan's
/// `stack.cjs`.
fn stack(base: &Project, n: usize) -> Project {
    let mut p = base.clone();
    let h = p.levels[0].height;
    let first: Vec<Element> = p.elements.iter().filter(|e| e.level == 0).cloned().collect();
    for k in 1..n {
        p.levels.push(crate::model::Level { name: format!("{}F", k + 1), elev: k as f32 * h, height: h });
        for e in &first {
            let mut c = e.clone();
            c.id = p.new_id();
            c.level = k;
            if let Kind::Panel { name, .. } | Kind::Equip { name, .. } = &mut c.kind {
                let renamed = name.split_once('-').filter(|(_, n)| n.len() == 3 && n.starts_with('1')).map(|(a, n)| format!("{a}-{}{}", k + 1, &n[1..]));
                if let Some(r) = renamed {
                    *name = r;
                }
            }
            p.elements.push(c);
        }
    }
    p
}

#[test]
fn w3_mdb_feeders() {
    let mut p = stack(&o28(), 2);
    let i = p.index_of(48).unwrap();
    p.elements[i].note = "ZONE=1 ROLE=MDB".into();
    let r = rep(&p);
    assert!(panel(&r, "EP-101").feeder_length_basis == FEEDER_ASSUMED_10M && panel(&r, "EP-101").feeder_length_m == 10.0);
    // other floor, no tray riser: |dx|+|dy| + storey height difference
    let e201 = panel(&r, "EP-201");
    assert_eq!(e201.feeder_length_basis, FEEDER_MDB_MANHATTAN);
    close(e201.feeder_length_m as f64, 0.0 + 3.9, 1e-4, "EP-201");
    let e202 = panel(&r, "EP-202");
    close(e202.feeder_length_m as f64, 14.0 + 3.9, 1e-4, "EP-202");
    // same floor, separate trees: |dx|+|dy|
    close(panel(&r, "EP-102").feeder_length_m as f64, 14.0, 1e-4, "EP-102");
    // a bridge: the feeder follows the trays (trace + 1.8 m at both panels)
    add_tray(&mut p, (11500., 9700.), (18700., 9700.), TraySys::Power);
    let r = rep(&p);
    let e102 = panel(&r, "EP-102");
    assert_eq!(e102.feeder_length_basis, FEEDER_MDB_TRACED);
    // EP-101 end (3,750 / 7,000) up to 9,700, along to 19,200 / 9,700 by the bridge,
    // down to 7,000 and across to the EP-102 end (17,750 / 7,000)
    let trace = 2.7 + (11500. - 3750.) / 1000. + 7.2 + 0.5 + 2.7 + 1.45;
    close(e102.feeder_length_m as f64, trace + 3.6, 0.01, "EP-102 traced");
    assert!(r.assumptions.iter().any(|a| a.contains("ROLE=MDB")));
}

// ---------------------------------------------------------------------------
// W1d review: a 0 m branch in the parallel stage takes the thinnest single cable
// ---------------------------------------------------------------------------

/// Mutation D07 of the W1d review (the later of two equal candidates) survived every
/// W1 test: candidates tie only when the copper is equal, i.e. a 0 m branch. A
/// 3,000 m feeder needs parallel cables, so the parallel stage runs; the 0 m branch
/// must keep the thinnest single cable that carries its AT.
#[test]
fn w3_zero_metre_branch_takes_the_thinnest_single_cable() {
    let spec = PanelSpec {
        supply: KecSupplyMode::LowVoltage,
        feeder_length_m: 3000.0,
        incomer_length_m: 0.0,
        incomer_drop_pct: 0.0,
        ambient_c: 30.0,
        breaker_use: BreakerUse::Industrial,
        phase_start: 0,
        feeder_tray_cables_incl_self: 1,
        circuits: vec![CircuitSpec { name: "M".into(), category: KecLoadCategory::HvacMotor, power_w: 50_000.0, voltage_v: 380.0, pf: 0.85, three_phase: true, demand_factor: 1.0, length_m: 0.0, tray_circuits_incl_self: 1, feeds_lights: false }],
    };
    let s = size_panel(&spec).unwrap();
    assert!(s.ok);
    assert!(s.feeder.unwrap().runs > 1, "the parallel stage ran: {:?}", s.feeder);
    let at = s.branches[0].at.at().unwrap();
    let thinnest = ampacity_candidates(at, LoadedConductors::Three, 30.0, 1, BreakerUse::Industrial).unwrap()[0];
    assert_eq!(s.branches[0].cable, Some(thinnest));
}

// ---------------------------------------------------------------------------
// Invariance
// ---------------------------------------------------------------------------

/// Everything W3 decides, without ids or coordinates: per circuit (panel tag, name,
/// cable, runs, AT, phase, length basis) with its length, per traced load its panel tag
/// with its length; sorted. Lengths are compared within 1 mm.
fn decisions(p: &Project) -> Vec<(String, f64)> {
    let r = rep(p);
    let feeds = crate::mepnet::tray_feeds(p, None);
    let tag_of = |id: u64| p.elements.iter().find(|e| e.id == id).and_then(|e| if let Kind::Panel { name, .. } = &e.kind { Some(name.clone()) } else { None }).unwrap_or_default();
    let mut out: Vec<(String, f64)> = r
        .panels
        .iter()
        .flat_map(|x| x.branches.iter().map(move |b| (format!("{} {} {} {} {} {} {}", x.panel_tag, b.circuit_name, b.selection.cable_mm2, b.selection.cable_runs, b.selection.at_a, b.selection.phase, b.length_basis), b.length_m as f64)))
        .collect();
    out.extend(feeds.loads.values().map(|f| (format!("load of {}", tag_of(f.panel)), f.length_m())));
    out.push((format!("violations {} panels {}", r.violation_count, r.panels.len()), 0.0));
    out.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)));
    out
}

fn same(got: &[(String, f64)], want: &[(String, f64)]) -> Result<(), String> {
    if got.len() != want.len() {
        return Err(format!("{} rows, want {}", got.len(), want.len()));
    }
    for (g, w) in got.iter().zip(want) {
        if g.0 != w.0 || (g.1 - w.1).abs() > 1e-3 {
            return Err(format!("{g:?} want {w:?}"));
        }
    }
    Ok(())
}

/// Only the elements W3 reads (panels, lights, equipment, trays).
fn electrical(p: &Project) -> Project {
    let mut q = p.clone();
    q.elements.retain(|e| matches!(e.kind, Kind::Panel { .. } | Kind::Light { .. } | Kind::Equip { .. } | Kind::Tray { .. }));
    q
}

fn moved(p: &Project, f: impl Fn(&mut Element)) -> Project {
    let mut q = p.clone();
    q.elements.iter_mut().for_each(f);
    q
}

/// Storage order, direction of every tray, far move, 15, 90 and 33 degrees (+ far
/// move): the same assignment, lengths and cables. Ids: renumbering keeps them too
/// here (no two panels at an equal trace or |dx|+|dy| in this model); where two are
/// equal the smaller id wins, so a renumbering could change that one choice.
#[test]
fn w3_invariant_under_order_ids_direction_move_and_turn() {
    let p = electrical(&o28());
    let want = decisions(&p);
    let c = p2(14000., 10000.);
    let far = p2(150_000., -90_000.);
    let mut cases: Vec<(&str, Project)> = vec![];
    let mut rev = p.clone();
    rev.elements.reverse();
    cases.push(("order", rev));
    cases.push(("direction", moved(&p, |e| {
        if let Kind::Tray { a, b, .. } = &mut e.kind {
            std::mem::swap(a, b);
        }
    })));
    cases.push(("far", moved(&p, |e| e.translate(far))));
    for deg in [15.0f32, 90.0, 33.0] {
        let turned = moved(&p, |e| e.rotate(c, deg.to_radians()));
        if deg == 33.0 {
            cases.push(("33+far", moved(&turned, |e| e.translate(far))));
        } else {
            cases.push((if deg == 15.0 { "15" } else { "90" }, turned));
        }
    }
    // ids: new, spaced ids in the same order. Ties broken by id (noted in the report):
    // panels of one level are ordered by id, and that order rotates the first phase
    // (EP-101 L1, EP-102 L2), so swapping two panels' ids swaps their phase rotation;
    // equal Manhattan distances (within 1 mm) go to the lower panel id; equal traces
    // (within FEED_TIE_M) go to the lower panel id.
    let mut ids = p.clone();
    for e in ids.elements.iter_mut() {
        e.id = 50_000 + 7 * e.id;
    }
    ids.next_id = 60_000;
    cases.push(("ids", ids));
    for (what, q) in cases {
        if let Err(e) = same(&decisions(&q), &want) {
            panic!("{what}: {e}");
        }
    }
}

// ---------------------------------------------------------------------------
// 15 storeys: the same panels and circuits in CSV, score, MCP, PlanScript, SLD
// ---------------------------------------------------------------------------

/// Plan 4.4 (3): 15 storeys x 10 panels x (26 lights + 1 AHU) on straight trays, built
/// without the automatic design.
fn fifteen() -> Project {
    let mut p = Project::blank();
    p.levels.clear();
    for l in 0..15 {
        p.levels.push(crate::model::Level { name: format!("{}F", l + 1), elev: l as f32 * 3900., height: 3900. });
        for k in 0..10 {
            let x = k as f32 * 8000.;
            p.add(l, Kind::Panel { p: p2(x, 0.), w: 250., d: 600., h: 1800., rot: 0., name: format!("EP-{}{:02}", l + 1, k + 1) });
            p.add(l, Kind::Tray { a: p2(x, 0.), b: p2(x, 30000.), w: 150., h: 100., z: 3650., sys: TraySys::Power });
            for j in 0..26 {
                p.add(l, Kind::Light { p: p2(x, 1000. + j as f32 * 1100.), w: 600., d: 600., z: 2800., rot: 0. });
            }
            p.add(l, Kind::Equip { p: p2(x, 30500.), w: 1500., d: 1200., h: 1600., rot: 0., et: crate::model::EquipType::Ahu, name: format!("AHU-{}{:02}", l + 1, k + 1) });
        }
    }
    p
}

#[test]
fn w3_fifteen_storeys_agree_everywhere() {
    let p = fifteen();
    let r = rep(&p);
    let circuits: usize = r.panels.iter().map(|x| x.branches.len()).sum();
    assert_eq!(r.panels.len(), 150);
    assert!(r.panels.iter().all(|x| !x.virtual_panel));
    // 26 lights -> 3 circuits, 1 outlet, 1 AHU
    assert_eq!(circuits, 150 * 5);
    assert!(r.panels.iter().all(|x| x.branches.iter().filter(|b| b.length_basis == LENGTH_TRAY_TRACED).count() == 4), "{:?}", r.panels[0].branches);
    // CSV
    let csv = export_kec_panel_schedule_csv(&r);
    assert_eq!(csv.lines().filter(|l| l.contains(",MAIN,")).count(), 150);
    // header, 150 MAIN rows and the 4C W4 INCOMER row
    assert_eq!(csv.lines().count() - 1 - 150 - 1, circuits);
    // score
    let card = crate::bimcheck::evaluate_bim_gates(&p, &Default::default());
    let reason = &card.check("KEC").unwrap().reason;
    let passed = r.panels.iter().filter(|x| x.kec_status == KecCheckStatus::OkOnAssumedValues).count();
    assert!(reason.contains(&format!("합격한 분전반 {passed} / (모델 분전반 + 분전반 없는 부하 층) 150")), "{reason}");
    assert!(reason.contains(&format!("트레이 추적 {}회로", 150 * 4)), "{reason}");
    // MCP
    let mut srv = crate::mcp::McpServer::new(p.clone());
    let call = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "evaluate_kec_panel", "arguments": {"inline": true}}});
    let out = srv.handle_json_str(&call.to_string()).unwrap();
    let text = out["result"]["content"][0]["text"].as_str().unwrap();
    let v: serde_json::Value = serde_json::from_str(text).unwrap();
    let mp = v["report"]["panels"].as_array().unwrap();
    assert_eq!(mp.len(), 150);
    assert_eq!(mp.iter().map(|x| x["branches"].as_array().unwrap().len()).sum::<usize>(), circuits);
    assert_eq!(v["panel_schedule_csv"].as_str().unwrap(), csv.trim_start_matches('\u{feff}'), "5A-3: the MCP text has no U+FEFF");
    // PlanScript
    let prev = crate::planscript::preview_script(&p, 0, "KECPANEL");
    let o = &prev.outcomes[0];
    assert!(o.ok && o.message.starts_with("KECPANEL 150 panels (0 virtual)"), "{}", o.message);
    assert_eq!(o.artifact.as_ref().unwrap().bytes, csv.as_bytes());
    // SLD: every panel's box label and every circuit once
    let pdf = crate::pdfplot::export_project_pdf_ext(&p, &crate::pdfplot::PdfPlotExtOptions { include_sld: true, ..Default::default() });
    let text = String::from_utf8_lossy(&pdf);
    // the box label "EP-101 (1F)" starts with the tag and a space; the table row is the
    // tag alone
    for x in &r.panels {
        assert_eq!(text.matches(&format!("Td ({} ", x.panel_tag)).count(), 1, "{}", x.panel_tag);
    }
    let branch_labels = text.lines().filter(|l| l.contains("Td (C") && (l.contains(" MCCB") || l.contains(" ELCB")) && l.contains("AT/")).count();
    assert_eq!(branch_labels, circuits);
}

// ---------------------------------------------------------------------------
// Ties, the assumed feeder and the review notice
// ---------------------------------------------------------------------------

fn put(p: &mut Project, id: u64, level: usize, kind: Kind) {
    p.elements.push(Element { id, level, kind, mark: String::new(), note: String::new() });
    p.next_id = p.next_id.max(id + 1);
}

fn ep(x: f32, name: &str) -> Kind {
    Kind::Panel { p: p2(x, 0.), w: 250., d: 600., h: 1800., rot: 0., name: name.into() }
}

/// Equal |dx|+|dy| (no trays, no ZONE=): the lower panel id takes the light, whatever
/// the storage order or the side.
#[test]
fn w3_equal_manhattan_goes_to_the_lower_panel_id() {
    for (left, right) in [(10u64, 20u64), (20, 10)] {
        let mut p = Project::blank();
        put(&mut p, right, 0, ep(5000., "EP-R"));
        put(&mut p, left, 0, ep(-5000., "EP-L"));
        put(&mut p, 30, 0, Kind::Light { p: p2(0., 3000.), w: 600., d: 600., z: 2800., rot: 0. });
        let r = rep(&p);
        let low = if left < right { "EP-L" } else { "EP-R" };
        let high = if left < right { "EP-R" } else { "EP-L" };
        assert_eq!((lights_of(panel(&r, low)), lights_of(panel(&r, high))), (1, 0), "{left} {right}");
        assert_eq!(panel(&r, low).branches.iter().find(|b| b.category == KecLoadCategory::Lighting).unwrap().length_basis, LENGTH_MANHATTAN);
    }
}

/// Equal traces: a tray with a panel at each end and a light at its middle goes to the
/// lower panel id (within FEED_TIE_M), whatever the storage order.
#[test]
fn w3_equal_traces_go_to_the_lower_panel_id() {
    for (left, right) in [(10u64, 20u64), (20, 10)] {
        let mut p = Project::blank();
        put(&mut p, right, 0, ep(10_000., "EP-R"));
        put(&mut p, 40, 0, Kind::Tray { a: p2(0., 0.), b: p2(10_000., 0.), w: 150., h: 100., z: 3650., sys: TraySys::Power });
        put(&mut p, left, 0, ep(0., "EP-L"));
        put(&mut p, 30, 0, Kind::Light { p: p2(5000., 0.), w: 600., d: 600., z: 2800., rot: 0. });
        let f = crate::mepnet::tray_feeds(&p, None);
        assert_eq!(f.loads[&30].panel, left.min(right), "{left} {right}");
        close(f.loads[&30].trace_m, 5.0, 1e-3, "middle");
    }
}

/// No ROLE=MDB: the feeder is the assumed 10 m plus the elevation of the panel's storey.
#[test]
fn w3_feeder_without_mdb_is_10m_plus_elevation() {
    let r = rep(&stack(&o28(), 3));
    for (tag, m) in [("EP-101", 10.0), ("EP-202", 13.9), ("EP-301", 17.8)] {
        let x = panel(&r, tag);
        assert_eq!(x.feeder_length_basis, FEEDER_ASSUMED_10M, "{tag}");
        close(x.feeder_length_m as f64, m, 1e-4, tag);
    }
    assert!(r.assumptions.iter().any(|a| a.contains("10 m") || a.contains("10m")), "{:?}", r.assumptions);
}

/// The review notice: 4 runs or more, or a parallel set with Iz/In of 3 or more.
#[test]
fn w3_review_notice_thresholds() {
    let c = |runs: u8, iz_a: f64| CableChoice { mm2: 50.0, runs, iz_a, kt: 1.0, kg: 1.0 };
    assert!(needs_placement_review(&c(4, 100.0), Some(100)));
    assert!(needs_placement_review(&c(4, 100.0), None));
    assert!(!needs_placement_review(&c(3, 299.0), Some(100)));
    assert!(needs_placement_review(&c(2, 300.0), Some(100)));
    assert!(needs_placement_review(&c(3, 300.0), Some(100)));
    assert!(!needs_placement_review(&c(1, 900.0), Some(100)), "a single cable is never a notice");
    assert!(!needs_placement_review(&c(2, 300.0), None));
    // the office has none, and a notice is not a violation
    let r = rep(&o28());
    assert!(r.notices.is_empty() && r.violation_count == 0);
}
