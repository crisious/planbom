//! 4C W3b: the conditions of the W3 review (keep\4c-w3-review\report.ko.md 3, 9, 11, 12).
//!
//! - The `ROLE=MDB` feeder's own grouping factor from the cables on the tray pieces it
//!   passes (it was always 1.00 while it counted on the other circuits' pieces).
//! - Tests for the mutants that survived: M10 (a lighting circuit's pieces are the union
//!   of its lights' pieces), M06 (the MDB feeder counts on other circuits' pieces), M13
//!   (another circuit's parallel cables count).
use crate::kecpanel::*;
use crate::model::{p2, EquipType, Kind, Project};

fn tray(p: &mut Project, a: (f32, f32), b: (f32, f32)) -> u64 {
    let id = p.add(0, Kind::Tray { a: p2(a.0, a.1), b: p2(b.0, b.1), w: 150.0, h: 100.0, z: 3650.0, sys: crate::model::TraySys::Power });
    let i = p.index_of(id).unwrap();
    p.elements[i].note = "AUTOROUTE".into();
    id
}

fn panel(p: &mut Project, x: f32, name: &str, note: &str) -> u64 {
    let id = p.add(0, Kind::Panel { p: p2(x, 0.0), w: 250.0, d: 600.0, h: 1800.0, rot: 0.0, name: name.into() });
    let i = p.index_of(id).unwrap();
    p.elements[i].note = note.into();
    id
}

fn light(p: &mut Project, x: f32, y: f32) -> u64 {
    p.add(0, Kind::Light { p: p2(x, y), w: 600.0, d: 600.0, z: 2800.0, rot: 0.0 })
}

fn equip(p: &mut Project, x: f32, y: f32, et: EquipType, name: &str, note: &str) -> u64 {
    let id = p.add(0, Kind::Equip { p: p2(x, y), w: 600.0, d: 600.0, h: 1600.0, rot: 0.0, et, name: name.into() });
    let i = p.index_of(id).unwrap();
    p.elements[i].note = note.into();
    id
}

fn panel_of<'a>(r: &'a KecProjectReport, tag: &str) -> &'a KecPanelSchedule {
    r.panels.iter().find(|p| p.panel_tag == tag).unwrap_or_else(|| panic!("no panel {tag}"))
}

fn close(got: f64, want: f64, tol: f64, what: &str) {
    assert!((got - want).abs() <= tol, "{what}: got {got:.4}, want {want:.4} +- {tol}");
}

/// The review's s9 (rebuilt here, mine/synth.js): MDB EP-10 at 0 and EP-20 at 60 m on one
/// trunk tray, 30 lights along it (15 each), 45 AHUs behind EP-20 on their own stubs.
fn s9() -> Project {
    let mut p = Project::blank();
    p.levels.truncate(1);
    panel(&mut p, 0.0, "EP-10", "ROLE=MDB");
    panel(&mut p, 60_000.0, "EP-20", "");
    tray(&mut p, (0.0, 0.0), (60_000.0, 0.0));
    for i in 0..30 {
        light(&mut p, 1_000.0 + i as f32 * 1_950.0, 400.0);
    }
    for i in 0..45 {
        let (x, y) = (61_000.0 + (i % 15) as f32 * 1_500.0, (i / 15) as f32 * 2_000.0 + 1_500.0);
        tray(&mut p, (60_000.0 + (i % 15) as f32 * 1_500.0 + 1_000.0, 0.0), (x, y - 400.0));
        equip(&mut p, x, y, EquipType::Ahu, &format!("AHU-{i}"), "");
    }
    tray(&mut p, (60_000.0, 0.0), (83_000.0, 0.0));
    p
}

