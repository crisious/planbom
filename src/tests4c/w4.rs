//! 4C W4: the building incomer (rule E7), equipment tags and fire loads (E9), the
//! short-circuit current (E10), one supply mode (E12) and the run record's demand factors.
//!
//! Precedence of the sources (plan 1.3 over the rules, the decisions over 1.3):
//! - owner decision 1: an incomer above 800AT is `OUT_OF_RANGE` and the item to confirm
//!   "수전 방식 확인", not a violation and no deduction; rule 13's "violation +1,
//!   KEC_INCOMER_NG" applies only to an incomer of 800AT or less that fails;
//! - plan 2.2 T14: MAIN demand factor 0.71 (6,300 / 8,900), not the rule file's 0.74
//!   (the old aggregate of both panels, 11,008 / 14,840).
//!
//! Fixture `o28x20-1f.planbom` (see w3.rs): EP-101 (#48) and EP-102 (#50).
use super::incomer_selection;
use crate::kecpanel::*;
use crate::model::{p2, Element, EquipType, Kind, Project};
use serde_json::{json, Value};

const O28: &[u8] = include_bytes!("o28x20-1f.planbom");

fn o28() -> Project {
    crate::model::read_project_report(O28).expect("fixture").0
}

fn close(got: f64, want: f64, tol: f64, what: &str) {
    assert!((got - want).abs() <= tol, "{what}: got {got:.4}, want {want:.4} +- {tol}");
}

/// Writes `kv` into the run record of every storey (one row for level 0 when empty).
fn set_inputs(p: &mut Project, kv: Value) {
    if p.run_table.rows.is_empty() {
        let row: crate::runtable::Row = serde_json::from_value(json!({ "level": 0 })).unwrap();
        p.run_table.rows.push(row);
    }
    for r in &mut p.run_table.rows {
        for (k, v) in kv.as_object().unwrap() {
            r.engineering.0.insert(k.clone(), v.clone());
        }
    }
}

fn panel_at(p: &mut Project, x: f32, name: &str) -> u64 {
    p.add(0, Kind::Panel { p: p2(x, 0.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: name.into() })
}

fn equip_at(p: &mut Project, x: f32, et: EquipType, name: &str, note: &str) -> u64 {
    let id = p.add(0, Kind::Equip { p: p2(x, 2000.0), w: 1000.0, d: 1000.0, h: 1600.0, rot: 0.0, et, name: name.into() });
    let i = p.index_of(id).unwrap();
    p.elements[i].note = note.into();
    id
}

fn note(p: &mut Project, id: u64, n: &str) {
    let i = p.index_of(id).unwrap();
    p.elements[i].note = n.into();
}

fn branch<'a>(r: &'a KecProjectReport, name: &str) -> &'a KecBranchRow {
    r.panels.iter().flat_map(|p| &p.branches).find(|b| b.circuit_name == name).unwrap_or_else(|| panic!("no circuit {name}"))
}

/// CSV cells of a line (quotes respected).
fn cells(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                out.last_mut().unwrap().push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(String::new()),
            _ => out.last_mut().unwrap().push(c),
        }
    }
    out
}

/// Rows as header name -> cell.
fn csv_rows(csv: &str) -> Vec<std::collections::BTreeMap<String, String>> {
    // the file starts with U+FEFF for spreadsheet programs; it is not part of the first name
    let mut lines = csv.strip_prefix('\u{feff}').unwrap_or(csv).lines();
    let head = cells(lines.next().unwrap());
    lines
        .map(|l| {
            let c = cells(l);
            assert_eq!(c.len(), head.len(), "column count: {l}");
            head.iter().cloned().zip(c).collect()
        })
        .collect()
}

fn incomer_row(csv: &str) -> std::collections::BTreeMap<String, String> {
    csv_rows(csv).into_iter().find(|r| r["Category"] == "INCOMER").expect("INCOMER row")
}

/// Three panels 50 m apart, each with one 3P AHU of `kw` (tags), power demand 1.00,
/// no outlet circuit, 30 C: phases add up to 3 x the AHU current.
fn three_panels(kw: f64) -> Project {
    let mut p = Project::blank();
    for k in 0..3 {
        let x = k as f32 * 50_000.0;
        panel_at(&mut p, x, &format!("EP-{}", k + 1));
        equip_at(&mut p, x + 1_000.0, EquipType::Ahu, &format!("AHU-{}", k + 1), &format!("KW={kw} V=380 PH=3 PF=0.85"));
    }
    set_inputs(&mut p, json!({ "demand_factors": { "power": 1.0, "outlet_w": 0, "ambient_c": 30 } }));
    p
}

fn planscript(p: &Project, line: &str) -> crate::planscript::LineOutcome {
    crate::planscript::preview_script(p, 0, line).outcomes.into_iter().next().unwrap()
}

fn mcp_kec(p: &Project, args: Value) -> Value {
    let mut srv = crate::mcp::McpServer::new(p.clone());
    let raw = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "evaluate_kec_panel", "arguments": args } });
    srv.handle_json_str(&raw.to_string()).unwrap()
}

fn mcp_report(resp: &Value) -> Value {
    serde_json::from_str(resp["result"]["content"][0]["text"].as_str().expect("text")).expect("json")
}

// ---------------------------------------------------------------------------
// Rule tests 12, 13 and the incomer boundaries (rule E7, owner decision 1)
// ---------------------------------------------------------------------------

/// Rule test 12: 200 kW, 380 V, pf 0.85, balanced, 30 C. 200000 / (sqrt3 x 380 x 0.85)
/// = 200000 / 559.45 = 357.5 A -> 400AT. 150 mm2 carries 399 A < 400 (out); 185 mm2 456 A.
/// The old SLD printed 225AT (its table ended there): it must not appear anywhere.
#[test]
fn w4_rule12_incomer_400at_185mm2() {
    let inc = size_incomer(&IncomerSpec { panel_phase_demand_a: vec![[357.5; 3]], min_at_a: 0.0, ambient_c: 30.0, length_m: None, breaker_use: BreakerUse::Industrial }).unwrap();
    assert_eq!(inc.at, AtPick::At(400));
    let c = inc.cable.unwrap();
    assert_eq!((c.mm2, c.runs), (185.0, 1));

    let mut p = Project::blank();
    panel_at(&mut p, 0.0, "EP-1");
    equip_at(&mut p, 1_000.0, EquipType::Ahu, "AHU-1", "KW=200 V=380 PH=3 PF=0.85");
    set_inputs(&mut p, json!({ "demand_factors": { "power": 1.0, "outlet_w": 0, "ambient_c": 30 } }));
    let r = evaluate_kec_project(&p, None);
    let inc = r.incomer.as_ref().unwrap();
    close(inc.ib_a as f64, 200_000.0 / (3f64.sqrt() * 380.0 * 0.85), 0.01, "Ib");
    close(inc.ib_a as f64, 357.5, 0.05, "Ib (rule)");
    assert_eq!((inc.at_a, inc.af_a, inc.cable_mm2, inc.cable_runs), (Some(400), Some(400), Some(185.0), 1));
    assert!(!inc.violation && inc.confirm.is_none());
    let row = incomer_row(&export_kec_panel_schedule_csv(&r));
    assert_eq!((row["AT"].as_str(), row["AF"].as_str(), row["CableMM2"].as_str()), ("400", "400", "185"));
    let sld = crate::pdfplot::sld_incomer_lines(&r).join(" ");
    assert!(sld.contains("400AT/400AF") && !sld.contains("225"), "{sld}");
}

