//! 4C W4c: the W4 review conditions (keep\4c-w4-review\report.ko.md, sections 1-6, 9).
//! 1. fire loads by whole Latin words and the Hangul words, `소화기` out, a notice for
//!    loads caught by a word only; 2. under hv the incomer breaker is judged at the
//!    transformer secondary, the feeder origin is named in the assumptions, no voltage
//!    factor and a notice below 10 % margin; 3. inputs that were ignored silently are
//!    told; 4. the delivery package and the lights' `EM` tag; 5. the small ones.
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

fn light_at(p: &mut Project, x: f32, mark: &str, note: &str) -> u64 {
    let id = p.add(0, Kind::Light { p: p2(x, 3_000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
    let i = p.index_of(id).unwrap();
    p.elements[i].mark = mark.into();
    p.elements[i].note = note.into();
    id
}

fn branch<'a>(r: &'a KecProjectReport, name: &str) -> &'a KecBranchRow {
    r.panels.iter().flat_map(|p| &p.branches).find(|b| b.circuit_name == name).unwrap_or_else(|| panic!("no circuit {name}"))
}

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

fn csv_rows(csv: &str) -> Vec<std::collections::BTreeMap<String, String>> {
    let mut lines = csv.lines();
    let head = cells(lines.next().unwrap());
    lines.map(|l| head.iter().cloned().zip(cells(l)).collect()).collect()
}

fn incomer_row(csv: &str) -> std::collections::BTreeMap<String, String> {
    csv_rows(csv).into_iter().find(|r| r["Category"] == "INCOMER").expect("INCOMER row")
}

fn mcp_kec(p: &Project, args: Value) -> Value {
    let mut srv = crate::mcp::McpServer::new(p.clone());
    let raw = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "evaluate_kec_panel", "arguments": args } });
    let resp = srv.handle_json_str(&raw.to_string()).unwrap();
    serde_json::from_str(resp["result"]["content"][0]["text"].as_str().expect("text")).expect("json")
}

fn equip(note: &str, name: &str) -> Element {
    Element { id: 7, level: 0, kind: Kind::Equip { p: p2(0.0, 0.0), w: 1.0, d: 1.0, h: 1.0, rot: 0.0, et: EquipType::Pump, name: name.into() }, mark: String::new(), note: note.into() }
}

fn element(kind: Kind, note: &str) -> Element {
    Element { id: 9, level: 0, kind, mark: String::new(), note: note.into() }
}

fn fire(name: &str, mark: &str, note: &str) -> bool {
    let mut e = equip(note, name);
    e.mark = mark.into();
    is_fire_load(&load_tags(&e), name, &e.mark)
}

// ---------------------------------------------------------------------------
// 1. fire loads
// ---------------------------------------------------------------------------

/// Latin words whole (cut at digits, symbols and Hangul; any case), the three phrases in
/// sequence, the Hangul words with `소화기` taken out first.
#[test]
fn w4c_fire_words_whole_and_hangul() {
    for n in ["fire pump", "FP-1", "FP2", "fp", "Sprinkler pump", "SPRINKLER", "소방FP", "EMERGENCY LIGHT", "emergency-light 3", "Exit Light", "EXIT SIGN", "exit_sign"] {
        assert!(fire(n, "", ""), "{n} is a fire load");
    }
    for n in ["Fireplace heater", "AFP-1", "FPX", "Fire2"] {
        // `Fire2` is the word FIRE (cut at the digit); the others are not fire words
        assert_eq!(fire(n, "", ""), n == "Fire2", "{n}");
    }
    for n in ["EMERGENCY", "LIGHT", "EXIT", "SIGN LIGHT", "LIGHT EMERGENCY", "Emergency generator light"] {
        assert!(!fire(n, "", ""), "{n} is not a fire load");
    }
    for n in ["소화펌프", "소방 전원", "제연팬", "배연기", "배연창", "스프링클러 펌프", "유도등", "비상조명", "비상등 전원", "소화기 옆 제연팬", "소화기와 소화전"] {
        assert!(fire(n, "", ""), "{n} is a fire load");
    }
    for n in ["소화기 보관함", "소화기", "비상발전기", "비상발전기 보기", "Pump", ""] {
        assert!(!fire(n, "", ""), "{n} is not a fire load");
    }
    // marks too
    assert!(fire("", "유도등", "") && fire("", "비상조명", "") && fire("", "FIRE", ""));
    assert!(!fire("", "Fireplace", ""));
    // EM first
    assert!(!fire("fire pump", "", "EM=0") && fire("Pump", "", "EM=1") && !fire("", "FIRE", "EM=0"));
    assert_eq!(fire_word("FP-소화펌프").as_deref(), Some("FP"));
    assert_eq!(fire_word("Exit sign").as_deref(), Some("EXIT SIGN"));
    assert_eq!(fire_word("소화기 옆 제연팬").as_deref(), Some("제연"));
    assert_eq!(fire_word("소화기와 소화전").as_deref(), Some("소화"));
}