/// Hand count (review 3, recounted from the model): the trunk piece next to EP-20 (x
/// 57,550 to 60,000) carries EP-20's two lighting circuits (15 lights: 8 + 7, both reach
/// x 57,550) and the MDB feeder: n = 3, Kg 0.82. Next to EP-10 (x 0 to 1,000) the same
/// with EP-10's two lighting circuits. The feeder's busiest piece therefore has 3 cables.
/// EP-20 main 359.98 A -> 400AT; 185 mm2: 456 x 0.91 (40 C) x 0.82 = 340.3 A < 400, so
/// 240 mm2: 538 x 0.91 x 0.82 = 401.5 A.
#[test]
fn w3b_s9_mdb_feeder_has_its_own_kg() {
    let p = s9();
    let r = evaluate_kec_project(&p, None);
    assert!(r.kg_settled, "{} rounds", r.kg_rounds);
    let ep20 = panel_of(&r, "EP-20");
    assert_eq!(ep20.feeder_length_basis, FEEDER_MDB_TRACED);
    let mb = &ep20.main_breaker;
    close(mb.design_current_a as f64, 359.98, 0.01, "EP-20 main");
    assert_eq!((mb.at_a, mb.cable_runs), (400, 1));
    close(mb.kg as f64, 0.82, 1e-6, "EP-20 feeder Kg");
    assert_eq!(mb.cable_mm2, 240.0, "185 mm2 carries only 340 A with Kg 0.82");
    close(mb.allowable_iz_a as f64, 538.0 * 0.91 * 0.82, 0.05, "Iz");
    // the lighting circuits of both panels see the feeder (M06)
    for tag in ["EP-10", "EP-20"] {
        let lit: Vec<&KecBranchRow> = panel_of(&r, tag).branches.iter().filter(|b| b.category == KecLoadCategory::Lighting).collect();
        assert_eq!(lit.len(), 2, "{tag}");
        for b in lit {
            close(b.selection.kg as f64, 0.82, 1e-6, &format!("{tag} {}", b.circuit_name));
        }
    }
    // the MDB's own feeder is off the trays (10 m + elevation, assumed): Kg 1.00, and the
    // assumption says so
    let ep10 = panel_of(&r, "EP-10");
    assert_eq!(ep10.feeder_length_basis, FEEDER_ASSUMED_10M);
    close(ep10.main_breaker.kg as f64, 1.0, 1e-9, "EP-10 feeder Kg");
    let cables = r.assumptions.iter().find(|a| a.starts_with("Cables:")).unwrap();
    assert!(cables.contains("each feeder traced on the trays (MDB_TRACED)") && cables.contains("off the trays (assumed or |dx|+|dy| length) has Kg 1.00"), "{cables}");
    assert!(!cables.contains("feeders included"), "{cables}");
}