/// Rule test 13 under owner decision 1: 500 kW -> 500000 / 559.45 = 893.7 A > 800AT.
/// Split over three panels (166.667 kW each, 297.9 A, 300AT mains) so only the incomer
/// is out of the table: `OUT_OF_RANGE`, the item to confirm, no violation, no deduction.
#[test]
fn w4_rule13_incomer_out_of_range_is_an_item_to_confirm() {
    let p = three_panels(166.6667);
    let r = evaluate_kec_project(&p, None);
    let inc = r.incomer.as_ref().unwrap();
    close(inc.ib_a as f64, 893.7, 0.1, "Ib");
    assert!(inc.out_of_range() && inc.at_a.is_none() && inc.af_a.is_none() && inc.cable_mm2.is_none());
    assert_eq!(inc.at_text(), OUT_OF_RANGE);
    assert!(!inc.violation, "above 800AT is not a violation (owner decision 1)");
    assert_eq!(r.violation_count, 0, "{:?}", r.panels.iter().map(|p| (&p.panel_tag, p.kec_status)).collect::<Vec<_>>());
    assert_eq!(r.confirm_items.len(), 1);
    assert!(r.confirm_items[0].starts_with(SUPPLY_CONFIRM) && r.confirm_items[0].contains("893.7"), "{:?}", r.confirm_items);
    let row = incomer_row(&export_kec_panel_schedule_csv(&r));
    assert_eq!((row["AT"].as_str(), row["AF"].as_str(), row["KEC_Check"].as_str()), (OUT_OF_RANGE, "", "CONFIRM"));
    assert!(row["Notes"].contains(SUPPLY_CONFIRM));
    // scoring: an Info item to confirm, the KEC ratio stays 1, the verdict is conditional
    let card = crate::bimcheck::evaluate_bim_gates(&p, &Default::default());
    let kec = card.check("KEC").unwrap();
    assert_eq!(kec.ratio, 1.0, "{}", kec.reason);
    let confirm: Vec<_> = card.defects.iter().filter(|d| d.code == "KEC_SUPPLY_CONFIRM").collect();
    assert_eq!(confirm.len(), 1);
    assert_eq!(confirm[0].severity, crate::bimcheck::DefectSeverity::Info);
    assert!(!card.defects.iter().any(|d| d.code == KEC_INCOMER_NG));
    assert_ne!(card.verdict, crate::bimcheck::Verdict::Pass);
    let (_, reasons) = crate::bimcheck::verdict_for(&card.checks, &card.defects, None);
    assert!(reasons.iter().any(|r| r.starts_with("확인 항목: 수전 방식 확인")), "{reasons:?}");
    assert!(crate::pdfplot::sld_incomer_lines(&r).join(" ").contains("MAIN OUT_OF_RANGE"));

    // hv: drop limits judged again with the high-voltage values; still above 800AT, so
    // OUT_OF_RANGE stays and only the text changes (coordinator default)
    let mut hv = p.clone();
    set_inputs(&mut hv, json!({ "supply_mode": "hv" }));
    let r = evaluate_kec_project(&hv, None);
    assert_eq!(r.supply_mode, KecSupplyMode::HighVoltageSubstation);
    assert!(r.incomer.as_ref().unwrap().out_of_range());
    assert!(r.confirm_items[0].starts_with(TR_SECONDARY_CONFIRM), "{:?}", r.confirm_items);
    assert_eq!(r.violation_count, 0);
    let card = crate::bimcheck::evaluate_bim_gates(&hv, &Default::default());
    let d = card.defects.iter().find(|d| d.code == "KEC_SUPPLY_CONFIRM").unwrap();
    assert!(d.message.starts_with(TR_SECONDARY_CONFIRM), "{}", d.message);
}

/// A panel main breaker or branch above 800AT stays a violation (decision note 4).
#[test]
fn w4_panel_above_800at_is_still_a_violation() {
    let mut p = Project::blank();
    panel_at(&mut p, 0.0, "EP-1");
    equip_at(&mut p, 1_000.0, EquipType::Chiller, "CH-1", "KW=500 V=380 PH=3 PF=0.85");
    set_inputs(&mut p, json!({ "demand_factors": { "power": 1.0, "outlet_w": 0, "ambient_c": 30 } }));
    let r = evaluate_kec_project(&p, None);
    assert!(r.violation_count >= 1);
    assert_eq!(r.panels[0].kec_status, KecCheckStatus::NgOnAssumedValues);
    assert!(branch(&r, "CH-1").selection.out_of_range);
    let inc = r.incomer.as_ref().unwrap();
    assert!(inc.out_of_range() && !inc.violation, "the incomer is the item to confirm, not a second violation");
}

#[test]
fn w4_incomer_boundaries() {
    let size = |ph: Vec<[f64; 3]>, min: f64| size_incomer(&IncomerSpec { panel_phase_demand_a: ph, min_at_a: min, ambient_c: 30.0, length_m: None, breaker_use: BreakerUse::Industrial }).unwrap();
    // exactly 800 A: 800AT, no item to confirm
    let at800 = size(vec![[400.0; 3], [400.0; 3]], 0.0);
    assert_eq!(at800.at, AtPick::At(800));
    let s = incomer_selection(&at800, KecSupplyMode::LowVoltage, None, 0.0);
    assert_eq!((s.at_a, s.confirm.is_none(), s.violation), (Some(800), true, false));
    // just above: OUT_OF_RANGE and the item to confirm
    let above = size(vec![[400.0, 400.0, 400.01], [400.0; 3]], 0.0);
    assert_eq!(above.at, AtPick::OutOfRange);
    let s = incomer_selection(&above, KecSupplyMode::LowVoltage, None, 0.0);
    assert!(s.at_a.is_none() && s.confirm.as_deref().is_some_and(|c| c.starts_with(SUPPLY_CONFIRM)) && !s.violation);
    // skewed phases: summed per phase, the largest phase decides
    let skew = size(vec![[100.0, 0.0, 0.0], [0.0, 0.0, 60.0], [0.0, 10.0, 0.0]], 0.0);
    assert_eq!(skew.phase_demand_a, [100.0, 10.0, 60.0]);
    assert_eq!((skew.ib_a, skew.at), (100.0, AtPick::At(100)));
    // the largest panel main AT is above the incomer current
    let big_main = size(vec![[10.0; 3]], 225.0);
    assert_eq!(big_main.at, AtPick::At(225));
}

