//! Numerical examples use physical inputs and independent reference values.
use crate::{
    airflow, autoroute, brief, engineering, floorplan, hvacload::*, mepdim, mepeng, mepnet, model::*, nfpc,
    planscript::preview_script,
};

fn close(v: f32, want: f32, tol: f32) {
    assert!((v - want).abs() <= tol, "got {v} expected {want} +/- {tol}")
}
fn room(p: &mut Project, name: &str, w: f32, d: f32) -> u64 {
    p.add(
        0,
        Kind::Room {
            a: p2(0., 0.),
            b: p2(w, d),
            name: name.into(),
            num: "1".into(),
        },
    )
}
fn wall(p: &mut Project, l: usize, w: f32, y: f32, h: f32) -> u64 {
    p.add(
        l,
        Kind::Wall {
            a: p2(0., y),
            b: p2(w, y),
            t: 300.,
            h,
            wt: WallType::Ext300,
        },
    )
}
fn window(p: &mut Project, host: u64, d: f32) {
    p.add(
        0,
        Kind::Window {
            host,
            d,
            w: 3000.,
            h: 1500.,
            sill: 800.,
        },
    );
}
fn office() -> (Project, u64) {
    let mut p = Project::blank();
    p.levels[0].height = 4000.;
    room(&mut p, "Office", 10000., 8000.);
    let host = wall(&mut p, 0, 10000., 0., 4000.);
    window(&mut p, host, 2500.);
    (p, host)
}
fn term(p: &mut Project, x: f32, y: f32, q: f32) -> u64 {
    p.add(
        0,
        Kind::Terminal {
            p: p2(x, y),
            size: 600.,
            flow: q,
            z: 2700.,
            sys: DuctSys::Supply,
        },
    )
}
fn equip(p: &mut Project, x: f32, y: f32, et: EquipType, note: &str) -> u64 {
    let id = p.add(
        0,
        Kind::Equip {
            p: p2(x, y),
            w: 1000.,
            d: 1000.,
            h: 1800.,
            rot: 0.,
            et,
            name: "Unit".into(),
        },
    );
    p.get_mut(id).unwrap().note = note.into();
    id
}
fn pipe(p: &mut Project, sys: PipeSys, dia: f32, note: &str) -> u64 {
    let id = p.add(
        0,
        Kind::Pipe {
            a: p2(0., 0.),
            b: p2(10000., 0.),
            dia,
            z: 3000.,
            sys,
        },
    );
    p.get_mut(id).unwrap().note = note.into();
    id
}
fn csv_val(csv: &str, prefix: &str, id: u64, unit: &str) -> String {
    let key = format!("{prefix}-{id}");
    let cells: Vec<_> = csv
        .lines()
        .skip(1)
        .map(|l| l.split(',').collect::<Vec<_>>())
        .find(|l| l[1] == key && l[5] == unit)
        .expect("TAB row");
    assert_eq!(&cells[7..11], &["", "", "", "미측정"]);
    cells[6].to_owned()
}
#[test]
fn h01_oa_is_a_coil_load() {
    let (p, _) = office();
    let r = room_airflow_rows(&p).remove(0);
    close(r.outdoor_cmh, 184.32, 0.01);
    let mut i = r.inputs.clone();
    i.oa_fraction = 0.4;
    let doubled = room_load_for_box(r.usage, 10000., 8000., 4000., r.envelope.clone(), i);
    close(doubled.outdoor_cmh, 368.64, 0.01);
    for v in [r.supply_cmh, doubled.supply_cmh] {
        close(v, 2173., 0.5)
    }
    assert!(doubled.total_cooling_w > r.total_cooling_w && doubled.chilled_water_lpm > r.chilled_water_lpm);
}
#[test]
fn h02_winter_no_floor_and_top_roof() {
    let (mut p, _) = office();
    let r = room_airflow_rows(&p).remove(0);
    close(r.heating_w, 2410.6, 1.);
    p.levels.truncate(1);
    let top = room_airflow_rows(&p).remove(0);
    close(top.heating_w, 2786.2, 1.);
    close(top.roof_heat_w, 375.6, 0.01)
}
#[test]
fn h03_wall_window_net_and_touch_boundary() {
    let (mut p, h) = office();
    close(room_airflow_rows(&p)[0].envelope_heat_w, 478., 0.5);
    window(&mut p, h, 7500.);
    for (y, loss) in [(249.9, 655.4), (250., 655.4), (250.1, 0.)] {
        if let Kind::Wall { a, b, .. } = &mut p.get_mut(h).unwrap().kind {
            a.y = y;
            b.y = y
        }
        close(room_airflow_rows(&p)[0].envelope_heat_w, loss, 0.5);
    }
}
#[test]
fn h04_usage_is_a_word_and_use_overrides() {
    let mut p = Project::blank();
    for name in ["Restaurant", "주방", "rest", "식당", "창고", "계단", "탕비", "주차장"] {
        assert_eq!(infer_room_usage_known(name), None);
        room(&mut p, name, 4000., 4000.);
    }
    for name in ["Rest Room", "화장실", "wc1", "toilet", "restroom"] {
        assert_eq!(infer_room_usage_known(name), Some(RoomUsageKind::Restroom));
    }
    let id = room(&mut p, "화장실", 4000., 4000.);
    p.get_mut(id).unwrap().note = "USE=Office".into();
    let s = summarize_hvac_loads(&p);
    assert_eq!(s.office_assumed_rooms, 8);
    assert_eq!(s.rooms.last().unwrap().usage, RoomUsageKind::Office);
    assert!(s.assumption_note().contains("Restaurant, 주방"));
}
#[test]
fn h05_no_virtual_rooms_or_fabricated_totals() {
    let mut p = Project::blank();
    p.levels[1].name = "2F".into();
    for y in [0., 8000.] {
        wall(&mut p, 1, 8000., y, 4000.);
    }
    let blank = summarize_hvac_loads(&p);
    assert!(blank.as_json()["total_supply_cmh"].is_null() && blank.summary().contains("해당 없음"));
    for name in ["Office", "회의실", "식당"] {
        room(&mut p, name, 5000., 4000.);
    }
    let s = summarize_hvac_loads(&p);
    assert_eq!(s.rooms.len(), 3);
    assert_eq!(s.levels_without_rooms, ["2F"]);
    assert!(s.markdown().contains("2F 실 없음"));
    assert_eq!(s.markdown().matches(LOAD_BASIS_NOTE).count(), 1);
}
#[test]
fn h06_n2_required_installed_and_tab() {
    let mut p = Project::blank();
    p.levels[0].height = 3900.;
    room(&mut p, "사무실 N2", 8000., 6800.);
    wall(&mut p, 0, 8000., 6800., 3900.);
    for x in [1500., 4000., 6500.] {
        term(&mut p, x, 3400., 550.);
    }
    let r = room_airflow_rows(&p).remove(0);
    close(r.supply_cmh, 1488.4, 0.1);
    close(r.installed_cmh, 1650., 0.01);
    close(r.difference_cmh, 161.6, 0.1);
    assert!(export_tab_balancing_csv(&p).contains("실 필요 1488.4 설치 1650.0 차이 +161.6"));
}
#[test]
fn h07_trace_before_duct_tag_and_repeat_autosize() {
    let mut p = Project::blank();
    let main = p.add(
        0,
        Kind::Duct {
            a: p2(0., 0.),
            b: p2(10000., 0.),
            w: 600.,
            h: 400.,
            z: 3000.,
            sys: DuctSys::Supply,
        },
    );
    let branch = p.add(
        0,
        Kind::Duct {
            a: p2(5000., 0.),
            b: p2(5000., 8000.),
            w: 300.,
            h: 200.,
            z: 3000.,
            sys: DuctSys::Supply,
        },
    );
    term(&mut p, 10000., 0., 500.);
    term(&mut p, 5000., 8000., 1000.);
    let csv = export_tab_balancing_csv(&p);
    assert_eq!(csv_val(&csv, "D", main, "CMH"), "1500.0", "{csv}");
    assert_eq!(csv_val(&csv, "D", branch, "CMH"), "1000.0");
    let ahu = equip(&mut p, -500., 0., EquipType::Ahu, "");
    p.get_mut(main).unwrap().note = "Q=4320CMH".into();
    let csv = export_tab_balancing_csv(&p);
    assert_eq!(csv_val(&csv, "E", ahu, "CMH"), "1500.0");
    assert_eq!(csv_val(&csv, "D", main, "CMH"), "1500.0");
    assert!(csv.contains("1% 초과"));
    let once = preview_script(&p, 0, "AUTOSIZE");
    let twice = preview_script(&once.proj, 0, "AUTOSIZE");
    assert_eq!(
        serde_json::to_value(&once.proj.elements).unwrap(),
        serde_json::to_value(&twice.proj.elements).unwrap()
    );
    assert!(twice.outcomes[0].message.contains("resized 0"), "{:?}", twice.outcomes);
}
#[test]
fn h08_water_tags_equipment_and_empty_measurements() {
    let mut p = Project::blank();
    let id = pipe(&mut p, PipeSys::HwSupply, 65., "Q=131.9LPM");
    let ahu = equip(&mut p, 10250., 0., EquipType::Ahu, "CHW=131.9LPM");
    let pump = equip(&mut p, -500., 0., EquipType::Pump, "");
    let fcu = equip(&mut p, 0., 5000., EquipType::Fcu, "Q=6CMH CHW=6CMH");
    let t = term(&mut p, 8000., 3000., 0.);
    let csv = export_tab_balancing_csv(&p);
    for (prefix, id) in [("P", id), ("E", ahu), ("E", pump)] {
        assert_eq!(csv_val(&csv, prefix, id, "LPM"), "131.9", "{csv}");
    }
    assert_eq!(csv_val(&csv, "T", t, "CMH"), "");
    assert!(csv.contains("유량 없음"));
    assert_eq!(csv_val(&csv, "E", fcu, "CMH"), "6.0");
    assert_eq!(csv_val(&csv, "E", fcu, "LPM"), "100.0");
    for u in ["mAq", "A", "rpm"] {
        assert_eq!(csv_val(&csv, "E", pump, u), "")
    }
    p.get_mut(id).unwrap().note.clear();
    assert_eq!(airflow::design_flow(&p)[&id].source, "연결 장비");
    p.get_mut(ahu).unwrap().note = "CHW=100LPM".into();
    for (q, bad) in [(100.99, false), (101., false), (101.01, true)] {
        p.get_mut(id).unwrap().note = format!("Q={q}LPM");
        let f = airflow::design_flow(&p);
        assert_eq!(f[&id].value, q);
        assert_eq!(f[&id].conflict.is_some(), bad);
    }
}
#[test]
fn h09_no_flow_five_applies_and_stale_report() {
    let mut p = Project::blank();
    let id = pipe(&mut p, PipeSys::ColdWater, 25., "");
    for _ in 0..5 {
        let r = preview_script(&p, 0, "HYDRONICS apply index_run=true");
        let m = &r.outcomes[0].message;
        assert!(
            m.contains("resized=0") && m.contains("유량 없음 1건 제외") && m.contains("max_tdh_m=N/A"),
            "{m}"
        );
        p = r.proj;
        assert!(matches!(p.get(id).unwrap().kind, Kind::Pipe { dia: 25., .. }));
    }
    p.get_mut(id).unwrap().note = "Q=100LPM".into();
    let rep = mepeng::analyze_hydronics(&p, &Default::default());
    assert_eq!(rep.resize_needed_count, 1);
    p.get_mut(id).unwrap().note.clear();
    assert_eq!(mepeng::apply_recommended_pipe_sizes(&mut p, &rep), 0);
    p.get_mut(id).unwrap().note = "Q=100LPM".into();
    assert_eq!(mepeng::apply_recommended_pipe_sizes(&mut p, &rep), 1);
    let rep = mepeng::analyze_hydronics(&p, &Default::default());
    assert_eq!(rep.resize_needed_count, 0);
}
#[test]
fn h13_steel_mass_and_painted_surface() {
    let mut p = Project::blank();
    pipe(&mut p, PipeSys::Fire, 100., "");
    let rep = compute_embodied_carbon(&p);
    close(rep.rows[0].mass_kg, 121.8, 0.1);
    close(
        crate::kestimate::compute_korean_estimate(&p, &Default::default()).paint_area_m2 as f32,
        3.591,
        0.001,
    );
    assert!(mepdim::for_system(PipeSys::Fire, 99.).is_none());
    assert!(mepdim::for_system(PipeSys::HotWater, 50.).is_none());
    close(mepdim::for_system(PipeSys::Sanitary, 100.).unwrap().kg_m, 1.737, 0.001);
}
#[test]
fn h14_duct_gauge_boundaries_and_mass() {
    let mut p = Project::blank();
    p.add(
        0,
        Kind::Duct {
            a: p2(0., 0.),
            b: p2(10000., 0.),
            w: 1200.,
            h: 400.,
            z: 3000.,
            sys: DuctSys::Supply,
        },
    );
    for (limit, here, next) in [(450., 0.5, 0.6), (750., 0.6, 0.8), (1500., 0.8, 1.), (2250., 1., 1.2)] {
        for (x, v) in [(limit - 0.1, here), (limit, here), (limit + 0.1, next)] {
            assert_eq!(autoroute::gauge_for_side(x), v)
        }
    }
    close(compute_embodied_carbon(&p).rows[0].mass_kg, 200.96, 0.01);
}
#[test]
fn f02_dn_and_inverse_breakpoints() {
    let mut prev = 0;
    for (dn, n) in [
        (25., 2),
        (32., 3),
        (40., 5),
        (50., 10),
        (65., 30),
        (80., 60),
        (90., 80),
        (100., 100),
        (125., 160),
        (150., usize::MAX),
    ] {
        for (x, v) in [(dn - 0.1, prev), (dn, n), (dn + 0.1, n)] {
            assert_eq!(nfpc::nfpc103_max_heads_for_dn(x), v)
        }
        if dn != 90. {
            assert_eq!(nfpc::nfpc103_recommended_dn_for_heads(n), dn);
        }
        if n != usize::MAX {
            assert_eq!(
                nfpc::nfpc103_recommended_dn_for_heads(n + 1),
                match n {
                    2 => 32.,
                    3 => 40.,
                    5 => 50.,
                    10 => 65.,
                    30 => 80.,
                    60 | 80 => 100.,
                    100 => 125.,
                    _ => 150.,
                }
            )
        }
        prev = n;
    }
    close(mepdim::steel_width(90.), 101.6, 0.01);
    assert!(!mepeng::STANDARD_PIPE_DNS.contains(&90.));
}
#[test]
fn diffuser_pitch_and_flow_at_either_side_of_an_exact_multiple() {
    for corridor in [false, true] {
        for (d, n) in [(7999.9, 2), (8000., 2), (8000.1, 3)] {
            assert_eq!(floorplan::diffuser_grid(d, 4000., 1., 550., 4000., corridor), (n, 1));
            assert_eq!(floorplan::diffuser_grid(4000., d, 1., 550., 4000., corridor), (1, n));
        }
    }
    for (q, n) in [(2199.9, 4), (2200., 4), (2200.1, 6)] {
        let (x, y) = floorplan::diffuser_grid(8000., 8000., q, 550., 4000., false);
        assert_eq!(x * y, n);
    }
}

