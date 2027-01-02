//! 07i: on the ESP critical path, a tee that is not a corner drop counts one fitting (the
//! branch) when the path goes down its drop, without the reducer of the through run the
//! path does not pass. A path along the through run counts as before (1 + reducer).
use super::tests07b::variants;
use crate::model::{p2, DuctSys, EquipType, Kind, Project};

/// AHU-1 west of (0,0); a 500x300 supply main (0,0)-(5000,0) runs straight on into a
/// `w`x300 main (5000,0)-(8000,0). A diffuser (1200 m3/h) hangs under the tee at (5000,0)
/// when `drop`, and one of `end` m3/h ends the main at (8000,0).
fn tee(w: f32, drop: bool, end: f32) -> Project {
    let mut p = Project::blank();
    let sup = DuctSys::Supply;
    p.add(0, Kind::Equip { p: p2(-1000., 0.), w: 2000., d: 1000., h: 1500., rot: 0., et: EquipType::Ahu, name: "AHU-1".into() });
    p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(5000., 0.), w: 500., h: 300., z: 2800., sys: sup });
    p.add(0, Kind::Duct { a: p2(5000., 0.), b: p2(8000., 0.), w, h: 300., z: 2800., sys: sup });
    if drop {
        p.add(0, Kind::Terminal { p: p2(5000., 0.), size: 400., flow: 1200., z: 2500., sys: sup });
    }
    p.add(0, Kind::Terminal { p: p2(8000., 0.), size: 400., flow: end, z: 2500., sys: sup });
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

/// The far diffuser takes only 10 m3/h, so the critical path goes down the drop (6.3 m:
/// 5 m main, 0.3 m drop, 1 m AHU connection): the tee branch (1) and the AHU connection
/// (1). Before 07i the tee also counted the 500/400 reducer of the through run it does not
/// pass (3). With a 500 main there is no reducer: 2 before and after.
#[test]
fn esp07i_tee_counts_one_into_the_drop() {
    assert_eq!(path(&tee(400., true, 10.)), (2, 6.3));
    assert_eq!(path(&tee(500., true, 10.)), (2, 6.3));
}

/// Both diffusers 1200 m3/h: the path to the far end (9.3 m) runs through the tee: the end
/// drop (1), the tee with its 500/400 reducer (2) and the AHU connection (1), as before
/// 07i. Without the drop the joint is one reducer: 3.
#[test]
fn esp07i_path_along_the_main_is_unchanged() {
    assert_eq!(path(&tee(400., true, 1200.)), (4, 9.3));
    assert_eq!(path(&tee(400., false, 1200.)), (3, 9.3));
}
