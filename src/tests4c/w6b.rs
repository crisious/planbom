//! 4C W6b: the conditions of the W5/W6 review. Expected values are worked by hand in the
//! comments, never taken from the product functions under test.

use crate::bimcheck::BimCheckConfig;
use crate::mepeng::{analyze_cable_trays, TrayConfig};
use crate::model::{p2, EquipType, Kind, Level, Project, TraySys};
use crate::planscript::preview_script;

fn levels(names: &[(&str, f32)]) -> Project {
    let mut p = Project::blank();
    p.levels.clear();
    for (n, e) in names {
        p.levels.push(Level { name: n.to_string(), elev: *e, height: 3900.0 });
    }
    p.make_default_views();
    p
}

fn script(p: &Project, level: usize, s: &str) -> Project {
    let pv = preview_script(p, level, s);
    assert_eq!(pv.err_count, 0, "{s}: {:?}", pv.outcomes.iter().map(|o| &o.message).collect::<Vec<_>>());
    pv.proj
}

fn equip(p: &mut Project, lv: usize, x: f32, y: f32, name: &str, note: &str) -> u64 {
    let id = p.add(lv, Kind::Equip { p: p2(x, y), w: 600.0, d: 600.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: name.into() });
    let i = p.index_of(id).unwrap();
    p.elements[i].note = note.into();
    id
}

/// Review scene g3: 1F panel, 100 m of tray to a tray riser to 2F, 100 m more on 2F and a
/// 1.1 m stub to a 15 kW AHU; 2F has no panel.
fn g3() -> Project {
    let p = levels(&[("1F", 0.0), ("2F", 3900.0)]);
    let p = script(&p, 0, "PANEL pos=(0,0) w=800 d=300\nTRAY from=(400,0) to=(100400,0) z=1950\nRISER at=(100400,0) kind=TRAY to=1");
    let mut p = script(&p, 1, "TRAY from=(100600,0) to=(200600,0) z=1950\nTRAY from=(200600,0) to=(200600,1100) z=1950");
    equip(&mut p, 1, 200_600.0, 1_500.0, "AHU-2F", "KW=15 V=380 PH=3 PF=0.85");
    p
}

/// Review scene g4: storeys [3F, 1F, 2F], panels on 1F and 2F, the riser from 1F to 3F,
/// 140 m of tray on 3F and a stub to a 15 kW AHU.
fn g4() -> Project {
    let p = levels(&[("3F", 7800.0), ("1F", 0.0), ("2F", 3900.0)]);
    let p = script(&p, 1, "PANEL pos=(0,0) w=800 d=300\nTRAY from=(400,0) to=(100400,0) z=1950\nRISER at=(100400,0) kind=TRAY to=0");
    let p = script(&p, 2, "PANEL pos=(0,0) w=800 d=300\nTRAY from=(400,0) to=(100400,0) z=1950");
    let mut p = script(&p, 0, "TRAY from=(100600,0) to=(240600,0) z=1950\nTRAY from=(240600,0) to=(240600,1100) z=1950");
    equip(&mut p, 0, 240_600.0, 1_500.0, "AHU-3F", "KW=15 V=380 PH=3 PF=0.85");
    p
}

/// Review scene g7: a tray riser from 1F to 3F, a 1.1 m stub on 3F to a 30 kW AHU.
fn g7() -> Project {
    let p = levels(&[("1F", 0.0), ("2F", 3900.0), ("3F", 7800.0)]);
    let p = script(&p, 0, "PANEL pos=(0,0) w=800 d=300\nTRAY from=(400,0) to=(5400,0) z=1950\nRISER at=(5400,0) kind=TRAY to=2");
    let mut p = script(&p, 2, "TRAY from=(5600,0) to=(5600,1100) z=1950");
    equip(&mut p, 2, 5_600.0, 1_500.0, "AHU-RISER", "KW=30 V=380 PH=3 PF=0.85");
    p
}

fn card(p: &Project) -> crate::bimcheck::BimScorecard {
    crate::autobim::score_with_table(p, &BimCheckConfig::default())
}

fn rows(p: &Project) -> crate::mepeng::TrayReport {
    analyze_cable_trays(p, &TrayConfig::default())
}

fn row(rep: &crate::mepeng::TrayReport, id: u64) -> &crate::mepeng::TrayCalcRow {
    rep.rows.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("tray #{id}"))
}