#[test]
fn shared_schema_validates_nested_inputs_and_defaults() {
    use serde_json::json;
    let mut input = json!({"site":"부산","fire_occupancy":"factory","fire_resistant":true,
       "supply_mode":"lv","demand_factors":{"lighting":0.65},"usage_loads":{"office":{"sensible":120.}},
       "incomer_length_m":10.,"transformer_kva":500.,"transformer_z_pct":5.,"seismic_nonfire":false,"fire_insulation":false,"alarm_loss_mpa":0.01,"fire_finish_noncombustible":true,"room_limits":{"min_area_m2":20.}});
    let schema = brief::brief_schema();
    let r = brief::brief_from_value(&input).unwrap();
    for k in engineering::KEYS {
        assert_eq!(schema["properties"][k], engineering::schema(k));
        assert!(r.explicit.contains(k) && r.input_rows().iter().any(|row| row.0 == k));
        let mut bad = input.clone();
        bad[k] = json!(null);
        assert!(brief::brief_from_value(&bad).is_err(), "{k}");
    }
    let i = LoadInputs::for_room(&r.brief.engineering, RoomUsageKind::Office);
    assert_eq!((i.outdoor_c, i.winter_c, i.sensible_w_m2, i.ach), (30.7, -5.3, 120., 4.));
    for key in ["site", "demand_factors", "usage_loads", "fire_resistant"] {
        let mut bad = input.clone();
        bad[key] = match key {
            "site" => json!("unknown"),
            "demand_factors" => json!({"power":1.0001}),
            "usage_loads" => json!({"office":{"sensible":-0.1}}),
            _ => json!(0),
        };
        assert!(brief::brief_from_value(&bad).is_err(), "{key}");
    }
    for (z, ok) in [
        (0.0009, false),
        (0.001, true),
        (0.0011, true),
        (99.999, true),
        (100., true),
        (100.001, false),
    ] {
        input["transformer_z_pct"] = json!(z);
        assert_eq!(brief::brief_from_value(&input).is_ok(), ok, "{z}");
    }
}
#[test]
fn tags_respect_targets_units_and_cobie_user_text() {
    let (mut p, _) = office();
    let ahu = equip(&mut p, 0., 0., EquipType::Ahu, "");
    let equipment = &p.get(ahu).unwrap().kind;
    let room = &p.elements[0].kind;
    for (key, v) in [("KW", "5kW"), ("V", "380V"), ("PH", "3"), ("PF", "0.95"), ("EM", "1")] {
        let note = format!("{key}={v}");
        assert_eq!(engineering::tag(equipment, &note, key), Some(v));
        assert_eq!(engineering::tag(room, &note, key), None);
    }
    for key in ["WC", "UR", "LAV", "SK", "SH", "FV"] {
        assert_eq!(engineering::tag(room, &format!("{key}=1"), key), Some("1"));
        assert!(engineering::tag(room, &format!("{key}=0.5"), key).is_none());
    }
    assert!(engineering::tag(room, "USE=Office USE=Lobby", "USE").is_none());
    assert!(engineering::tag(equipment, "V=220W", "V").is_none());
    assert_eq!(
        crate::openbim::user_note("AUTOROUTE PIPE Q=50LPM KW=10kW PH=3 ROLE=MDB USE=Office FV=0 FIRE_WALL=1 현장 메모"),
        "현장 메모"
    );
}
#[test]
fn shared_graph_splits_riser_and_counts_both_levels() {
    use std::collections::BTreeMap;
    let mut p = Project::blank();
    p.levels[0].elev = 0.;
    p.levels[1].elev = 3900.;
    let mut demand = BTreeMap::new();
    let mut ids = vec![];
    for l in 0..2 {
        let stub = p.add(
            l,
            Kind::Pipe {
                a: p2(0., 0.),
                b: p2(-250., 0.),
                dia: if l == 0 { 32. } else { 25. },
                z: 3000.,
                sys: PipeSys::Fire,
            },
        );
        p.get_mut(stub).unwrap().note = "RISER 1F->2F FP END=B".into();
        let line = p.add(
            l,
            Kind::Pipe {
                a: p2(0., 0.),
                b: p2(10000., 0.),
                dia: 25.,
                z: 3000.,
                sys: PipeSys::Fire,
            },
        );
        ids.push((stub, line));
        for x in [5000., 9900.] {
            demand.insert(p.add(l, Kind::Sprinkler { p: p2(x, 0.), z: 2700. }), 1.);
        }
    }
    let g = mepnet::pipe_graph(&p, mepnet::RunClass::Pipe(PipeSys::Fire));
    assert_eq!(g.sources.len(), 1);
    assert_eq!(g.discarded, 0);
    assert_eq!(g.pairs.len(), 7);
    let t = g.trace(&g.sources, &demand);
    assert!(!t.cyclic);
    assert_eq!(t.reached.len(), 4);
    let rising = g.edges.iter().find(|e| e.riser).unwrap();
    assert_eq!((rising.w, rising.len_mm, rising.id), (25., 3900., ids[1].0));
    let loads: Vec<_> = g
        .edges
        .iter()
        .zip(&t.downstream)
        .filter(|(e, _)| !e.vertical)
        .map(|(e, q)| (e.len_mm, *q))
        .collect();
    assert_eq!(
        loads,
        [(250., 2.), (5000., 2.), (5000., 1.), (250., 2.), (5000., 2.), (5000., 1.)]
    );
    // The source is at the shaft end. Only the local pair leaves on each stub.
    assert!(nfpc::evaluate_project_nfpc103(&p, None).schedule_over_table.is_empty());
    let riser_index = g.edges.iter().position(|e| e.riser).unwrap();
    assert_eq!(t.downstream[riser_index], 2.);
    let pair = g.pairs.iter().find(|p| p.ids == [ids[1].0, ids[0].0]).unwrap();
    assert_eq!(
        (pair.points[0].p.x, pair.points[0].z, pair.points[1].z),
        (-250., 6900., 3000.)
    );
}
#[test]
fn graph_rejects_cycles_and_unserved_heads() {
    let mut p = Project::blank();
    pipe(&mut p, PipeSys::Fire, 100., "");
    equip(&mut p, -500., 0., EquipType::Pump, "");
    p.add(
        0,
        Kind::Sprinkler {
            p: p2(5000., 0.),
            z: 2700.,
        },
    );
    assert!(nfpc::evaluate_project_nfpc103(&p, None).schedule_note.contains("관경표 만족"));
    p.add(
        0,
        Kind::Sprinkler {
            p: p2(5000., 5000.),
            z: 2700.,
        },
    );
    assert!(nfpc::evaluate_project_nfpc103(&p, None).schedule_note.contains("미연결"));
    for pair in [p2(0., 0.), p2(0., 5000.), p2(10000., 5000.), p2(10000., 0.)].windows(2) {
        p.add(
            0,
            Kind::Pipe {
                a: pair[0],
                b: pair[1],
                dia: 50.,
                z: 3000.,
                sys: PipeSys::Fire,
            },
        );
    }
    assert!(nfpc::evaluate_project_nfpc103(&p, None).schedule_note.contains("루프"));
}
#[test]
fn hand_rows_align_without_moving_fixtures_or_creating_short_runs() {
    for seed in 0..20 {
        let mut p = Project::blank();
        p.add(
            0,
            Kind::Pipe {
                a: p2(0., 0.),
                b: p2(24000., 0.),
                dia: 100.,
                z: 3300.,
                sys: PipeSys::Fire,
            },
        );
        let shift = |i: i32| ((i * 37 + seed * 13) % 81 - 40) as f32;
        for i in 0..8 {
            for j in 0..5 {
                p.add(
                    0,
                    Kind::Sprinkler {
                        p: p2(
                            1500. + i as f32 * 3000. + shift(i * 5 + j),
                            2000. + j as f32 * 3000. + shift(i * 4 + j),
                        ),
                        z: 2700.,
                    },
                );
            }
        }
        let original = serde_json::to_value(&p.elements).unwrap();
        let r = autoroute::route_level_fire(&mut p, 0, 3300., &[]);
        assert_eq!((r.created.len(), r.blocked), (40, 0), "{r:?}");
        assert!(r.unreached.is_empty());
        assert_eq!(serde_json::to_value(&p.elements[..41]).unwrap(), original);
        assert!(r.created.iter().all(|id| p.get(*id).unwrap().length() >= 50.));
        assert_eq!(autoroute::route_level_fire(&mut p, 0, 3300., &[]).created.len(), 0);
        let mut d = Project::blank();
        equip(&mut d, 1500., 0., EquipType::Ahu, "");
        for i in 0..5 {
            for j in 0..5 {
                term(
                    &mut d,
                    1500. + i as f32 * 3000. + shift(i * 5 + j) / 4.,
                    2000. + j as f32 * 3000. + shift(i * 4 + j) / 4.,
                    500.,
                );
            }
        }
        let r = autoroute::route_level_ducts(
            &mut d,
            0,
            &autoroute::DuctRouteOpts {
                z: 3300.,
                h0: 400.,
                boxes: &[],
            },
        );
        assert!(r.blocked == 0 && r.unreached.is_empty() && r.created.len() <= 30, "{r:?}");
        assert!(r.created.iter().all(|id| d.get(*id).unwrap().length() >= 50.));
        assert_eq!(autoroute::autoroute_level_ducts(&mut d, 0, 3300.), 0);
    }
}
#[test]
fn calculation_basis_tracks_actual_settings_and_missing_air() {
    use crate::kestimate::*;
    let mut p = Project::blank();
    p.add(
        0,
        Kind::Duct {
            a: p2(0., 0.),
            b: p2(10000., 0.),
            w: 500.,
            h: 300.,
            z: 3000.,
            sys: DuctSys::Supply,
        },
    );
    let mut cfg = EstimateConfig::default();
    cfg.indirect.profit_rate = 0.10;
    cfg.surcharge.high_elev_mm = 3200.;
    let est = compute_korean_estimate(&p, &cfg);
    for text in [export_estimate_csv(&est), export_c3r_xml(&est, "TEST")] {
        for key in ["내장 예시 단가", "이윤 10%", "3200 mm"] {
            assert!(text.contains(key), "{text}");
        }
    }
    assert!(export_4d_schedule_csv(&build_project_4d_schedule(&p)).contains("240,000원"));
    assert_eq!(airflow::analyze_duct_esp_and_nc(&p).required_esp_pa, None);
    assert!(preview_script(&p, 0, "AIRFLOW esp=true").outcomes[0]
        .message
        .contains("풍량 없음"));
    let duct = p.elements[0].id;
    p.get_mut(duct).unwrap().note = "Q=900CMH".into();
    assert_eq!(airflow::design_flow(&p)[&duct].value, 900.);
    assert!(airflow::analyze_duct_esp_and_nc(&p).required_esp_pa.is_some());
}