/// W4 follows the thicker feeder: the drop, the fault level at the panel and the SLD.
#[test]
fn w3b_thicker_feeder_reaches_drop_fault_level_and_sld() {
    let mut p = s9();
    let row: crate::runtable::Row = serde_json::from_value(serde_json::json!({ "level": 0 })).unwrap();
    p.run_table.rows.push(row);
    for r in &mut p.run_table.rows {
        r.engineering.0.insert("transformer_kva".into(), serde_json::json!(1000));
        r.engineering.0.insert("transformer_z_pct".into(), serde_json::json!(5));
    }
    let r = evaluate_kec_project(&p, None);
    let ep20 = panel_of(&r, "EP-20");
    let mb = &ep20.main_breaker;
    assert_eq!(mb.cable_mm2, 240.0);
    // feeder drop on 240 mm2 (no incomer length): 17.8 L / (1000 A) x (2 Ia - (Ib + Ic) / 2)
    // of the worst phase, over 220 V; the length is the traced one
    let len = ep20.feeder_length_m as f64;
    assert!(len > 59.0, "traced feeder {len}");
    // phase demand currents from the branch rows (3P on every phase)
    let mut ph = [0.0_f64; 3];
    for br in &ep20.branches {
        let d = br.selection.design_current_a as f64 * br.demand_factor as f64;
        match br.selection.phase.as_str() {
            "L1" => ph[0] += d,
            "L2" => ph[1] += d,
            "L3" => ph[2] += d,
            _ => ph.iter_mut().for_each(|x| *x += d),
        }
    }
    close(ph.iter().copied().fold(0.0, f64::max), mb.design_current_a as f64, 0.05, "main = worst phase");
    let worst = (0..3).map(|k| 2.0 * ph[k] - (ph[(k + 1) % 3] + ph[(k + 2) % 3]) / 2.0).fold(f64::MIN, f64::max);
    close(ep20.feeder_drop_pct as f64, 17.8 * len * worst / (1000.0 * 240.0) / 220.0 * 100.0, 0.005, "feeder drop");
    // the fault level at EP-20's main: transformer X and the 240 mm2 feeder
    let x = transformer_x_ohm(1000.0, 5.0, 380.0);
    let want = fault_current_a(380.0, x, cable_r_ohm(len, 240.0)) / 1000.0;
    close(mb.isc_ka.unwrap() as f64, want, 0.01, "Isc at EP-20");
    // the SLD feeder text
    let opts = crate::pdfplot::PdfPlotExtOptions {
        include_sections: false,
        include_mech_detail: false,
        include_spool_iso: false,
        text_mode: crate::pdfplot::PdfTextMode::Base14Ascii,
        ..Default::default()
    };
    let pdf = String::from_utf8_lossy(&crate::pdfplot::export_project_pdf_ext(&p, &opts)).to_string();
    // 4C W6b: EP-20's feeder is traced on the trays from the MDB (MDB_TRACED): its
    // length has no `*`; the MDB's own 10 m plus the elevation is assumed and keeps it
    assert_eq!(ep20.feeder_length_basis, FEEDER_MDB_TRACED);
    let want = format!("CV {}mm2 L={:.0}m {:.2}%", mb.cable_text(), ep20.feeder_length_m, ep20.feeder_drop_pct);
    assert_eq!(mb.cable_text(), "240.0");
    assert!(pdf.contains(&want), "SLD feeder text {want}");
    let ep10 = panel_of(&r, "EP-10");
    assert_eq!(ep10.feeder_length_basis, FEEDER_ASSUMED_10M);
    let want = format!("CV {}mm2 L=10m* {:.2}%", ep10.main_breaker.cable_text(), ep10.feeder_drop_pct);
    assert!(pdf.contains(&want), "SLD feeder text {want}");
}

/// A feeder from the MDB that is not on the trays (|dx|+|dy| length) keeps Kg 1.00.
#[test]
fn w3b_feeder_off_the_trays_keeps_kg_one() {
    let mut p = Project::blank();
    p.levels.truncate(1);
    panel(&mut p, 0.0, "EP-10", "ROLE=MDB");
    panel(&mut p, 60_000.0, "EP-20", "");
    tray(&mut p, (60_000.0, 0.0), (70_000.0, 0.0));
    for i in 0..12 {
        light(&mut p, 61_000.0 + i as f32 * 700.0, 400.0);
    }
    let r = evaluate_kec_project(&p, None);
    let ep20 = panel_of(&r, "EP-20");
    assert_eq!(ep20.feeder_length_basis, FEEDER_MDB_MANHATTAN);
    close(ep20.main_breaker.kg as f64, 1.0, 1e-9, "feeder Kg");
}