fn no_panel(c: &crate::bimcheck::BimScorecard) -> Vec<&crate::bimcheck::BimDefect> {
    c.defects.iter().filter(|d| d.code == "KEC_NO_PANEL").collect()
}

/// W6b-3, review scene g3. Hand lengths along the trays from EP-1 (the tray starts at the
/// box edge x 400): #2 100 m, the 1F stub #3 to x 100,600 100.2 m; the riser at x
/// 100,400 climbs 3.9 m (z 1,950 on both storeys): 2F stub #4 103.9 + 0.2 = 104.1 m,
/// #5 + 100 m = 204.1 m, the AHU stub #6 + 1.1 m = 205.2 m. No circuit passes a 2F tray
/// (the AHU is on the virtual LP-2F of its own level), so each says where it is fed from
/// and that its drop is not reviewed; KEC_NO_PANEL says the same with the longest path.
/// Nothing is deducted for it: TRAY stays 4 of 4 and the warning stays a warning.
#[test]
fn w6b_g3_riser_fed_level_without_panel() {
    let p = g3();
    let rep = rows(&p);
    let text = |_: u64, m: &str| format!("다른 층 분전반 EP-1(1F)에서 입상으로 이어진 경로 {m} m, 전압강하 미검토");
    assert_eq!(row(&rep, 4).drop_text(), text(4, "104.1"));
    assert_eq!(row(&rep, 5).drop_text(), text(5, "204.1"));
    assert_eq!(row(&rep, 6).drop_text(), text(6, "205.2"));
    for id in [2, 3] {
        assert_eq!(row(&rep, id).drop_text(), crate::mepeng::TRAY_NO_CIRCUIT, "1F #{id} is EP-1's own");
    }
    let f = row(&rep, 6).riser_from.clone().unwrap();
    assert_eq!((f.panel_id, f.panel.as_str()), (1, "EP-1(1F)"));
    let c = card(&p);
    let np = no_panel(&c);
    assert_eq!(np.len(), 1);
    assert_eq!(np[0].severity, crate::bimcheck::DefectSeverity::Warning);
    assert_eq!(
        np[0].message,
        "2F 부하에 모델 분전반이 없습니다. 이 층 부하는 가상 분전반 LP-2F에서 잰 짧은 길이로 계산했습니다. 이 층 트레이는 다른 층 분전반 EP-1(1F)에서 입상으로 이어진 경로 205.2 m(최장 트레이 #6)이며, 이 경로의 전압강하는 어디에서도 검토하지 않았습니다(전압강하 미검토)."
    );
    // the 2F AHU is calculated on the short virtual length, as the warning says
    let kec = crate::kecpanel::evaluate_kec_project(&p, None);
    let lp = kec.panels.iter().find(|s| s.virtual_panel).unwrap();
    assert_eq!((lp.panel_tag.as_str(), lp.level), ("LP-2F", 1));
    assert!(lp.branches.iter().any(|b| b.circuit_name == "AHU-2F" && b.length_m < 5.0 && b.length_basis == crate::kecpanel::LENGTH_MANHATTAN));
    // TRAY: 1F 100 + 0.2 m, 2F 0.2 + 100 + 1.1 m all pass; two 1F trays have no circuit,
    // three 2F trays are riser fed (the longest #6)
    let tray = c.checks.iter().find(|x| x.code == "TRAY").unwrap();
    assert_eq!(tray.score, 4.0);
    assert!(tray.reason.starts_with("합격 201.5 m / 201.5 m"), "{}", tray.reason);
    let basis = crate::mepeng::tray_basis(&rep, TrayConfig::default().cable_area_mm2);
    assert!(basis.contains(", 전압강하는 KEC 회로 값: 지나는 회로 없음 2건, 다른 층 분전반에서 입상으로 이어진 트레이 3건(전압강하 미검토, 최장 트레이 #6 다른 층 분전반 EP-1(1F)에서 입상으로 이어진 경로 205.2 m)"), "{basis}");
    assert!(tray.reason.contains(&basis), "{}", tray.reason);
    assert!(!c.defects.iter().any(|d| d.code == "TRAY_VDROP_OVER"));
    // TRAYCHECK, MCP and the delivery report say the same
    let pv = preview_script(&p, 1, "TRAYCHECK level=all");
    assert!(pv.outcomes[0].message.contains(&basis), "{}", pv.outcomes[0].message);
    // 2F alone: its three trays, fed over the riser (not unconnected)
    let pv = preview_script(&p, 1, "TRAYCHECK");
    let m = &pv.outcomes[0].message;
    assert!(m.starts_with("TRAYCHECK trays=3 fail=0 (A 태그 0건, 12000 mm2 가정 3건, 분전반 미연결 0건,") && m.contains("다른 층 분전반에서 입상으로 이어진 트레이 3건") && m.ends_with("[2F]"), "{m}");
    let mut srv = crate::mcp::McpServer::new(p.clone());
    let r = srv.handle_json_str(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"run_engineering_checks","arguments":{}}}"#).unwrap();
    let v: serde_json::Value = serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(v["tray_basis"].as_str(), Some(basis.as_str()));
    let pkg = crate::autobim::build_delivery_package(&p, "W6b", &c, "w6b");
    let md = String::from_utf8(pkg.files.iter().find(|(k, _)| k == "bim-verification-report.md").unwrap().1.clone()).unwrap();
    assert!(md.contains("다른 층 분전반 EP-1(1F)에서 입상으로 이어진 경로 205.2 m"), "{md}");
}