#[test]
fn f09_remote_heads_are_not_branch_loads() {
    let mut p = Project::blank();
    pipe(&mut p, PipeSys::Fire, 50., "");
    let pump = equip(&mut p, 0., 0., EquipType::Pump, "");
    for x in [3000., 7000.] {
        p.add(
            0,
            Kind::Pipe {
                a: p2(x, 0.),
                b: p2(x, 4000.),
                dia: 25.,
                z: 3000.,
                sys: PipeSys::Fire,
            },
        );
        for y in [2000., 4000.] {
            p.add(0, Kind::Sprinkler { p: p2(x, y), z: 2700. });
        }
    }
    for i in 0..20 {
        p.add(
            0,
            Kind::Sprinkler {
                p: p2(500. * i as f32, 9000.),
                z: 2700.,
            },
        );
    }
    let report = nfpc::evaluate_project_nfpc103(&p, None);
    assert!(report.schedule_over_table.is_empty());
    assert!(
        report.schedule_note.contains("미연결 헤드")
            && !report.schedule_note.contains("관경표 만족")
            && !report.schedule_note.contains("수원 미상"),
        "{}",
        report.schedule_note
    );
    let g = mepnet::pipe_graph(&p, mepnet::RunClass::Pipe(PipeSys::Fire));
    let q = g.trace(
        &g.device_nodes(pump).collect(),
        &p.elements
            .iter()
            .filter(|e| matches!(e.kind, Kind::Sprinkler { .. }))
            .map(|e| (e.id, 1.))
            .collect(),
    );
    assert_eq!(q.reached.len(), 4);
    assert_eq!(q.downstream.iter().copied().fold(0., f64::max), 4.);
}