/// Loads caught by a word only give one notice line per panel (name and reason, `EM=1` /
/// `EM=0` asked); no deduction, no violation, nothing else changes.
#[test]
fn w4c_fire_by_word_notice_per_panel() {
    let mut p = Project::blank();
    panel_at(&mut p, 0.0, "EP-1");
    panel_at(&mut p, 60_000.0, "EP-2");
    let a = equip_at(&mut p, 1_000.0, EquipType::Pump, "Fire pump", "");
    let b = equip_at(&mut p, 2_000.0, EquipType::Fan, "제연팬", "");
    let c = light_at(&mut p, 3_000.0, "유도등", "");
    equip_at(&mut p, 4_000.0, EquipType::Pump, "소화펌프 B", "EM=1");
    equip_at(&mut p, 5_000.0, EquipType::Fan, "AFP-1", "");
    equip_at(&mut p, 6_000.0, EquipType::Fan, "배연팬 2", "EM=0");
    let e = equip_at(&mut p, 61_000.0, EquipType::Pump, "FP2", "");
    let r = evaluate_kec_project(&p, None);
    let lines: Vec<&String> = r.notices.iter().filter(|n| n.starts_with(FIRE_BY_NAME_CONFIRM)).collect();
    assert_eq!(lines.len(), 2, "{:?}", r.notices);
    assert_eq!(*lines[0], format!("{FIRE_BY_NAME_CONFIRM}: 1층 EP-1: #{a} Fire pump (이름의 'FIRE'), #{b} 제연팬 (이름의 '제연'), #{c} (마크의 '유도등') - EM=1(소방) 또는 EM=0(소방 아님)으로 확정"));
    assert!(lines[1].contains(&format!("1층 EP-2: #{e} FP2 (이름의 'FP')")), "{}", lines[1]);
    assert!(!lines.iter().any(|l| l.contains("소화펌프 B") || l.contains("AFP-1") || l.contains("배연팬 2")));
    assert_eq!(branch(&r, "AFP-1").category, KecLoadCategory::HvacMotor);
    assert_eq!(branch(&r, "배연팬 2").category, KecLoadCategory::HvacMotor);
    // the same result with the words confirmed by EM=1: only the notice goes
    let mut q = p.clone();
    for id in [a, b, c, e] {
        let i = q.index_of(id).unwrap();
        q.elements[i].note = "EM=1".into();
    }
    let rq = evaluate_kec_project(&q, None);
    assert!(!rq.notices.iter().any(|n| n.starts_with(FIRE_BY_NAME_CONFIRM)));
    assert_eq!(export_kec_panel_schedule_csv(&rq), export_kec_panel_schedule_csv(&r));
    assert_eq!((rq.violation_count, rq.kec_status), (r.violation_count, r.kec_status));
    let card = crate::bimcheck::evaluate_bim_gates(&p, &Default::default());
    let card_q = crate::bimcheck::evaluate_bim_gates(&q, &Default::default());
    assert_eq!((card.total_score, card.check("KEC").unwrap().ratio), (card_q.total_score, card_q.check("KEC").unwrap().ratio));
    // a panel named as a fire panel is not a load: no notice
    let mut s = Project::blank();
    panel_at(&mut s, 0.0, "소방 EP-1");
    equip_at(&mut s, 1_000.0, EquipType::Pump, "Pump", "");
    let rs = evaluate_kec_project(&s, None);
    assert!(rs.notices.is_empty() && rs.fire_loads.is_empty(), "{:?}", rs.notices);
}

/// W4 review mutation 24: the lights' `EM` tag. `EM=1` alone makes a fire light (own
/// circuit, demand 1.00, alarm review); mark `FIRE` with `EM=0` is a plain light (ELCB).
#[test]
fn w4c_light_em_tags() {
    let mut p = Project::blank();
    panel_at(&mut p, 0.0, "EP-1");
    let a = light_at(&mut p, 1_000.0, "", "EM=1");
    let b = light_at(&mut p, 2_000.0, "FIRE", "EM=0");
    let r = evaluate_kec_project(&p, None);
    let fl = branch(&r, "Fire Lighting 1EA");
    assert_eq!((fl.category, fl.demand_factor), (KecLoadCategory::FireEmergency, 1.0));
    assert_eq!((fl.selection.breaker_kind.as_str(), fl.selection.elcb_sensitivity_ma), ("MCCB", None));
    assert!(fl.selection.notes.iter().any(|n| n == LEAKAGE_ALARM_REVIEW));
    let l = branch(&r, "Lighting 1EA");
    assert_eq!((l.category, l.selection.breaker_kind.as_str(), l.selection.elcb_sensitivity_ma), (KecLoadCategory::Lighting, "ELCB", Some(30)));
    assert_eq!(r.fire_loads, vec![format!("#{a}: EM=1"), format!("#{b}: EM=0이라 소방 아님 (마크의 'FIRE' 무시)")]);
    assert!(!r.notices.iter().any(|n| n.starts_with(FIRE_BY_NAME_CONFIRM)));
}

// ---------------------------------------------------------------------------
// 2. the fault level
// ---------------------------------------------------------------------------

/// One panel with a 150 kW AHU (about 268 A): the incomer is 300AT on a 400AF frame
/// (Icu 25 kA). 1,000 kVA 5 %, incomer 100 m.
fn hv_case(mode: &str) -> Project {
    let mut p = Project::blank();
    panel_at(&mut p, 0.0, "EP-1");
    equip_at(&mut p, 1_000.0, EquipType::Ahu, "AHU-1", "KW=150 V=380 PH=3 PF=0.85");
    set_inputs(&mut p, json!({ "supply_mode": mode, "transformer_kva": 1000, "transformer_z_pct": 5, "incomer_length_m": 100, "demand_factors": { "power": 1.0, "outlet_w": 0, "ambient_c": 30 } }));
    p
}

/// Under hv the incomer breaker is the transformer secondary main breaker: R = 0, 30.39
/// kA, a 25 kA breaker is NG (the reviewer's case). Under lv it stays at the cable end.
#[test]
fn w4c_hv_incomer_judged_at_the_secondary() {
    let x = transformer_x_ohm(1000.0, 5.0, 380.0);
    let lv = evaluate_kec_project(&hv_case("lv"), None);
    let li = lv.incomer.as_ref().unwrap();
    assert_eq!((li.af_a.map(default_icu_ka), li.length_m), (Some(25), Some(100.0)));
    let r_inc = cable_r_ohm(100.0, li.cable_mm2.unwrap() as f64 * li.cable_runs as f64);
    close(li.isc_ka.unwrap() as f64 * 1000.0, fault_current_a(380.0, x, r_inc), 1.0, "lv incomer at the cable end");
    assert_eq!((li.isc_basis.as_str(), li.sc_check.as_str(), li.violation), (ISC_WITH_CABLE, "OK_ASSUMED", false));
    let hv = evaluate_kec_project(&hv_case("hv"), None);
    let hi = hv.incomer.as_ref().unwrap();
    close(hi.isc_ka.unwrap() as f64, 30.39, 0.005, "hv incomer at the secondary");
    assert_eq!((hi.isc_basis.as_str(), hi.sc_check.as_str(), hi.violation), (ISC_TR_ONLY, "NG_ASSUMED", true));
    assert!(hi.notes.iter().any(|n| n == KEC_INCOMER_NG) && hi.notes.iter().any(|n| n.contains("필요 차단용량 30.39 kA")), "{:?}", hi.notes);
    assert_eq!(hv.violation_count, lv.violation_count + 1);
    // the same place in the CSV, the SLD lines, the summary and MCP
    let row = incomer_row(&export_kec_panel_schedule_csv(&hv));
    assert_eq!((row["Isc_kA"].as_str(), row["Isc_Basis"].as_str(), row["SC_Check"].as_str()), ("30.39", ISC_TR_ONLY, "NG_ASSUMED"));
    assert!(crate::pdfplot::sld_incomer_lines(&hv).join(" ").contains("Isc 30.39kA"), "{:?}", crate::pdfplot::sld_incomer_lines(&hv));
    assert!(incomer_summary(&hv).contains("Isc 30.39 kA NG_ASSUMED"), "{}", incomer_summary(&hv));
    assert_eq!(mcp_kec(&hv_case("hv"), json!({}))["report"]["incomer"]["isc_ka"].as_f64().map(|v| (v * 100.0).round() / 100.0), Some(30.39));
    // the panels still see the incomer cable under hv (it runs between them)
    let pl = &hv.panels[0];
    let r_f = cable_r_ohm(pl.feeder_length_m as f64, pl.main_breaker.cable_mm2 as f64 * pl.main_breaker.cable_runs as f64);
    close(pl.main_breaker.isc_ka.unwrap() as f64 * 1000.0, fault_current_a(380.0, x, r_inc + r_f), 1.0, "panel under hv");
    // incomer_selection itself
    let inc = size_incomer(&IncomerSpec { panel_phase_demand_a: vec![[268.0; 3]], min_at_a: 0.0, ambient_c: 30.0, length_m: Some(100.0), breaker_use: BreakerUse::Industrial }).unwrap();
    let r = cable_r_ohm(100.0, inc.cable.unwrap().total_mm2());
    assert_eq!(incomer_selection(&inc, KecSupplyMode::HighVoltageSubstation, Some(x), r).isc_basis, ISC_TR_ONLY);
    assert_eq!(incomer_selection(&inc, KecSupplyMode::LowVoltage, Some(x), r).isc_basis, ISC_WITH_CABLE);
}

