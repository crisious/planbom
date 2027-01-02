//! 4C W6: the tray check has no voltage drop of its own. Each power tray shows the KEC
//! circuit that passes it with the largest total / limit (or none); the TRAY score counts
//! only fill and unconnected panels; TRAY, TRAYCHECK, the MCP tray basis and the report
//! say the same; `ROUTE TRAY` makes nothing.

use crate::bimcheck::{evaluate_bim_gates, BimCheckConfig};
use crate::mepeng::{analyze_cable_trays, tray_basis, TrayConfig, TRAY_NO_CIRCUIT, TRAY_SINGLE_LAYER_UNCHECKED};
use crate::model::{p2, EquipType, Kind, Project, TraySys};
use crate::planscript::preview_script;

/// An AHU on its own stub tray from the trunk at `x` (as in the W3b models: the stub ends
/// 100 mm short of the 600 x 600 footprint).
fn ahu(p: &mut Project, x: f32, name: &str, note: &str) -> u64 {
    p.add(0, Kind::Tray { a: p2(x, 0.0), b: p2(x, 1_100.0), w: 150.0, h: 100.0, z: 3650.0, sys: TraySys::Power });
    let id = p.add(0, Kind::Equip { p: p2(x, 1_500.0), w: 600.0, d: 600.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: name.into() });
    let i = p.index_of(id).unwrap();
    p.elements[i].note = note.into();
    id
}