/// M10: one lighting circuit with lights on two trays leaving the panel (2 east near, 3
/// west far). The FCU on the east tray shares the east pieces with the lighting circuit
/// although its farthest light is west: n = 2, Kg 0.88 (the union of the lights' pieces).
#[test]
fn w3b_lighting_pieces_are_the_union_of_its_lights() {
    let mut p = Project::blank();
    p.levels.truncate(1);
    panel(&mut p, 0.0, "EP-1", "");
    tray(&mut p, (0.0, 0.0), (8_000.0, 0.0));
    tray(&mut p, (0.0, 0.0), (-15_000.0, 0.0));
    for x in [3_000.0, 5_000.0, -6_000.0, -10_000.0, -14_000.0] {
        light(&mut p, x, 400.0);
    }
    tray(&mut p, (7_500.0, 0.0), (7_500.0, 1_100.0));
    equip(&mut p, 7_500.0, 1_500.0, EquipType::Fcu, "FCU-E", "");
    let r = evaluate_kec_project(&p, None);
    let ep = panel_of(&r, "EP-1");
    let lit: Vec<&KecBranchRow> = ep.branches.iter().filter(|b| b.category == KecLoadCategory::Lighting).collect();
    assert_eq!(lit.len(), 1, "one lighting circuit");
    assert_eq!(lit[0].length_basis, LENGTH_TRAY_TRACED);
    let fcu = ep.branches.iter().find(|b| b.circuit_name == "FCU-E").unwrap();
    assert_eq!(fcu.length_basis, LENGTH_TRAY_TRACED);
    close(fcu.selection.kg as f64, 0.88, 1e-6, "FCU Kg");
    close(lit[0].selection.kg as f64, 0.88, 1e-6, "lighting Kg");
}

/// M13: a 150 kW AHU (268 A, 300AT) 999 m down a 1 km tray needs two cables in parallel
/// for the drop (one 300 mm2: 30.8 x 1000 x 268 / 300,000 / 380 = 7.2 % > 5.5 %). The lighting circuit next to the panel shares the first
/// pieces with both of them: n = 1 + 2 = 3, Kg 0.82 (another circuit's parallel cables
/// count, not one per circuit).
#[test]
fn w3b_parallel_branch_cables_count_on_shared_pieces() {
    let mut p = Project::blank();
    p.levels.truncate(1);
    panel(&mut p, 0.0, "EP-1", "");
    tray(&mut p, (0.0, 0.0), (1_000_000.0, 0.0));
    light(&mut p, 2_000.0, 400.0);
    light(&mut p, 3_000.0, 400.0);
    tray(&mut p, (999_000.0, 0.0), (999_000.0, 1_100.0));
    equip(&mut p, 999_000.0, 1_500.0, EquipType::Ahu, "AHU-FAR", "KW=150 V=380 PH=3 PF=0.85");
    let r = evaluate_kec_project(&p, None);
    let ep = panel_of(&r, "EP-1");
    let ahu = ep.branches.iter().find(|b| b.circuit_name == "AHU-FAR").unwrap();
    assert_eq!(ahu.length_basis, LENGTH_TRAY_TRACED);
    assert_eq!(ahu.selection.cable_runs, 2, "parallel branch: {}", ahu.selection.cable_text());
    assert!(ahu.selection.kec_ok, "{:?}", ahu.selection.notes);
    let lit = ep.branches.iter().find(|b| b.category == KecLoadCategory::Lighting).unwrap();
    close(lit.selection.kg as f64, 0.82, 1e-6, "lighting Kg");
}

/// The KEC score sentence says the feeder and branch lengths apart (review 8).
#[test]
fn w3b_score_sentence_splits_feeder_and_branch_lengths() {
    let p = s9();
    let card = crate::bimcheck::evaluate_bim_gates(&p, &Default::default());
    let kec = card.check("KEC").unwrap();
    assert!(!kec.reason.contains("회로 길이는 가정값"), "{}", kec.reason);
    assert!(kec.reason.contains("부하, 역률, 수용률은 가정값, 간선 길이는 트레이 추적 1면·가정 10 m+층 높이 1면, 분기 길이는 전력 트레이 추적"), "{}", kec.reason);
}

/// The iteration text no longer claims the safe side (review 3, 12 rounds).
#[test]
fn w3b_not_settled_text_is_not_the_safe_side() {
    assert_eq!(KG_NOT_SETTLED, "KG_ITERATION_NOT_SETTLED");
}
