//! 07j: a plan gap of exactly JOIN_MM (150.0 mm) always joins and 150.1 mm never does, and
//! two ends exactly END_MEET_MM (50.0 mm) apart always meet and 50.1 mm apart never do,
//! whatever the placement. The old margin of 0.01 mm (none for END_MEET_MM) sat inside
//! the f32 noise of a copy moved or rotated far from the origin (the 300-sweep case 255
//! at 33 degrees, a 25A end 150.0 mm off another 25A). The margin now follows the size of
//! the coordinates (`mepnet::grid_margin`), so near the origin it stays 0.01 mm.
use super::tests07b::{fits, variants};
use crate::model::{p2, Kind, PipeSys, Project, P2};

/// A 100A main along y at x = 1000 from y = 0 to 6000 (outline x = 950..1050) and a 25A
/// branch along x at y = 3000 whose end stops `gap` mm off the outline (x = 1050 + gap).
fn reach(gap: f32) -> Project {
    let mut p = Project::blank();
    let f = PipeSys::Fire;
    p.add(0, Kind::Pipe { a: p2(1000., 0.), b: p2(1000., 6000.), dia: 100., z: 3550., sys: f });
    p.add(0, Kind::Pipe { a: p2(1050. + gap, 3000.), b: p2(4000., 3000.), dia: 25., z: 3550., sys: f });
    p
}

/// The 300-sweep case 255 pair: a 25A fire pipe along y at x = 25650 from y = 7350 down to
/// y = 5160, and a 25A along y at x = 25812.5 from 9330 to 2970 (outline x = 25800..25825).
/// The first one's end is 150.0 mm off that outline, `gap` moves it out to 150 + `more`.
fn case255(more: f32) -> Project {
    let mut p = Project::blank();
    let f = PipeSys::Fire;
    p.add(0, Kind::Pipe { a: p2(25650. - more, 7350.), b: p2(25650. - more, 5160.), dia: 25., z: 3550., sys: f });
    p.add(0, Kind::Pipe { a: p2(25812.5, 9330.), b: p2(25812.5, 2970.), dia: 25., z: 3550., sys: f });
    p
}

/// Two 50A pipes at 3550 and 2800 (heights 700 mm apart, more than JOIN_DZ_MM), the upper
/// along x ending at (3000, 2000), the lower along y starting `gap` mm further in x.
fn meet(gap: f32) -> Project {
    let mut p = Project::blank();
    let f = PipeSys::Fire;
    p.add(0, Kind::Pipe { a: p2(0., 2000.), b: p2(3000., 2000.), dia: 50., z: 3550., sys: f });
    p.add(0, Kind::Pipe { a: p2(3000. + gap, 2000.), b: p2(3000. + gap, 6000.), dia: 50., z: 2800., sys: f });
    p
}

/// Rotated by `deg` about the origin, then moved by `off`, in f64 and rounded to f32 once,
/// optionally with the storage order reversed.
fn placed(p: &Project, deg: f64, off: (f64, f64), reverse: bool) -> Project {
    let (s, c) = deg.to_radians().sin_cos();
    let f = |q: &mut P2| {
        let (x, y) = (q.x as f64, q.y as f64);
        *q = p2((x * c - y * s + off.0) as f32, (x * s + y * c + off.1) as f32);
    };
    let mut m = p.clone();
    for e in &mut m.elements {
        if let Kind::Pipe { a, b, .. } = &mut e.kind {
            f(a);
            f(b);
        }
    }
    if reverse {
        m.elements.reverse();
    }
    m
}

/// The fittings of `p` in the eight placements of `variants` and at nine angles times
/// five positions from the origin out to the big33 distance (250,000, 180,000), both
/// storage orders; each must be `want`.
fn everywhere(p: &Project, what: &str, want: &[&str], bad: &mut Vec<String>) {
    let mut check = |name: String, m: &Project| {
        let got = fits(m);
        if got != want {
            bad.push(format!("{what} {name}: {got:?}"));
        }
    };
    for (name, m) in variants(p) {
        check(name.into(), &m);
    }
    for deg in [0., 7.3, 15., 33., 45., 90., 137.5, 211., 300.] {
        for off in [(0., 0.), (1000., -2000.), (30000., 20000.), (123456.7, -98765.4), (250000., 180000.)] {
            for reverse in [false, true] {
                check(format!("{deg} deg at {off:?} reversed {reverse}"), &placed(p, deg, off, reverse));
            }
        }
    }
}

/// By hand: the branch end at 150.0 mm joins the main's side, a tee 100A x 25A; at
/// 150.1 mm the two pipes stay apart and there is no fitting. In case 255 both ends of the
/// 25A at x = 25650 are 150.0 mm off the other's outline, so both join it (a loop, two 25A
/// tees) as in the sweep model at its base placement; at 150.1 mm neither does. The ends
/// 50.0 mm apart meet for a vertical link and turn twice through it (two 50A elbows); at
/// 50.1 mm they do not meet and there is no fitting. Before 07j the 33-degree copy far
/// from the origin joined one end only in case 255, and the rot15 copy of the 50.0 mm meet
/// did not meet.
#[test]
fn join07j_boundary_gaps_in_every_placement() {
    let mut bad = vec![];
    everywhere(&reach(150.), "reach 150.0", &["티(T) 100A x 25A"], &mut bad);
    everywhere(&reach(150.1), "reach 150.1", &[], &mut bad);
    everywhere(&case255(0.), "case 255 150.0", &["티(T) 25A", "티(T) 25A"], &mut bad);
    everywhere(&case255(0.1), "case 255 150.1", &[], &mut bad);
    everywhere(&meet(50.), "meet 50.0", &["엘보 90도 50A", "엘보 90도 50A"], &mut bad);
    everywhere(&meet(50.1), "meet 50.1", &[], &mut bad);
    assert!(bad.is_empty(), "{} failures: {bad:#?}", bad.len());
}

/// The margin: 0.01 mm near the origin (the 150.02 mm gap of the 4B contact test stays
/// apart), 4 ulp of the largest coordinate further out, never over half of TIE_MM.
#[test]
fn join07j_margin_follows_the_coordinates() {
    use crate::mepnet::grid_margin;
    assert_eq!(grid_margin([p2(550., -400.)]), 0.01);
    // 2^16 .. 2^17: ulp 2^-7, 4 ulp = 0.03125
    assert_eq!(grid_margin([p2(0., 0.), p2(-70000., 5.)]), 0.03125);
    // from 2^17 = 131,072 mm 4 ulp is 0.0625 or more: held at 0.05
    assert_eq!(grid_margin([p2(131072., 0.)]), 0.05);
    assert_eq!(grid_margin([p2(250000., 180000.)]), 0.05);
}