/// W6b-3, review scene g4 (props2g with a 15 kW AHU at the 3F end). Both panels are
/// `EP-1`; the 3F trays are nearer the 2F one (#7 100 m + 3.9 m up = 103.9 m at the
/// riser, the 1F one 100 m + 7.8 m): 3F stub #5 104.1 m, #8 + 140 m = 244.1 m, the AHU
/// stub #9 245.2 m. The 2F stub #4 is EP-1(2F)'s own tray (100.2 m, same level).
#[test]
fn w6b_g4_riser_fed_from_the_nearer_panel() {
    let p = g4();
    let rep = rows(&p);
    assert_eq!(row(&rep, 8).drop_text(), "다른 층 분전반 EP-1(2F)에서 입상으로 이어진 경로 244.1 m, 전압강하 미검토");
    assert_eq!(row(&rep, 9).drop_text(), "다른 층 분전반 EP-1(2F)에서 입상으로 이어진 경로 245.2 m, 전압강하 미검토");
    assert_eq!(row(&rep, 4).drop_text(), crate::mepeng::TRAY_NO_CIRCUIT);
    let c = card(&p);
    let np = no_panel(&c);
    assert_eq!(np.len(), 1);
    assert!(np[0].message.starts_with("3F 부하에 모델 분전반이 없습니다. 이 층 부하는 가상 분전반 LP-3F에서 잰 짧은 길이로 계산했습니다. 이 층 트레이는 다른 층 분전반 EP-1(2F)에서 입상으로 이어진 경로 245.2 m(최장 트레이 #9)"), "{}", np[0].message);
    assert_eq!(c.checks.iter().find(|x| x.code == "TRAY").unwrap().score, 4.0);
}

/// W6b-3, review scene g7: only a tray riser, 1F to 3F. 1F: #2 5 m; the riser at x 5,400
/// climbs 7.8 m: 2F stub #4 5 + 3.9 + 0.2 = 9.1 m (2F has no load: no KEC_NO_PANEL for
/// it, its tray still says where it is fed from), 3F stub #5 5 + 7.8 + 0.2 = 13.0 m, the
/// AHU stub #6 14.1 m.
#[test]
fn w6b_g7_riser_only() {
    let p = g7();
    let rep = rows(&p);
    assert_eq!(row(&rep, 4).drop_text(), "다른 층 분전반 EP-1(1F)에서 입상으로 이어진 경로 9.1 m, 전압강하 미검토");
    assert_eq!(row(&rep, 6).drop_text(), "다른 층 분전반 EP-1(1F)에서 입상으로 이어진 경로 14.1 m, 전압강하 미검토");
    let c = card(&p);
    let np = no_panel(&c);
    assert_eq!(np.len(), 1);
    assert!(np[0].message.starts_with("3F 부하에 모델 분전반이 없습니다. 이 층 부하는 가상 분전반 LP-3F에서") && np[0].message.contains("경로 14.1 m(최장 트레이 #6)"), "{}", np[0].message);
}

