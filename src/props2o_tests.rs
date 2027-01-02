//! Single-source rings and close, parallel risers, including saved old models.
use crate::{airflow, bimcheck, mepnet, model::*, planscript};

fn script(p: &Project, src: &str) -> Project {
    let result = planscript::preview_script(p, 0, src);
    assert_eq!(result.err_count, 0, "{src}");
    result.proj
}

fn ring(demand: f32, up: bool) -> Project {
    let mut p = crate::props2m_tests::stack();
    p.elements.clear();
    p.next_id = 1;
    p.add(0, Kind::Equip { p: p2(0.,0.), w: 600., d: 600., h: 1500., rot: 0., et: EquipType::Ahu, name: "AHU".into() });
    let duct = |a, b, w, h| Kind::Duct { a, b, w, h, z: 1950., sys: DuctSys::Supply };
    let start = p2(6000.,0.);
    let end = p2(6000.,6000.);
    p.add(0, duct(p2(0.,0.), start, 1000.,600.));
    for x in [3000.,9000.] {
        let mid = p2(x,3000.);
        p.add(0, duct(start, mid, 400.,300.));
        p.add(0, duct(mid, end, 400.,300.));
    }
    let junction = p2(6000.,10000.);
    p.add(0, duct(end, junction, 1000.,600.));
    let mut outlet = junction;
    if up {
        for level in 0..=1 {
            let id = p.add(level, duct(p2(6200.,10000.), junction, 1000.,600.));
            p.get_mut(id).unwrap().note = "RISER B1->1F sa OUT=6200.0,10000.0 END=A".into();
        }
        outlet = p2(6000.,16000.);
        p.add(1, duct(junction, outlet, 1000.,600.));
    }
    p.add(usize::from(up), Kind::Terminal { p: outlet, size: 450., flow: demand, z: 1700., sys: DuctSys::Supply });
    p
}

#[test]
fn one_riser_after_a_ring_carries_the_load_once() {
    for up in [true, false] {
        for q in [5000., 8000.] {
            for order in 0..4 {
                let mut p = ring(q, up);
                if order & 1 != 0 { p.elements.reverse(); }
                if order & 2 != 0 {
                    for e in &mut p.elements {
                        e.id = 300 - e.id;
                        if !e.note.starts_with("RISER ") {
                            if let Kind::Duct { a, b, .. } = &mut e.kind { std::mem::swap(a, b); }
                        }
                    }
                    p.next_id = 301;
                }
                let q = q as f64;
                let result = airflow::compute(&p, &Default::default());
                assert_eq!(result.ducts.len(), if up { 9 } else { 6 });
                for d in &result.ducts {
                    if d.w == 400. {
                        assert_eq!(d.state, airflow::State::Undetermined, "{d:?}");
                        assert!(!d.flow.is_finite() && !d.r.is_finite() && !d.v.is_finite());
                    } else {
                        assert_eq!(d.flow, q, "{d:?}");
                    }
                    assert_eq!(d.suggest, None);
                }
                assert_eq!(result.bounds.len(), 1);
                let b = &result.bounds[0];
                assert_eq!(b.demand, q);
                assert!((b.velocity - q.min(6912.)).abs() < 0.001);
                assert!((b.both - q.min(5918.3813)).abs() < 0.001);
                let card = bimcheck::evaluate_bim_gates(&p, &Default::default());
                let gate = card.checks.iter().find(|g| g.code == "DUCT_VEL").unwrap();
                assert!((gate.ratio as f64 - b.both / q).abs() < 0.00001);
                assert!(!card.defects.iter().any(|d| matches!(d.code.as_str(), "DUCT_NO_AIR" | "DUCT_OVER_LIMIT")));
                assert_eq!(card.defects.iter().filter(|d| d.code == "DUCT_CAPACITY_SHORT").count(), usize::from(q > 6912.));
                assert_eq!(card.defects.iter().filter(|d| d.code == "DUCT_FLOW_UNDETERMINED" && d.element_ids.len()==4).count(), 1);
                let sized = script(&p, "AUTOSIZE DUCT level=all");
                assert_eq!(serde_json::to_vec(&sized.elements).unwrap(), serde_json::to_vec(&p.elements).unwrap());
            }
        }
    }
}

