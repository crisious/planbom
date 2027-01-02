//! Independent examples for the 4B work order. The first set is also
//! compiled unchanged against the 4A snapshot, via the public report shapes.
use crate::{airflow, fabspool::*, hvacload, kestimate::*, mepeng, model::*, nfpc::*};
use serde_json::{json, Value};
fn near(a: f64, b: f64, t: f64) {
    assert!((a - b).abs() <= t, "{a} vs {b} +/- {t}")
}
fn pipe(p: &mut Project, a: P2, b: P2, d: f32, sys: PipeSys) -> u64 {
    p.add(
        0,
        Kind::Pipe {
            a,
            b,
            dia: d,
            sys,
            z: 2800.,
        },
    )
}
fn fire(p: &mut Project, a: P2, b: P2, d: f32) -> u64 {
    pipe(p, a, b, d, PipeSys::Fire)
}
fn head(p: &mut Project, x: f32, y: f32) -> u64 {
    p.add(0, Kind::Sprinkler { p: p2(x, y), z: 2800. })
}
fn inlet(d: f32) -> Project {
    let mut p = Project::blank();
    p.levels[0].elev = 0.;
    let stub = fire(&mut p, p2(0., 0.), p2(250., 0.), d);
    p.get_mut(stub).unwrap().note = "RISER 1F->2F FP END=A".into();
    p
}
fn line(d: f32, meters: f32, n: usize) -> Project {
    let mut p = inlet(d);
    fire(&mut p, p2(250., 0.), p2(meters * 1000., 0.), d);
    for i in 1..=n {
        head(&mut p, meters * 1000. * i as f32 / n as f32, 0.);
    }
    p
}
fn opt(p: &mut Project, key: &str, v: Value) {
    if p.run_table.rows.is_empty() {
        p.run_table.rows.push(serde_json::from_str("{}").unwrap());
    }
    p.run_table.rows[0].engineering.0.insert(key.into(), v);
}
fn report(p: &Project, ps: Option<f32>) -> Value {
    serde_json::to_value(evaluate_project_nfpc103(p, ps)).unwrap()
}
fn verdict<'a>(r: &'a Value, key: &str) -> &'a str {
    r["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["code"] == key)
        .unwrap()["verdict"]
        .as_str()
        .unwrap()
}
fn field(r: &Value, key: &str) -> f64 {
    r["critical_check"][key].as_f64().unwrap()
}
#[test]
fn f01_f05_14_unknown_pressure_source_and_cycle() {
    let mut p = Project::blank();
    fire(&mut p, p2(0., 0.), p2(4000., 0.), 40.);
    head(&mut p, 2000., 0.);
    let r = report(&p, None);
    assert!(r["source_supply_mpa"].is_null() && r["critical_check"]["end_pressure_mpa"].is_null());
    assert!(field(&r, "required_source_mpa") > 0.1);
    assert_eq!(verdict(&r, "NFPC_SOURCE"), "preliminary");
    for (a, b) in [
        (p2(0., 0.), p2(0., 4000.)),
        (p2(0., 4000.), p2(4000., 4000.)),
        (p2(4000., 4000.), p2(4000., 0.)),
    ] {
        fire(&mut p, a, b, 40.);
    }
    let r = report(&p, Some(0.4));
    assert_eq!(r["status"], "not_evaluable");
    assert!(r["critical_check"].is_null());
    let mut p = line(40., 4., 1);
    let id = head(&mut p, 2000., 2000.);
    let r = report(&p, None);
    assert_eq!(verdict(&r, "NFPC_UNREACHED"), "fail");
    assert!(r["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["code"] == "NFPC_UNREACHED" && v["element_ids"] == json!([id])));
}
#[test]
fn f03_13_side_and_main() {
    for n in [7, 8, 9] {
        let mut p = inlet(80.);
        fire(&mut p, p2(250., 0.), p2(3000., 0.), 80.);
        for sign in [-1., 1.] {
            fire(&mut p, p2(3000., 0.), p2(3000., sign * n as f32 * 1000.), 50.);
            for i in 1..=n {
                head(&mut p, 3000., sign * i as f32 * 1000.);
            }
        }
        let r = report(&p, None);
        assert_eq!(verdict(&r, "NFPC_HEADS_PER_SIDE"), if n > 8 { "fail" } else { "pass" });
        for e in &mut p.elements[..2] {
            if let Kind::Pipe { dia, .. } = &mut e.kind {
                *dia = 32.
            }
        }
        assert_eq!(verdict(&report(&p, None), "NFPC_CROSS_MAIN_DN"), "fail");
    }
}
#[test]
fn f04_03_flow_by_section_is_not_an_average() {
    let mut p = line(32., 10., 0);
    for x in [4000., 7000., 10000.] {
        head(&mut p, x, 0.);
    }
    for _ in 0..2 {
        let r = report(&p, Some(0.45));
        near(field(&r, "friction_pipe_mpa"), 0.03250, 0.00032);
        near(field(&r, "end_pressure_mpa"), 0.4175, 0.00032);
        p.elements.reverse();
    }
}
#[test]
fn f04_04_remote_diameter_and_split() {
    let mut p = line(50., 20., 0);
    fire(&mut p, p2(20000., 0.), p2(23000., 0.), 25.);
    head(&mut p, 23000., 0.);
    for i in 1..=6 {
        near(field(&report(&p, None), "friction_pipe_mpa"), 0.010634, 0.000106);
        fire(&mut p, p2(0., i as f32 * 2000.), p2(5000., i as f32 * 2000.), 150.);
    }
    let id = p.elements[1].id;
    if let Kind::Pipe { b, .. } = &mut p.get_mut(id).unwrap().kind {
        *b = p2(5000., 0.)
    }
    fire(&mut p, p2(5000., 0.), p2(20000., 0.), 50.);
    near(field(&report(&p, None), "friction_pipe_mpa"), 0.010634, 0.000106);
}
#[test]
fn f05_05_low_conditional_and_alarm() {
    let mut p = line(50., 40., 0);
    fire(&mut p, p2(40000., 0.), p2(43000., 0.), 150.);
    for i in 1..=10 {
        head(&mut p, 40000. + i as f32 * 300., 0.);
    }
    let low = report(&p, Some(0.25));
    assert_eq!(verdict(&low, "NFPC_PRESSURE_LOW"), "fail");
    let mid = report(&p, Some(0.40));
    assert_eq!(verdict(&mid, "NFPC_PRESSURE_LOW"), "preliminary");
    assert_eq!(mid["shortfall_expected"], true);
    let high = report(&p, Some(0.45));
    assert_eq!(high["shortfall_expected"], false);
    near(field(&high, "end_pressure_mpa"), 0.1317, 0.0004);
    opt(&mut p, "alarm_loss_mpa", json!(0.04));
    let valve = report(&p, Some(0.45));
    near(field(&valve, "end_pressure_mpa"), 0.0917, 0.0004);
    assert_eq!(valve["shortfall_expected"], true);
}
#[test]
fn f05_07_and_12_high_and_velocity() {
    for (ps, v) in [(1.25, "pass"), (1.5, "preliminary")] {
        assert_eq!(verdict(&report(&line(32., 10., 1), Some(ps)), "NFPC_PRESSURE_HIGH"), v)
    }
    for (d, n, v) in [(25., 3, "preliminary"), (32., 3, "not_applicable"), (25., 6, "fail")] {
        assert_eq!(verdict(&report(&line(d, 10., n), Some(0.8)), "NFPC_VELOCITY"), v)
    }
}
#[test]
fn f04_11_design_count() {
    for (levels, z, heads, occ, want) in [
        (10, 7900., 42, "other", 10),
        (11, 2700., 42, "other", 30),
        (10, 7999., 30, "other", 10),
        (10, 8000., 30, "other", 20),
        (10, 8001., 30, "other", 20),
        (1, 2700., 6, "factory", 6),
        (5, 2700., 24, "factory", 20),
        (1, 2700., 40, "mixed_retail", 30),
    ] {
        let mut p = Project::blank();
        p.levels.clear();
        for l in 0..levels {
            p.levels.push(Level {
                name: format!("{}F", l + 1),
                height: 8500.,
                elev: l as f32 * 8500.,
            });
            for _ in 0..heads {
                p.add(l, Kind::Sprinkler { p: p2(0., 0.), z });
            }
        }
        opt(&mut p, "fire_occupancy", json!(occ));
        assert_eq!(report(&p, None)["design_heads"], want)
    }
}
fn room(p: &mut Project, a: P2, b: P2, name: &str) -> u64 {
    p.add(
        0,
        Kind::Room {
            a,
            b,
            name: name.into(),
            num: "101".into(),
        },
    )
}
fn wall(p: &mut Project, a: P2, b: P2) -> u64 {
    p.add(
        0,
        Kind::Wall {
            a,
            b,
            t: 150.,
            h: 3800.,
            wt: WallType::Int200,
        },
    )
}
#[test]
fn f07_15_wall_and_16_distance() {
    let mut p = Project::blank();
    for x in [0., 1200., 2400.] {
        wall(&mut p, p2(x, 0.), p2(x, 3000.));
    }
    for y in [0., 3000.] {
        wall(&mut p, p2(0., y), p2(2400., y));
    }
    head(&mut p, 1350., 1500.);
    let fab = serde_json::to_value(analyze_fab_spools(&p)).unwrap();
    assert_eq!(fab["coverage"]["zones"][0]["covered_m2"], 0.);
    assert_eq!(fab["coverage"]["near_wall"].as_array().unwrap().len(), 1);
    for (x, y, want) in [
        (2900., 2900., "pass"),
        (3200., 3000., "preliminary"),
        (3400., 3200., "fail"),
    ] {
        let mut p = Project::blank();
        room(&mut p, p2(0., 0.), p2(x, y), "office");
        head(&mut p, x / 2., y / 2.);
        let status = |p: &Project| {
            serde_json::to_value(analyze_fab_spools(p)).unwrap()["coverage"]["zones"][0]["verdict"].clone()
        };
        assert_eq!(status(&p), want);
        opt(&mut p, "fire_resistant", json!(true));
        assert_eq!(status(&p), if x > 3200. { "fail" } else { "pass" });
    }
}
#[test]
fn f07_17_area_and_count() {
    let mut p = Project::blank();
    room(&mut p, p2(0., 0.), p2(8400., 8400.), "office");
    for x in [2100., 6300.] {
        for y in [2100., 6300.] {
            head(&mut p, x, y);
        }
    }
    let s = analyze_fab_spools(&p);
    assert_eq!(s.sprinkler_heads_needed, 9);
    assert_eq!(s.sprinkler_coverage_status, SprinklerCoverageStatus::NotCovered);
    let z = &serde_json::to_value(&s).unwrap()["coverage"]["zones"][0];
    near(
        z["covered_m2"].as_f64().unwrap() / 70.56,
        std::f64::consts::FRAC_PI_4,
        0.005,
    );
}
fn duct(p: &mut Project, a: P2, b: P2, z: f32) -> u64 {
    p.add(
        0,
        Kind::Duct {
            a,
            b,
            w: 500.,
            h: 300.,
            z,
            sys: DuctSys::Supply,
        },
    )
}
#[test]
fn f08_20_and_f04_08_office() {
    let b = crate::brief::parse_brief_text("{}").unwrap();
    let ans = crate::autobim::run_autonomous_bim_loop(&Project::blank(), &b, &Default::default(), None);
    let p = &ans.project;
    let r = report(p, None);
    let s = analyze_fab_spools(p);
    println!(
        "office {r} T={} L={}",
        s.seismic_braces_transverse, s.seismic_braces_longitudinal
    );
    assert_eq!((s.seismic_braces_transverse, s.seismic_braces_longitudinal), (4, 2));
    assert_eq!(
        (r["total_sprinklers"].as_u64(), r["design_heads"].as_u64()),
        (Some(66), Some(10))
    );
    assert_eq!(r["status"], "preliminary");
    assert_eq!(r["schedule_over_table"], json!([]));
}
#[test]
fn h06_16_17_and_f09_21_owned_fittings() {
    let mut p = Project::blank();
    pipe(&mut p, p2(0., 0.), p2(3000., 0.), 50., PipeSys::ColdWater);
    pipe(&mut p, p2(3000., 0.), p2(3000., 3000.), 50., PipeSys::Sanitary);
    pipe(&mut p, p2(0., 5000.), p2(10000., 5000.), 100., PipeSys::HwSupply);
    pipe(&mut p, p2(5000., 5000.), p2(5000., 8000.), 50., PipeSys::HwSupply);
    pipe(&mut p, p2(0., 11000.), p2(5000., 11000.), 50., PipeSys::HwReturn);
    pipe(&mut p, p2(5000., 11000.), p2(8000., 14000.), 50., PipeSys::HwReturn);
    let r = analyze_fab_spools(&p);
    assert_eq!(r.fittings_count, 2);
    assert!(r.pieces.iter().any(|x| x.kind == "티(T)" && x.spec == "100A x 50A"));
    assert!(r.pieces.iter().any(|x| x.kind == "엘보 45도" && x.spec == "50A"));
    let v = build_spool_iso_views(&p, &r);
    assert_eq!(v.iter().map(|x| x.fittings_summary.len()).sum::<usize>(), 2);
    assert_eq!(v[2].fittings_summary.len(), 1);
    assert_eq!(v[4].fittings_summary.len(), 1);
    let e = compute_korean_estimate(&p, &Default::default());
    assert!(!e.lines.iter().any(|l| l.code == "M-P-FIT"));
    assert_eq!(e.lines.iter().find(|l| l.code == "M-FB-P").unwrap().qty, 2.);
}
#[test]
fn f09_22_compartment_dampers() {
    let mut p = Project::blank();
    p.levels[0].elev = 0.;
    p.levels[1].elev = 3900.;
    duct(&mut p, p2(0., 0.), p2(10000., 0.), 3000.);
    for i in 1..=4 {
        let x = 2000. * i as f32;
        let id = wall(&mut p, p2(x, -1000.), p2(x, 1000.));
        if i == 4 {
            p.get_mut(id).unwrap().note = "FIRE_WALL=1".into()
        }
    }
    for l in 0..2 {
        let id = p.add(
            l,
            Kind::Duct {
                a: p2(0., 0.),
                b: p2(-250., 0.),
                w: 500.,
                h: 300.,
                z: 3000.,
                sys: DuctSys::Supply,
            },
        );
        p.get_mut(id).unwrap().note = "RISER 1F->2F SA END=B".into();
    }
    let r = analyze_fab_spools(&p);
    assert_eq!(r.fire_dampers_fd, 2);
    assert_eq!(serde_json::to_value(r).unwrap()["unconfirmed_walls"], 3);
}
#[test]
fn h08_10_11_fixture_and_stack() {
    let mut p = Project::blank();
    let id = room(&mut p, p2(0., 0.), p2(3000., 3000.), "화장실");
    p.get_mut(id).unwrap().note = "WC=1 UR=1 LAV=1 FV=1".into();
    let v = serde_json::to_value(evaluate_project_sanitary_units(&p)).unwrap();
    assert_eq!(v["basis"], "entered");
    assert_eq!(v["total_drain_dfu"], 9.);
    assert_eq!(v["recommended_drain_stack_dn_mm"], 80.);
    for (fu, fv, want) in [
        (10., true, 102.2),
        (17., true, 123.4),
        (34., true, 165.),
        (12., false, 60.6),
        (1000., true, 787.3),
        (1000., false, 787.3),
    ] {
        near(
            serde_json::to_value(hunter_fu_to_lpm(fu, fv))
                .unwrap()
                .as_f64()
                .unwrap(),
            want,
            0.1,
        )
    }
    for (dfu, dn) in [(22., 80.), (600., 150.), (1000., 200.)] {
        assert_eq!(
            size_sanitary_from_units(10., dfu, false).recommended_drain_stack_dn_mm,
            Some(dn)
        )
    }
}
#[test]
fn h09_13_fire_insulation_mixed_and_price() {
    let mut p = Project::blank();
    let id = fire(&mut p, p2(0., 0.), p2(10000., 0.), 100.);
    let a = compute_korean_estimate(&p, &Default::default());
    near(a.insul_area_m2, 0., 1e-8);
    near(a.paint_area_m2, 3.591, 0.001);
    let mass = hvacload::compute_embodied_carbon(&p)
        .rows
        .into_iter()
        .find(|r| r.element_id == id)
        .unwrap()
        .mass_kg;
    near(mass as f64, 121.8, 0.1);
    duct(&mut p, p2(0., 2000.), p2(12000., 2000.), 3000.);
    let b = compute_korean_estimate(&p, &Default::default());
    opt(&mut p, "seismic_nonfire", json!(true));
    let c = compute_korean_estimate(&p, &Default::default());
    assert_eq!(c.summary.direct_material - b.summary.direct_material, 90000.);
    opt(&mut p, "fire_insulation", json!(true));
    let d = compute_korean_estimate(&p, &Default::default());
    near(
        d.insul_area_m2 - c.insul_area_m2,
        std::f64::consts::PI * (0.1143 + 0.002 * EstimateConfig::default().insul_t_mm as f64) * 10.,
        1e-6,
    )
}
#[test]
fn h09_14_15_duct_and_vertical_mass() {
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
    for i in 0..2 {
        p.add(
            0,
            Kind::Pipe {
                a: p2(i as f32 * 5000., 2000.),
                b: p2((i + 1) as f32 * 5000., 2000.),
                dia: 65.,
                sys: PipeSys::HwSupply,
                z: 3000. + i as f32 * 1000.,
            },
        );
    }
    let c = hvacload::compute_embodied_carbon(&p);
    let kg = |t: &str| c.rows.iter().filter(|r| r.trade == t).map(|r| r.mass_kg as f64).sum();
    near(kg("HVAC"), 200.96, 0.01);
    near(kg("Piping"), 11. * 6.54, 0.04)
}
fn equipment(p: &mut Project, x: f32, y: f32, h: f32, et: EquipType) -> u64 {
    p.add(
        0,
        Kind::Equip {
            et,
            p: p2(x, y),
            w: 500.,
            d: 500.,
            h,
            rot: 0.,
            name: "TEST".into(),
        },
    )
}
#[test]
fn h07_18_round_trip_and_missing() {
    let mut p = Project::blank();
    let a = pipe(&mut p, p2(0., 0.), p2(20000., 0.), 65., PipeSys::HwSupply);
    let b = pipe(&mut p, p2(0., 200.), p2(20000., 200.), 65., PipeSys::HwReturn);
    for id in [a, b] {
        p.get_mut(id).unwrap().note = "Q=131.9LPM".into();
    }
    equipment(&mut p, 0., 100., 2800., EquipType::Pump);
    equipment(&mut p, 20000., 100., 2800., EquipType::Ahu);
    let r = mepeng::analyze_critical_index_runs(&p, &Default::default());
    assert_eq!(r.index_runs.len(), 1, "{r:?}");
    near(r.index_runs[0].required_tdh_m as f64, 4.61, 0.02);
    p.get_mut(b).unwrap().note.clear();
    let r = mepeng::analyze_critical_index_runs(&p, &Default::default());
    assert!(r.index_runs.is_empty());
    assert!(serde_json::to_value(r).unwrap()["max_tdh_m"].is_null())
}
#[test]
fn h07_19_esp_follows_tee() {
    let mut p = Project::blank();
    equipment(&mut p, 0., 0., 2800., EquipType::Ahu);
    duct(&mut p, p2(0., 0.), p2(10000., 0.), 2950.);
    duct(&mut p, p2(5000., 0.), p2(5000., 8000.), 2950.);
    for (pt, q) in [(p2(5000., 8000.), 1200.), (p2(10000., 0.), 600.)] {
        p.add(
            0,
            Kind::Terminal {
                p: pt,
                size: 500.,
                flow: q,
                z: 2800.,
                sys: DuctSys::Supply,
            },
        );
    }
    let r = airflow::analyze_duct_esp_and_nc(&p);
    near(r.total_length_m as f64, 13., 0.001);
    assert_eq!(r.critical_path_ids.len(), 2);
    near(
        r.fitting_dynamic_pa as f64,
        0.35 * 1.204 * 0.5 * (1200f64 / 3600. / 0.15).powi(2),
        0.001,
    )
}

#[test]
fn f04_02_06_hydraulics_and_equivalents() {
    near(hw_loss_mpa(80., 27.5, 1.), 0.0027954, 0.000013);
    near(hw_loss_mpa(2000., 105., 1.), 0.00158, 0.000015);
    for sign in [-1., 1.] {
        near(
            static_pressure_mpa(3000., 3000. + 42900. * sign),
            sign as f64 * 0.420705,
            0.000002,
        );
    }
    for (dn, el, tee) in [
        (25., 0.71, 1.78),
        (32., 1.07, 2.14),
        (40., 1.40, 2.81),
        (50., 1.62, 3.25),
        (65., 2.91, 5.83),
        (80., 2.58, 5.52),
        (90., 2.92, 6.20),
        (100., 3.52, 7.03),
        (125., 3.93, 8.19),
        (150., 4.46, 9.57),
    ] {
        near(equivalent_m(dn, false).unwrap(), el, 0.02);
        near(equivalent_m(dn, true).unwrap(), tee, 0.02);
    }
    assert!(equivalent_m(37., true).is_none());
}

#[test]
fn f05_at_both_pressure_bounds() {
    let p = line(25., 10., 1);
    let v = report(&p, None);
    let lower = field(&v, "optimistic_required_mpa");
    let needed = field(&v, "required_source_mpa");
    let upper = 1.2 + hw_loss_mpa(80. * 12f64.sqrt(), 27.5, 10.);
    for change in [-0.000001, 0.000001] {
        let a = report(&p, Some((lower + change) as f32));
        assert_eq!(verdict(&a, "NFPC_PRESSURE_LOW") == "fail", change < 0.);
        let b = report(&p, Some((needed + change) as f32));
        assert_eq!(b["shortfall_expected"], change < 0.);
        let c = report(&p, Some((upper + change) as f32));
        assert_eq!(verdict(&c, "NFPC_PRESSURE_HIGH") == "preliminary", change > 0.);
    }
}

#[test]
fn f07_exact_radii() {
    for r in [2099., 2100., 2101., 2299., 2300., 2301.] {
        let mut p = Project::blank();
        let h = p2(0.6 * r, 0.8 * r);
        room(&mut p, p2(0., 0.), h * 2., "office");
        head(&mut p, h.x, h.y);
        let verdict = |p: &Project| crate::coverage::sprinkler_coverage(p).zones[0].verdict.clone();
        assert_eq!(
            verdict(&p),
            if r <= 2100. {
                "pass"
            } else if r <= 2300. {
                "preliminary"
            } else {
                "fail"
            },
            "{r}"
        );
        for on in [true, false] {
            opt(&mut p, "fire_resistant", json!(on));
            assert_eq!(
                verdict(&p),
                if r <= if on { 2300. } else { 2100. } {
                    "pass"
                } else {
                    "fail"
                },
                "{r}"
            );
        }
    }
}

#[test]
fn f08_18_19_lower_bounds() {
    for (length, t, l) in [
        (5900, 1, 1),
        (5999, 1, 1),
        (6000, 2, 1),
        (6001, 2, 1),
        (15599, 2, 1),
        (15600, 2, 1),
        (15601, 3, 1),
        (15700, 3, 1),
        (23999, 3, 1),
        (24000, 3, 1),
        (24001, 3, 2),
        (24100, 3, 2),
        (30000, 4, 2),
        (100000, 10, 5),
    ] {
        assert_eq!(brace_counts(length as f64, false, false, false), (t, l, 0), "{length}");
    }
    for (length, count) in [
        (999, 0),
        (1000, 0),
        (1001, 1),
        (7800, 1),
        (7999, 1),
        (8000, 1),
        (8001, 2),
        (8100, 2),
    ] {
        assert_eq!(brace_counts(length as f64, false, false, true), (0, 0, count));
    }
    for length in [1199., 1200., 1201.] {
        let n = usize::from(length > 1200.);
        assert_eq!(brace_counts(length, false, true, false), (n, n, 0));
    }
    for length in [3699., 3700., 3701.] {
        for dn in [32., 50., 65., 80.] {
            let p = line(dn, length / 1000., 1);
            let s = analyze_fab_spools(&p);
            assert_eq!(
                (s.seismic_braces_transverse, s.seismic_braces_longitudinal),
                (usize::from(length >= 3700. && dn >= 65.), 0),
                "{:?}",
                s.brace_runs
            );
        }
    }
}

#[test]
fn h08_12_limits_and_bore() {
    use crate::mepeng::PipeMaterial::*;
    for (v, b) in [(false, 1.), (true, 5.)] {
        for x in [b - 0.01, b, b + 0.01, 4999.99, 5000., 5000.01] {
            assert_eq!(hunter_fu_to_lpm(x, v).is_some(), x >= b && x <= 5000.);
        }
    }
    assert_eq!(supply_dn(123.4, Steel), Some(40.));
    assert_eq!(supply_dn(123.4, Stainless), Some(50.));
}

#[test]
fn f01_real_cleanroom_cycle() {
    let b = crate::brief::parse_brief_text(r#"{"preset":"cleanroom"}"#).unwrap();
    let ans = crate::autobim::run_autonomous_bim_loop(&Project::blank(), &b, &Default::default(), None);
    let p = &ans.project;
    let g = crate::mepnet::pipe_graph(p, crate::mepnet::RunClass::Pipe(PipeSys::Fire));
    let w = g.walk(g.fire_roots(p));
    let mut cycles = 0;
    for (k, e) in g.edges.iter().enumerate() {
        let [a, b] = e.ends;
        if w.parent[a] != Some((b, k)) && w.parent[b] != Some((a, k)) && w.origin[a].is_some() {
            cycles += 1;
            println!(
                "extra edge #{}, {:?} - {:?}, incidence {:?} {:?}",
                e.id,
                g.nodes[a],
                g.nodes[b],
                g.adj[a].iter().map(|t| g.edges[t.1].id).collect::<Vec<_>>(),
                g.adj[b].iter().map(|t| g.edges[t.1].id).collect::<Vec<_>>()
            );
        }
    }
    println!(
        "vertices {} edges {} unreachable {} discarded {}",
        g.nodes.len(),
        g.edges.len(),
        g.nodes.len() - w.order.len(),
        g.discarded
    );
    assert!(cycles > 0);
    let r = report(p, None);
    assert_eq!(r["status"], "not_evaluable");
    assert!(r["critical_check"].is_null());
}

#[test]
fn h09_exact_four_corners() {
    let mut p = Project::blank();
    duct(&mut p, p2(0., 0.), p2(10000., 0.), 3000.);
    let est = compute_korean_estimate(&p, &Default::default());
    near(est.insul_area_m2, 2. * (0.55 + 0.35) * 10., 1e-8);
    near(est.insul_vol_m3, (0.55 * 0.35 - 0.50 * 0.30) * 10., 1e-8);
    let carbon = hvacload::compute_embodied_carbon(&p);
    near(carbon.insulation_co2e_kg as f64, 0.425 * 50. * 1.55, 0.0001);
}

#[test]
fn f08_large_spool_response_both_modes() {
    let mut p = Project::blank();
    for i in 0..380 {
        let y = 1200. * i as f32;
        duct(&mut p, p2(0., y), p2(10000., y), 3000.);
    }
    let mut server = crate::mcp::McpServer::new(p);
    for full in [false, true] {
        let req = json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{
            "name":"analyze_fab_spools","arguments":{"inline":full}
        }});
        let out = server.handle_json_str(&req.to_string()).unwrap();
        assert_eq!(out["result"]["isError"], false);
        assert_eq!(out.to_string().chars().count() > 50_000, full);
        let v: Value = serde_json::from_str(out["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(v["nonfire_runs"], 380);
        if full {
            assert_eq!(v["brace_runs"].as_array().unwrap().len(), 380);
            assert_eq!(v["csv"].as_str().unwrap().len() as u64, v["csv_bytes"].as_u64().unwrap());
        } else {
            assert_eq!(v["details_omitted"], true);
            assert_eq!(v["brace_run_count"], 380);
            assert!(v["hint"].as_str().unwrap().contains("inline:true"));
        }
    }
}

// A translated four-head layout has its worst point at the bisector crossing,
// even when every sample used for the *area* lies within the coverage radius.
fn coverage_quad(dx: f32, a: f32, resistant: bool) -> Project {
    let mut p = Project::blank();
    let corners = [p2(0., 0.), p2(5600., 0.), p2(5600., 5600.), p2(0., 5600.)];
    for k in 0..4 {
        wall(&mut p, corners[k], corners[(k + 1) % 4]);
    }
    room(&mut p, corners[0], corners[2], "office");
    opt(&mut p, "fire_resistant", json!(resistant));
    // As in a brief with fire piping: BIMCHECK then scores COVERAGE instead
    // of reporting it excluded by the brief.
    p.run_table.rows[0].include_pipe = true;
    for x in [2800. + dx - a, 2800. + dx + a] {
        for y in [2800. - a, 2800. + a] {
            head(&mut p, x, y);
        }
    }
    p
}

#[test]
fn f07_peak_interior_translation_and_reversal() {
    let mut wrong = vec![];
    let shifts = [0., 1., 5., 10., 15., 20., 30., 40.];
    let cases = shifts.map(|dx| (dx, 1490., false));
    for (dx, a, resistant) in cases.into_iter().chain([
        (0., 1490., true),
        (15., 1490., true),
        (15.21739, 1490., false),
        (15.21739, 1484., false),
        (15.21739, 1500., false),
    ]) {
        let mut p = coverage_quad(dx, a, resistant);
        for _ in 0..2 {
            let f = analyze_fab_spools(&p);
            let z = &f.coverage.zones[0];
            let expected = 2f64.sqrt() * a as f64;
            let gap = expected > if resistant { 2300. } else { 2100. };
            if z.verdict != if gap { "fail" } else { "pass" }
                || (z.max_mm.unwrap() as f64 - expected).abs() > 0.001
                || z.farthest.dist(p2(2800. + dx, 2800.)) > 0.001
                || z.gap != gap.then_some(z.farthest)
                || f.uncovered_zones != usize::from(gap)
            {
                wrong.push((dx, a, resistant, z.clone()));
            }
            p.elements.reverse();
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn f07_peak_boundary_between_collinear_heads() {
    let mut p = Project::blank();
    room(&mut p, p2(0., 0.), p2(7600., 1000.), "office");
    opt(&mut p, "fire_resistant", json!(false));
    for x in [1774.323, 5856.323, 5856.323] {
        head(&mut p, x, 500.);
    }
    let f = analyze_fab_spools(&p);
    let z = &f.coverage.zones[0];
    assert_eq!(z.verdict, "fail");
    near(z.max_mm.unwrap() as f64, 2041f64.hypot(500.), 0.001);
    near(z.farthest.x as f64, 3815.323, 0.001);
    assert!(z.farthest.y == 0. || z.farthest.y == 1000.);
    assert_eq!(z.heads, 3);
    assert_eq!(f.coverage.fallback, vec![0]);
}

#[test]
fn f07_peak_gap_not_hidden_by_area_score() {
    let p = coverage_quad(15., 1490., false);
    let f = analyze_fab_spools(&p);
    let z = &f.coverage.zones[0];
    near(z.covered_m2 / z.area_m2, 1., 1e-6);
    assert_eq!(f.sprinkler_coverage_status, SprinklerCoverageStatus::NotCovered);
    let card = crate::bimcheck::evaluate_bim_gates(&p, &Default::default());
    let v = crate::bimcheck::scorecard_value(&card);
    let d = v["defects"].as_array().unwrap().iter().find(|d| d["code"] == "SPRINKLER_COVERAGE_GAP").unwrap();
    let preview = crate::planscript::preview_script(&p, 0, "BIMCHECK;SPOOL");
    assert_eq!(preview.ok_count, 2);
    for line in preview.outcomes {
        assert!(line.warn && line.message.contains("2107.178"), "{}", line.message);
    }
    for text in [f.coverage_note, d.to_string()] {
        assert!(text.contains("2107.178") && text.contains("2815") && text.contains("2800"), "{text}");
    }
}

#[test]
fn f07_peak_diagonal_outline_is_not_a_proven_pass() {
    let mut p = Project::blank();
    for (a, b) in [(p2(0., 0.), p2(1500., 0.)), (p2(1500., 0.), p2(0., 1500.)), (p2(0., 1500.), p2(0., 0.))] {
        wall(&mut p, a, b);
    }
    room(&mut p, p2(0., 0.), p2(1500., 1500.), "office");
    head(&mut p, 500., 500.);
    let f = analyze_fab_spools(&p);
    assert!(f.coverage.diagonal);
    assert!(!f.coverage.zones.is_empty());
    assert!(f.coverage.zones.iter().all(|z| z.verdict == "needs_review"));
    assert_eq!(f.sprinkler_coverage_status, SprinklerCoverageStatus::NeedsReview);
}

#[test]
fn f07_peak_threshold_at_adjacent_model_coordinates() {
    for (resistant, x, y) in [(false, 1260f32, 1680.), (true, 1380., 1840.)] {
        for end in [(2. * x).next_down(), 2. * x, (2. * x).next_up()] {
            let mut p = Project::blank();
            room(&mut p, p2(0., 0.), p2(end, 2. * y), "office");
            opt(&mut p, "fire_resistant", json!(resistant));
            head(&mut p, x, y);
            let c = crate::coverage::sprinkler_coverage(&p);
            let z = &c.zones[0];
            let d = (x.max(end - x) as f64).hypot(y as f64);
            near(z.max_mm.unwrap() as f64, d, 1e-9);
            assert_eq!(z.verdict, if end > 2. * x { "fail" } else { "pass" });
            assert_eq!(z.gap.is_some(), end > 2. * x);
        }
    }
}

#[test]
fn f07_peak_concave_room_and_absent_heads() {
    let mut p = Project::blank();
    let a = [p2(0., 0.), p2(4000., 0.), p2(4000., 1000.), p2(1000., 1000.), p2(1000., 4000.), p2(0., 4000.)];
    for i in 0..a.len() {
        wall(&mut p, a[i], a[(i + 1) % a.len()]);
    }
    let empty = analyze_fab_spools(&p);
    assert_eq!(empty.sprinkler_coverage_status, SprinklerCoverageStatus::NotApplicable);
    assert!(empty.coverage.zones[0].max_mm.is_none());
    head(&mut p, 500., 500.);
    let c = crate::coverage::sprinkler_coverage(&p);
    assert_eq!(c.zones.len(), 1);
    near(c.zones[0].area_m2, 7., 1e-9);
    near(c.zones[0].max_mm.unwrap() as f64, 3500f64.hypot(500.), 1e-9);
    assert_eq!(c.zones[0].farthest, p2(0., 4000.));
}

#[test]
fn f07_peak_dense_rectangular_array() {
    let mut p = Project::blank();
    room(&mut p, p2(-500., -100.), p2(9500., 7900.), "office");
    for i in 0..5 {
        for k in 0..4 {
            head(&mut p, 500. + 2000. * i as f32, 900. + 2000. * k as f32);
        }
    }
    let c = crate::coverage::sprinkler_coverage(&p);
    near(c.zones[0].max_mm.unwrap() as f64, 1000f64.hypot(1000.), 1e-9);
    assert_eq!(c.zones[0].verdict, "pass");
}

#[test]
fn f07_peak_undeclared_resistance_stays_not_covered() {
    // 2100 < sqrt(2) * 1550 = 2192.031 <= 2300 without a fire-resistance input.
    let mut p = Project::blank();
    let corners = [p2(0., 0.), p2(5600., 0.), p2(5600., 5600.), p2(0., 5600.)];
    for k in 0..4 {
        wall(&mut p, corners[k], corners[(k + 1) % 4]);
    }
    for x in [1250., 4350.] {
        for y in [1250., 4350.] {
            head(&mut p, x, y);
        }
    }
    let f = analyze_fab_spools(&p);
    let z = &f.coverage.zones[0];
    assert_eq!(z.verdict, "preliminary");
    near(z.max_mm.unwrap(), 2f64.sqrt() * 1550., 1e-6);
    assert_eq!(f.sprinkler_coverage_status, SprinklerCoverageStatus::NotCovered);
    assert!(f.coverage_note.contains("내화구조 확인 필요 최대 거리 2192.031 mm 위치 (2800.000, 2800.000)"), "{}", f.coverage_note);
}

/// The 50-storey model of `many_runs_score_quickly`, scored the same way, with the
/// time spent in the exact farthest-point search reported separately.
#[test]
#[ignore]
fn f07_peak_cost_on_50_storeys() {
    use crate::autobim::{run_autonomous_bim_loop, AutoBimConfig, RunRecord};
    let mut p = Project::blank();
    let mut rec: Option<RunRecord> = None;
    for l in 0..50 {
        let s = if l == 0 { r#"{"budget_krw":250000000}"#.to_string() } else { format!(r#"{{"level":{l},"budget_krw":250000000}}"#) };
        let mut r = crate::brief::parse_brief_bytes(s.as_bytes()).unwrap();
        if rec.is_some() {
            r.base = Some(crate::brief::BriefBase::Current);
        }
        let cfg = AutoBimConfig { offline_mode: true, ..AutoBimConfig::default() };
        let res = run_autonomous_bim_loop(&p, &r, &cfg, None);
        assert!(res.built);
        rec = Some(RunRecord::of(&res, None, &Default::default()).finish());
        p = res.project;
    }
    let rec = rec.unwrap();
    p.name.push('x');
    let order = std::sync::atomic::Ordering::Relaxed;
    for round in 0..3 {
        crate::coverage::PEAK_NANOS.store(0, order);
        let t0 = std::time::Instant::now();
        let _card = rec.card_for(&p);
        let card_s = t0.elapsed().as_secs_f64();
        let in_card = crate::coverage::PEAK_NANOS.swap(0, order) as f64 * 1e-9;
        let t1 = std::time::Instant::now();
        let c = crate::coverage::sprinkler_coverage(&p);
        let cov_s = t1.elapsed().as_secs_f64();
        let peak_s = crate::coverage::PEAK_NANOS.swap(0, order) as f64 * 1e-9;
        let heads: usize = c.zones.iter().map(|z| z.heads).sum();
        eprintln!(
            "round {round}: card {card_s:.6} s (peak search {in_card:.6} s); one coverage pass {cov_s:.6} s, peak search {peak_s:.6} s; zones {} heads {heads}",
            c.zones.len()
        );
    }
}

/// The studio's command line and its MCP bridge on the opened model, then the
/// same after saving and opening the file again: one verdict, distance and spot.
#[test]
fn f07_peak_same_gap_in_studio_commands_bridge_and_reopen() {
    let cc = eframe::CreationContext::_new_kittest(eframe::egui::Context::default());
    let mut app = crate::app::App::new(&cc, Some("x.png".into()), None, None);
    app.replace_project(coverage_quad(15.21739, 1490., false), None);
    let dir = std::env::temp_dir().join(format!("f07-reopen-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("shift.planbom");
    let ask = |app: &mut crate::app::App, tool: &str, args: Value| -> Value {
        let raw = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }).to_string();
        let v: Value = serde_json::from_str(&app.bridge_request(&raw).unwrap()).unwrap();
        let text = v["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string();
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    };
    let mut seen = vec![];
    for round in 0..2 {
        // SPOOL also offers its CSV in a save dialog, so the command line's
        // preview of it gives the line here.
        let r = crate::planscript::apply_script(&mut app, "BIMCHECK", crate::planscript::EchoSource::User, "test");
        assert_eq!(r.err_count, 0);
        let spool_line = crate::planscript::preview_script(&app.proj, 0, "SPOOL");
        assert_eq!(spool_line.ok_count, 1);
        for line in r.outcomes.iter().chain(&spool_line.outcomes) {
            assert!(line.warn && line.message.contains("2107.178"), "{round}: {}", line.message);
        }
        let gates = ask(&mut app, "evaluate_bim_gates", json!({}));
        let gap: Vec<&Value> = gates["defects"].as_array().unwrap().iter().filter(|d| d["code"] == "SPRINKLER_COVERAGE_GAP").collect();
        assert_eq!(gap.len(), 1, "{gates}");
        let spool = ask(&mut app, "analyze_fab_spools", json!({ "inline": true }));
        assert_eq!(spool["sprinkler_coverage_status"], "not_covered", "{spool}");
        let z = &spool["coverage"]["zones"][0];
        near(z["max_mm"].as_f64().unwrap(), 2f64.sqrt() * 1490., 1e-6);
        assert_eq!(z["verdict"], "fail");
        let at = &gap[0]["position_mm"];
        near(at[0].as_f64().unwrap(), z["farthest"]["x"].as_f64().unwrap(), 1e-9);
        near(at[1].as_f64().unwrap(), z["farthest"]["y"].as_f64().unwrap(), 1e-9);
        near(at[0].as_f64().unwrap(), 2815.21739, 1e-3);
        near(at[1].as_f64().unwrap(), 2800., 1e-3);
        assert!(gap[0]["message"].as_str().unwrap().contains("2107.178"), "{}", gap[0]["message"]);
        seen.push((at.clone(), gap[0]["message"].clone(), z["farthest"].clone(), spool["coverage_note"].clone()));
        if round == 0 {
            let saved = ask(&mut app, "save_project", json!({ "path": file.to_string_lossy() }));
            assert!(file.exists(), "{saved}");
            let loaded = ask(&mut app, "load_project", json!({ "path": file.to_string_lossy() }));
            assert_eq!(loaded["ok"], true, "{loaded}");
        }
    }
    assert_eq!(seen[0], seen[1]);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------
// Why and where a level is left for review (F7 review, counterexamples 1 and 2)

fn put(p: &mut Project, level: usize, kind: Kind) -> u64 {
    while p.levels.len() <= level {
        let n = p.levels.len();
        p.levels.push(Level { name: format!("{}층", n + 1), elev: 4000. * n as f32, height: 4000. });
    }
    p.add(level, kind)
}
fn level_wall(p: &mut Project, level: usize, a: P2, b: P2) -> u64 {
    put(p, level, Kind::Wall { a, b, t: 150., h: 3800., wt: WallType::Int200 })
}
fn level_room(p: &mut Project, level: usize, a: P2, b: P2) -> u64 {
    put(p, level, Kind::Room { a, b, name: "office".into(), num: "101".into() })
}
fn level_head(p: &mut Project, level: usize, x: f32, y: f32) -> u64 {
    put(p, level, Kind::Sprinkler { p: p2(x, y), z: 2800. })
}
/// A closed 5.6 m room with four heads (farthest 1979.899 mm).
fn closed_room(p: &mut Project, level: usize) {
    let c = [p2(0., 0.), p2(5600., 0.), p2(5600., 5600.), p2(0., 5600.)];
    for k in 0..4 {
        level_wall(p, level, c[k], c[(k + 1) % 4]);
    }
    level_room(p, level, c[0], c[2]);
    for x in [1400., 4200.] {
        for y in [1400., 4200.] {
            level_head(p, level, x, y);
        }
    }
}
/// 1,500 short wall pieces outside the room: a compressed wall grid of 4.5 million cells.
fn many_stubs(p: &mut Project, level: usize) {
    for i in 0..1500 {
        let (x, y) = (10000. + 7. * i as f32, 10000. + 7. * i as f32);
        level_wall(p, level, p2(x, y), p2(x + 3., y));
    }
}
/// A triangle room bounded by the slanted wall 10000,0 -> 8000,2000, one head inside.
fn slanted_room(p: &mut Project, level: usize) -> u64 {
    level_wall(p, level, p2(8000., 0.), p2(10000., 0.));
    let slant = level_wall(p, level, p2(10000., 0.), p2(8000., 2000.));
    level_wall(p, level, p2(8000., 2000.), p2(8000., 0.));
    level_head(p, level, 8600., 600.);
    slant
}
fn coverage_defects(p: &Project) -> Vec<Value> {
    let card = crate::bimcheck::evaluate_bim_gates(p, &Default::default());
    let v = crate::bimcheck::scorecard_value(&card);
    v["defects"].as_array().unwrap().iter().filter(|d| d["code"] == "SPRINKLER_COVERAGE_GAP").cloned().collect()
}
/// The BIMCHECK line, the spool note and the delivery report give the same reason.
fn same_reason_everywhere(p: &Project, phrase: &str) {
    let spool = analyze_fab_spools(p);
    assert!(spool.coverage_note.contains(phrase), "spool: {}", spool.coverage_note);
    let csv = crate::fabspool::export_spool_schedule_csv(p);
    assert!(csv.contains(phrase), "spool csv");
    let line = crate::planscript::preview_script(p, 0, "BIMCHECK");
    assert!(line.outcomes[0].warn && line.outcomes[0].message.contains(phrase), "BIMCHECK: {}", line.outcomes[0].message);
    let defects = coverage_defects(p);
    assert!(defects.iter().any(|d| d["message"].as_str().unwrap().contains(phrase)), "{defects:?}");
}

#[test]
fn f07_review_grid_limit_names_the_real_reason() {
    let mut p = Project::blank();
    closed_room(&mut p, 0);
    many_stubs(&mut p, 0);
    let f = analyze_fab_spools(&p);
    assert_eq!(f.sprinkler_coverage_status, SprinklerCoverageStatus::NeedsReview);
    assert!(f.coverage.fallback.is_empty(), "the walls are closed: {:?}", f.coverage.fallback);
    assert!(!f.coverage_note.contains(SPRINKLER_OUTSIDE_ROOMS_NOTE), "{}", f.coverage_note);
    for phrase in ["평면이 복잡해", "자동으로 확인하지 못함", "2,000,000칸", "이 층 구획 전체"] {
        same_reason_everywhere(&p, phrase);
    }
    let v = serde_json::to_value(&f.coverage).unwrap();
    assert_eq!(v["reviews"][0]["kind"], "grid_limit", "{}", v["reviews"]);
    // no spot of the room is offered as the problem
    for d in coverage_defects(&p) {
        assert!(d["position_mm"].is_null(), "{d}");
    }
}

#[test]
fn f07_review_slanted_wall_beside_a_plain_room() {
    let mut p = Project::blank();
    closed_room(&mut p, 0);
    let slant = slanted_room(&mut p, 0);
    let defects = coverage_defects(&p);
    assert_eq!(defects.len(), 1, "{defects:?}");
    let d = &defects[0];
    assert_eq!(d["element_ids"], json!([slant]), "{d}");
    assert_eq!(d["position_mm"], json!([9000., 1000.]), "{d}");
    for phrase in [format!("#{slant}"), "(10000.0, 0.0)→(8000.0, 2000.0)".into(), "이 층 구획 전체".into(), "점검하지 못했을 수 있음".into(), "구획에 들지 않은 헤드 1개".into()] {
        same_reason_everywhere(&p, &phrase);
    }
    // the plain room's farthest point is not the problem spot
    let f = analyze_fab_spools(&p);
    assert_eq!(f.sprinkler_coverage_status, SprinklerCoverageStatus::NeedsReview);
    assert!(!f.coverage_note.contains("구획 경계 확인 필요 최대 거리"), "{}", f.coverage_note);
}

#[test]
fn f07_review_slanted_room_alone_is_not_called_open() {
    let mut p = Project::blank();
    let slant = slanted_room(&mut p, 0);
    level_room(&mut p, 0, p2(8000., 0.), p2(10000., 2000.));
    let f = analyze_fab_spools(&p);
    assert!(f.coverage.fallback.is_empty(), "{:?}", f.coverage.fallback);
    assert!(!f.coverage_note.contains(SPRINKLER_OUTSIDE_ROOMS_NOTE), "{}", f.coverage_note);
    assert_ne!(f.sprinkler_coverage_status, SprinklerCoverageStatus::RoughCheckNoGapFound);
    same_reason_everywhere(&p, &format!("#{slant}"));
    same_reason_everywhere(&p, "점검하지 못했을 수 있음");
}

#[test]
fn f07_review_open_walls_keep_their_words() {
    let mut p = Project::blank();
    let c = [p2(0., 0.), p2(5600., 0.), p2(5600., 5600.), p2(0., 5600.)];
    for k in 0..3 {
        level_wall(&mut p, 0, c[k], c[k + 1]);
    }
    level_room(&mut p, 0, c[0], c[2]);
    level_head(&mut p, 0, 2800., 2800.);
    let f = analyze_fab_spools(&p);
    assert_eq!(f.coverage.fallback, vec![0]);
    assert!(f.coverage_note.contains(&format!("1층 {SPRINKLER_OUTSIDE_ROOMS_NOTE}")), "{}", f.coverage_note);
    let v = serde_json::to_value(&f.coverage).unwrap();
    assert_eq!(v["reviews"], json!([]), "{v}");
}

#[test]
fn f07_review_reasons_stay_on_their_own_levels() {
    let mut p = Project::blank();
    closed_room(&mut p, 0);
    let slant = slanted_room(&mut p, 0);
    closed_room(&mut p, 1);
    closed_room(&mut p, 2);
    many_stubs(&mut p, 2);
    let f = analyze_fab_spools(&p);
    let zones: Vec<(usize, &str)> = f.coverage.zones.iter().map(|z| (z.level, z.verdict.as_str())).collect();
    assert_eq!(zones, vec![(0, "needs_review"), (1, "pass"), (2, "needs_review")]);
    let v = serde_json::to_value(&f.coverage).unwrap();
    let reviews: Vec<(u64, &str)> = v["reviews"].as_array().unwrap().iter().map(|r| (r["level"].as_u64().unwrap(), r["kind"].as_str().unwrap())).collect();
    assert_eq!(reviews, vec![(0, "slanted_wall"), (2, "grid_limit")]);
    let defects = coverage_defects(&p);
    assert_eq!(defects.len(), 2, "{defects:?}");
    assert!(defects[0]["message"].as_str().unwrap().starts_with("1층 ") && defects[0]["element_ids"] == json!([slant]));
    assert!(defects[1]["message"].as_str().unwrap().starts_with("3층 ") && defects[1]["position_mm"].is_null());
    same_reason_everywhere(&p, "3층 평면이 복잡해");
    same_reason_everywhere(&p, &format!("1층 경사벽 1개 #{slant}"));
}

// ---------------------------------------------------------------------------------
// F7 r2 follow-ups: a level with heads but no room over the grid limit, the slanted
// wall named regardless of element order, and both reasons on one level

/// Closed walls without a room, four heads, and enough wall pieces to pass the grid limit.
fn heads_without_rooms_over_the_limit(p: &mut Project) {
    let c = [p2(0., 0.), p2(5600., 0.), p2(5600., 5600.), p2(0., 5600.)];
    for k in 0..4 {
        level_wall(p, 0, c[k], c[(k + 1) % 4]);
    }
    for x in [1400., 4200.] {
        for y in [1400., 4200.] {
            level_head(p, 0, x, y);
        }
    }
    many_stubs(p, 0);
}

#[test]
fn f07_follow_heads_without_rooms_over_the_limit_need_review() {
    let mut p = Project::blank();
    heads_without_rooms_over_the_limit(&mut p);
    let f = analyze_fab_spools(&p);
    assert_eq!(f.sprinkler_coverage_status, SprinklerCoverageStatus::NeedsReview, "{}", f.coverage_note);
    same_reason_everywhere(&p, "평면이 복잡해");
    same_reason_everywhere(&p, "실 사각형이 없어 점검 못함");
    // no compartment was found, so the words do not speak of compartments
    assert!(!f.coverage_note.contains("구획 전체"), "{}", f.coverage_note);
    // the COVERAGE item itself stays unevaluated: no score is given for it
    let card = crate::bimcheck::evaluate_bim_gates(&p, &Default::default());
    let v = crate::bimcheck::scorecard_value(&card);
    let check = v["checks"].as_array().unwrap().iter().find(|c| c["code"] == "COVERAGE").unwrap().clone();
    assert_eq!(check["basis"], "NotEvaluated", "{check}");
    assert_eq!(check["score"], 0.0, "{check}");
}

/// Three slanted triangles beside a closed room, in two element orders.
fn three_slants(reverse: bool) -> (Project, Vec<u64>) {
    let mut p = Project::blank();
    closed_room(&mut p, 0);
    let mut ids = vec![];
    for dx in [0., 3500., 7000.] {
        level_wall(&mut p, 0, p2(8000. + dx, 0.), p2(10000. + dx, 0.));
        ids.push(level_wall(&mut p, 0, p2(10000. + dx, 0.), p2(8000. + dx, 2000.)));
        level_wall(&mut p, 0, p2(8000. + dx, 2000.), p2(8000. + dx, 0.));
        level_head(&mut p, 0, 8600. + dx, 600.);
    }
    if reverse {
        p.elements.reverse();
    }
    (p, ids)
}

#[test]
fn f07_follow_slanted_wall_named_regardless_of_element_order() {
    let (a, ids) = three_slants(false);
    let (b, _) = three_slants(true);
    let (ca, cb) = (crate::coverage::sprinkler_coverage(&a), crate::coverage::sprinkler_coverage(&b));
    let (ra, rb) = (serde_json::to_value(&ca.reviews).unwrap(), serde_json::to_value(&cb.reviews).unwrap());
    assert_eq!(ra, rb, "the same model gives the same words");
    assert_eq!(ra[0]["ids"], json!(ids), "{ra}");
    assert!(ra[0]["message"].as_str().unwrap().contains(&format!("경사벽 3개 #{} ", ids[0])), "{ra}");
    assert_eq!(coverage_defects(&a), coverage_defects(&b));
    // the zones themselves do not depend on the order either
    assert_eq!(serde_json::to_value(&ca.zones).unwrap(), serde_json::to_value(&cb.zones).unwrap());
}

#[test]
fn f07_follow_grid_limit_and_slanted_wall_both_shown() {
    let mut p = Project::blank();
    closed_room(&mut p, 0);
    let slant = slanted_room(&mut p, 0);
    many_stubs(&mut p, 0);
    let c = crate::coverage::sprinkler_coverage(&p);
    let v = serde_json::to_value(&c.reviews).unwrap();
    assert_eq!(v.as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v[0]["kind"], "grid_limit", "{v}");
    assert_eq!(v[0]["ids"], json!([slant]), "{v}");
    let defects = coverage_defects(&p);
    assert!(defects.iter().any(|d| d["element_ids"] == json!([slant])), "{defects:?}");
    for phrase in ["평면이 복잡해".to_string(), format!("경사벽 1개 #{slant}"), "(10000.0, 0.0)→(8000.0, 2000.0)".into()] {
        same_reason_everywhere(&p, &phrase);
    }
}

// ---------------------------------------------------------------------------------
// F7 r3: levels that could not be checked count against the score and name the
// status; levels without heads do not; the spool summary keeps the two apart

fn coverage_check(p: &Project) -> Value {
    let card = crate::bimcheck::evaluate_bim_gates(p, &Default::default());
    let v = crate::bimcheck::scorecard_value(&card);
    v["checks"].as_array().unwrap().iter().find(|c| c["code"] == "COVERAGE").unwrap().clone()
}
/// Level 1 over the grid limit with heads and no room; level 2 a normal closed room.
fn unresolved_beside_normal() -> Project {
    let mut p = Project::blank();
    heads_without_rooms_over_the_limit(&mut p);
    closed_room(&mut p, 1);
    p
}

#[test]
fn f07_r3_heads_on_an_unchecked_level_cost_score() {
    let p = unresolved_beside_normal();
    let check = coverage_check(&p);
    // 4 of 8 heads were checked; the checked room is fully covered
    let ratio = check["ratio"].as_f64().unwrap();
    assert!((ratio - 0.5).abs() < 1e-6, "{check}");
    // a normal model keeps its full credit
    let mut q = Project::blank();
    closed_room(&mut q, 0);
    assert!(coverage_check(&q)["ratio"].as_f64().unwrap() > 0.999999);
    // no zone at all stays unevaluated with no score
    let mut r = Project::blank();
    heads_without_rooms_over_the_limit(&mut r);
    assert_eq!(coverage_check(&r)["basis"], "NotEvaluated");
    // zones and their distances are as before
    let c = crate::coverage::sprinkler_coverage(&p);
    assert_eq!(c.zones.len(), 1);
    assert_eq!((c.zones[0].level, c.zones[0].verdict.as_str()), (1, "pass"));
    assert!((c.zones[0].max_mm.unwrap() - 1979.898987322333).abs() < 1e-9);
}

#[test]
fn f07_r3_grid_limit_beside_a_normal_level_needs_review() {
    let p = unresolved_beside_normal();
    let f = analyze_fab_spools(&p);
    assert_eq!(f.sprinkler_coverage_status, SprinklerCoverageStatus::NeedsReview, "{}", f.coverage_note);
    // a real gap elsewhere is still "not covered"
    let mut q = unresolved_beside_normal();
    put(&mut q, 2, Kind::Room { a: p2(0., 0.), b: p2(9000., 9000.), name: "office".into(), num: "301".into() });
    level_head(&mut q, 2, 4500., 4500.);
    assert_eq!(analyze_fab_spools(&q).sprinkler_coverage_status, SprinklerCoverageStatus::NotCovered);
    // a level with heads left unchecked with no reason on record needs review too (F7 r4)
    let mut r = unresolved_beside_normal();
    level_head(&mut r, 2, 4500., 4500.);
    assert_eq!(analyze_fab_spools(&r).sprinkler_coverage_status, SprinklerCoverageStatus::NeedsReview);
}

#[test]
fn f07_r3_a_level_without_heads_does_not_set_the_status() {
    // level 1: over the grid limit, no heads; level 2: heads but no walls or rooms
    let mut p = Project::blank();
    let c = [p2(0., 0.), p2(5600., 0.), p2(5600., 5600.), p2(0., 5600.)];
    for k in 0..4 {
        level_wall(&mut p, 0, c[k], c[(k + 1) % 4]);
    }
    many_stubs(&mut p, 0);
    for x in [1400., 4200.] {
        level_head(&mut p, 1, x, 1400.);
    }
    let f = analyze_fab_spools(&p);
    assert_ne!(f.sprinkler_coverage_status, SprinklerCoverageStatus::NeedsReview, "{}", f.coverage_note);
    // the level with heads is named in the note, with its heads
    assert!(f.coverage_note.contains("2층 헤드 2개 점검 못함"), "{}", f.coverage_note);
}

#[test]
fn f07_r3_spool_summary_counts_gaps_and_reviews_apart() {
    // one real gap (level 1) and one zone left for review (slanted wall, level 2)
    let mut p = Project::blank();
    put(&mut p, 0, Kind::Room { a: p2(0., 0.), b: p2(9000., 9000.), name: "office".into(), num: "101".into() });
    level_head(&mut p, 0, 4500., 4500.);
    closed_room(&mut p, 1);
    slanted_room(&mut p, 1);
    let f = analyze_fab_spools(&p);
    let verdicts: Vec<&str> = f.coverage.zones.iter().map(|z| z.verdict.as_str()).collect();
    assert_eq!(verdicts, ["fail", "needs_review"]);
    let csv = crate::fabspool::export_spool_schedule_csv(&p);
    assert!(csv.contains("요약,전체,미충족구획,,,,1,EA"), "{csv}");
    assert!(csv.contains("요약,전체,확인필요구획,,,,1,EA"), "{csv}");
}

#[test]
fn f07_r3_spool_line_warns_when_review_is_needed() {
    let spool_warn = |p: &Project| crate::planscript::preview_script(p, 0, "SPOOL").outcomes[0].warn;
    let mut p = Project::blank();
    heads_without_rooms_over_the_limit(&mut p);
    assert!(spool_warn(&p), "a level that could not be checked warns");
    let mut q = Project::blank();
    closed_room(&mut q, 0);
    assert!(!spool_warn(&q), "a covered room does not warn");
    let mut r = Project::blank();
    closed_room(&mut r, 0);
    slanted_room(&mut r, 0);
    assert!(spool_warn(&r), "a slanted-wall level warns");
}

// ---------------------------------------------------------------------------------
// F7 r4: heads outside every compartment and heads in rooms left out by name; a level
// with heads that could not be checked is "needs review" on its own or beside others

/// Heads only, no walls or rooms (the reviewer's NW block).
fn heads_only(p: &mut Project, level: usize) {
    for x in [1400., 4200.] {
        for y in [1400., 4200.] {
            level_head(p, level, x, y);
        }
    }
}
/// Over the grid limit with walls and no heads (the reviewer's GE block).
fn walls_over_the_limit_without_heads(p: &mut Project, level: usize) {
    let c = [p2(0., 0.), p2(5600., 0.), p2(5600., 5600.), p2(0., 5600.)];
    for k in 0..4 {
        level_wall(p, level, c[k], c[(k + 1) % 4]);
    }
    many_stubs(p, level);
}
/// A stairwell, left out of the check by its name, with four heads and no walls.
fn stair_with_heads(p: &mut Project, level: usize) {
    put(p, level, Kind::Room { a: p2(0., 0.), b: p2(5600., 5600.), name: "계단실".into(), num: "S1".into() });
    heads_only(p, level);
}
fn status(p: &Project) -> SprinklerCoverageStatus {
    analyze_fab_spools(p).sprinkler_coverage_status
}

#[test]
fn f07_r4_heads_outside_every_compartment_cost_score() {
    // a closed room with four heads and two heads outside its walls (OUTW)
    let mut p = Project::blank();
    closed_room(&mut p, 0);
    level_head(&mut p, 0, 8000., 1000.);
    level_head(&mut p, 0, 9000., 1000.);
    let check = coverage_check(&p);
    assert!((check["ratio"].as_f64().unwrap() - 4. / 6.).abs() < 1e-6, "{check}");
    let f = analyze_fab_spools(&p);
    assert!(f.coverage_note.contains("1층 구획에 들지 않은 헤드 2개"), "{}", f.coverage_note);
    assert!(check["reason"].as_str().unwrap().contains("점검 못한 헤드 2/6개는 점수에서 뺌"), "{check}");
    // the room itself is as before
    assert_eq!(f.coverage.zones.len(), 1);
    assert_eq!(f.coverage.zones[0].verdict, "pass");
    assert!((f.coverage.zones[0].max_mm.unwrap() - 1979.898987322333).abs() < 1e-9);
    // a head on the wall axis between two rooms belongs to one of them: no loss
    let mut q = Project::blank();
    closed_room(&mut q, 0);
    let c = [p2(5600., 0.), p2(11200., 0.), p2(11200., 5600.), p2(5600., 5600.)];
    for k in 0..3 {
        level_wall(&mut q, 0, c[k], c[k + 1]);
    }
    level_head(&mut q, 0, 5600., 2800.);
    level_head(&mut q, 0, 8400., 2800.);
    let cov = crate::coverage::sprinkler_coverage(&q);
    assert_eq!(cov.zones.len(), 2);
    assert!(cov.unchecked.is_empty(), "{:?}", cov.unchecked);
    assert!((cov.checked_share() - 1.).abs() < 1e-12);
}

#[test]
fn f07_r4_heads_in_rooms_left_out_by_name_neither_cost_nor_earn() {
    // a closed room on level 1, a stairwell with heads on level 2
    let mut p = Project::blank();
    closed_room(&mut p, 0);
    stair_with_heads(&mut p, 1);
    assert!(coverage_check(&p)["ratio"].as_f64().unwrap() > 0.999999, "{}", coverage_check(&p));
    assert_eq!(status(&p), SprinklerCoverageStatus::RoughCheckNoGapFound);
    // the same room with a gap keeps its gap ratio: the stair heads do not dilute it
    let mut q = Project::blank();
    put(&mut q, 0, Kind::Room { a: p2(0., 0.), b: p2(9000., 9000.), name: "office".into(), num: "101".into() });
    level_head(&mut q, 0, 4500., 4500.);
    let alone = coverage_check(&q)["ratio"].as_f64().unwrap();
    stair_with_heads(&mut q, 1);
    assert!((coverage_check(&q)["ratio"].as_f64().unwrap() - alone).abs() < 1e-9);
    // beside heads that could not be checked, the stair heads do not raise the share:
    // 4 checked of 8 heads to check (not 8 of 12)
    let mut s = Project::blank();
    closed_room(&mut s, 0);
    heads_only(&mut s, 1);
    stair_with_heads(&mut s, 2);
    let check = coverage_check(&s);
    assert!((check["ratio"].as_f64().unwrap() - 0.5).abs() < 1e-6, "{check}");
    assert!(check["reason"].as_str().unwrap().contains("점검 못한 헤드 4/8개"), "{check}");
    // only a stairwell with heads: nothing to check
    let mut r = Project::blank();
    stair_with_heads(&mut r, 0);
    assert_eq!(status(&r), SprinklerCoverageStatus::NotApplicable, "{}", analyze_fab_spools(&r).coverage_note);
    assert_eq!(coverage_check(&r)["basis"], "NotEvaluated");
}

#[test]
fn f07_r4_heads_that_could_not_be_checked_need_review() {
    use SprinklerCoverageStatus::*;
    let mut nw = Project::blank();
    heads_only(&mut nw, 0);
    assert_eq!(status(&nw), NeedsReview, "{}", analyze_fab_spools(&nw).coverage_note);
    // beside a normal level, the same
    let mut p_nw = Project::blank();
    closed_room(&mut p_nw, 0);
    heads_only(&mut p_nw, 1);
    assert_eq!(status(&p_nw), NeedsReview);
    // a real gap comes first
    let mut f_nw = Project::blank();
    put(&mut f_nw, 0, Kind::Room { a: p2(0., 0.), b: p2(9000., 9000.), name: "office".into(), num: "101".into() });
    level_head(&mut f_nw, 0, 4500., 4500.);
    heads_only(&mut f_nw, 1);
    assert_eq!(status(&f_nw), NotCovered);
    // a walled level without heads comes first too (4B)
    let mut nw_ge = Project::blank();
    heads_only(&mut nw_ge, 0);
    walls_over_the_limit_without_heads(&mut nw_ge, 1);
    assert_eq!(status(&nw_ge), NotCovered);
    // no heads at all: not applicable
    let mut ge = Project::blank();
    walls_over_the_limit_without_heads(&mut ge, 0);
    assert_eq!(status(&ge), NotApplicable);
}

#[test]
fn f07_r4_spool_line_warns_on_every_gap_or_review() {
    let spool_warn = |p: &Project| crate::planscript::preview_script(p, 0, "SPOOL").outcomes[0].warn;
    // the reviewer's R9: a slanted-wall level beside heads with no walls
    let mut s_nw = Project::blank();
    closed_room(&mut s_nw, 0);
    slanted_room(&mut s_nw, 0);
    heads_only(&mut s_nw, 1);
    assert!(spool_warn(&s_nw));
    // not covered only because of a walled level without heads, with and without review zones
    for slanted in [false, true] {
        let mut p = Project::blank();
        closed_room(&mut p, 0);
        if slanted {
            slanted_room(&mut p, 0);
        }
        walls_over_the_limit_without_heads(&mut p, 1);
        let f = analyze_fab_spools(&p);
        assert_eq!(f.sprinkler_coverage_status, SprinklerCoverageStatus::NotCovered);
        assert_eq!(f.uncovered_zones, 0);
        assert!(spool_warn(&p), "slanted={slanted}: {}", f.coverage_note);
    }
    let mut nw = Project::blank();
    heads_only(&mut nw, 0);
    assert!(spool_warn(&nw));
    let mut ok = Project::blank();
    closed_room(&mut ok, 0);
    assert!(!spool_warn(&ok));
    let mut stair = Project::blank();
    stair_with_heads(&mut stair, 0);
    assert!(!spool_warn(&stair));
}

#[test]
fn f07_r4_a_walled_level_without_heads_says_so() {
    let mut p = Project::blank();
    closed_room(&mut p, 0);
    walls_over_the_limit_without_heads(&mut p, 1);
    let f = analyze_fab_spools(&p);
    assert_eq!(f.sprinkler_coverage_status, SprinklerCoverageStatus::NotCovered);
    assert!(f.coverage_note.contains("2층 평면이 복잡해"), "{}", f.coverage_note);
    assert!(f.coverage_note.contains("이 층에 헤드 없음"), "{}", f.coverage_note);
    assert!(!f.coverage_note.contains("확인 필요로 둠"), "{}", f.coverage_note);
}

// ---------------------------------------------------------------------------------
// F7 r4b: any head no zone holds leaves the check for review; the order of the rules
// and the counting of heads in rooms left out by name are fixed by tests

/// A closed room with four heads and `n` heads beside it, outside its walls.
fn room_with_heads_outside(n: usize) -> Project {
    let mut p = Project::blank();
    closed_room(&mut p, 0);
    for i in 0..n {
        level_head(&mut p, 0, 8000. + 1000. * (i % 8) as f32, 1000. + 1000. * (i / 8) as f32);
    }
    p
}

#[test]
fn f07_r4b_heads_outside_compartments_need_review() {
    let spool_warn = |p: &Project| crate::planscript::preview_script(p, 0, "SPOOL").outcomes[0].warn;
    let p = room_with_heads_outside(40);
    let f = analyze_fab_spools(&p);
    assert_eq!(f.sprinkler_coverage_status, SprinklerCoverageStatus::NeedsReview, "{}", f.coverage_note);
    assert!(spool_warn(&p));
    // the score is as in r4: the room's covered share times 4 of 44 heads
    let check = coverage_check(&p);
    assert!((check["ratio"].as_f64().unwrap() - 0.9999999403953552 * 4. / 44.).abs() < 1e-6, "{check}");
    assert!(f.coverage_note.contains("1층 구획에 들지 않은 헤드 40개"), "{}", f.coverage_note);
    // one head outside is enough
    assert_eq!(status(&room_with_heads_outside(1)), SprinklerCoverageStatus::NeedsReview);
    // a measured gap still comes first
    let mut q = room_with_heads_outside(3);
    put(&mut q, 1, Kind::Room { a: p2(0., 0.), b: p2(9000., 9000.), name: "office".into(), num: "201".into() });
    level_head(&mut q, 1, 4500., 4500.);
    assert_eq!(status(&q), SprinklerCoverageStatus::NotCovered);
}

#[test]
fn f07_r4b_walled_level_without_heads_comes_before_left_out_rooms() {
    // heads only in a stairwell, and a walled level without heads: not covered (4B first)
    let mut p = Project::blank();
    stair_with_heads(&mut p, 0);
    walls_over_the_limit_without_heads(&mut p, 1);
    assert_eq!(status(&p), SprinklerCoverageStatus::NotCovered, "{}", analyze_fab_spools(&p).coverage_note);
}

#[test]
fn f07_r4b_a_stair_inside_a_zone_counts_its_heads_once() {
    // an office room without walls (a room-only zone) holding a stairwell rectangle
    let mut p = Project::blank();
    put(&mut p, 0, Kind::Room { a: p2(0., 0.), b: p2(5600., 5600.), name: "office".into(), num: "101".into() });
    put(&mut p, 0, Kind::Room { a: p2(0., 0.), b: p2(2000., 2000.), name: "계단실".into(), num: "S1".into() });
    for x in [1400., 4200.] {
        for y in [1400., 4200.] {
            level_head(&mut p, 0, x, y);
        }
    }
    let c = crate::coverage::sprinkler_coverage(&p);
    // the head at (1400, 1400) is in the stair and in the zone: a zone head, once
    assert_eq!((c.heads, c.excluded_heads), (4, 0));
    assert!(c.unchecked.is_empty(), "{:?}", c.unchecked);
    assert_eq!(c.zones.iter().map(|z| z.heads).sum::<usize>(), 4);
    // a stair outside every zone: its heads are left out, and the note says how many
    let mut q = Project::blank();
    closed_room(&mut q, 0);
    stair_with_heads(&mut q, 1);
    let f = analyze_fab_spools(&q);
    assert_eq!(f.coverage.excluded_heads, 4);
    assert!(f.coverage_note.contains("제외 실의 헤드 4개는 점검 대상에서 뺌"), "{}", f.coverage_note);
}
