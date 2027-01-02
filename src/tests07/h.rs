//! 07h: on the ESP critical path a corner drop (07a: elbow + tee) counts two fittings when
//! the path runs on along the other horizontal leg and one (the tee branch) when it goes
//! down the drop. Counts by hand from the coordinates; every placement of tests07b.
use super::tests07b::variants;
use crate::model::{p2, DuctSys, EquipType, Kind, Project};

/// AHU-1 west of (0,0); a 500x300 supply main (0,0)-(5000,0) turns north at the corner
/// (5000,0) into a 400x300 leg of `north` mm. A diffuser hangs directly under the corner
/// when `drop` is set (a corner drop: elbow + tee) and one ends the north leg when `end`.
fn corner(north: f32, drop: bool, end: bool) -> Project {
    let mut p = Project::blank();
    let sup = DuctSys::Supply;
    p.add(0, Kind::Equip { p: p2(-1000., 0.), w: 2000., d: 1000., h: 1500., rot: 0., et: EquipType::Ahu, name: "AHU-1".into() });
    p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(5000., 0.), w: 500., h: 300., z: 2800., sys: sup });
    p.add(0, Kind::Duct { a: p2(5000., 0.), b: p2(5000., north), w: 400., h: 300., z: 2800., sys: sup });
    if drop {
        p.add(0, Kind::Terminal { p: p2(5000., 0.), size: 400., flow: 1200., z: 2500., sys: sup });
    }
    if end {
        p.add(0, Kind::Terminal { p: p2(5000., north), size: 400., flow: 1200., z: 2500., sys: sup });
    }
    p
}

/// Fittings and length of the one critical path, the same in every placement.
fn path(p: &Project) -> (usize, f32) {
    let mut out = None;
    for (name, m) in variants(p) {
        let r = crate::airflow::analyze_duct_esp_and_nc(&m);
        assert_eq!(r.paths.len(), 1, "{name}");
        let x = (r.paths[0].fittings, (r.paths[0].length_m * 10.).round() / 10.);
        assert!(out.is_none_or(|o| o == x), "{name} {x:?} {out:?}");
        out = Some(x);
    }
    out.unwrap()
}

/// The path to the diffuser at the north end: the drop to the end diffuser (1), the
/// corner where it runs on from the 500 main into the north leg (elbow + tee, 2, instead
/// of a tee and its 500/400 reducer) and the AHU connection (1). With a 500x300 north leg
/// there is no reducer: before 07h the corner counted 1, now 2.
#[test]
fn esp07h_corner_drop_counts_two_when_the_path_runs_on() {
    assert_eq!(path(&corner(5000., true, true)), (4, 11.3));
    let mut p = corner(5000., true, true);
    if let Kind::Duct { w, .. } = &mut p.elements[2].kind {
        *w = 500.;
    }
    assert_eq!(path(&p), (4, 11.3));
    // Without the drop the corner is one (reducing) elbow.
    assert_eq!(path(&corner(5000., false, true)), (3, 11.3));
}

/// Only the diffuser under the corner, the north leg a dead end: the path goes down the
/// drop, the tee branch (1) and the AHU connection (1). Before 07h the corner counted the
/// tee and the reducer of the main into the north leg it does not pass (2).
#[test]
fn esp07h_corner_drop_counts_one_into_the_drop() {
    assert_eq!(path(&corner(5000., true, false)), (2, 6.3));
}
