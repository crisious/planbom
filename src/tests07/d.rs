//! 07d: at a crossing whose main bends by up to 10 degrees, the main is still the through
//! run. `bend()` treats up to 10 degrees as straight for the flow; the fitting count did
//! not: an exactly straight branch pair beat a main bent by more than TIE_DEG (0.25), and
//! the main reducer was lost. Now every pair within 10 degrees is straight and, among
//! straight pairs, the larger section is the through run. Checked under renumbering,
//! order, direction, translation and rotation (`check` of 07c, no drawn lengths).
use super::tests07c::check;
use crate::mepnet::RunClass;
use crate::model::{p2, DuctSys, Kind, Project};

/// The crossing of `fit06_a_one_degree_bend_is_not_merged`: an 850x400 main (0,0) to
/// (0,-3000), a 700x400 main 2500 mm long at `deg` from north, 350x200 branches west and
/// east. (2500, not 2400 as there: a 2400 mm duct is exactly two 1.2 m flange pitches and
/// `(len_m / 1.2).ceil()` in autoroute.rs gives 2 or 3 flanges after a move or rotation,
/// 17,646 won apart, before and after 07; reported separately.)
fn kink(deg: f32) -> Project {
    let r = deg.to_radians();
    let mut p = Project::blank();
    for (b, w, h) in [((0., -3000.), 850., 400.), ((2500. * r.sin(), 2500. * r.cos()), 700., 400.), ((-1600., 0.), 350., 200.), ((2500., 0.), 350., 200.)] {
        p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(b.0, b.1), w, h, z: 3300., sys: DuctSys::Supply });
    }
    p
}

/// By hand: up to 10 degrees the main runs through, a cross 850x400 x 350x200 and the main
/// reducer 850x400 x 700x400, as at 0 degrees. Beyond 10 degrees the main really turns and
/// the straight branch pair is the through run: one cross 350x200 x 700x400 x 850x400.
#[test]
fn kink07d_a_main_bent_within_10_degrees_keeps_its_reducer() {
    let class = RunClass::Duct(DuctSys::Supply);
    for deg in [0f32, 0.2, 0.26, 0.5, 1., 2., 5., 9., 9.9] {
        check(&kink(deg), &["레듀서 850x400 x 700x400", "크로스 850x400 x 350x200"], class, &[]);
    }
    for deg in [10.5f32, 11., 15., 30.] {
        check(&kink(deg), &["크로스 350x200 x 700x400 x 850x400"], class, &[]);
    }
}