#[test]
fn f10_pump_supplies_one_hundred_heads_above() {
    let mut p = Project::blank();
    p.levels[0].elev = -3900.;
    p.levels[1].elev = 0.;
    let main = pipe(&mut p, PipeSys::Fire, 25., "");
    equip(&mut p, 0., 0., EquipType::Pump, "");
    for l in 0..2 {
        let stub = p.add(
            l,
            Kind::Pipe {
                a: p2(10000., 0.),
                b: p2(10250., 0.),
                dia: 100.,
                z: 3000.,
                sys: PipeSys::Fire,
            },
        );
        p.get_mut(stub).unwrap().note = "RISER B1->1F FP OUT=10500.0,0.0 END=B".into();
    }
    p.add(
        1,
        Kind::Pipe {
            a: p2(10000., 0.),
            b: p2(10000., 100000.),
            dia: 100.,
            z: 3000.,
            sys: PipeSys::Fire,
        },
    );
    for n in 1..=100 {
        p.add(
            1,
            Kind::Sprinkler {
                p: p2(10000., n as f32 * 1000.),
                z: 2700.,
            },
        );
    }
    let report = nfpc::evaluate_project_nfpc103(&p, None);
    assert_eq!(
        report.schedule_over_table.len(),
        1,
        "{:?} {}",
        report.schedule_over_table,
        report.schedule_note
    );
    let row = &report.schedule_over_table[0];
    assert_eq!(
        (
            row.element_id,
            row.level,
            row.current_dn_mm,
            row.downstream_heads,
            row.limit,
            row.required_dn_mm
        ),
        (main, 0, 25., 100, 2, 100.)
    );
    assert!(report.schedule_note.contains("유속 확인 필요") && report.schedule_note.contains("수리계산 필요"));
}