/// A level without a panel and no tray from another level keeps the W6 sentence.
#[test]
fn w6b_no_panel_level_without_riser_keeps_the_sentence() {
    let p = levels(&[("1F", 0.0), ("2F", 3900.0)]);
    let mut p = script(&p, 0, "PANEL pos=(0,0) w=800 d=300\nTRAY from=(400,0) to=(10400,0) z=1950");
    equip(&mut p, 1, 5_000.0, 5_000.0, "AHU-2F", "KW=5 V=380 PH=3 PF=0.85");
    let c = card(&p);
    assert_eq!(no_panel(&c)[0].message, "2F 부하에 모델 분전반이 없습니다 (가상 분전반으로 계산).");
    assert!(rows(&p).rows.iter().all(|r| r.riser_from.is_none()));
}

fn panel(p: &mut Project, x: f32, name: &str) -> u64 {
    p.add(0, Kind::Panel { p: p2(x, 0.0), w: 600.0, d: 300.0, h: 1800.0, rot: 0.0, name: name.into() })
}

fn tray(p: &mut Project, a: (f32, f32), b: (f32, f32)) -> u64 {
    p.add(0, Kind::Tray { a: p2(a.0, a.1), b: p2(b.0, b.1), w: 300.0, h: 100.0, z: 3650.0, sys: TraySys::Power })
}

/// EP-1; first in the model the stub to EQ-1 at x 60 m (1.1 m), then the 60 m trunk, a
/// 5 m dead end at x 20 m and 10 lights (600 x 300) at y 300 between x 40 and 44.5 m,
/// touching the trunk (a light joins a tray within 150 mm).
/// Circuits by the numbering rule (lights, the outlet circuit, equipment by id): C1
/// `Lighting 10EA` (one circuit: 400 W, 1.91 A), C2 `Power Outlets`, C3 `EQ-1`
/// (KW=0.4 V=220 PH=1 PF=0.9, 2.02 A, a little more than the lighting current, over 61 m
/// instead of about 46 m). Both on 2.5 mm2 with the same feeder: EQ-1 has the larger total drop, but
/// against 5 % instead of the lighting's 3 % the smaller drop / limit (checked below).
fn two_limits() -> (Project, [u64; 3]) {
    let mut p = Project::blank();
    panel(&mut p, 0.0, "EP-1");
    let stub = tray(&mut p, (60_000.0, 0.0), (60_000.0, 1_100.0));
    let trunk = tray(&mut p, (0.0, 0.0), (60_000.0, 0.0));
    let dead = tray(&mut p, (20_000.0, 0.0), (20_000.0, -5_000.0));
    for k in 0..10 {
        p.add(0, Kind::Light { p: p2(40_000.0 + k as f32 * 500.0, 300.0), w: 600.0, d: 300.0, z: 2700.0, rot: 0.0 });
    }
    let id = p.add(0, Kind::Equip { p: p2(60_000.0, 1_500.0), w: 600.0, d: 600.0, h: 1600.0, rot: 0.0, et: EquipType::Fcu, name: "EQ-1".into() });
    let i = p.index_of(id).unwrap();
    p.elements[i].note = "KW=0.4 V=220 PH=1 PF=0.9".into();
    (p, [stub, trunk, dead])
}

/// Review mutants 205 (worst by total, not total / limit), 206 (every power tray counted
/// as without a circuit), 207 (the report's worst = the first tray with a circuit) and
/// 208 (circuit number + 1).
#[test]
fn w6b_worst_circuit_by_ratio_names_and_counts() {
    let (p, [stub, trunk, dead]) = two_limits();
    let rep = rows(&p);
    let all = crate::mepeng::tray_circuits(&crate::kecpanel::evaluate_kec_project(&p, None));
    let on = &all[&trunk];
    let lit = on.iter().find(|c| c.name == "EP-1 C1 Lighting 10EA").unwrap_or_else(|| panic!("{on:?}"));
    let eq = on.iter().find(|c| c.name == "EP-1 C3 EQ-1").unwrap_or_else(|| panic!("{on:?}"));
    assert!(lit.limit_pct == 3.0 && eq.limit_pct == 5.0, "{on:?}");
    assert!(lit.total_drop_pct < eq.total_drop_pct && lit.ratio() > eq.ratio());
    assert_eq!(row(&rep, trunk).worst_circuit.as_ref().map(|c| c.name.as_str()), Some("EP-1 C1 Lighting 10EA"));
    assert_eq!(row(&rep, stub).worst_circuit.as_ref().map(|c| c.name.as_str()), Some("EP-1 C3 EQ-1"));
    assert!(row(&rep, dead).worst_circuit.is_none());
    // the stub comes first in the model, the trunk has the larger ratio
    assert_eq!(rep.worst.as_ref().map(|(id, c)| (*id, c.name.as_str())), Some((trunk, "EP-1 C1 Lighting 10EA")));
    let basis = crate::mepeng::tray_basis(&rep, TrayConfig::default().cable_area_mm2);
    assert!(basis.contains(&format!("합계/한도 최대 트레이 #{trunk} EP-1 C1 Lighting 10EA ")) && basis.ends_with(", 지나는 회로 없음 1건"), "{basis}");
}

