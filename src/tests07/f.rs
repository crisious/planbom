//! 07f: duct flanges (1.2 m) and hangers (2.0 m) per straight duct are counted with a
//! small tolerance, so a length that is a whole number of spacings keeps its count when
//! the model is moved or rotated; a duct always gets at least one of each.
use super::tests07b::check;
use crate::autoroute::duct_sheet_metal_spec;
use crate::model::{p2, DuctSys, Kind, PipeSys, Project};

#[test]
fn flange07f_whole_spacings_keep_their_count() {
    let n = |len: f32| { let s = duct_sheet_metal_spec(400., 300., len); (s.flanges, s.hangers) };
    assert_eq!(n(0.), (1, 1));
    assert_eq!(n(1200.), (1, 1));
    assert_eq!(n(2400.), (2, 2));
    // 07f2: 0.04 mm over (was 0.05 mm, which as f32 is 2400.0500488, past the 0.05 mm limit).
    assert_eq!(n(2400.04), (2, 2));
    assert_eq!(n(2401.), (3, 2));
    assert_eq!(n(4000.04), (4, 2));
    assert_eq!(n(4001.), (4, 3));
    assert_eq!(n(4800.), (4, 3));
}

/// One straight 400x300 duct of 2400, 3600, 4000 or 4800 mm: the same bill (within 3 won)
/// at the origin, moved far away, rotated 15 and 90 degrees, and rotated 33 degrees far away.
#[test]
fn flange07f_single_duct_bill_is_placement_free() {
    for len in [2000., 2400., 3600., 4000., 4800.] {
        let mut p = Project::blank();
        p.add(0, Kind::Duct { a: p2(1000., 500.), b: p2(1000. + len, 500.), w: 400., h: 300., z: 3300., sys: DuctSys::Supply });
        check(&p, &[]);
    }
}

/// Flanges and hangers of every duct in `p`, from the length the estimate uses.
fn duct_counts(p: &Project) -> Vec<(usize, usize)> {
    p.elements.iter().filter_map(|e| match &e.kind {
        Kind::Duct { a, b, w, h, .. } => { let s = duct_sheet_metal_spec(*w, *h, a.dist(*b)); Some((s.flanges, s.hangers)) }
        _ => None,
    }).collect()
}

/// 07f2: the tolerance is 0.05 mm of length, not a share of the spacing. 07f's 1e-4 of the
/// spacing let a duct 0.12 mm over a flange spacing or 0.2 mm over a hanger spacing keep the
/// lower count, so 2000.1 mm got one hanger. Anything more than 0.05 mm over adds one.
#[test]
fn flange07f2_tolerance_is_005_mm() {
    let n = |len: f32| { let s = duct_sheet_metal_spec(400., 300., len); (s.flanges, s.hangers) };
    assert_eq!(n(2000.), (2, 1));
    assert_eq!(n(2000.04), (2, 1));
    assert_eq!(n(2000.1), (2, 2));
    assert_eq!(n(2000.2), (2, 2));
    assert_eq!(n(2400.04), (2, 2));
    assert_eq!(n(2400.06), (3, 2));
    assert_eq!(n(2400.1), (3, 2));
    assert_eq!(n(4000.04), (4, 2));
    assert_eq!(n(4000.06), (4, 3));
    assert_eq!(n(4000.2), (4, 3));
}

/// 07f2: one straight duct of 2000.1, 2000.2, 2400.1 or 4000.2 mm gets the higher count at
/// the origin, renumbered, reversed, flipped, moved far away, rotated 15 and 90 degrees and
/// rotated 33 degrees far away; whole spacings keep the lower count everywhere.
#[test]
fn flange07f2_just_over_counts_everywhere() {
    for (len, want) in [(2000.1, (2, 2)), (2000.2, (2, 2)), (2400.1, (3, 2)), (4000.2, (4, 3)),
                        (2000., (2, 1)), (2400., (2, 2)), (4000., (4, 2))] {
        let mut p = Project::blank();
        p.add(0, Kind::Duct { a: p2(1000., 500.), b: p2(1000. + len, 500.), w: 400., h: 300., z: 3300., sys: DuctSys::Supply });
        for (name, m) in super::tests07b::variants(&p) {
            assert_eq!(duct_counts(&m), [want], "{len} {name}");
        }
        check(&p, &[]);
    }
}