#[test]
fn diffuser_manual_supply_keeps_its_exact_location_and_rate() {
    let mut p = Project::blank();
    room(&mut p, "Office", 8000., 8000.);
    let id = term(&mut p, 4201., 4302., 278.);
    for spacing in [3999., 4000., 4001.] {
        crate::autobim::macro_auto_terminals(&mut p, 0, spacing, 550.).unwrap();
        assert_eq!(
            p.elements.iter().filter(|e| matches!(e.kind, Kind::Terminal { .. })).count(),
            1
        );
        assert!(matches!(p.get(id).unwrap().kind,Kind::Terminal{p,flow:278.,..} if p==p2(4201.,4302.)));
    }
}

#[test]
fn tab_ahu_counts_both_branches_once_without_assigning_shared_air() {
    let mut p = Project::blank();
    let id = equip(&mut p, 0., 0., EquipType::Ahu, "");
    for (x, q) in [(5000., 1100.), (-5000., 550.)] {
        p.add(
            0,
            Kind::Duct {
                a: p2(0., 0.),
                b: p2(x, 0.),
                w: 400.,
                h: 250.,
                z: 3000.,
                sys: DuctSys::Supply,
            },
        );
        term(&mut p, x, 0., q);
    }
    let text = export_tab_balancing_csv(&p);
    assert_eq!(csv_val(&text, "E", id, "CMH"), "1650.0");
    equip(&mut p, 0., 100., EquipType::Ahu, "");
    assert_eq!(csv_val(&export_tab_balancing_csv(&p), "E", id, "CMH"), "");
}