/// EP-1 with a 120 m power tray (AHU-1 11 kW at its end, AHU-3 2 kW half way), a 10 m
/// power tray the other way (AHU-2 2 kW) and a communication tray.
fn tray_case() -> (Project, u64) {
    let mut p = Project::blank();
    p.add(0, Kind::Panel { p: p2(0.0, 0.0), w: 600.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP-1".into() });
    let tray = p.add(0, Kind::Tray { a: p2(0.0, 0.0), b: p2(120_000.0, 0.0), w: 300.0, h: 100.0, z: 3650.0, sys: TraySys::Power });
    p.add(0, Kind::Tray { a: p2(0.0, 0.0), b: p2(-10_000.0, 0.0), w: 300.0, h: 100.0, z: 3650.0, sys: TraySys::Power });
    p.add(0, Kind::Tray { a: p2(0.0, 6_000.0), b: p2(20_000.0, 6_000.0), w: 200.0, h: 100.0, z: 3600.0, sys: TraySys::Comm });
    ahu(&mut p, 120_000.0, "AHU-1", "KW=11 V=380 PH=3 PF=0.85");
    ahu(&mut p, 60_000.0, "AHU-3", "KW=2 V=380 PH=3 PF=0.85");
    ahu(&mut p, -10_000.0, "AHU-2", "KW=2 V=380 PH=3 PF=0.85");
    (p, tray)
}

/// One basis sentence everywhere: the TRAY check reason, TRAYCHECK, the MCP
/// `run_engineering_checks` tray_basis and the delivery report.
#[test]
fn w6_tray_check_traycheck_mcp_and_report_agree() {
    let (p, tray) = tray_case();
    let cfg = TrayConfig::default();
    let rep = analyze_cable_trays(&p, &cfg);
    let basis = tray_basis(&rep, cfg.cable_area_mm2);
    let row = rep.rows.iter().find(|r| r.id == tray).unwrap();
    let w = row.worst_circuit.clone().expect("the AHU circuit passes the tray");
    assert!(w.name.starts_with("EP-1 C") && basis.contains(&w.text()), "{basis}");
    // the largest total / limit of the circuits on that tray, and the largest of all trays
    let all = crate::mepeng::tray_circuits(&crate::kecpanel::evaluate_kec_project(&p, None));
    let on = &all[&tray];
    assert!(on.len() >= 2, "{on:?}");
    assert!(on.iter().all(|c| c.ratio() <= w.ratio()) && on.iter().any(|c| c.ratio() < w.ratio()), "{on:?}");
    assert!(w.name.contains("AHU-1") && basis.contains(&format!("트레이 #{tray} {}", w.text())), "{basis}");
    assert!(all.values().flatten().all(|c| c.ratio() <= w.ratio()));
    assert!(basis.contains(TRAY_SINGLE_LAYER_UNCHECKED) && basis.contains("전압강하 해당 없음"), "{basis}");
    let card = evaluate_bim_gates(&p, &BimCheckConfig::default());
    let reason = &card.checks.iter().find(|c| c.code == "TRAY").unwrap().reason;
    assert!(reason.contains(&basis) && reason.contains("채움과 분전반 연결만 봄"), "{reason}");
    let pv = preview_script(&p, 0, "TRAYCHECK");
    assert!(pv.outcomes[0].message.contains(&basis), "{}", pv.outcomes[0].message);
    let mut srv = crate::mcp::McpServer::new(p.clone());
    let r = srv.handle_json_str(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"run_engineering_checks","arguments":{}}}"#).unwrap();
    let v: serde_json::Value = serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(v["tray_basis"].as_str(), Some(basis.as_str()));
    let pkg = crate::autobim::build_delivery_package(&p, "W6", &card, "w6");
    let md = String::from_utf8(pkg.files.iter().find(|(k, _)| k == "bim-verification-report.md").unwrap().1.clone()).unwrap();
    assert!(md.contains(&w.text()) && !md.contains("63 A"), "{md}");
}

/// The TRAY score ignores the voltage drop: the same tray with and without a KEC circuit
/// with a large drop scores the same; the circuit is judged by KEC.
#[test]
fn w6_tray_score_is_fill_and_panels_only() {
    let (mut far, tray) = tray_case();
    let empty = {
        let mut q = far.clone();
        q.elements.retain(|e| !matches!(e.kind, Kind::Equip { .. }));
        q
    };
    let i = far.elements.iter().position(|e| matches!(e.kind, Kind::Equip { .. })).unwrap();
    far.elements[i].note = "KW=30 V=380 PH=3 PF=0.85".into();
    let score = |q: &Project| {
        let c = evaluate_bim_gates(q, &BimCheckConfig::default());
        let t = c.checks.iter().find(|c| c.code == "TRAY").unwrap();
        (t.score, t.ratio, c.defects.iter().any(|d| d.code == "TRAY_VDROP_OVER"))
    };
    let over = analyze_cable_trays(&far, &TrayConfig::default()).rows.into_iter().find(|r| r.id == tray).unwrap().worst_circuit.unwrap();
    // KEC sizes the cable to its limit (3.88 % / 5.17 %): a large drop, not counted here
    assert!(over.ratio() > 0.5, "{over:?}");
    assert_eq!(score(&far), score(&empty));
    assert!(!score(&far).2);
    let rows = analyze_cable_trays(&empty, &TrayConfig::default()).rows;
    assert_eq!(rows.iter().find(|r| r.id == tray).unwrap().drop_text(), TRAY_NO_CIRCUIT);
}

/// `ROUTE TRAY` (and any kind other than DUCT or PIPE) creates nothing and says to use
/// TRAY or AUTOROUTE TRAY; ROUTE DUCT still works.
#[test]
fn w6_route_tray_makes_nothing() {
    for kind in ["TRAY", "tray", "CABLE"] {
        let pv = preview_script(&Project::blank(), 0, &format!("ROUTE {kind} from=(0,0) to=(4000,3000)"));
        assert_eq!((pv.err_count, pv.proj.elements.len()), (1, 0), "{kind}");
        let m = &pv.outcomes[0].message;
        assert!(m.contains("TRAY from=") && m.contains("AUTOROUTE TRAY") && m.contains("아무것도 만들지 않음"), "{m}");
    }
    let pv = preview_script(&Project::blank(), 0, "ROUTE DUCT from=(0,0) to=(4000,3000)");
    assert_eq!(pv.err_count, 0, "{:?}", pv.outcomes.iter().map(|o| &o.message).collect::<Vec<_>>());
    assert!(pv.proj.elements.iter().all(|e| matches!(e.kind, Kind::Duct { .. })) && !pv.proj.elements.is_empty());
}

/// A feeder traced on a tray is one of its circuits: `EP-2 Main Feeder` from the MDB.
#[test]
fn w6_feeder_on_the_tray_is_a_circuit() {
    let mut p = Project::blank();
    let m = p.add(0, Kind::Panel { p: p2(0.0, 0.0), w: 600.0, d: 300.0, h: 1800.0, rot: 0.0, name: "MDB".into() });
    let i = p.index_of(m).unwrap();
    p.elements[i].note = "ROLE=MDB".into();
    let feeder = p.add(0, Kind::Tray { a: p2(0.0, 0.0), b: p2(80_000.0, 0.0), w: 300.0, h: 100.0, z: 3650.0, sys: TraySys::Power });
    p.add(0, Kind::Panel { p: p2(80_000.0, 0.0), w: 600.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP-2".into() });
    p.add(0, Kind::Tray { a: p2(80_000.0, 0.0), b: p2(80_000.0, 10_000.0), w: 300.0, h: 100.0, z: 3650.0, sys: TraySys::Power });
    let a = p.add(0, Kind::Equip { p: p2(80_000.0, 10_400.0), w: 600.0, d: 600.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-9".into() });
    let i = p.index_of(a).unwrap();
    p.elements[i].note = "KW=5 V=380 PH=3 PF=0.85".into();
    let kec = crate::kecpanel::evaluate_kec_project(&p, None);
    let ep2 = kec.panels.iter().find(|s| s.panel_tag == "EP-2").unwrap();
    assert!(ep2.feeder_tray_ids.contains(&feeder), "{:?}", ep2.feeder_tray_ids);
    let all = crate::mepeng::tray_circuits(&kec);
    let f = all[&feeder].iter().find(|c| c.name == "EP-2 Main Feeder").expect("the feeder is on the tray");
    assert_eq!((f.total_drop_pct, f.limit_pct), (ep2.main_breaker.voltage_drop_pct, ep2.main_breaker.allowed_drop_pct));
}