/// The 28 x 20 office: EP-101 13.926 / 9.071 / 10.009 + EP-102 9.071 / 13.926 / 10.142
/// = 22.997 / 22.997 / 20.151 -> Ib 23.0 A, 30AT (main ATs 15). Plan 2.2 lists 20.4 A:
/// that is the total demand as one balanced 3P load (12.63 kW / (sqrt3 x 380 x 0.94)),
/// not rule 7's sum per phase; rule 7 is followed here.
#[test]
fn w4_office_incomer_sum_per_phase() {
    let r = evaluate_kec_project(&o28(), None);
    let inc = r.incomer.as_ref().unwrap();
    close(inc.phase_demand_a[0] as f64, 22.997, 0.002, "L1");
    close(inc.phase_demand_a[1] as f64, 22.997, 0.002, "L2");
    close(inc.phase_demand_a[2] as f64, 20.151, 0.002, "L3");
    close(inc.ib_a as f64, 22.997, 0.002, "Ib");
    assert_eq!((inc.at_a, inc.af_a, inc.min_at_a), (Some(30), Some(50), 15));
    assert!(inc.cable_mm2.is_some() && !inc.violation && inc.confirm.is_none());
    assert_eq!(r.violation_count, 0);
}

// ---------------------------------------------------------------------------
// Rule test 14 (plan T14) and 15
// ---------------------------------------------------------------------------

/// Plan T14: EP-101 6,300 / 8,900 = 0.7079 -> 0.71 (the rule file's 0.74 is the old
/// aggregate of both panels). The INCOMER row: demand / connected of the building.
#[test]
fn w4_t14_main_demand_factor() {
    let r = evaluate_kec_project(&o28(), None);
    let ep101 = r.panels.iter().find(|p| p.panel_tag == "EP-101").unwrap();
    close(ep101.main_demand_factor.unwrap() as f64, 6300.0 / 8900.0, 1e-4, "EP-101 MAIN DF");
    let csv = export_kec_panel_schedule_csv(&r);
    let main = csv_rows(&csv).into_iter().find(|x| x["PanelTag"] == "EP-101" && x["Category"] == "MAIN").unwrap();
    assert_eq!(main["DemandFactor"], "0.71");
    let inc = incomer_row(&csv);
    let want = r.total_demand_kw / r.total_connected_kw;
    assert_eq!(inc["DemandFactor"], format!("{want:.2}"));
}

/// Rule test 15: 500 kVA, 380 V, %Z 5 -> 500 / (1.732 x 0.38 x 0.05) = 15.19 kA;
/// 1,000 kVA 30.39 kA. Without data: `SC_NOT_CALCULATED`, the cell blank, never a pass.
#[test]
fn w4_rule15_short_circuit() {
    close(transformer_isc_a(Some(500.0), Some(5.0), 380.0).unwrap().unwrap(), 15_193.0, 1.0, "Isc 500");
    close(transformer_isc_a(Some(1000.0), Some(5.0), 380.0).unwrap().unwrap(), 30_386.0, 1.0, "Isc 1000");
    assert_eq!(transformer_isc_a(Some(500.0), None, 380.0).unwrap(), None);

    // no data: blank Isc everywhere, never OK
    let r = evaluate_kec_project(&o28(), None);
    assert!(r.isc_ka.is_none());
    let rows = csv_rows(&export_kec_panel_schedule_csv(&r));
    assert!(rows.iter().all(|x| x["Isc_kA"].is_empty()), "Isc cell filled without data");
    assert!(rows.iter().all(|x| x["SC_Check"] == SC_NOT_CALCULATED), "{:?}", rows.iter().map(|x| &x["SC_Check"]).collect::<Vec<_>>());
    // the product Icu and the calculated Isc are separate cells
    assert!(rows.iter().filter(|x| x["Category"] != "INCOMER").all(|x| !x["SC_kA"].is_empty()));

    // 500 kVA 5 %, no incomer length: the incomer (30AT / 50AF, Icu 10 kA) sees the
    // secondary value 15.19 kA -> KEC_INCOMER_NG with the capacity it needs
    let mut p = o28();
    set_inputs(&mut p, json!({ "transformer_kva": 500, "transformer_z_pct": 5 }));
    let r = evaluate_kec_project(&p, None);
    close(r.isc_ka.unwrap() as f64, 15.193, 0.001, "report Isc");
    let inc = r.incomer.as_ref().unwrap();
    assert_eq!((inc.icu_ka, inc.sc_check.as_str(), inc.isc_basis.as_str(), inc.violation), (Some(10), "NG_ASSUMED", ISC_TR_ONLY, true));
    assert!(inc.notes.iter().any(|n| n == KEC_INCOMER_NG) && inc.notes.iter().any(|n| n.contains("필요 차단용량 15.19 kA")), "{:?}", inc.notes);
    // panel breakers: transformer + the 10 m, 2.5 mm2 feeder -> 3.02 kA, Icu 10 passes
    // only with the cable, and the feeder length is assumed -> a notice, no violation
    assert_eq!(r.violation_count, 1);
    for pl in &r.panels {
        let want = fault_current_a(380.0, transformer_x_ohm(500.0, 5.0, 380.0), cable_r_ohm(pl.feeder_length_m as f64, pl.main_breaker.cable_mm2 as f64 * pl.main_breaker.cable_runs as f64));
        for s in std::iter::once(&pl.main_breaker).chain(pl.branches.iter().map(|b| &b.selection)) {
            close(s.isc_ka.unwrap() as f64 * 1000.0, want, 1.0, "panel Isc");
            assert_eq!((s.isc_basis.as_str(), s.sc_check.as_str()), (ISC_WITH_ASSUMED_LENGTH, "OK_ASSUMED"));
            assert!(s.notes.iter().any(|n| n == SC_ASSUMED_FEEDER));
        }
    }
    assert!(r.notices.iter().any(|n| n.starts_with(SC_ASSUMED_FEEDER)), "{:?}", r.notices);
    let rows = csv_rows(&export_kec_panel_schedule_csv(&r));
    let row = rows.iter().find(|x| x["Category"] == "INCOMER").unwrap();
    assert_eq!((row["Isc_kA"].as_str(), row["Isc_Basis"].as_str(), row["SC_Check"].as_str(), row["SC_kA"].as_str()), ("15.19", ISC_TR_ONLY, "NG_ASSUMED", "10"));
    let card = crate::bimcheck::evaluate_bim_gates(&p, &Default::default());
    let d = card.defects.iter().find(|d| d.code == KEC_INCOMER_NG).unwrap();
    assert!(d.message.contains("필요 차단용량 15.19 kA"), "{}", d.message);
    assert!(card.check("KEC").unwrap().ratio < 1.0);

    // incomer length 10 m: the incomer cable is taken off too, the incomer passes
    let mut p2 = p.clone();
    set_inputs(&mut p2, json!({ "incomer_length_m": 10 }));
    let r = evaluate_kec_project(&p2, None);
    let inc = r.incomer.as_ref().unwrap();
    let r_inc = cable_r_ohm(10.0, inc.cable_mm2.unwrap() as f64 * inc.cable_runs as f64);
    close(inc.isc_ka.unwrap() as f64 * 1000.0, fault_current_a(380.0, transformer_x_ohm(500.0, 5.0, 380.0), r_inc), 1.0, "incomer Isc with cable");
    assert_eq!((inc.isc_basis.as_str(), inc.sc_check.as_str(), inc.violation), (ISC_WITH_CABLE, "OK_ASSUMED", false));
    assert_eq!(r.violation_count, 0);
    // the panels: incomer cable + feeder cable
    for pl in &r.panels {
        let r_f = cable_r_ohm(pl.feeder_length_m as f64, pl.main_breaker.cable_mm2 as f64 * pl.main_breaker.cable_runs as f64);
        let want = fault_current_a(380.0, transformer_x_ohm(500.0, 5.0, 380.0), r_inc + r_f);
        close(pl.main_breaker.isc_ka.unwrap() as f64 * 1000.0, want, 1.0, "panel Isc with incomer and feeder");
    }
}