/// Review mutant 201: two circuits with the same drop / limit on one tray: the first (by
/// panel and circuit order) is kept. AHU-A and AHU-B (same tags) on stubs at x 40 m, one
/// each side: the same length, cable and drop. C1 is the outlet circuit.
#[test]
fn w6b_equal_ratio_keeps_the_first_circuit() {
    let mut p = Project::blank();
    panel(&mut p, 0.0, "EP-1");
    let trunk = tray(&mut p, (0.0, 0.0), (40_000.0, 0.0));
    for (name, y) in [("AHU-A", 1.0f32), ("AHU-B", -1.0)] {
        tray(&mut p, (40_000.0, 0.0), (40_000.0, 1_100.0 * y));
        equip(&mut p, 0, 40_000.0, 1_500.0 * y, name, "KW=5 V=380 PH=3 PF=0.85");
    }
    let all = crate::mepeng::tray_circuits(&crate::kecpanel::evaluate_kec_project(&p, None));
    let on = &all[&trunk];
    let (a, b) = (on.iter().find(|c| c.name == "EP-1 C2 AHU-A").unwrap(), on.iter().find(|c| c.name == "EP-1 C3 AHU-B").unwrap());
    assert_eq!((a.total_drop_pct, a.limit_pct), (b.total_drop_pct, b.limit_pct), "{on:?}");
    assert_eq!(row(&rows(&p), trunk).worst_circuit.as_ref().map(|c| c.name.as_str()), Some("EP-1 C2 AHU-A"));
}

/// Review mutant 209: a circuit traced over a trunk of three pieces and a stub is on all
/// four trays.
#[test]
fn w6b_circuit_is_on_every_piece_of_its_path() {
    let mut p = Project::blank();
    panel(&mut p, 0.0, "EP-1");
    let t: Vec<u64> = [(0.0, 20_000.0), (20_000.0, 40_000.0), (40_000.0, 60_000.0)].iter().map(|&(a, b)| tray(&mut p, (a, 0.0), (b, 0.0))).collect();
    let stub = tray(&mut p, (60_000.0, 0.0), (60_000.0, 1_100.0));
    equip(&mut p, 0, 60_000.0, 1_500.0, "AHU-9", "KW=5 V=380 PH=3 PF=0.85");
    let kec = crate::kecpanel::evaluate_kec_project(&p, None);
    let b = kec.panels[0].branches.iter().find(|b| b.circuit_name == "AHU-9").unwrap();
    assert_eq!(b.tray_ids, vec![t[0], t[1], t[2], stub]);
    let rep = rows(&p);
    assert!(rep.rows.iter().all(|r| r.worst_circuit.as_ref().is_some_and(|c| c.name == "EP-1 C2 AHU-9")), "{:?}", rep.rows.iter().map(|r| r.drop_text()).collect::<Vec<_>>());
}

