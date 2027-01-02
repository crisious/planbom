//! Hydraulic bounds are independent of the choice of a flow split.
use crate::{airflow, bimcheck, model::*};

pub(crate) fn stack() -> Project {
    let mut p = Project::blank();
    p.levels = ["B1", "1F", "2F", "3F", "RF"].into_iter().enumerate()
        .map(|(i, name)| Level { name: name.into(), elev: (i as f32 - 1.0) * 3900.0, height: 3900.0 }).collect();
    p.make_default_views();
    for level in 0..5 {
        let end = level == 0 || level == 4;
        let duct = |a, b, w, h| Kind::Duct { a, b, w, h, z: 1950.0, sys: DuctSys::Supply };
        let start = p2(200.0, 0.0);
        let id = p.add(level, duct(p2(0.0, 0.0), start, if end { 400.0 } else { 500.0 }, 300.0));
        p.get_mut(id).unwrap().note = "RISER B1->RF sa OUT=0.0,0.0".into();
        if end {
            p.add(level, duct(start, p2(200.0, -6000.0), 1000.0, 500.0));
            p.add(level, Kind::Equip { p: p2(200.0, -6600.0), w: 1200.0, d: 1200.0, h: 1500.0, rot: 0.0, et: EquipType::Ahu, name:"AHU".into() });
        } else {
            p.add(level, duct(start, p2(6000.0, 0.0), 1000.0, 500.0));
            p.add(level, Kind::Terminal { p: p2(6000.0, 0.0), size: 450.0, flow: 3000.0, z: 1700.0, sys: DuctSys::Supply });
        }
    }
    p
}

#[test]
fn g7_supply_bound_and_unresolved_inlets() {
    let mut p = stack();
    for reversed in [false, true] {
        if reversed {
            p.elements.reverse();
            for e in &mut p.elements {
                if let Kind::Duct { a, b,.. } = &mut e.kind { std::mem::swap(a, b); }
            }
        }
        let res = airflow::compute(&p, &Default::default());
        for d in &res.ducts {
            if [1, 2, 13, 14].contains(&d.id) {
                assert!(!d.flow.is_finite() && !d.v.is_finite() && !d.r.is_finite() && d.suggest.is_none(), "{d:?}");
            } else {
                assert_eq!(d.flow, 3000.0);
            }
        }
        let card = bimcheck::evaluate_bim_gates(&p, &Default::default());
        let report = bimcheck::format_verification_report_md("G7", &card);
        assert!(!report.contains("DUCT_NO_AIR") && !report.contains("NaN"));
        for word in ["DUCT_CAPACITY_SHORT","9000","6912","2088","분담","12.4 m","18.0 m"] {
            assert!(report.contains(word),"{word}: {report}");
        }
    }
}

#[test]
fn g7_velocity_limit_is_inclusive() {
    for (q, short) in [(2304.0, false), (2305.0, true)] {
        let mut p = stack();
        for id in [6, 9, 12] {
            if let Kind::Terminal { flow, .. } = &mut p.get_mut(id).unwrap().kind { *flow = if id == 12 { q } else { 2304.0 }; }
        }
        // Isolate the velocity cut. At 3456 CMH the friction is over 1.5 Pa/m.
        let cfg = bimcheck::BimCheckConfig { duct_max_friction_pa_m: 10.0,..Default::default() };
        let card = bimcheck::evaluate_bim_gates(&p, &cfg);
        assert_eq!(card.defects.iter().any(|d|d.code=="DUCT_CAPACITY_SHORT"), short);
        assert!(card.defects.iter().any(|d|d.code=="DUCT_FLOW_UNDETERMINED"));
        assert!(!card.defects.iter().any(|d|d.code=="DUCT_NO_AIR"));
    }
}