/// Coordinator's hand values (380 V, 5 %): 500 kVA alone 15,193 A; 500 kVA with
/// 2.5 mm2 10 m 3,020 A; 1,000 kVA with 2.5 mm2 10 m 3,066 A; 500 kVA with 185 mm2 10 m
/// 15,160 A. Parallel: 2 x 150 mm2 20 m, R = 0.0178 x 20 / 300 = 0.0011867, X = 0.01444,
/// Z = 0.0144887 -> 219.393 / 0.0144887 = 15,142 A.
#[test]
fn w4_fault_level_hand_values() {
    let x5 = transformer_x_ohm(500.0, 5.0, 380.0);
    let x10 = transformer_x_ohm(1000.0, 5.0, 380.0);
    close(x5, 0.01444, 1e-9, "X 500 kVA");
    close(fault_current_a(380.0, x5, 0.0), 15_193.0, 1.0, "500 kVA");
    close(fault_current_a(380.0, x5, cable_r_ohm(10.0, 2.5)), 3_020.0, 1.0, "500 kVA 2.5 10 m");
    close(fault_current_a(380.0, x10, cable_r_ohm(10.0, 2.5)), 3_066.0, 1.0, "1000 kVA 2.5 10 m");
    close(fault_current_a(380.0, x5, cable_r_ohm(10.0, 185.0)), 15_160.0, 1.0, "500 kVA 185 10 m");
    close(fault_current_a(380.0, x5, cable_r_ohm(20.0, 2.0 * 150.0)), 15_142.0, 1.0, "parallel 2 x 150 20 m");
    // judging: Icu at least the secondary value passes outright, no notice
    let c = fault_cell(Some(x5), Some(250), cable_r_ohm(10.0, 2.5), true);
    assert_eq!((c.check.as_str(), c.assumed_notice, c.note.is_none()), ("OK_ASSUMED", false, true));
    // passes only with the cable: a notice only when the length is assumed
    let c = fault_cell(Some(x5), Some(50), cable_r_ohm(10.0, 2.5), false);
    assert_eq!((c.check.as_str(), c.assumed_notice, c.basis.as_str()), ("OK_ASSUMED", false, ISC_WITH_CABLE));
    let c = fault_cell(Some(x5), Some(50), cable_r_ohm(10.0, 2.5), true);
    assert_eq!((c.check.as_str(), c.assumed_notice, c.basis.as_str()), ("OK_ASSUMED", true, ISC_WITH_ASSUMED_LENGTH));
    // the boundary Icu = Isc (10 kA): just above the equal length passes, shorter fails
    let z = 380.0 / 3f64.sqrt() / 10_000.0;
    let r_eq = (z * z - x5 * x5).sqrt();
    assert_eq!(fault_cell(Some(x5), Some(50), r_eq * (1.0 + 1e-12), false).check, "OK_ASSUMED");
    let ng = fault_cell(Some(x5), Some(50), r_eq * 0.999, false);
    assert_eq!(ng.check, "NG_ASSUMED");
    assert!(ng.note.as_deref().is_some_and(|n| n.contains("필요 차단용량 10.0")), "{:?}", ng.note);
    // no data
    assert_eq!(fault_cell(None, Some(50), 0.0, false), FaultCell { check: SC_NOT_CALCULATED.to_string(), ..Default::default() });
}