#[test]
fn resize_only_the_loaded_common_section() {
    let mut p = ring(5000., true);
    if let Kind::Duct { w, h, .. } = &mut p.get_mut(7).unwrap().kind { *w = 400.; *h = 300.; }
    for _ in 0..2 {
        p.elements.reverse();
        let a = airflow::compute(&p, &Default::default());
        let toll: Vec<_> = a.ducts.iter().filter_map(|d| d.suggest.map(|s| (d.id, s))).collect();
        assert_eq!(toll, [(7, (750.,300.))]);
        let fixed = script(&p, "AUTOSIZE DUCT level=all");
        for id in 3..=7 {
            let Kind::Duct { w,h,.. } = fixed.get(id).unwrap().kind else { panic!() };
            assert_eq!((w,h), (if id == 7 {750.} else {400.},300.));
        }
        assert!(airflow::compute(&fixed, &Default::default()).ducts.iter().all(|d| d.suggest.is_none()));
    }
}

fn towers() -> Project {
    let mut p = Project::blank();
    p.levels = [("A동 1F",0.),("B동 1F",0.),("중층",3900.),("A동 2F",7800.),("B동 2F",8100.)]
        .into_iter().map(|(name,elev)| Level { name:name.into(), elev, height:3900. }).collect();
    p.make_default_views();
    p
}

fn actual(p: &Project) -> Vec<(u64,u64,i32)> {
    let mut links: Vec<_> = mepnet::riser_links(p).iter().map(|l| (l.lower, l.upper, l.len_mm as i32)).collect();
    links.sort_unstable();
    links
}

#[test]
fn move_both_upper_ends_without_swapping_parallel_shafts() {
    for (gap, dy) in [(60,35),(60,30),(60,31),(60,29),(80,45),(99,50),(100,50),(101,50),(60,49),(49,0)] {
        for sign in [1,-1] {
            for reversed in [true,false] {
                let (y,z) = if reversed { (500+sign*gap,500) } else { (500,500+sign*gap) };
                let mut p = script(&towers(), &format!("RISER at=(500,{y}) kind=PIPE sys=fire to=2 dn=15\nRISER at=(500,{z}) kind=PIPE sys=fire to=2 dn=15\nMOVE id=2 dy={0}\nMOVE id=4 dy={0}", sign*dy));
                for _ in 0..2 {
                    p.elements.reverse();
                    let q: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
                    assert_eq!(actual(&q), [(1,2,3900),(3,4,3900)], "{gap} {dy} {sign} {reversed}");
                }
            }
        }
    }
}

#[test]
fn missing_end_and_actual_branch_keep_independent_sides() {
    let p = script(&towers(), "RISER at=(500,500) kind=PIPE sys=fire to=2 dn=15\nRISER at=(500,560) kind=PIPE sys=fire to=2 dn=15\nMOVE id=2 dy=35\nMOVE id=4 dy=35");
    assert_eq!(actual(&script(&p,"DELETE id=2")), [(3,4,3900)]);
    assert_eq!(actual(&script(&p,"DELETE id=4")), [(3,2,3900)]);
    let q = script(&p,"LEVEL \"중층\"\nRISER at=(500,535) kind=PIPE sys=fire to=3 dn=15\nRISER at=(500,595) kind=PIPE sys=fire to=4 dn=15");
    assert_eq!(actual(&q), [(1,2,3900),(2,5,3900),(3,4,3900),(4,6,4200)]);
}