/// The feeder origin breaker is not judged: the assumptions name the fault level there
/// (incomer cable only); no number without transformer data; no "safe side" claim, the
/// missing voltage factor said.
#[test]
fn w4c_feeder_origin_and_voltage_factor_sentence() {
    let x = transformer_x_ohm(1000.0, 5.0, 380.0);
    for mode in ["lv", "hv"] {
        let r = evaluate_kec_project(&hv_case(mode), None);
        let li = r.incomer.as_ref().unwrap();
        let r_inc = cable_r_ohm(100.0, li.cable_mm2.unwrap() as f64 * li.cable_runs as f64);
        let want = format!("간선 시작점의 차단기는 판정하지 않음. 그 자리의 단락전류 {:.2} kA 이상을 끊을 수 있는 제품이 필요", fault_current_a(380.0, x, r_inc) / 1000.0);
        let all = r.assumptions.join(" ");
        assert!(all.contains(&want), "{mode}: {all}");
        assert!(all.contains("no voltage factor c") && all.contains("10 %"), "{all}");
        assert!(!all.to_lowercase().contains("safe side"), "{all}");
    }
    // no incomer length: the secondary value
    let mut p = hv_case("lv");
    for r in &mut p.run_table.rows {
        r.engineering.0.remove("incomer_length_m");
    }
    let all = evaluate_kec_project(&p, None).assumptions.join(" ");
    assert!(all.contains("그 자리의 단락전류 30.39 kA 이상"), "{all}");
    // no transformer: no number
    let all = evaluate_kec_project(&o28(), None).assumptions.join(" ");
    assert!(!all.contains("간선 시작점") && !all.to_lowercase().contains("safe side"), "{all}");
}

/// A breaker that passes within 10 % of the fault level gets [`SC_THIN_MARGIN`] (note and
/// notice); no deduction.
#[test]
fn w4c_thin_margin_notice() {
    // 25 kA (400AF) at the secondary of 790 kVA 5 %: 24.0 kA -> passes, below 26.4
    let x = transformer_x_ohm(790.0, 5.0, 380.0);
    let c = fault_cell(Some(x), Some(400), 0.0, false);
    assert_eq!((c.check.as_str(), c.thin_margin), ("OK_ASSUMED", true));
    // 1,000 kVA with a cable down to 22.0 kA: 25 >= 24.2 -> no notice; 23.5 kA -> notice
    let x10 = transformer_x_ohm(1000.0, 5.0, 380.0);
    let r_for = |ka: f64| ((380.0 / 3f64.sqrt() / (ka * 1000.0)).powi(2) - x10 * x10).sqrt();
    assert!(!fault_cell(Some(x10), Some(400), r_for(22.0), false).thin_margin);
    assert!(fault_cell(Some(x10), Some(400), r_for(23.5), false).thin_margin);
    assert!(!fault_cell(Some(x10), Some(400), r_for(26.0), false).thin_margin, "NG is not a thin margin");
    assert_eq!(fault_cell(Some(x10), Some(400), r_for(26.0), false).check, "NG_ASSUMED");
    // in the product: the hv incomer at 24.0 kA
    let mut p = hv_case("hv");
    set_inputs(&mut p, json!({ "transformer_kva": 790 }));
    let r = evaluate_kec_project(&p, None);
    let inc = r.incomer.as_ref().unwrap();
    assert_eq!((inc.sc_check.as_str(), inc.violation), ("OK_ASSUMED", false));
    assert!(inc.notes.iter().any(|n| n == SC_THIN_MARGIN));
    let notice = r.notices.iter().find(|n| n.starts_with(SC_THIN_MARGIN)).expect("notice");
    assert!(notice.contains("인입"), "{notice}");
    let mut q = p.clone();
    set_inputs(&mut q, json!({ "transformer_kva": 500 }));
    let rq = evaluate_kec_project(&q, None);
    assert_eq!(r.violation_count, rq.violation_count, "a notice is not a violation");
    assert!(!rq.notices.iter().any(|n| n.starts_with(SC_THIN_MARGIN) && n.contains("인입")));
}

// ---------------------------------------------------------------------------
// 3. inputs ignored silently
// ---------------------------------------------------------------------------