#[test]
fn custom_design_inputs_size_the_riser_before_the_run_is_saved() {
    let b = brief::parse_brief_text(r#"{"site":"부산","usage_loads":{"office":{"sensible":145.0,"latent":30.0,"ach":5.0}}}"#)
        .unwrap();
    let result = crate::autobim::run_autonomous_bim_loop(&Project::blank(), &b, &Default::default(), None);
    let p = &result.project;
    assert!(result.built);
    assert_eq!(
        result.scorecard.critical_defects(),
        0,
        "{:?}",
        result.scorecard.verdict_reasons
    );
    let mut counts = vec![];
    for e in &p.elements {
        if let Kind::Pipe {
            sys: PipeSys::HwSupply | PipeSys::HwReturn,
            dia,
            ..
        } = e.kind
        {
            if e.note.starts_with("RISER ") {
                counts.push(dia);
            }
        }
    }
    counts.sort_by(f32::total_cmp);
    assert_eq!(counts, [40., 40., 50., 50.]);
    let copy: Project = serde_json::from_slice(&serde_json::to_vec(p).unwrap()).unwrap();
    assert_eq!(p.run_table.row(0).unwrap().engineering, b.brief.engineering);
    assert_eq!(export_tab_balancing_csv(&copy), export_tab_balancing_csv(p));
    assert!(!export_tab_balancing_csv(p).contains("1% 초과"));
    let loads = summarize_hvac_loads(&copy);
    close(loads.total_supply_cmh, 14279.96, 0.05);
    close(loads.total_installed_cmh, 19800., 0.01);
}

fn review_line(p: &mut Project, sys: PipeSys, a: P2, b: P2, note: &str) -> u64 {
    let id = p.add(
        0,
        Kind::Pipe {
            a,
            b,
            dia: if sys == PipeSys::Fire { 25. } else { 65. },
            z: 3000.,
            sys,
        },
    );
    p.get_mut(id).unwrap().note = note.into();
    id
}

#[test]
fn review_fire_schedule_is_invariant_to_pipe_splits() {
    for chain in [
        vec![0., 10000.],
        vec![0., 1000., 10000.],
        vec![0., 9000., 10000.],
        vec![0., 8500., 9000., 9500., 10000.],
    ] {
        let mut p = Project::blank();
        for s in chain.windows(2) {
            review_line(&mut p, PipeSys::Fire, p2(s[0], 0.), p2(s[1], 0.), "");
        }
        for x in [2000., 4000., 6000., 8000.] {
            p.add(
                0,
                Kind::Sprinkler {
                    p: p2(x, 0.),
                    z: 2700.,
                },
            );
        }
        equip(&mut p, -500., 0., EquipType::Pump, "");
        let report = nfpc::evaluate_project_nfpc103(&p, None);
        assert!(report
            .schedule_over_table
            .iter()
            .any(|e| e.downstream_heads == 4));
        equip(&mut p, 10500., 0., EquipType::Pump, "");
        for _ in 0..2 {
            let report = nfpc::evaluate_project_nfpc103(&p, None);
            assert!(
                report.schedule_over_table.is_empty()
                    && report.schedule_note.contains("분담 미확인"),
                "{report:?}"
            );
            p.elements.reverse();
        }
    }
}
#[test]
fn review_pump_counts_one_side_and_keeps_independent_branches() {
    let mut p = Project::blank();
    let pump = equip(&mut p, 10000., 0., EquipType::Pump, "");
    let r = |p: &Project| csv_val(&export_tab_balancing_csv(p), "E", pump, "LPM");
    let sys = PipeSys::HwSupply;
    review_line(&mut p, sys, p2(20000., 0.), p2(10500., 0.), "Q=100LPM");
    equip(&mut p, 20000., 0., EquipType::Ahu, "CHW=100LPM");
    assert_eq!(r(&p), "100.0");
    let supply = review_line(&mut p, sys, p2(0., 0.), p2(9500., 0.), "Q=100LPM");
    assert_eq!(r(&p), "100.0");
    equip(&mut p, 0., 0., EquipType::Chiller, "");
    assert_eq!(r(&p), "100.0");
    review_line(&mut p, sys, p2(10000., 500.), p2(10000., 5000.), "Q=40LPM");
    equip(&mut p, 10000., 5000., EquipType::Ahu, "CHW=40LPM");
    assert_eq!(r(&p), "");
    p.get_mut(supply).unwrap().note = "Q=140LPM".into();
    assert_eq!(r(&p), "140.0");
    p.elements.reverse();
    assert_eq!(r(&p), "140.0");
}
#[test]
fn review_independent_parallel_pumps_do_not_share_flow() {
    let mut p = Project::blank();
    for (y, q) in [(0., 60.), (4000., 40.)] {
        equip(&mut p, 0., y, EquipType::Pump, "");
        review_line(
            &mut p,
            PipeSys::HwSupply,
            p2(500., y),
            p2(9000., y),
            &format!("Q={q}LPM"),
        );
        equip(&mut p, 9000., y, EquipType::Ahu, &format!("CHW={q}LPM"));
    }
    let csv = export_tab_balancing_csv(&p);
    assert_eq!(csv_val(&csv, "E", 1, "LPM"), "60.0");
    assert_eq!(csv_val(&csv, "E", 4, "LPM"), "40.0");
}
#[test]
fn review_tagged_duct_changes_speed_and_sizing() {
    let mut p = Project::blank();
    let id = p.add(
        0,
        Kind::Duct {
            a: p2(0., 0.),
            b: p2(10000., 0.),
            w: 100.,
            h: 100.,
            z: 3000.,
            sys: DuctSys::Supply,
        },
    );
    let check = |p: &Project| airflow::compute(p, &Default::default()).ducts.remove(0);
    assert!(check(&p).suggest.is_none());
    for (q, fast) in [(287.99, false), (288., false), (288.01, true), (900., true)] {
        p.get_mut(id).unwrap().note = format!("Q={q}CMH");
        let d = check(&p);
        assert!((d.v - q / 36.).abs() < 0.001);
        assert_eq!(d.state == airflow::State::Fast, fast);
    }
    let pat = preview_script(&p, 0, "AIRFLOW\nAIRFLOW esp=true");
    assert!(pat.outcomes[0].message.contains("fail=1"));
    // Isolated tagged straight duct: De=0.109316534, f=0.02036986,
    // 10 m x 79.58944 Pa/m x 1.1. No elbow or filter in this path.
    assert!(pat.outcomes[1].message.contains("esp_pa=875.5"),"{:?}",pat.outcomes);
    let esp=airflow::analyze_duct_esp_and_nc(&p);
    assert_eq!((esp.fitting_dynamic_pa,esp.terminal_filter_pa),(0.,0.));
    let run = preview_script(&p, 0, "AUTOSIZE");
    assert!(matches!(run.proj.get(id).unwrap().kind,Kind::Duct{w,h,..}if w*h>10000.));
    assert!(check(&run.proj).suggest.is_none());
}
#[test]
fn review_room_boundary_uses_one_owner_in_both_orders() {
    let mut p = Project::blank();
    room(&mut p, "West Office", 5000., 8000.);
    p.add(
        0,
        Kind::Room {
            a: p2(5000., 0.),
            b: p2(10000., 8000.),
            name: "East Office".into(),
            num: "2".into(),
        },
    );
    let id = term(&mut p, 5000., 4000., 550.);
    for (x, owner) in [
        (4999.9, "West Office"),
        (5000., "West Office"),
        (5000.1, "East Office"),
    ] {
        if let Kind::Terminal { ref mut p, .. } = p.get_mut(id).unwrap().kind {
            p.x = x;
        }
        for _ in 0..2 {
            p.elements.reverse();
            let csv = export_tab_balancing_csv(&p);
            assert!(csv.contains(owner) && csv.contains("설치 550.0"), "{csv}");
            let rows = room_airflow_rows(&p);
            assert_eq!(rows.iter().map(|r| r.installed_cmh).sum::<f32>(), 550.);
            assert_eq!(
                rows.iter()
                    .find(|r| r.installed_cmh > 0.)
                    .unwrap()
                    .room_name,
                owner
            );
        }
    }
}
#[test]
fn review_riser_explicit_q_and_untagged_trace() {
    let b = brief::parse_brief_text(r#"{"levels":3,"floor_height_mm":3300}"#).unwrap();
    let mut p =
        crate::autobim::run_autonomous_bim_loop(&Project::blank(), &b, &Default::default(), None)
            .project;
    let id = p
        .elements
        .iter()
        .find(|e| {
            e.level == 0
                && e.note.starts_with("RISER ")
                && matches!(
                    e.kind,
                    Kind::Pipe {
                        sys: PipeSys::HwSupply,
                        ..
                    }
                )
        })
        .unwrap()
        .id;
    let trace = mepeng::riser_flows(&p)[&id];
    let check = |p: &Project| mepeng::analyze_hydronics(p, &Default::default());
    let count = check(&p).rows.iter().filter(|r| r.flow_from_tag).count();
    let without = p
        .get(id)
        .unwrap()
        .note
        .split_whitespace()
        .filter(|x| !x.starts_with("Q="))
        .collect::<Vec<_>>()
        .join(" ");
    p.get_mut(id).unwrap().note = format!("{without} Q=11LPM");
    let d = airflow::design_flow(&p);
    assert_eq!(d[&id].value, 11.);
    assert!(d[&id].conflict.is_some() && trace > 100.);
    p.get_mut(id).unwrap().note = without;
    assert_eq!(airflow::design_flow(&p)[&id].value, trace);
    assert_eq!(
        check(&p).rows.iter().filter(|r| r.flow_from_tag).count() + 1,
        count
    );
}
#[test]
fn review_revision_basis_distinguishes_quantity_and_ve_prices() {
    let p = Project::blank();
    let mut q = p.clone();
    pipe(&mut q, PipeSys::Fire, 100., "");
    for expected in [1, 0] {
        let report = crate::revdiff::compare_projects_ve(&p, &q);
        let text = crate::revdiff::format_revision_ve_markdown(&report);
        assert!(text.contains(&format!(
            "예시 단가 사용 요소 행 변경 전 0개, 변경 후 {expected}개"
        )));
        assert!(text.contains("VE 공사비") && text.contains("모델 단가표를 반영하지 않음"));
        q.prices.insert("pipe:100".into(), 1100.);
    }
}
#[test]
fn review_plant_preserves_required_floor_area_and_explicit_width() {
    let b =
        brief::parse_brief_text(r#"{"width_mm":80000,"depth_mm":50000,"rooms_x":8,"rooms_y":2}"#)
            .unwrap();
    let mut spec = crate::autobim::level_spec_for(&b.brief);
    let layout = |x: &floorplan::LevelSpec| floorplan::plan_level(x);
    let auto = layout(&spec).unwrap();
    assert!(
        auto.zones.iter().any(|z| z.mech_w == 4000.)
            && auto.zones.iter().any(|z| z.mech_w == 6000.)
    );
    assert!(auto.zones.iter().all(|z| z.cmh <= 18000.));
    for (name, area, ok) in [("사무실 S2",95.2,true),("사무실 S2",95.21,false),
                              ("사무실 N2",200.,true),("사무실 S99",50.,false)] {
        let b = brief::parse_brief_text(&serde_json::json!({"width_mm":80000,"depth_mm":50000,
            "rooms_x":8,"rooms_y":2,"room_limits":{"area_by_room_m2":{(name):area}}}).to_string());
        assert_eq!(b.is_ok(), ok, "{name}");
        if let Ok(rb) = b {
            assert!(layout(&crate::autobim::level_spec_for(&rb.brief)).is_ok());
        } else if let Err(e) = b {
            assert!(e.problems.iter().any(|s| s.contains(name) && (s.contains("누락") || s.contains("확대 불가"))));
        }
    }
    for (area, ok) in [(95.19, true), (95.2, true), (95.21, false)] {
        spec.engineering.0.insert(
            "room_limits".into(),
            serde_json::json!({"min_area_m2":area}),
        );
        assert_eq!(layout(&spec).is_ok(), ok);
    }
    for (width, ok) in [
        (4000., false),
        (5999.9, false),
        (6000., true),
        (6000.1, true),
        (7500.1, false),
    ] {
        spec.engineering.0.insert(
            "room_limits".into(),
            serde_json::json!({"mech_width_mm":width}),
        );
        let result = layout(&spec);
        assert_eq!(result.is_ok(), ok);
        if let Ok(p) = result {
            assert!(p.zones.iter().all(|z| z.mech_w == width));
        }
    }
}

// Each design is limited to floor(18000 / 550) = 32 diffusers. In the
// first two rows solve the sensible heat balance at 17,600 CMH, in the
// third solve width * depth * (0.72 * height) * 20 ACH = 17,600.
#[test]
fn recheck_plant_first_tenth_preserves_the_room() {
    for (usage, depth, height, density, area, width) in [
        ("datacenter", 12300., 3900., 400., 140., 4098.9_f32),
        ("office", 32000., 3900., 153., 381.25, 4085.9),
        ("cleanroom", 24500., 4200., 150., 290., 4122.3),
    ] {
        let mut input = serde_json::json!({"width_mm":16000,"depth_mm":depth,"floor_height_mm":height,"rooms_x":1,"rooms_y":1,
          "room_usage":usage, "budget_krw":null,"room_limits":{"min_area_m2":area}});
        if usage == "office" {
            input["usage_loads"] = serde_json::json!({"office":{"sensible":density}});
        }
        let plan = |v: &serde_json::Value| {
            let b = brief::parse_brief_text(&v.to_string()).map_err(|e| e.problems)?;
            floorplan::plan_level(&crate::autobim::level_spec_for(&b.brief))
        };
        let auto = plan(&input).unwrap();
        let zone = &auto.zones[0];
        close(zone.mech_w, width, 0.001);
        assert_eq!(auto.diffusers.len(), 32);
        assert_eq!(zone.cmh, 17600.);
        let room = auto.rooms.iter().find(|r| !r.mech).unwrap();
        assert!(room.required_cmh <= 17600. && room.required_cmh > 17599.);
        assert!(auto
            .notes
            .iter()
            .any(|n| n.contains("기둥") && n.contains("직전")));
        for (fixed, pass) in [(width - 0.1, false), (width, true), (width + 0.1, true)] {
            input["room_limits"]["mech_width_mm"] = fixed.into();
            let result = plan(&input);
            // A tenth above the office minimum also violates the area brief.
            assert_eq!(
                result.is_ok(),
                pass && !(usage == "office" && fixed > width),
                "{usage} {fixed}"
            );
            if let Ok(p) = result {
                close(p.zones[0].mech_w, fixed, 0.001);
            }
        }
        input["room_limits"] =
            serde_json::json!({"min_area_m2":(16000.-width as f64)*depth/1e6+0.01});
        assert!(plan(&input).is_err());
    }
}

fn recheck_serial(cuts: &[f32], link: &str, backwards: bool) -> (Project, [u64; 2]) {
    let mut p = Project::blank();
    equip(&mut p, 0., 0., EquipType::Chiller, "");
    let ids = [4000., 8000.].map(|x| equip(&mut p, x, 0., EquipType::Pump, ""));
    equip(&mut p, 12000., 0., EquipType::Ahu, "CHW=100LPM");
    let mut line = |x, y, note: &str| {
        let (a, b) = if backwards { (y, x) } else { (x, y) };
        review_line(&mut p, PipeSys::HwSupply, p2(a, 0.), p2(b, 0.), note);
    };
    line(500., 3500., "Q=100LPM");
    let mut x = 4500.;
    for &y in cuts.iter().chain([7500.].iter()) {
        line(x, y, link);
        x = y;
    }
    line(8500., 11500., "Q=100LPM");
    (p, ids)
}

#[test]
fn recheck_serial_pumps_same_duty_even_after_splits() {
    for cuts in [&[][..], &[6000.], &[5000., 7000.], &[4812., 5927., 6881.]] {
        for reverse in [false, true] {
            for (tag, want) in [
                ("Q=100LPM", "100.0"),
                ("Q=99LPM", "100.0"),
                ("Q=101LPM", "100.0"),
                ("Q=98.99LPM", ""),
                ("Q=101.01LPM", ""),
                ("Q=150LPM", ""),
                ("", ""),
                ("Q=100CMH", ""),
            ] {
                let (mut p, ids) = recheck_serial(cuts, tag, reverse);
                for _ in 0..2 {
                    let csv = export_tab_balancing_csv(&p);
                    let f = airflow::design_flow(&p);
                    for id in ids {
                        assert_eq!(csv_val(&csv, "E", id, "LPM"), want, "{cuts:?} {tag} {id}");
                        assert_eq!(csv_val(&csv, "E", id, "mAq"), "");
                        assert_eq!(f.contains_key(&id), !want.is_empty());
                        if !want.is_empty() {
                            assert_eq!(f[&id].value, 100.);
                            assert!(f[&id].source.contains("직렬"));
                        }
                    }
                    p.elements.reverse();
                }
            }
        }
    }
}

#[test]
fn recheck_serial_conflict_inside_the_link_and_disconnect() {
    let (mut p, ids) = recheck_serial(&[5000., 7000.], "Q=100LPM", false);
    p.get_mut(7).unwrap().note = "Q=150LPM".into();
    for cut in [false, true] {
        if cut {
            p.elements.retain(|e| e.id != 7);
        }
        let csv = export_tab_balancing_csv(&p);
        // A broken link cannot transfer the AHU duty upstream. The downstream
        // pump still has a separately tagged inlet and its own connected AHU.
        assert_eq!(csv_val(&csv,"E",ids[0],"LPM"),"");
        assert_eq!(csv_val(&csv,"E",ids[1],"LPM"),if cut {"100.0"}else{""});
        assert!(!csv.contains("직렬 펌프 동일 유량"));
    }
}

#[test]
fn recheck_parallel_header_requires_a_balanced_split() {
    for cuts in [&[][..], &[1000.], &[1000., 3000.], &[2000.]] {
        for (a, b, accept) in [
            (100., 100., false),
            (60., 40., true),
            (60., 39., true),
            (60., 38.99, false),
        ] {
            let mut p = Project::blank();
            let ids = [0., 4000.].map(|y| equip(&mut p, 0., y, EquipType::Pump, ""));
            let mut y = 0.;
            for &end in cuts.iter().chain([4000.].iter()) {
                let q = if end <= 2000. { a } else { b };
                review_line(
                    &mut p,
                    PipeSys::HwSupply,
                    p2(500., y),
                    p2(500., end),
                    &format!("Q={q}LPM"),
                );
                y = end;
            }
            review_line(
                &mut p,
                PipeSys::HwSupply,
                p2(500., 2000.),
                p2(9500., 2000.),
                "Q=100LPM",
            );
            equip(&mut p, 10000., 2000., EquipType::Ahu, "CHW=100LPM");
            for _ in 0..2 {
                let csv = export_tab_balancing_csv(&p);
                for (id, q) in ids.into_iter().zip([a, b]) {
                    let val = if accept && !cuts.is_empty() {
                        format!("{q:.1}")
                    } else {
                        String::new()
                    };
                    assert_eq!(csv_val(&csv, "E", id, "LPM"), val, "{a} {b} {cuts:?}");
                }
                p.elements.reverse();
            }
        }
    }
}

#[test]
fn recheck_clear_area_deducts_columns_only_inside_wall_faces() {
    // The ordinary room retains the existing centreline area contract.
    // 4,100 mm leaves (11.9 - .075 - .125)*(12.3 - .250)
    // - 2*.125^2 = 140.95375 m2 clear, 146.37 m2 between axes.
    for (width, minimum, ok) in [
        (Some(4100.), 140.95374, true),
        (Some(4100.), 140.95375, true),
        (Some(4100.), 140.95376, false),
        (None, 140.96699, true),
        (None, 140.967006, true),
        (None, 140.967007, false),
        (None, 140.96701, false),
        (None, 140.96702, false),
        (None, 145., false),
    ] {
        let mut input = serde_json::json!({"width_mm":16000,"depth_mm":12300,"rooms_x":1,"rooms_y":1,
            "floor_height_mm":3900,"room_usage":"datacenter","budget_krw":null,
            "room_limits":{"min_area_m2":145., "min_clear_area_m2":minimum}});
        if let Some(w) = width {
            input["room_limits"]["mech_width_mm"] = serde_json::json!(w);
        }
        let parsed = brief::parse_brief_text(&input.to_string());
        assert_eq!(parsed.is_ok(), ok, "{width:?} {minimum}");
        if let Err(e) = parsed {
            if width.is_none() && minimum < 140.96702 {
                assert!(e.problems.iter().any(|v| v.contains("공제 후 140.9670061")));
            }
            assert!(e
                .problems
                .iter()
                .any(|v| v.contains("기둥") && v.contains("확대 불가")));
        }
    }
}