/// Review mutant 210: `ROUTE duct` (lower case) makes the same ducts as `ROUTE DUCT`.
#[test]
fn w6b_route_kind_ignores_case() {
    let up = preview_script(&Project::blank(), 0, "ROUTE DUCT from=(0,0) to=(4000,3000)");
    for kind in ["duct", "Duct"] {
        let pv = preview_script(&Project::blank(), 0, &format!("ROUTE {kind} from=(0,0) to=(4000,3000)"));
        assert_eq!(pv.err_count, 0, "{kind}: {:?}", pv.outcomes.iter().map(|o| &o.message).collect::<Vec<_>>());
        assert_eq!(pv.proj.elements.len(), up.proj.elements.len());
        assert!(pv.proj.elements.iter().all(|e| matches!(e.kind, Kind::Duct { .. })) && !pv.proj.elements.is_empty());
    }
    let pv = preview_script(&Project::blank(), 0, "ROUTE pipe from=(0,0) to=(4000,3000)");
    assert_eq!(pv.err_count, 0);
    assert!(pv.proj.elements.iter().all(|e| matches!(e.kind, Kind::Pipe { .. })) && !pv.proj.elements.is_empty());
}

/// W7 P1: the MCP example sentence is the README's and it reads: 28 x 18 m, 5 x 2 rooms,
/// cleanroom, 800 CFM a diffuser = 800 x 1.699011 = 1,359.2 CMH, nothing left unread.
#[test]
fn w6b_mcp_example_sentence_reads() {
    let mut srv = crate::mcp::McpServer::new(Project::blank());
    let r = srv.handle_json_str(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#).unwrap();
    let list = r["result"]["tools"].as_array().unwrap();
    let auto = list.iter().find(|t| t["name"] == "run_autonomous_bim").unwrap();
    let desc = auto["inputSchema"]["properties"]["text"]["description"].as_str().unwrap();
    assert!(desc.ends_with("e.g. '클린룸 28m x 18m 5x2실 디퓨저 800 CFM'"), "{desc}");
    let b = crate::brief::parse_brief_text("클린룸 28m x 18m 5x2실 디퓨저 800 CFM").unwrap();
    assert!(b.unparsed.is_empty(), "{:?}", b.unparsed);
    assert_eq!((b.brief.width_mm, b.brief.depth_mm, b.brief.rooms_x, b.brief.rooms_y), (28_000.0, 18_000.0, 5, 2));
    assert!((b.brief.cmh_per_terminal - 1359.2).abs() < 0.1, "{}", b.brief.cmh_per_terminal);
    assert_eq!(format!("{:?}", b.brief.room_usage), "Cleanroom");
}

/// W7 P2: the assumptions say the drop coefficients are 20 C copper without reactance,
/// below the drop at the operating temperature (the calculation is unchanged).
#[test]
fn w6b_drop_coefficients_are_stated() {
    let (p, _) = two_limits();
    let kec = crate::kecpanel::evaluate_kec_project(&p, None);
    let cables = kec.assumptions.iter().find(|a| a.starts_with("Cables:")).unwrap();
    assert!(cables.contains("35.6 / 30.8 / 17.8") && cables.contains("copper at 20 C without cable reactance") && cables.contains("lower than at the real operating temperature"), "{cables}");
}

/// W7 P4: the TRAY item is named for what it checks, in both languages.
#[test]
fn w6b_tray_item_title() {
    let (p, _) = two_limits();
    let c = card(&p);
    let t = c.checks.iter().find(|x| x.code == "TRAY").unwrap();
    assert_eq!(t.title, "트레이 채움과 분전반 연결");
    assert_eq!(crate::bimcheck::CHECKS.iter().find(|x| x.0 == "TRAY").unwrap().1, "트레이 채움과 분전반 연결");
    // the English name is picked by the global language switch: read from the source
    assert!(include_str!("../bimcheck.rs").contains("\"TRAY\" => \"Tray fill and panel connection\","));
    assert!(!include_str!("../bimcheck.rs").contains(concat!("Tray fill and ", "voltage drop")));
}

/// N1: the KEC notices other than the placement reviews are written under the report's
/// KEC line, each once; after 12 the rest are counted. None: nothing is written.
#[test]
fn w6b_kec_notices_in_the_report() {
    let (p, _) = two_limits();
    let mut kec = crate::kecpanel::evaluate_kec_project(&p, None);
    kec.notices.clear();
    assert_eq!(crate::autobim::kec_notice_lines(&kec), "");
    kec.notices = vec![
        format!("1층 EP-1 C3: 2x35 mm2, Iz/In 1.2 - {}", crate::kecpanel::REVIEW_PLACEMENT),
        "실행 기록 값 무시: 'Supply_mode'는 대문자와 소문자가 다름, 무시 ('supply_mode'로 적어야 함)".to_string(),
        "실행 기록 값 무시: 'Supply_mode'는 대문자와 소문자가 다름, 무시 ('supply_mode'로 적어야 함)".to_string(),
        "소방 부하 이름 확인".to_string(),
    ];
    assert_eq!(
        crate::autobim::kec_notice_lines(&kec),
        "  - KEC 알림: 실행 기록 값 무시: 'Supply_mode'는 대문자와 소문자가 다름, 무시 ('supply_mode'로 적어야 함)\n  - KEC 알림: 소방 부하 이름 확인\n"
    );
    kec.notices = (1..=15).map(|k| format!("알림 {k}")).collect();
    let lines = crate::autobim::kec_notice_lines(&kec);
    assert_eq!(lines.lines().count(), 13);
    assert!(lines.contains("  - KEC 알림: 알림 12\n") && !lines.contains("알림 13\n"));
    assert!(lines.ends_with("  - KEC 알림 3건 더 (MCP `evaluate_kec_panel`의 notices에 모두 있음)\n"), "{lines}");
    // a real run-record notice reaches the delivery report and KECPANEL counts it
    let mut q = p.clone();
    let row: crate::runtable::Row = serde_json::from_value(serde_json::json!({ "level": 0 })).unwrap();
    q.run_table.rows.push(row);
    q.run_table.rows[0].engineering.0.insert("Supply_mode".into(), serde_json::json!("hv"));
    let kec = crate::kecpanel::evaluate_kec_project(&q, None);
    let want = "실행 기록 값 무시: 'Supply_mode'는 대문자와 소문자가 다름, 무시 ('supply_mode'로 적어야 함)";
    assert!(kec.notices.iter().any(|n| n == want), "{:?}", kec.notices);
    let pkg = crate::autobim::build_delivery_package(&q, "N1", &card(&q), "n1");
    let md = String::from_utf8(pkg.files.iter().find(|(k, _)| k == "bim-verification-report.md").unwrap().1.clone()).unwrap();
    let at = md.find("- KEC Panelboards:").unwrap();
    let next = md[at..].find('\n').unwrap() + at + 1;
    assert!(md[next..].starts_with(&format!("  - KEC 알림: {want}\n")), "{}", &md[at..]);
    let pv = preview_script(&q, 0, "KECPANEL");
    assert!(pv.outcomes[0].message.contains(&format!(", 알림 {}건 - assumptions:", kec.notices.len())), "{}", pv.outcomes[0].message);
    let pv = preview_script(&p, 0, "KECPANEL");
    assert!(!pv.outcomes[0].message.contains(", 알림 "), "{}", pv.outcomes[0].message);
}

/// A tray reached over two risers from a panel of its own level is not fed from another
/// level: 1F EP-1, 10 m of tray up a riser to 2F, 10 m there and a riser back down to an
/// island tray on 1F. The 2F tray names EP-1(1F); the 1F island says no circuit passes.
#[test]
fn w6b_own_level_over_risers_is_not_another_level() {
    let p = levels(&[("1F", 0.0), ("2F", 3900.0)]);
    let p = script(&p, 0, "PANEL pos=(0,0) w=800 d=300\nTRAY from=(400,0) to=(10400,0) z=1950\nRISER at=(10400,0) kind=TRAY to=1");
    let p = script(&p, 1, "TRAY from=(10600,0) to=(20400,0) z=1950\nRISER at=(20400,0) kind=TRAY to=0");
    let p = script(&p, 0, "TRAY from=(20600,0) to=(30600,0) z=1950");
    let rep = rows(&p);
    let up = rep.rows.iter().find(|r| r.level == 1 && r.length_m > 9.0).unwrap();
    assert!(up.drop_text().starts_with("다른 층 분전반 EP-1(1F)에서 입상으로 이어진 경로 "), "{}", up.drop_text());
    let island = rep.rows.iter().find(|r| r.level == 0 && r.length_m > 9.0 && r.feeder_len_m > 25.0).unwrap_or_else(|| panic!("{:?}", rep.rows.iter().map(|r| (r.id, r.level, r.length_m, r.feeder_len_m, r.panel_id)).collect::<Vec<_>>()));
    assert!(island.panel_id.is_some(), "fed over the risers");
    assert_eq!(island.drop_text(), crate::mepeng::TRAY_NO_CIRCUIT);
}