fn light(note: &str) -> Element {
    element(Kind::Light { p: p2(0.0, 0.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 }, note)
}

fn panel(note: &str) -> Element {
    element(Kind::Panel { p: p2(0.0, 0.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP-1".into() }, note)
}

/// Each written-but-unread electrical tag is one problem with the right way to write
/// it; other tags and plain words are not looked at.
#[test]
fn w4c_ignored_tags_are_told() {
    for (e, why) in [
        (equip("kw=5", ""), "대문자"),
        (equip("Kw=5", ""), "대문자"),
        (equip("KW = 5", ""), "KW=5처럼 붙여 씀"),
        (equip("KW =5", ""), "KW=5처럼 붙여 씀"),
        (equip("KW= 5", ""), "KW=5처럼 붙여 씀"),
        (equip("kw = 5", ""), "KW=5처럼 붙여 씀"),
        (equip("W=500", ""), "기기에는 쓰지 않는 태그"),
        (light("KW=1"), "조명에는 쓰지 않는 태그"),
        (light("w=100"), "대문자"),
        (light("PH=3"), "조명에는 쓰지 않는 태그"),
        (panel("KW=10"), "분전반에는 쓰지 않는 태그"),
        (panel("EM=1"), "분전반에는 쓰지 않는 태그"),
        (panel("ROLE=mdb"), "ROLE=MDB"),
        (panel("role=MDB"), "대문자"),
    ] {
        let got = ignored_elec_tags(&e);
        assert_eq!(got.len(), 1, "{}: {got:?}", e.note);
        assert!(got[0].contains(why) && got[0].starts_with(&format!("#{} ", e.id)), "{}: {got:?}", e.note);
    }
    for e in [equip("KW=5 V=380 PH=3 PF=0.85 EM=1", ""), equip("CHW=120LPM Q=5 ZONE=A", ""), equip("W 500 정격, kW 표기는 도면 참조", ""), equip("A=560MM2 HEADS=6", ""), light("W=100 EM=1 ZONE=B"), panel("ROLE=MDB ZONE=A"), panel("메모: 소방 EP-1")] {
        assert!(ignored_elec_tags(&e).is_empty(), "{}: {:?}", e.note, ignored_elec_tags(&e));
    }
    // a load's ignored tag reaches the report as a notice; the value is not used
    let mut p = Project::blank();
    let ep = panel_at(&mut p, 0.0, "EP-1");
    let i = p.index_of(ep).unwrap();
    p.elements[i].note = "ROLE=mdb".into();
    equip_at(&mut p, 1_000.0, EquipType::Ahu, "AHU-1", "kw=50");
    let r = evaluate_kec_project(&p, None);
    assert_eq!(r.tag_problems.len(), 2, "{:?}", r.tag_problems);
    assert!(r.notices.iter().filter(|n| n.starts_with("태그 확인 필요")).count() == 2);
    assert_eq!(branch(&r, "AHU-1").load_basis, LOAD_ASSUMED_EQUIP);
    assert_eq!(r.violation_count, 0);
    // load_tags carries the problem too (KW= with nothing after it is one problem)
    let t = load_tags(&equip("KW=", ""));
    assert_eq!((t.kw, t.problems.len()), (None, 1), "{t:?}");
}

/// Run-record keys that look like KEC keys and are not read, and half the transformer,
/// are notices (no error, no violation); the assumption says only what is missing.
#[test]
fn w4c_run_record_keys_told() {
    let base = evaluate_kec_project(&o28(), None);
    for (kv, want) in [
        (json!({ "supply": "hv" }), "'supply'는 모르는 키"),
        (json!({ "supply_mod": "hv" }), "'supply_mod'는 모르는 키"),
        (json!({ "transformer": 1000 }), "'transformer'는 모르는 키"),
        (json!({ "incomer_length": 50 }), "'incomer_length'는 모르는 키"),
        (json!({ "demand": { "power": 1 } }), "'demand'는 모르는 키"),
        // 4C W4d: was "'ambient_c'는 모르는 키"; it is a demand_factors field written at the top
        (json!({ "ambient_c": 30 }), "'ambient_c'는 demand_factors 안에 적어야 함"),
        (json!({ "transformer_kva": 1000 }), "transformer_kva만 있고 transformer_z_pct가 없어"),
        (json!({ "transformer_z_pct": 5 }), "transformer_z_pct만 있고 transformer_kva가 없어"),
    ] {
        let mut p = o28();
        set_inputs(&mut p, kv.clone());
        let st = kec_settings(&p);
        assert!(st.errors.is_empty(), "{kv}: {:?}", st.errors);
        assert_eq!(st.warnings.len(), 1, "{kv}: {:?}", st.warnings);
        assert!(st.warnings[0].starts_with(RUN_KEY_IGNORED) && st.warnings[0].contains(want), "{kv}: {:?}", st.warnings);
        let r = evaluate_kec_project(&p, None);
        assert!(r.notices.contains(&st.warnings[0]));
        assert_eq!((r.violation_count, r.supply_mode), (base.violation_count, KecSupplyMode::LowVoltage), "{kv}");
        assert_eq!(export_kec_panel_schedule_csv(&r), export_kec_panel_schedule_csv(&base), "{kv}");
    }
    let mut p = o28();
    set_inputs(&mut p, json!({ "transformer_kva": 1000 }));
    let all = evaluate_kec_project(&p, None).assumptions.join(" ");
    assert!(all.contains("no transformer_z_pct in the run record (transformer_kva only)") && !all.contains("no transformer kVA and %Z"), "{all}");
    // known keys and other features' keys are not told
    let mut p = o28();
    set_inputs(&mut p, json!({ "site": "서울", "supply_mode": "lv", "demand_factors": { "power": 0.8 }, "fire_occupancy": "other" }));
    assert!(kec_settings(&p).warnings.is_empty());
}

// ---------------------------------------------------------------------------
// 4. the delivery package (W4 review mutation 14)
// ---------------------------------------------------------------------------

/// The package of an hv model: the report's supply mode, `panel-schedule.csv` (the same
/// bytes as MCP and PlanScript) and the SLD all hv.
#[test]
fn w4c_delivery_package_follows_the_run_record() {
    let mut p = o28();
    set_inputs(&mut p, json!({ "supply_mode": "hv" }));
    let csv = export_kec_panel_schedule_csv(&evaluate_kec_project(&p, None));
    assert!(csv_rows(&csv).iter().all(|x| x["SupplyMode"] == "hv"));
    let pkg = crate::autobim::package_current(&p, None, None, "");
    let file = |n: &str| pkg.files.iter().find(|f| f.0 == n).map(|f| f.1.clone()).unwrap_or_else(|| panic!("no {n}"));
    assert_eq!(String::from_utf8(file("panel-schedule.csv")).unwrap(), csv);
    assert_eq!(mcp_kec(&p, json!({}))["panel_schedule_csv"].as_str().unwrap(), csv.trim_start_matches('\u{feff}'), "5A-3: the MCP text has no U+FEFF");
    let o = crate::planscript::preview_script(&p, 0, "KECPANEL").outcomes.into_iter().next().unwrap();
    assert_eq!(String::from_utf8(o.artifact.unwrap().bytes).unwrap(), csv);
    let md = String::from_utf8(file("bim-verification-report.md")).unwrap();
    let line = md.lines().find(|l| l.starts_with("- KEC Panelboards")).expect("KEC line");
    assert!(line.contains("수전 hv,"), "{line}");
    assert!(String::from_utf8_lossy(&file("drawings.pdf")).contains("SUPPLY HV"));
}

// ---------------------------------------------------------------------------
// 5. the small ones
// ---------------------------------------------------------------------------

/// demand_factors that differ between storeys are one error, not one more per field.
#[test]
fn w4c_demand_factors_differ_once() {
    let mut p = o28();
    set_inputs(&mut p, json!({ "demand_factors": { "power": 0.8, "lighting": 0.7 } }));
    let mut row = p.run_table.rows[0].clone();
    row.level = 1;
    row.engineering.0.insert("demand_factors".into(), json!({ "power": 0.9, "lighting": 0.6 }));
    p.run_table.rows.push(row);
    let r = evaluate_kec_project(&p, None);
    assert_eq!((r.input_errors.len(), r.violation_count), (1, 1), "{:?}", r.input_errors);
    assert!(r.input_errors[0].starts_with("'demand_factors' 값이 층마다 다름"));
    // a field out of range on top is still its own error
    let mut q = p.clone();
    q.run_table.rows[0].engineering.0.insert("demand_factors".into(), json!({ "power": 1.5, "lighting": 0.7 }));
    assert_eq!(evaluate_kec_project(&q, None).input_errors.len(), 2);
}

/// Tag numbers are f64 (`KW=0.85` is 0.85, not 0.8500000238); a current that rounds to
/// 800.0 A is written as just above 800 A.
#[test]
fn w4c_tags_f64_and_the_800_sentence() {
    let t = load_tags(&equip("KW=166.6667 PF=0.85 V=380", ""));
    assert_eq!((t.kw, t.pf, t.v), (Some(166.6667), Some(0.85), Some(380.0)));
    assert_eq!(note_val_f64("KW=5kW", "KW"), Some(5.0));
    assert_eq!(note_val_f64("KW=5,5", "KW"), None);
    assert_eq!(note_val_f64("KW=1e3", "KW"), None);
    let inc = |a: f64| size_incomer(&IncomerSpec { panel_phase_demand_a: vec![[a; 3]], min_at_a: 0.0, ambient_c: 30.0, length_m: None, breaker_use: BreakerUse::Industrial }).unwrap();
    let just = incomer_selection(&inc(800.00003), KecSupplyMode::LowVoltage, None, 0.0);
    assert_eq!(just.confirm.as_deref(), Some(&*format!("{SUPPLY_CONFIRM}: 인입 800.000 A가 800 A를 조금 넘음 (고압 수전이나 인입 나누기 검토)")));
    let hv = incomer_selection(&inc(800.04), KecSupplyMode::HighVoltageSubstation, None, 0.0);
    assert_eq!(hv.confirm.as_deref(), Some(&*format!("{TR_SECONDARY_CONFIRM}: 인입 800.040 A가 800 A를 조금 넘음")));
    let far = incomer_selection(&inc(804.4), KecSupplyMode::LowVoltage, None, 0.0);
    assert_eq!(far.confirm.as_deref(), Some(&*format!("{SUPPLY_CONFIRM}: 인입 804.4 A가 800AT를 넘음 (고압 수전이나 인입 나누기 검토)")));
    assert!(incomer_selection(&inc(800.0), KecSupplyMode::LowVoltage, None, 0.0).confirm.is_none());
}

/// An incomer above 800AT has no breaker: the CSV's Breaker, SC_kA and SC_Source are
/// blank, and with transformer data `sc_check` is [`SC_NO_BREAKER`] (never empty).
#[test]
fn w4c_out_of_range_incomer_has_no_breaker_cells() {
    let mut p = Project::blank();
    for k in 0..3 {
        let x = k as f32 * 50_000.0;
        panel_at(&mut p, x, &format!("EP-{}", k + 1));
        equip_at(&mut p, x + 1_000.0, EquipType::Ahu, &format!("AHU-{}", k + 1), "KW=166.6667 V=380 PH=3 PF=0.85");
    }
    set_inputs(&mut p, json!({ "demand_factors": { "power": 1.0, "outlet_w": 0, "ambient_c": 30 } }));
    let r = evaluate_kec_project(&p, None);
    assert!(r.incomer.as_ref().unwrap().out_of_range());
    let row = incomer_row(&export_kec_panel_schedule_csv(&r));
    assert_eq!((row["Breaker"].as_str(), row["AT"].as_str(), row["AF"].as_str(), row["SC_kA"].as_str(), row["SC_Source"].as_str()), ("", OUT_OF_RANGE, "", "", ""));
    set_inputs(&mut p, json!({ "transformer_kva": 1000, "transformer_z_pct": 5 }));
    let r = evaluate_kec_project(&p, None);
    let inc = r.incomer.as_ref().unwrap();
    assert_eq!(inc.sc_check, SC_NO_BREAKER);
    assert_eq!(incomer_row(&export_kec_panel_schedule_csv(&r))["SC_Check"], SC_NO_BREAKER);
    assert_eq!(fault_cell(Some(transformer_x_ohm(1000.0, 5.0, 380.0)), None, 0.0, false).check, SC_NO_BREAKER);
    // a breaker in range keeps its cells
    let row = incomer_row(&export_kec_panel_schedule_csv(&evaluate_kec_project(&o28(), None)));
    assert_eq!((row["Breaker"].as_str(), row["SC_Source"].as_str()), ("MCCB", SC_DEFAULT_BY_FRAME));
}

// --- W3b review (keep\4c-w3-review\report-w3b.ko.md 3): the parallel feeder and the stop

fn tray_w3b(p: &mut Project, a: (f32, f32), b: (f32, f32)) {
    let id = p.add(0, Kind::Tray { a: p2(a.0, a.1), b: p2(b.0, b.1), w: 150.0, h: 100.0, z: 3650.0, sys: crate::model::TraySys::Power });
    let i = p.index_of(id).unwrap();
    p.elements[i].note = "AUTOROUTE".into();
}

/// The review's p1n / p1: MDB EP-10 at 0 and EP-20 at 60 m on one trunk tray, 85 AHUs
/// behind EP-20 on their own stubs; `lights` puts 30 lights along the trunk (15 each).
fn p1(lights: bool) -> Project {
    let mut p = Project::blank();
    p.levels.truncate(1);
    for (x, name, note) in [(0.0, "EP-10", "ROLE=MDB"), (60_000.0, "EP-20", "")] {
        let id = p.add(0, Kind::Panel { p: p2(x, 0.0), w: 250.0, d: 600.0, h: 1800.0, rot: 0.0, name: name.into() });
        let i = p.index_of(id).unwrap();
        p.elements[i].note = note.into();
    }
    tray_w3b(&mut p, (0.0, 0.0), (60_000.0, 0.0));
    if lights {
        for i in 0..30 {
            p.add(0, Kind::Light { p: p2(1_000.0 + i as f32 * 1_950.0, 400.0), w: 600.0, d: 600.0, z: 2800.0, rot: 0.0 });
        }
    }
    for i in 0..85 {
        let (x, y) = (61_000.0 + (i % 15) as f32 * 1_500.0, (i / 15) as f32 * 2_000.0 + 1_500.0);
        tray_w3b(&mut p, (60_000.0 + (i % 15) as f32 * 1_500.0 + 1_000.0, 0.0), (x, y - 400.0));
        let id = p.add(0, Kind::Equip { p: p2(x, y), w: 600.0, d: 600.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: format!("AHU-{i}") });
        let _ = id;
    }
    tray_w3b(&mut p, (60_000.0, 0.0), (83_000.0, 0.0));
    p
}

/// The feeder's own two runs count once on the pieces it passes (review R5: counting them
/// twice, `1 - own.min(1)`, survived). Kg from the perforated-tray table (1 circuit 1.00, 2
/// 0.88, 3 0.82, 4 0.77), Kt 0.91 at 40 C, Iz = runs x Io x Kt x Kg.
/// - p1n (no lights): 674.57 A -> 700AT; the busiest trunk piece carries the feeder's 2 runs
///   only: n = 2, Kg 0.88; 185 mm2: 2 x 456 x 0.91 x 0.88 = 730.33 A >= 700.
///   (R5 counts 3: Kg 0.82, 2 x 456 x 0.91 x 0.82 = 680.5 A < 700, so 240 mm2.)
/// - p1 (30 trunk lights): EP-20's two lighting circuits + the 2 feeder runs: n = 4, Kg
///   0.77; 185 mm2: 2 x 456 x 0.91 x 0.77 = 639.0 A < 700, so 240 mm2: 2 x 538 x 0.91 x
///   0.77 = 753.95 A; the lighting circuits see the same 4 cables: Kg 0.77.
#[test]
fn w4c_parallel_feeder_counts_its_own_runs_once() {
    let kt = 0.91;
    let r = evaluate_kec_project(&p1(false), None);
    assert!(r.kg_settled, "{} rounds", r.kg_rounds);
    let ep20 = r.panels.iter().find(|p| p.panel_tag == "EP-20").unwrap();
    let mb = &ep20.main_breaker;
    assert_eq!(ep20.feeder_length_basis, FEEDER_MDB_TRACED);
    close(mb.design_current_a as f64, 674.57, 0.01, "EP-20 main (review p1n)");
    assert_eq!((mb.at_a, mb.cable_mm2, mb.cable_runs), (700, 185.0, 2));
    close(mb.kg as f64, 0.88, 1e-6, "p1n feeder Kg (2 cables)");
    close(mb.allowable_iz_a as f64, 2.0 * 456.0 * kt * 0.88, 0.01, "p1n Iz");
    close(mb.allowable_iz_a as f64, 730.33, 0.01, "p1n Iz (review)");

    let r = evaluate_kec_project(&p1(true), None);
    assert!(r.kg_settled, "{} rounds", r.kg_rounds);
    let ep20 = r.panels.iter().find(|p| p.panel_tag == "EP-20").unwrap();
    let mb = &ep20.main_breaker;
    assert_eq!((mb.at_a, mb.cable_mm2, mb.cable_runs), (700, 240.0, 2));
    close(mb.kg as f64, 0.77, 1e-6, "p1 feeder Kg (4 cables)");
    assert!(2.0 * 456.0 * kt * 0.77 < 700.0);
    close(mb.allowable_iz_a as f64, 2.0 * 538.0 * kt * 0.77, 0.01, "p1 Iz");
    close(mb.allowable_iz_a as f64, 753.95, 0.01, "p1 Iz (review)");
    let lit: Vec<&KecBranchRow> = ep20.branches.iter().filter(|b| b.category == KecLoadCategory::Lighting).collect();
    assert_eq!(lit.len(), 2);
    for b in lit {
        close(b.selection.kg as f64, 0.77, 1e-6, &format!("EP-20 {}", b.circuit_name));
    }
}

/// The iteration stops at its most rounds: with 1 round the s9-like p1 model (its counts
/// change after the first sizing) is not settled and says KG_ITERATION_NOT_SETTLED; with
/// the default 12 it settles and says nothing.
#[test]
fn w4c_kg_iteration_stops_at_its_most_rounds() {
    let p = p1(true);
    let inputs = kec_settings(&p).inputs;
    let one = evaluate_kec_panels_rounds(&p, KecSupplyMode::LowVoltage, &inputs, 1);
    assert_eq!((one.kg_rounds, one.kg_settled), (1, false));
    assert!(one.assumptions.iter().any(|a| a.starts_with(KG_NOT_SETTLED)), "{:?}", one.assumptions);
    let full = evaluate_kec_panels_rounds(&p, KecSupplyMode::LowVoltage, &inputs, KG_MAX_ROUNDS);
    assert!(full.kg_settled && full.kg_rounds > 1 && full.kg_rounds < KG_MAX_ROUNDS, "{}", full.kg_rounds);
    assert!(!full.assumptions.iter().any(|a| a.contains(KG_NOT_SETTLED)));
    assert_eq!(format!("{:?}", full), format!("{:?}", evaluate_kec_panels_with(&p, KecSupplyMode::LowVoltage, &inputs)));
}

// --- 4C W4d: the conditions of the W4c review (keep\4c-w4-review\report-w4c.ko.md)

/// L4: the margin notice boundary. Isc = Icu / f at the breaker (the transformer reactance
/// chosen for it, no cable): f = 1.1 exactly has no notice, 1.0999 has one (review
/// mutant 45 moved the boundary by 0.1 %); 1.0 passes with the notice, 0.9999 is NG.
#[test]
fn w4d_thin_margin_boundary_is_exactly_1_1() {
    let af = 100;
    let icu = default_icu_ka(af) as f64 * 1000.0;
    for (f, check, thin) in [(0.9999, "NG_ASSUMED", false), (1.0, "OK_ASSUMED", true), (1.0999, "OK_ASSUMED", true), (1.1, "OK_ASSUMED", false), (1.1001, "OK_ASSUMED", false)] {
        let isc = icu / f;
        let x = 380.0 / (3f64.sqrt() * isc);
        close(fault_current_a(380.0, x, 0.0), isc, 1e-6, "Isc from x");
        let c = fault_cell(Some(x), Some(af), 0.0, false);
        assert_eq!((c.check.as_str(), c.thin_margin), (check, thin), "f = {f}");
    }
}

/// M1: run-record keys are compared without case. A known key in another case is named
/// with its right spelling and not read (`Supply_mode: "hv"` stays lv, as before, but is
/// told); L3: demand_factors fields written at the top are told where they belong.
#[test]
fn w4d_run_record_key_case_and_place() {
    let base = evaluate_kec_project(&hv_case("lv"), None);
    for (kv, want) in [
        (json!({ "Supply_mode": "hv" }), "'Supply_mode'는 대문자와 소문자가 다름, 무시 ('supply_mode'로 적어야 함)"),
        (json!({ "SUPPLY_MODE": "hv" }), "'SUPPLY_MODE'는 대문자와 소문자가 다름, 무시 ('supply_mode'로 적어야 함)"),
        (json!({ "Transformer_kva": 500 }), "'Transformer_kva'는 대문자와 소문자가 다름, 무시 ('transformer_kva'로 적어야 함)"),
        (json!({ "Incomer_Length_M": 10 }), "('incomer_length_m'로 적어야 함)"),
        (json!({ "DEMAND_FACTORS": { "power": 0.5 } }), "('demand_factors'로 적어야 함)"),
        (json!({ "SUPPLY": "hv" }), "'SUPPLY'는 모르는 키"),
        (json!({ "outlet_w": 0 }), "'outlet_w'는 demand_factors 안에 적어야 함"),
        (json!({ "power": 0.5 }), "'power'는 demand_factors 안에 적어야 함"),
        (json!({ "Lighting": 0.5 }), "'Lighting'는 demand_factors 안에 적어야 함"),
        (json!({ "outlets": 0.5 }), "'outlets'는 demand_factors 안에 적어야 함"),
    ] {
        let mut p = hv_case("lv");
        for r in &mut p.run_table.rows {
            for (k, v) in kv.as_object().unwrap() {
                r.engineering.0.insert(k.clone(), v.clone());
            }
        }
        let st = kec_settings(&p);
        assert!(st.errors.is_empty(), "{kv}: {:?}", st.errors);
        assert!(st.warnings.iter().any(|w| w.starts_with(RUN_KEY_IGNORED) && w.contains(want)), "{kv}: {:?}", st.warnings);
        let r = evaluate_kec_project(&p, None);
        assert_eq!((r.supply_mode, r.violation_count), (KecSupplyMode::LowVoltage, base.violation_count), "{kv}: not read");
        assert_eq!(export_kec_panel_schedule_csv(&r), export_kec_panel_schedule_csv(&base), "{kv}");
    }
    // the reviewer's case: hv in another case is told (it is not taken as hv)
    let mut p = hv_case("lv");
    for r in &mut p.run_table.rows {
        r.engineering.0.remove("supply_mode");
        r.engineering.0.insert("Supply_mode".into(), json!("hv"));
    }
    let r = evaluate_kec_project(&p, None);
    assert!(r.notices.iter().any(|n| n.contains("'Supply_mode'") && n.contains("'supply_mode'로 적어야 함")), "{:?}", r.notices);
}

/// The other inputs that used to risk a silent default: each is an input error (counted
/// as a violation), none is read as something else.
#[test]
fn w4d_run_record_values_never_silent() {
    for (kv, want) in [
        (json!({ "supply_mode": "HV" }), "'supply_mode' 값 \"HV\" 확인 필요 (lv 또는 hv)"),
        (json!({ "supply_mode": "medium" }), "'supply_mode' 값 \"medium\" 확인 필요"),
        (json!({ "supply_mode": 1 }), "'supply_mode' 값 1 확인 필요"),
        (json!({ "demand_factors": { "Lighting": 0.5 } }), "'demand_factors.Lighting' 모르는 키 (대문자와 소문자가 다름: 'lighting'로 적어야 함)"),
        (json!({ "demand_factors": { "light": 0.5 } }), "'demand_factors.light' 모르는 키 (읽는 키: lighting, outlets, power, ambient_c, outlet_w)"),
        (json!({ "demand_factors": { "power": "0.5" } }), "'demand_factors.power' 값 \"0.5\" 확인 필요"),
        (json!({ "transformer_kva": "1000" }), "'transformer_kva' 값 \"1000\" 확인 필요"),
        (json!({ "incomer_length_m": null }), "'incomer_length_m' 값 null 확인 필요"),
    ] {
        let mut p = hv_case("lv");
        for r in &mut p.run_table.rows {
            for (k, v) in kv.as_object().unwrap() {
                r.engineering.0.insert(k.clone(), v.clone());
            }
        }
        let st = kec_settings(&p);
        assert!(st.errors.iter().any(|e| e.contains(want)), "{kv}: {:?}", st.errors);
        let r = evaluate_kec_project(&p, None);
        assert!(r.violation_count >= 1 && r.input_errors.iter().any(|e| e.contains(want)), "{kv}");
    }
}

/// M2: a tag the kind does not use is told so, in lower case and with spaces too; the
/// advice of the other notices is followed and then the tag is read.
#[test]
fn w4d_lower_case_unused_tags_are_told_unused() {
    let mut p = Project::blank();
    let eq = equip_at(&mut p, 1_000.0, EquipType::Fan, "FAN-1", "w=500");
    let li = light_at(&mut p, 2_000.0, "", "kw=1");
    let pa = panel_at(&mut p, 0.0, "EP-1");
    let i = p.index_of(pa).unwrap();
    p.elements[i].note = "kw=1 em = 1 role=mdb".into();
    let li2 = light_at(&mut p, 3_000.0, "", "ph = 3");
    let tell = |id: u64| ignored_elec_tags(p.get(id).unwrap());
    let e = tell(eq);
    assert_eq!(e, vec![format!("#{eq} w=500: 기기에는 쓰지 않는 태그, 무시 (기기: KW= V= PH= PF= EM=)")]);
    assert_eq!(tell(li), vec![format!("#{li} kw=1: 조명에는 쓰지 않는 태그, 무시 (조명: W= EM=)")]);
    assert_eq!(tell(li2), vec![format!("#{li2} ph =: 조명에는 쓰지 않는 태그, 무시 (조명: W= EM=)")]);
    let pn = tell(pa);
    assert_eq!(pn, vec![
        format!("#{pa} kw=1: 분전반에는 쓰지 않는 태그, 무시 (분전반: ROLE=)"),
        format!("#{pa} em =: 분전반에는 쓰지 않는 태그, 무시 (분전반: ROLE=)"),
        format!("#{pa} role=mdb: 태그 이름은 대문자, 무시 (ROLE=MDB처럼 씀)"),
    ]);
    // the advice works: written as told, the tag is read and nothing is told
    for (note, kind_eq) in [("KW=5", true), ("KW=5 PH=1", true)] {
        let mut q = Project::blank();
        let id = if kind_eq { equip_at(&mut q, 0.0, EquipType::Fan, "F", note) } else { light_at(&mut q, 0.0, "", note) };
        assert!(ignored_elec_tags(q.get(id).unwrap()).is_empty(), "{note}");
    }
    let mut q = Project::blank();
    let id = panel_at(&mut q, 0.0, "EP-1");
    let i = q.index_of(id).unwrap();
    q.elements[i].note = "ROLE=MDB".into();
    assert!(ignored_elec_tags(q.get(id).unwrap()).is_empty());
    // advice for a used tag in lower case with a space: capitals and no space
    let mut q = Project::blank();
    let id = equip_at(&mut q, 0.0, EquipType::Fan, "F", "kw = 5");
    assert_eq!(ignored_elec_tags(q.get(id).unwrap()), vec![format!("#{id} kw =: 등호 옆 빈칸, 무시 (KW=5처럼 붙여 씀)")]);
}

/// L1: SPRINKLERS, EMERGENCY LIGHTING, EXIT LIGHTING; full-width forms are read as
/// half-width while judging; 소화조 (a sewage digester) is not fire; FP stays, names
/// written together stay not caught.
#[test]
fn w4d_fire_words_more() {
    let yes = ["SPRINKLERS", "Sprinklers pump", "EMERGENCY LIGHTING", "Emergency lighting", "EXIT LIGHTING", "exit lighting 1", "ＦＩＲＥ pump", "ＦＰ－１", "FIRE　PUMP", "ＥＸＩＴ　ＳＩＧＮ", "FP-1", "소화펌프"];
    for n in yes {
        assert!(fire_word(n).is_some(), "{n}");
    }
    let no = ["소화조 교반기", "소화조", "소화기", "FirePump", "FIREPUMP", "Fireplace heater", "AFP-1", "ＡＦＰ－１", "Emergency generator", "Exit fan", "소　화펌프"];
    for n in no {
        assert_eq!(fire_word(n), None, "{n}");
    }
    assert_eq!(fire_word("ＦＰ－１").as_deref(), Some("FP"));
    assert_eq!(fire_word("소화조 옆 소화펌프").as_deref(), Some("소화"));
}

/// W4e (review C1): a run-record key with spaces (or a tab) before or after it is compared
/// trimmed. A known key so written is told with its right name and not read: `" supply_mode":
/// "hv"` beside the right `supply_mode: "lv"` stays lv, and the key is shown in quotes with a
/// tab as `\t` so the spaces can be seen. A space and another case are told together.
#[test]
fn w4e_run_record_key_spaces() {
    let base = evaluate_kec_project(&hv_case("lv"), None);
    for (kv, want) in [
        (json!({ " supply_mode": "hv" }), "' supply_mode'는 앞뒤 빈칸이 있음, 무시 ('supply_mode'로 적어야 함)"),
        (json!({ "supply_mode ": "hv" }), "'supply_mode '는 앞뒤 빈칸이 있음, 무시 ('supply_mode'로 적어야 함)"),
        (json!({ " Supply_mode ": "hv" }), "' Supply_mode '는 앞뒤 빈칸이 있고 대문자와 소문자가 다름, 무시 ('supply_mode'로 적어야 함)"),
        (json!({ "supply_mode\t": "hv" }), "'supply_mode\\t'는 앞뒤 빈칸이 있음, 무시 ('supply_mode'로 적어야 함)"),
        (json!({ " Transformer_kva": 500 }), "' Transformer_kva'는 앞뒤 빈칸이 있고 대문자와 소문자가 다름, 무시 ('transformer_kva'로 적어야 함)"),
        (json!({ " outlet_w": 500 }), "' outlet_w'는 앞뒤 빈칸이 있고 demand_factors 안에 적어야 함, 무시 (\"demand_factors\": {\"outlet_w\": ..})"),
    ] {
        let mut p = hv_case("lv");
        for r in &mut p.run_table.rows {
            for (k, v) in kv.as_object().unwrap() {
                r.engineering.0.insert(k.clone(), v.clone());
            }
        }
        let st = kec_settings(&p);
        assert!(st.errors.is_empty(), "{kv}: {:?}", st.errors);
        let told: Vec<&String> = st.warnings.iter().filter(|w| w.starts_with(RUN_KEY_IGNORED)).collect();
        assert_eq!(told.len(), 1, "{kv}: {:?}", st.warnings);
        assert!(told[0].ends_with(want), "{kv}: {told:?}");
        // not read: the right key alone gives the same result
        let r = evaluate_kec_project(&p, None);
        assert_eq!((r.supply_mode, r.violation_count), (KecSupplyMode::LowVoltage, base.violation_count), "{kv}: not read");
        assert_eq!(export_kec_panel_schedule_csv(&r), export_kec_panel_schedule_csv(&base), "{kv}");
        assert_eq!((st.inputs.transformer_kva, st.inputs.outlet_w), (kec_settings(&hv_case("lv")).inputs.transformer_kva, 0.0), "{kv}");
    }
    // the reviewer's case, without the right key: told, and lv (8.30 kA OK), not hv (30.39 NG)
    let mut p = hv_case("lv");
    for r in &mut p.run_table.rows {
        r.engineering.0.remove("supply_mode");
        r.engineering.0.insert(" supply_mode".into(), json!("hv"));
    }
    let r = evaluate_kec_project(&p, None);
    assert_eq!(r.supply_mode, KecSupplyMode::LowVoltage);
    assert!(!r.incomer.as_ref().unwrap().violation);
    assert!(r.notices.iter().any(|n| n.contains("' supply_mode'는 앞뒤 빈칸이 있음") && n.contains("'supply_mode'로 적어야 함")), "{:?}", r.notices);
    // the right key beside a spaced one: only the right one is read (hv, 30.39 kA NG), and told
    let mut p = hv_case("hv");
    for r in &mut p.run_table.rows {
        r.engineering.0.insert(" supply_mode ".into(), json!("lv"));
    }
    let r = evaluate_kec_project(&p, None);
    let hv = evaluate_kec_project(&hv_case("hv"), None);
    assert_eq!((r.supply_mode, r.violation_count), (KecSupplyMode::HighVoltageSubstation, hv.violation_count));
    assert_eq!(export_kec_panel_schedule_csv(&r), export_kec_panel_schedule_csv(&hv));
    assert!(r.notices.iter().any(|n| n.contains("' supply_mode '는 앞뒤 빈칸이 있음")), "{:?}", r.notices);
    // other features' top keys, also with spaces, are not KEC keys: no notice
    for k in ["site", "room_limits", "usage_loads", "fire_occupancy", "seismic_nonfire", "alarm_loss_mpa", "power_factor", " site", " room_limits ", "usage_loads\t", " power_factor"] {
        let mut p = hv_case("lv");
        for r in &mut p.run_table.rows {
            r.engineering.0.insert(k.into(), json!(1));
        }
        let st = kec_settings(&p);
        assert!(!st.warnings.iter().any(|w| w.starts_with(RUN_KEY_IGNORED)), "{k:?}: {:?}", st.warnings);
    }
}