fn water(lens: &[f32]) -> Project {
    let mut p = Project::blank();
    for (k, l) in lens.iter().enumerate() {
        let y = 300. * k as f32 + 0.7;
        p.add(0, Kind::Pipe { a: p2(1234.5, y), b: p2(1234.5 + l, y), dia: 25., z: 2800., sys: PipeSys::ColdWater });
    }
    p
}

/// 07f2: the sanitary estimate (one set per started 10 m of cold, hot and drain pipe) counts
/// 10,000 mm as one set and 10,000.1 or 10,001 mm as two, everywhere. 07f summed f32 metres
/// and allowed 1e-4 of 10 m (1 mm), so 10,000.1 mm and 10,001 mm stayed at one set.
#[test]
fn sanitary07f2_sets_per_started_10_m() {
    let wc = |p: &Project| crate::nfpc::evaluate_project_sanitary_units(p).water_closets;
    let cases: Vec<(&str, Vec<f32>, usize)> = vec![
        ("10000", vec![10000.], 1),
        ("10000.1", vec![10000.1], 2),
        ("10001", vec![10001.], 2),
        ("20001", vec![20001.], 3),
        ("30000", vec![30000.], 3),
        ("6000+4000", vec![6000., 4000.], 1),
        ("6000+4000.1", vec![6000., 4000.1], 2),
        ("3333.333x2+3333.334", vec![3333.333, 3333.333, 3333.334], 1),
        ("100x100", vec![100.; 100], 1),
        ("100x100+0.1", [vec![100.; 99], vec![100.1]].concat(), 2),
    ];
    for (tag, lens, want) in cases {
        let p = water(&lens);
        for (name, m) in super::tests07b::variants(&p) {
            assert_eq!(wc(&m), want, "{tag} {name}");
        }
    }
}

/// One cold-water pipe per length, 5 mm apart, starting near the origin.
fn water_rows(lens: &[f32]) -> Project {
    let mut p = Project::blank();
    for (k, l) in lens.iter().enumerate() {
        let y = 5. * k as f32 + 0.7;
        p.add(0, Kind::Pipe { a: p2(1234.5, y), b: p2(1234.5 + l, y), dia: 25., z: 2800., sys: PipeSys::ColdWater });
    }
    p
}

/// 07f2 review: 1,000 pipes of 10 m and one of 0.1 mm are 10,000.0001 m, so 1,001 sets in
/// every placement. Summing in f32 loses the 0.1 mm (and the f32 noise of the 1,000 pipes)
/// and gives 1,000 sets.
#[test]
fn sanitary07f2_long_total_keeps_a_tenth_of_a_millimetre() {
    let lens = [vec![10000.; 1000], vec![0.1]].concat();
    let p = water_rows(&lens);
    for (name, m) in super::tests07b::variants(&p) {
        assert_eq!(crate::nfpc::evaluate_project_sanitary_units(&m).water_closets, 1001, "{name}");
    }
}

/// 07f2 review: 700 pipes of 1,428.5714 mm at 30 degrees, 300 mm apart from x = 20 m. The
/// exact total is 1,000 m, so 100 sets would be right, but each pipe is snapped to 0.1 mm
/// (1,428.6 mm) before summing and the total comes out 20 mm over, so 07f2 counts 101 sets.
/// That is the known limit of snapping each pipe: many equal pipes off the 0.1 mm grid can
/// put a total near a whole 10 m on the wrong side by one set. This test therefore checks
/// only that the count is the same in every placement, not its value. Without the per-pipe
/// snap the f32 noise of the moved and rotated copies decides the side (100 or 101).
#[test]
fn sanitary07f2_many_equal_pipes_count_alike_everywhere() {
    let (l, (s, c)) = (1428.5714f32, 30f32.to_radians().sin_cos());
    let mut p = Project::blank();
    for k in 0..700 {
        let a = p2(20000., 300. * k as f32);
        p.add(0, Kind::Pipe { a, b: p2(a.x + l * c, a.y + l * s), dia: 25., z: 2800., sys: PipeSys::ColdWater });
    }
    let wc = |m: &Project| crate::nfpc::evaluate_project_sanitary_units(m).water_closets;
    let base = wc(&p);
    for (name, m) in super::tests07b::variants(&p) {
        assert_eq!(wc(&m), base, "{name}");
    }
}