#[test]
fn office_zone_limit_reports_a_checked_alternative() {
    let problem=crate::brief::parse_brief_bytes(br#"{"preset":"office","rooms_x":2,"rooms_y":2,"width_mm":62000,"depth_mm":21000,"floor_height_mm":4300,"levels":1,"budget_krw":null}"#).unwrap_err().problems.join(" ");
    for word in ["27500 CMH","18000 CMH","rooms_x=4","13750 CMH"] {
        assert!(problem.contains(word),"{problem}");
    }
}

#[test]
fn parallel_stack_with_two_supplies_has_one_set_of_demands() {
    let mut p = stack();
    for level in 0..5 {
        let a = p2(0.0, 3000.0);
        let b = p2(200.0, 3000.0);
        let id = p.add(level, Kind::Duct { a, b, w: 400.0, h: 300.0, z: 1950.0, sys: DuctSys::Supply });
        p.get_mut(id).unwrap().note = "RISER B1->RF sa OUT=0.0,3000.0".into();
        if level == 0 || level == 4 {
            p.add(level, Kind::Duct { a: b, b: p2(200.0, 0.0), w: 1000.0, h: 500.0, z: 1950.0, sys: DuctSys::Supply });
        }
    }
    let res = airflow::compute(&p, &Default::default());
    assert_eq!(res.bounds.len(), 1);
    let cut = &res.bounds[0];
    // Both parallel feeds still have to cross the two ORIGINAL inlet cuts.
    assert_eq!(cut.sources, [3, 15]);
    assert_eq!(cut.demand, 9000.0);
    assert!((cut.velocity - 6912.0).abs() < 0.001);
    assert!((cut.both - 5918.3813).abs() < 0.001);
    assert_eq!(res.ducts.iter().filter(|d| d.measured()).count(), 6);
    assert!(res.ducts.iter().filter(|d| d.measured()).all(|d| d.flow == 3000.0));
}

#[test]
fn disconnected_and_empty_are_distinct_from_an_unresolved_split() {
    for (remove, kind) in [(vec![3, 15],"no_source"), (vec![6, 9, 12],"no_load"), (vec![15],"tree")] {
        let mut p = stack();
        p.elements.retain(|e| !remove.contains(&e.id));
        let res = airflow::compute(&p, &Default::default());
        assert!(res.bounds.is_empty());
        let card = bimcheck::evaluate_bim_gates(&p, &Default::default());
        assert!(!card.defects.iter().any(|d| d.code=="DUCT_FLOW_UNDETERMINED"));
        match kind {
            "no_source" => {
                assert!(card.defects.iter().any(|d|d.code=="MEP_NO_SOURCE"));
                assert!(res.ducts.iter().all(|d|d.state == airflow::State::Unfed));
            }
            "no_load" => assert!(res.ducts.iter().all(|d|d.state == airflow::State::NoAir && d.flow == 0.0)),
            _ => {
                let inlet = res.ducts.iter().find(|d|d.id == 1).unwrap();
                assert_eq!(inlet.flow, 9000.0);
                assert!((inlet.v - 20.833333).abs()<0.001);
                assert!(card.defects.iter().any(|d|d.code=="DUCT_OVER_LIMIT" && d.element_ids == [1]));
            }
        }
    }
}

fn supply(p: &mut Project, x: f32, y: f32) {
    p.add(0, Kind::Equip { p: p2(x, y), w: 600.0, d: 600.0, h: 1500.0, rot: 0.0, et: EquipType::Ahu, name:"same".into() });
}
fn branch(p: &mut Project, a: P2, b: P2, w: f32, h: f32) -> u64 {
    p.add(0, Kind::Duct { a, b, w, h, z: 2700.0, sys: DuctSys::Supply })
}
fn terminal(p: &mut Project, at: P2, flow: f32) {
    p.add(0, Kind::Terminal { p: at, size: 450.0, flow, z: 2100.0, sys: DuctSys::Supply });
}

#[test]
fn merge_then_split_counts_a_shared_bottleneck_once() {
    let mut p = Project::blank();
    for x in [-6000.0, 6000.0] {
        supply(&mut p, x, 0.0);
        branch(&mut p, p2(x, 0.0), p2(0.0, 0.0), 1000.0, 600.0);
        branch(&mut p, p2(0.0, 5000.0), p2(x, 5000.0), 1000.0, 600.0);
        terminal(&mut p, p2(x, 5000.0), 3000.0);
    }
    let trunk = branch(&mut p, p2(0.0, 0.0), p2(0.0, 5000.0), 400.0, 300.0);
    let mut cfg = airflow::Limits { r_max: 10.0,..Default::default() };
    for (width, velocity, expect) in [(400.0, 8.0, 3456.0), (400.0, 6.0, 2592.0), (800.0, 8.0, 6000.0)] {
        if let Kind::Duct { w, .. } = &mut p.get_mut(trunk).unwrap().kind {*w = width; }
        cfg.v_max = velocity;
        let res = airflow::compute(&p, &cfg);
        assert_eq!(res.bounds.len(), 1);
        let net = &res.bounds[0];
        assert_eq!(net.demand, 6000.0);
        assert!((net.velocity - expect).abs()<0.001);
        let main = res.ducts.iter().find(|d|d.id == trunk).unwrap();
        assert_eq!(main.flow, 6000.0);
        assert_eq!(res.ducts.iter().filter(|d|d.flow == 3000.0).count(), 2);
        assert_eq!(res.ducts.iter().filter(|d|!d.measured()).count(), 2);
        p.elements.reverse();
    }
}

#[test]
fn multiple_outlets_do_not_duplicate_an_ahu_rating() {
    let mut p = Project::blank();
    supply(&mut p, 0.0, 0.0);
    supply(&mut p, 15000.0, 0.0);
    for y in [-450.0, 450.0] {
        branch(&mut p, p2(0.0, y), p2(7500.0, 0.0), 2000.0, 1000.0);
    }
    branch(&mut p, p2(15000.0, 0.0), p2(7500.0, 0.0), 2000.0, 1000.0);
    branch(&mut p, p2(7500.0, 0.0), p2(7500.0, 8000.0), 2000.0, 1000.0);
    terminal(&mut p, p2(7500.0, 8000.0), 40000.0);
    let res = airflow::compute(&p, &Default::default());
    let net = &res.bounds[0];
    assert_eq!(net.sources.len(), 2);
    assert_eq!(net.demand, 40000.0);
    assert_eq!(net.velocity, 36000.0);
}