#[test]
fn no_forced_pair_on_an_equal_cost_square() {
    let p = script(&towers(),"RISER at=(470,500) kind=PIPE sys=fire to=2 dn=15\nRISER at=(530,500) kind=PIPE sys=fire to=2 dn=15\nMOVE id=2 dx=30 dy=40\nMOVE id=4 dx=-30 dy=-40");
    assert!(actual(&p).is_empty());
    let mut reversed = p;
    reversed.elements.reverse();
    assert!(actual(&reversed).is_empty());
}

fn four_ends(points: [(f32, f32); 4]) -> Project {
    let mut p = script(&towers(), "RISER at=(500,500) kind=PIPE sys=fire to=2 dn=15\nRISER at=(516,516) kind=PIPE sys=fire to=2 dn=15");
    for (e, (x,y)) in p.elements.iter_mut().zip(points) {
        if let Kind::Pipe { a,b,.. } = &mut e.kind {
            *a = p2(x,y);
            *b = p2(x + if e.id <= 2 { -200. } else { 200. },y);
        }
        e.note = format!("RISER A동_1F->중층 소화 OUT={x},{y} END=A");
    }
    p
}

#[test]
fn tied_paths_under_rigid_motion_and_id_changes() {
    // Both assignments cost (19+19)√2 = (35+3)√2 in the first case.
    for (b,c,e,dx,dy) in [
        (16.,19.,35.,1.,1.), (16.,19.,35.,0.,1.), (15.,20.,35.,1.,1.),
        (13.,20.,35.,1.,1.), (4.,5.,9.,3.,4.), (14.,19.,33.,1.,1.),
        (4.,5.,9.,1.,2.),
    ] {
        for (u,v) in [(dx,dy), (-dy,dx), (-dx,-dy), (dy,-dx), (-dx,dy), (dx,-dy)] {
            for (x,y) in [(500.,500.), (-12345.5,56789.25)] {
                let mut p = four_ends([0.,c,b,e].map(|i| (x+i*u,y+i*v)));
                for _ in 0..2 {
                    assert!(actual(&p).is_empty(), "{b} {c} {e} {u} {v}");
                    p.elements.reverse();
                    for a in &mut p.elements { a.id = 500-a.id; }
                    p.next_id = 501;
                    p = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
                    assert!(actual(&p).is_empty());
                }
            }
        }
    }
}

#[test]
fn an_equal_cost_subcycle_preserves_the_forced_pair_in_its_component() {
    let p = four_ends([(500.,500.),(519.,519.),(516.,516.),(535.,535.)]);
    // 5→4 is also within 50 mm, so all six ends are in the same component.
    let mut q = script(&p,"RISER at=(570,570) kind=PIPE sys=fire to=2 dn=15");
    for _ in 0..2 {
        assert_eq!(actual(&q), [(5,6,3900)]);
        q.elements.reverse();
    }
}

#[test]
fn almost_collinear_paths_have_a_real_winner() {
    // Lifting one upper end favours pairing that end with the farther
    // lower end. Even the smaller difference is real in the input f32s.
    for offset in [0.001, 0.0000001] {
        for first in [true, false] {
            let (a,b) = if first { (offset,0.) } else { (0.,offset) };
            let mut p = four_ends([(0.,0.),(19.,a),(16.,0.),(35.,b)]);
            let wanted = if first { [(1,2,3900),(3,4,3900)] } else { [(1,4,3900),(3,2,3900)] };
            for _ in 0..2 {
                assert_eq!(actual(&p), wanted);
                p.elements.reverse();
            }
        }
    }
}

#[test]
fn candidate_radius_has_no_assignment_error_allowance() {
    for (x,y,inside) in [(49.,0.,true),(50.,0.,true),(51.,0.,false),(30.,40.,true),
        (50.,0.001,false),(50.,0.0000001,false)] {
        let mut p = four_ends([(0.,0.),(x,y),(500.,500.),(500.,500.)]);
        p.elements.retain(|e| e.id <= 2);
        assert_eq!(actual(&p).len(), usize::from(inside), "{x} {y}");
    }
}