/// A thick feeder keeps the fault level high downstream: a 200 kW AHU (400AT main,
/// thick feeder) with lights and the outlet on 50AF breakers (Icu 10 kA) under
/// 500 kVA: the small breakers fail at about 15 kA, the 400AF ones (25 kA) pass.
#[test]
fn w4_thick_feeder_downstream_violation() {
    let mut p = Project::blank();
    panel_at(&mut p, 0.0, "EP-1");
    equip_at(&mut p, 1_000.0, EquipType::Ahu, "AHU-1", "KW=200 V=380 PH=3 PF=0.85");
    for k in 0..4 {
        p.add(0, Kind::Light { p: p2(2_000.0 + k as f32 * 1_000.0, 3_000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
    }
    set_inputs(&mut p, json!({ "transformer_kva": 500, "transformer_z_pct": 5, "demand_factors": { "power": 1.0 } }));
    let r = evaluate_kec_project(&p, None);
    let pl = &r.panels[0];
    let small: Vec<&KecBranchRow> = pl.branches.iter().filter(|b| b.selection.af_a == 50).collect();
    assert!(!small.is_empty());
    for b in &small {
        assert_eq!(b.selection.sc_check, "NG_ASSUMED", "{}", b.circuit_name);
        assert!(b.selection.isc_ka.unwrap() > 14.0 && !b.selection.kec_ok);
        assert!(b.selection.notes.iter().any(|n| n.starts_with("SC_NG") && n.contains("필요 차단용량")));
    }
    assert_eq!(branch(&r, "AHU-1").selection.sc_check, "OK_ASSUMED");
    assert_eq!(pl.main_breaker.sc_check, "OK_ASSUMED");
    assert_eq!(pl.kec_status, KecCheckStatus::NgOnAssumedValues);
    assert_eq!(r.violation_count, small.len());
    let card = crate::bimcheck::evaluate_bim_gates(&p, &Default::default());
    let d = card.defects.iter().find(|d| d.code == "KEC_PANEL_NG").unwrap();
    assert!(d.message.contains("차단용량 10 kA < 단락전류") && d.message.contains("필요 차단용량"), "{}", d.message);
}

// ---------------------------------------------------------------------------
// Rule test 17: one supply mode for every output
// ---------------------------------------------------------------------------

#[test]
fn w4_rule17_one_supply_mode_everywhere() {
    let mut p = o28();
    set_inputs(&mut p, json!({ "supply_mode": "hv" }));
    let r = evaluate_kec_project(&p, None);
    assert_eq!(r.supply_mode, KecSupplyMode::HighVoltageSubstation);
    let ltg: Vec<f32> = r.panels.iter().flat_map(|p| &p.branches).filter(|b| b.category == KecLoadCategory::Lighting).map(|b| b.selection.allowed_drop_pct).collect();
    assert!(!ltg.is_empty() && ltg.iter().all(|l| (*l - 6.0).abs() < 1e-6), "{ltg:?}");
    let csv = export_kec_panel_schedule_csv(&r);
    let rows = csv_rows(&csv);
    assert!(rows.iter().all(|x| x["SupplyMode"] == "hv"));
    assert!(rows.iter().filter(|x| x["Category"] == "LTG").all(|x| x["AllowedDropPct"] == "6.00"));
    // PlanScript: the run record's mode; `supply=` overrides this call only
    let o = planscript(&p, "KECPANEL");
    assert!(o.ok && o.message.contains("supply hv"), "{}", o.message);
    assert_eq!(String::from_utf8(o.artifact.unwrap().bytes).unwrap(), csv);
    let lv = planscript(&p, "KECPANEL supply=lv");
    assert!(lv.ok && lv.message.contains("supply lv"), "{}", lv.message);
    let lv_csv = String::from_utf8(lv.artifact.unwrap().bytes).unwrap();
    assert!(csv_rows(&lv_csv).iter().filter(|x| x["Category"] == "LTG").all(|x| x["AllowedDropPct"] == "3.00"));
    assert!(!planscript(&p, "KECPANEL supply=HV1").ok);
    assert!(!planscript(&p, "KECPANEL supply_mode=hv").ok);
    // MCP: omitted = the run record; lv overrides; HV1 is an error
    let resp = mcp_kec(&p, json!({}));
    let rep = mcp_report(&resp);
    assert_eq!(rep["report"]["supply_mode"], "HighVoltageSubstation");
    assert_eq!(rep["panel_schedule_csv"].as_str().unwrap(), csv.trim_start_matches('\u{feff}'), "5A-3: the MCP text has no U+FEFF");
    assert_eq!(mcp_report(&mcp_kec(&p, json!({ "supply_mode": "lv" })))["report"]["supply_mode"], "LowVoltage");
    let bad = mcp_kec(&p, json!({ "supply_mode": "HV1" }));
    assert!(bad.get("error").is_some() || bad["result"]["isError"] == true, "{bad}");
    // SLD: the PDF reads the same setting
    let opts = crate::pdfplot::PdfPlotExtOptions { include_sld: true, ..Default::default() };
    let pdf = crate::pdfplot::export_project_pdf_ext(&p, &opts);
    assert!(String::from_utf8_lossy(&pdf).contains("SUPPLY HV"), "SLD not on hv");
    // the run record value HV1 is an input error (violation), the default lv is used
    let mut bad = o28();
    set_inputs(&mut bad, json!({ "supply_mode": "HV1" }));
    let r = evaluate_kec_project(&bad, None);
    assert_eq!(r.supply_mode, KecSupplyMode::LowVoltage);
    assert_eq!((r.input_errors.len(), r.violation_count), (1, 1), "{:?}", r.input_errors);
}

/// Under hv a branch whose own drop is above the low-voltage limit is `권고 초과`, not a
/// violation: the long lighting run passes 6 % but its own drop is above 3 %.
#[test]
fn w4_hv_branch_over_lv_limit_is_advisory() {
    let mut p = Project::blank();
    panel_at(&mut p, 0.0, "EP-1");
    for k in 0..10 {
        p.add(0, Kind::Light { p: p2(60_000.0 + k as f32 * 1_000.0, 0.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
    }
    let mut hv = p.clone();
    set_inputs(&mut hv, json!({ "supply_mode": "hv" }));
    let r = evaluate_kec_project(&hv, None);
    let b = r.panels[0].branches.iter().find(|b| b.category == KecLoadCategory::Lighting).unwrap();
    if b.selection.notes.iter().any(|n| n == ADVISORY_OVER_LV) {
        assert!(b.selection.kec_ok, "advisory is not a violation");
        assert_eq!(r.violation_count, 0);
    } else {
        // the cable was sized up below 3 % as well; then nothing is advisory
        assert!(b.selection.voltage_drop_pct <= 6.0);
    }
}

// ---------------------------------------------------------------------------
// Rule tests 18, 19 and the tags
// ---------------------------------------------------------------------------

fn ahu_of_ep101(p: &Project) -> u64 {
    let feeds = crate::mepnet::tray_feeds(p, None);
    p.elements.iter().find(|e| matches!(e.kind, Kind::Equip { .. }) && feeds.loads.get(&e.id).is_some_and(|f| f.panel == 48)).unwrap().id
}

/// Rule test 18: `KW=11 V=380 PH=3 PF=0.85` -> 11000 / 559.45 = 19.66 A, 20AT, TAG;
/// without tags 5500 / 559.45 = 9.83 A, ASSUMED.
#[test]
fn w4_rule18_equipment_tags_first() {
    let p0 = o28();
    let id = ahu_of_ep101(&p0);
    let ahu = |r: &KecProjectReport| r.panels.iter().find(|p| p.panel_tag == "EP-101").unwrap().branches.iter().find(|b| b.category == KecLoadCategory::HvacMotor).unwrap().clone();
    let before = ahu(&evaluate_kec_project(&p0, None));
    close(before.selection.design_current_a as f64, 9.83, 0.005, "assumed AHU");
    assert_eq!((before.load_basis.as_str(), before.elec_basis.as_str()), (LOAD_ASSUMED_EQUIP, PF_DF_V_ASSUMED));
    let mut p = p0.clone();
    note(&mut p, id, "KW=11 V=380 PH=3 PF=0.85");
    let r = evaluate_kec_project(&p, None);
    let after = ahu(&r);
    close(after.selection.design_current_a as f64, 19.66, 0.005, "tagged AHU");
    assert_eq!(after.selection.at_a, 20);
    assert_eq!((after.load_basis.as_str(), after.elec_basis.as_str()), (LOAD_FROM_TAG, PF_DF_V_FROM_TAG));
    let row = csv_rows(&export_kec_panel_schedule_csv(&r)).into_iter().find(|x| x["CircuitName"] == after.circuit_name && x["PanelTag"] == "EP-101").unwrap();
    assert_eq!((row["LoadSource"].as_str(), row["PF_DF_V_Source"].as_str()), ("TAG", "TAG"));
    // only KW: voltage, phase and pf by type
    note(&mut p, id, "KW=11");
    let part = ahu(&evaluate_kec_project(&p, None));
    assert_eq!((part.load_basis.as_str(), part.elec_basis.as_str()), (LOAD_FROM_TAG, PF_DF_V_ASSUMED));
    note(&mut p, id, "KW=11 PF=0.9");
    assert_eq!(ahu(&evaluate_kec_project(&p, None)).elec_basis, PF_DF_V_PARTLY_TAG);
}

fn equip(note: &str, name: &str) -> Element {
    Element { id: 7, level: 0, kind: Kind::Equip { p: p2(0.0, 0.0), w: 1.0, d: 1.0, h: 1.0, rot: 0.0, et: EquipType::Pump, name: name.into() }, mark: String::new(), note: note.into() }
}

/// Values with units, 0, negative, letters, written twice, out of range: never silently
/// ignored.
#[test]
fn w4_tag_values() {
    let t = load_tags(&equip("KW=11kW V=380V PH=3 PF=0.85", ""));
    assert_eq!((t.kw, t.v, t.ph, t.pf, t.problems.len()), (Some(11.0), Some(380.0), Some(3), Some(0.85), 0));
    for (n, why) in [("KW=0", "읽을 수 없거나"), ("KW=-3", "읽을 수 없거나"), ("KW=abc", "읽을 수 없거나"), ("KW=5 KW=6", "두 번"), ("V=50", "100~1000"), ("PF=1.2", "읽을 수 없거나"), ("PH=2", "읽을 수 없거나"), ("EM=2", "읽을 수 없거나"), ("KW=20000", "10000")] {
        let t = load_tags(&equip(n, ""));
        assert!(t.kw.is_none() && t.v.is_none() && t.ph.is_none() && t.pf.is_none() && t.em.is_none(), "{n}: {t:?}");
        assert_eq!(t.problems.len(), 1, "{n}: {t:?}");
        assert!(t.problems[0].contains(why) && t.problems[0].starts_with("#7 "), "{n}: {:?}", t.problems);
    }
    // in the product: the problem is a notice, the load falls back to the assumed value
    let mut p = o28();
    let id = ahu_of_ep101(&p);
    note(&mut p, id, "KW=abc PH=3");
    let r = evaluate_kec_project(&p, None);
    assert!(r.tag_problems.iter().any(|x| x.contains("KW=abc")), "{:?}", r.tag_problems);
    assert!(r.notices.iter().any(|x| x.starts_with("태그 확인 필요") && x.contains("KW=abc")));
    let ahu = r.panels.iter().find(|p| p.panel_tag == "EP-101").unwrap().branches.iter().find(|b| b.category == KecLoadCategory::HvacMotor).unwrap();
    assert_eq!((ahu.load_basis.as_str(), ahu.elec_basis.as_str()), (LOAD_ASSUMED_EQUIP, PF_DF_V_PARTLY_TAG));
    assert_eq!(r.violation_count, 0, "a bad tag is a notice, not a violation");
}

/// Rule E9 fire words (name or mark), `EM` first. 4C W4c: Latin words are whole words,
/// so `AFP-1` and `Fireplace fan` are no longer fire loads (the W4 rule caught them;
/// the W4 report said the opposite, corrected in the W4c note).
#[test]
fn w4_fire_loads_and_names_caught() {
    let fire = |name: &str, mark: &str, n: &str| {
        let mut e = equip(n, name);
        e.mark = mark.into();
        is_fire_load(&load_tags(&e), name, &e.mark)
    };
    assert!(fire("소화펌프", "", "") && fire("제연팬", "", "") && fire("배연기", "", "") && fire("소방 전원", "", ""));
    assert!(fire("FIRE PUMP", "", "") && fire("fire pump", "", "") && fire("", "FP-01", ""));
    // 4C W4c: not fire words any more (whole Latin words only)
    assert!(!fire("AFP-1", "", "") && !fire("Fireplace fan", "", ""));
    assert!(!fire("Pump", "", "") && !fire("", "", ""));
    // EM decides when written
    assert!(!fire("FP-소화펌프", "", "EM=0") && fire("Pump", "", "EM=1"));

    let mut p = Project::blank();
    panel_at(&mut p, 0.0, "EP-1");
    let a = equip_at(&mut p, 1_000.0, EquipType::Pump, "소화펌프", "");
    let b = equip_at(&mut p, 2_000.0, EquipType::Pump, "FP-소화펌프", "EM=0");
    let c = equip_at(&mut p, 3_000.0, EquipType::Fan, "AFP-1", "");
    let d = equip_at(&mut p, 4_000.0, EquipType::Fan, "Fan", "EM=1");
    let light = p.add(0, Kind::Light { p: p2(1_000.0, 3_000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
    p.elements.last_mut().unwrap().mark = "FIRE".into();
    p.add(0, Kind::Light { p: p2(2_000.0, 3_000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
    let r = evaluate_kec_project(&p, None);
    let fa = branch(&r, "소화펌프");
    assert_eq!((fa.category, fa.demand_factor), (KecLoadCategory::FireEmergency, 1.0));
    assert_eq!((fa.selection.breaker_kind.as_str(), fa.selection.elcb_sensitivity_ma), ("MCCB", None));
    assert!(fa.selection.notes.iter().any(|n| n == LEAKAGE_ALARM_REVIEW));
    assert_eq!(branch(&r, "FP-소화펌프").category, KecLoadCategory::HvacMotor);
    assert_eq!(branch(&r, "AFP-1").category, KecLoadCategory::HvacMotor);
    assert_eq!(branch(&r, "Fan").category, KecLoadCategory::FireEmergency);
    // fire lights on a circuit of their own
    let fl = branch(&r, "Fire Lighting 1EA");
    assert_eq!((fl.category, fl.demand_factor), (KecLoadCategory::FireEmergency, 1.0));
    assert_eq!(branch(&r, "Lighting 1EA").category, KecLoadCategory::Lighting);
    let want = [
        format!("#{a} 소화펌프: 이름의 '소화'"),
        format!("#{b} FP-소화펌프: EM=0이라 소방 아님 (이름의 'FP' 무시)"),
        format!("#{d} Fan: EM=1"),
        format!("#{light}: 마크의 'FIRE'"),
    ];
    assert_eq!(r.fire_loads, want);
    assert!(r.assumptions.iter().any(|x| x.contains("소화펌프")) && !r.assumptions.iter().any(|x| x.contains("AFP-1")));
    let _ = c;
}

/// Rule test 19: leakage protection by category, never by AT. A 1P outlet-type load of
/// 60AT and a 1P motor of 40AT are ELCBs (outlet 30 mA); a lighting circuit whatever
/// its AT is an ELCB; a fire load is `누전경보 대체 검토`.
#[test]
fn w4_rule19_leakage_by_category_only() {
    assert_eq!(leakage_protection(KecLoadCategory::Lighting, false), LeakageProtection::Elcb30mA);
    assert_eq!(leakage_protection(KecLoadCategory::PowerOutlet, false), LeakageProtection::Elcb30mA);
    assert_eq!(leakage_protection(KecLoadCategory::FireEmergency, false), LeakageProtection::AlarmReview);
    let mut p = Project::blank();
    panel_at(&mut p, 0.0, "EP-1");
    equip_at(&mut p, 1_000.0, EquipType::Custom(1), "Heater", "KW=10 PH=1");
    equip_at(&mut p, 2_000.0, EquipType::Fcu, "FCU-1", "KW=6 PH=1");
    let r = evaluate_kec_project(&p, None);
    let h = branch(&r, "Heater");
    assert_eq!((h.category, h.selection.at_a), (KecLoadCategory::PowerOutlet, 60));
    assert_eq!((h.selection.breaker_kind.as_str(), h.selection.elcb_sensitivity_ma), ("ELCB", Some(30)));
    let f = branch(&r, "FCU-1");
    assert_eq!((f.category, f.selection.at_a), (KecLoadCategory::HvacMotor, 40));
    assert_eq!(f.selection.breaker_kind, "ELCB");
}

// ---------------------------------------------------------------------------
// demand_factors, save and reopen, no data, invariance
// ---------------------------------------------------------------------------

#[test]
fn w4_demand_factors_everywhere_and_after_reopen() {
    let mut p = o28();
    set_inputs(&mut p, json!({ "supply_mode": "hv", "demand_factors": { "lighting": 0.6, "outlets": 0.4, "power": 0.9, "ambient_c": 35, "outlet_w": 1800 } }));
    let r = evaluate_kec_project(&p, None);
    for b in r.panels.iter().flat_map(|p| &p.branches) {
        let want = match b.category {
            KecLoadCategory::Lighting => 0.6,
            KecLoadCategory::PowerOutlet => 0.4,
            KecLoadCategory::HvacMotor => 0.9,
            KecLoadCategory::FireEmergency => 1.0,
        };
        assert!((b.demand_factor - want).abs() < 1e-6, "{} {}", b.circuit_name, b.demand_factor);
        assert!((b.selection.ambient_c - 35.0).abs() < 1e-6);
    }
    assert!(r.panels.iter().flat_map(|p| &p.branches).any(|b| b.category == KecLoadCategory::PowerOutlet && b.connected_w == 1800.0));
    assert!(r.assumptions.iter().any(|a| a.contains("run record demand_factors")));
    let csv = export_kec_panel_schedule_csv(&r);
    // the same value at every output
    assert_eq!(String::from_utf8(planscript(&p, "KECPANEL").artifact.unwrap().bytes).unwrap(), csv);
    assert_eq!(mcp_report(&mcp_kec(&p, json!({})))["panel_schedule_csv"].as_str().unwrap(), csv.trim_start_matches('\u{feff}'), "5A-3: the MCP text has no U+FEFF");
    assert_eq!(export_kec_panel_schedule_csv(&evaluate_kec_panels(&p, KecSupplyMode::HighVoltageSubstation)), csv);
    // save and reopen
    let bytes = serde_json::to_vec(&p).unwrap();
    let back = crate::model::read_project(&bytes).unwrap();
    assert_eq!(kec_settings(&back), kec_settings(&p));
    assert_eq!(export_kec_panel_schedule_csv(&evaluate_kec_project(&back, None)), csv);
}

#[test]
fn w4_demand_factor_input_errors_and_no_load() {
    for (kv, what) in [
        (json!({ "demand_factors": { "lighting": 1.5 } }), "demand_factors.lighting"),
        (json!({ "demand_factors": { "ambient_c": 70 } }), "demand_factors.ambient_c"),
        (json!({ "demand_factors": { "outlet_w": -1 } }), "demand_factors.outlet_w"),
        (json!({ "demand_factors": { "power": "a" } }), "demand_factors.power"),
        (json!({ "transformer_kva": 0 }), "transformer_kva"),
        (json!({ "incomer_length_m": -5 }), "incomer_length_m"),
    ] {
        let mut p = o28();
        set_inputs(&mut p, kv.clone());
        let r = evaluate_kec_project(&p, None);
        assert_eq!(r.input_errors.len(), 1, "{kv}: {:?}", r.input_errors);
        assert!(r.input_errors[0].contains(what), "{kv}: {:?}", r.input_errors);
        assert_eq!(r.violation_count, 1, "{kv}");
        assert_eq!(r.kec_status, KecCheckStatus::NgOnAssumedValues);
        // defaults are used
        assert_eq!(export_kec_panel_schedule_csv(&r), export_kec_panel_schedule_csv(&evaluate_kec_project(&o28(), None)));
    }
    // two storeys giving different building values
    let mut p = o28();
    set_inputs(&mut p, json!({ "supply_mode": "lv" }));
    let mut row = p.run_table.rows[0].clone();
    row.level = 1;
    row.engineering.0.insert("supply_mode".into(), json!("hv"));
    p.run_table.rows.push(row);
    let st = kec_settings(&p);
    assert!(st.errors.iter().any(|e| e.contains("supply_mode") && e.contains("층마다 다름")), "{:?}", st.errors);
    // outlet_w 0: a panel with no load is NO_LOAD
    let mut p = Project::blank();
    panel_at(&mut p, 0.0, "EP-1");
    panel_at(&mut p, 80_000.0, "EP-2");
    p.add(0, Kind::Light { p: p2(1_000.0, 3_000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
    set_inputs(&mut p, json!({ "demand_factors": { "outlet_w": 0 } }));
    let r = evaluate_kec_project(&p, None);
    let ep2 = r.panels.iter().find(|p| p.panel_tag == "EP-2").unwrap();
    assert!(ep2.no_load && ep2.notes.iter().any(|n| n == NO_LOAD));
    assert!(csv_rows(&export_kec_panel_schedule_csv(&r)).iter().any(|x| x["PanelTag"] == "EP-2" && x["Notes"] == NO_LOAD));
}

/// No incomer length and no transformer: no incomer drop or Isc number in the CSV, the
/// SLD, MCP, the report or PlanScript.
#[test]
fn w4_no_data_no_numbers() {
    let p = o28();
    let r = evaluate_kec_project(&p, None);
    let inc = r.incomer.as_ref().unwrap();
    assert!(inc.length_m.is_none() && inc.drop_pct.is_none() && inc.isc_ka.is_none());
    assert!(inc.notes.iter().any(|n| n == INCOMER_LENGTH_NOT_GIVEN) && inc.notes.iter().any(|n| n == SC_NOT_CALCULATED));
    let row = incomer_row(&export_kec_panel_schedule_csv(&r));
    assert_eq!((row["LengthM"].as_str(), row["DropPct"].as_str(), row["Isc_kA"].as_str()), ("", "", ""));
    assert_eq!(row["LengthSource"], INCOMER_LENGTH_NOT_GIVEN);
    let sld = crate::pdfplot::sld_incomer_lines(&r);
    assert!(sld[1].ends_with(INCOMER_LENGTH_NOT_GIVEN) && sld[2] == format!("Isc {SC_NOT_CALCULATED}"), "{sld:?}");
    let m = mcp_report(&mcp_kec(&p, json!({})));
    let mi = &m["report"]["incomer"];
    assert!(mi["length_m"].is_null() && mi["drop_pct"].is_null() && mi["isc_ka"].is_null() && m["report"]["isc_ka"].is_null(), "{mi}");
    let o = planscript(&p, "KECPANEL");
    assert!(o.message.contains(INCOMER_LENGTH_NOT_GIVEN) && o.message.contains(&format!("Isc {SC_NOT_CALCULATED}")), "{}", o.message);
    assert!(incomer_summary(&r).ends_with(&format!("{INCOMER_LENGTH_NOT_GIVEN}, Isc {SC_NOT_CALCULATED}")), "{}", incomer_summary(&r));
    // the old 15 m incomer of the SLD is gone
    assert!(!sld.join(" ").contains("15.0m"));
}

/// Incomer length given: its drop is added to every total, its length to every total
/// length (a longer total raises the limit above 100 m).
#[test]
fn w4_incomer_length_added_to_totals() {
    let base = evaluate_kec_project(&o28(), None);
    let mut p = o28();
    set_inputs(&mut p, json!({ "incomer_length_m": 30 }));
    let r = evaluate_kec_project(&p, None);
    let inc = r.incomer.as_ref().unwrap();
    assert_eq!(inc.length_m, Some(30.0));
    let d = inc.drop_pct.unwrap() as f64;
    assert!(d > 0.0);
    for (a, b) in base.panels.iter().zip(&r.panels) {
        close((b.main_breaker.voltage_drop_pct - a.main_breaker.voltage_drop_pct) as f64, d, 1e-4, "feeder total");
        for (x, y) in a.branches.iter().zip(&b.branches) {
            if x.selection.cable_mm2 == y.selection.cable_mm2 {
                close((y.selection.voltage_drop_pct - x.selection.voltage_drop_pct) as f64, d, 1e-4, &y.circuit_name);
            }
        }
    }
    let row = incomer_row(&export_kec_panel_schedule_csv(&r));
    assert_eq!((row["LengthM"].as_str(), row["DropPct"].clone()), ("30.0", format!("{d:.2}")));
    assert_eq!(row["LengthSource"], "RUN_RECORD");
    // 100 m incomer: lighting totals above 100 m get the length allowance
    let mut far = o28();
    set_inputs(&mut far, json!({ "incomer_length_m": 100 }));
    let r = evaluate_kec_project(&far, None);
    assert!(r.panels.iter().flat_map(|p| &p.branches).filter(|b| b.category == KecLoadCategory::Lighting).all(|b| b.selection.allowed_drop_pct > 3.0));
}

/// The incomer and the schedule do not depend on the storage order or the ids.
#[test]
fn w4_incomer_invariant_to_order_and_ids() {
    let p = o28();
    let want = evaluate_kec_project(&p, None);
    let csv = export_kec_panel_schedule_csv(&want);
    let mut rev = p.clone();
    rev.elements.reverse();
    let r = evaluate_kec_project(&rev, None);
    assert_eq!(r.incomer, want.incomer);
    assert_eq!(export_kec_panel_schedule_csv(&r), csv);
    let mut ids = p.clone();
    for e in &mut ids.elements {
        e.id += 10_000;
    }
    let r = evaluate_kec_project(&ids, None);
    assert_eq!(r.incomer, want.incomer);
    assert_eq!(export_kec_panel_schedule_csv(&r), csv);
}

/// Every CSV row has the header's column count; the new columns sit before the sources.
#[test]
fn w4_csv_columns() {
    let mut p = o28();
    set_inputs(&mut p, json!({ "transformer_kva": 1000, "transformer_z_pct": 5, "incomer_length_m": 12.5 }));
    let csv = export_kec_panel_schedule_csv(&evaluate_kec_project(&p, None));
    let head = cells(csv.lines().next().unwrap());
    let at = |n: &str| head.iter().position(|h| h == n).unwrap();
    assert_eq!(head.len(), 40);
    assert!(at("Notes") + 1 == at("Isc_kA") && at("Isc_kA") + 1 == at("Isc_Basis") && at("Isc_Basis") + 1 == at("SC_Check") && at("SupplyMode") + 1 == at("PanelSource"));
    let rows = csv_rows(&csv);
    assert!(rows.iter().all(|x| !x["Isc_kA"].is_empty() && !x["Isc_Basis"].is_empty() && x["SupplyMode"] == "lv"));
    // the incomer with its 12.5 m cable is below the secondary 30.39 kA
    let inc = rows.last().unwrap();
    assert_eq!(inc["Isc_Basis"], ISC_WITH_CABLE);
    assert!(inc["Isc_kA"].parse::<f64>().unwrap() < 30.39);
    assert_eq!(rows.last().unwrap()["Category"], "INCOMER");
}

/// The item to confirm alone makes a pass conditional (owner decision 1). The KEC item
/// is assumed and already conditional in the product, so the verdict is checked with
/// that item read as a model item.
#[test]
fn w4_confirm_item_never_passes_outright() {
    let p = three_panels(166.6667);
    let card = crate::bimcheck::evaluate_bim_gates(&p, &Default::default());
    let mut kec = card.check("KEC").unwrap().clone();
    kec.basis = crate::bimcheck::CheckBasis::Model;
    let confirm: Vec<_> = card.defects.iter().filter(|d| d.code == "KEC_SUPPLY_CONFIRM").cloned().collect();
    assert_eq!(confirm.len(), 1);
    let checks = vec![kec];
    assert_eq!(crate::bimcheck::verdict_for(&checks, &[], None).0, crate::bimcheck::Verdict::Pass);
    let (v, reasons) = crate::bimcheck::verdict_for(&checks, &confirm, None);
    assert_eq!(v, crate::bimcheck::Verdict::Conditional);
    assert_eq!(reasons, vec![format!("확인 항목: {}", confirm[0].message)]);
}

/// In the product, the largest panel main AT can be above the incomer current: a
/// 200 kW AHU (357.5 A, 400AT branch and main) at power demand 0.5 gives 178.8 A per
/// phase; the incomer is 400AT, not the 200AT of its own current.
#[test]
fn w4_incomer_at_least_largest_main() {
    let mut p = Project::blank();
    panel_at(&mut p, 0.0, "EP-1");
    equip_at(&mut p, 1_000.0, EquipType::Ahu, "AHU-1", "KW=200 V=380 PH=3 PF=0.85");
    set_inputs(&mut p, json!({ "demand_factors": { "power": 0.5, "outlet_w": 0, "ambient_c": 30 } }));
    let r = evaluate_kec_project(&p, None);
    let inc = r.incomer.as_ref().unwrap();
    close(inc.ib_a as f64, 178.75, 0.05, "Ib");
    assert_eq!(r.panels[0].main_breaker.at_a, 400);
    assert_eq!((inc.min_at_a, inc.at_a), (400, Some(400)));
}
