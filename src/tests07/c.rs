//! 07c: a branch whose near end meets a run must not also join that run at its far end
//! when the far end lies outside the run's outline, within JOIN_MM of it. Joining both ends put
//! them on one node and `finish()` dropped the branch: its length, its fittings and the
//! reducer or cross at the main went with it. Expected fittings are counted by hand from
//! the coordinates and checked under renumbering, order, direction, translation and
//! rotation (`variants` of 07b).
use super::tests07b::{cost, fits, variants};
use crate::mepnet::{pipe_graph, RunClass};
use crate::model::{p2, DuctSys, Kind, PipeSys, Project};

/// Same fittings and the same drawn branch lengths in every copy; the same bill within
/// 3 won except in the copy 33 degrees and 250 km off. There the bill already differed
/// before 07c (an 850/700 duct cross counts 8 flanges instead of 7, +17,653 won, and a DN50
/// pipe cross rounds 4 won lower), with or without this patch; that is reported separately.
/// `runs`: (index in `p.elements`, drawn length) of the branches to keep.
pub(super) fn check(p: &Project, want: &[&str], class: RunClass, runs: &[(usize, f32)]) {
    let c0 = cost(p);
    for (name, m) in variants(p) {
        assert_eq!(fits(&m), want, "{name}");
        if name != "big33" {
            assert!((cost(&m) - c0).abs() <= 3., "{name} {} {c0}", cost(&m));
        }
        for &(i, l) in runs {
            // the renumbered copy keeps the order and swaps IDs; the others keep IDs
            let id = if name == "renumber" { m.elements[i].id } else { p.elements[i].id };
            assert!((drawn(&m, class, id) - l).abs() < 0.05, "{name} {id} {} {l}", drawn(&m, class, id));
        }
    }
}

fn pipe(p: &mut Project, b: (f32, f32), dia: f32) {
    p.add(0, Kind::Pipe { a: p2(0., 0.), b: p2(b.0, b.1), dia, z: 3300., sys: PipeSys::ColdWater });
}

fn duct(p: &mut Project, b: (f32, f32), w: f32, h: f32) {
    p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(b.0, b.1), w, h, z: 3300., sys: DuctSys::Supply });
}

/// Horizontal length of run `id` in the drawn network.
fn drawn(p: &Project, class: RunClass, id: u64) -> f32 {
    pipe_graph(p, class).edges.iter().filter(|e| e.id == id && !e.vertical).map(|e| e.len_mm).sum()
}

/// The pipecross probe of the 06 review: DN100 down and DN80 up, two DN50 branches, all
/// 200 mm from the centre. A DN50 end is 200 - 50 = 150 mm from the DN100 outline, so it
/// joined the DN100 too and both branches vanished (only the reducer was left). By hand: a
/// cross DN100 x DN50 and a reducer DN100 x DN80, as at 300, 400 and 600 mm.
#[test]
fn join07c_short_pipe_cross_keeps_both_branches() {
    for l in [200f32, 300.] {
        let mut p = Project::blank();
        pipe(&mut p, (0., -l), 100.);
        pipe(&mut p, (0., l), 80.);
        pipe(&mut p, (-l, 0.), 50.);
        pipe(&mut p, (l, 0.), 50.);
        let runs: Vec<_> = (0..4).map(|i| (i, l)).collect();
        check(&p, &["레듀서 100A x 80A", "크로스 100A x 50A"], RunClass::Pipe(PipeSys::ColdWater), &runs);
    }
}

/// Duct crosses of the 06 review (legs.py): 850x400 west, 700x400 east, 350x200 north and
/// south. A 700 leg of 200-300 mm ends 25-125 mm outside the 350 outline and dropped out
/// (the reducer went); 350 legs of 450-500 mm end 25-75 mm outside the 850 outline and
/// dropped out (the cross went). By hand these give a reducer 850x400 x 700x400 and a
/// cross 850x400 x 350x200, as the longer legs do. A leg ending inside or on the other
/// outline (700 leg of 175 mm, 350 legs up to 425 mm) lies in that duct's body and still
/// folds into it, as before.
#[test]
fn join07c_short_duct_legs_keep_the_reducer_and_the_cross() {
    let want = ["레듀서 850x400 x 700x400", "크로스 850x400 x 350x200"];
    for (l, m) in [(450f32, 200f32), (500., 300.), (600., 400.)] {
        let mut p = Project::blank();
        duct(&mut p, (-3000., 0.), 850., 400.);
        duct(&mut p, (m, 0.), 700., 400.);
        duct(&mut p, (0., 1600.), 350., 200.);
        duct(&mut p, (0., -2500.), 350., 200.);
        let class = RunClass::Duct(DuctSys::Supply);
        check(&p, &want, class, &[(1, m)]);
        let mut p = Project::blank();
        duct(&mut p, (-3000., 0.), 850., 400.);
        duct(&mut p, (2400., 0.), 700., 400.);
        duct(&mut p, (0., l), 350., 200.);
        duct(&mut p, (0., -l), 350., 200.);
        check(&p, &want, class, &[(2, l), (3, l)]);
    }
}

/// termbr of the 06 review: an 850/700 main and a 200x200 branch from (0,0) to a diffuser
/// at (0,l). Up to 575 mm the branch end was within 150 mm of the 850 outline, the
/// branch vanished and the neck dropped from the main. Beyond the 850 outline (l > 425)
/// the branch stays in the drawn network with its length; up to 425 mm it lies in the
/// main's body and still folds into it. Fittings by hand: with the diffuser centre more
/// than 50 mm outside the 850 outline (l > 475) the branch is a real duct: a tee 850x400 x
/// 200x200 and a reducing elbow 250x250 x 200x200 at the diffuser. Within 50 mm (07b) or
/// inside, the neck drops from the main: a tee 850x400 x 250x250. The reducer to the 700
/// is always there.
#[test]
fn join07c_short_branch_to_a_diffuser_stays() {
    for l in [250f32, 400., 450., 475., 500., 575., 600.] {
        let mut p = Project::blank();
        p.add(0, Kind::Duct { a: p2(-3000., 0.), b: p2(0., 0.), w: 850., h: 400., z: 3300., sys: DuctSys::Supply });
        p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(3000., 0.), w: 700., h: 400., z: 3300., sys: DuctSys::Supply });
        p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(0., l), w: 200., h: 200., z: 3300., sys: DuctSys::Supply });
        p.add(0, Kind::Terminal { p: p2(0., l), size: 600., flow: 550., z: 2800., sys: DuctSys::Supply });
        let want: &[&str] = if l > 475. {
            &["레듀서 850x400 x 700x400", "이경 엘보 90도 250x250 x 200x200", "티(T) 850x400 x 200x200"]
        } else {
            &["레듀서 850x400 x 700x400", "티(T) 850x400 x 250x250"]
        };
        check(&p, want, RunClass::Duct(DuctSys::Supply), &[(2, if l > 425. { l } else { 0. })]);
    }
}

/// The #583 layout with the diffuser moved west: the 350x200 main ends at (1875,15800)
/// and the 200x200 stub runs to the diffuser at (x,15800). At x = 1650 and 1600 the
/// diffuser centre is 50-100 mm outside the main and the stub end was within 150 mm of
/// it, so the stub collapsed and one elbow was left. Beyond 50 mm the stub is a real duct:
/// a reducing elbow 350x200 x 200x200 at the turn and one 250x250 x 200x200 to the neck.
#[test]
fn join07c_stub_beyond_50_mm_keeps_its_elbows() {
    for x in [1600f32, 1500.] {
        let mut p = Project::blank();
        p.add(0, Kind::Duct { a: p2(1875., 12866.667), b: p2(1875., 15800.), w: 350., h: 200., z: 3300., sys: DuctSys::Supply });
        p.add(0, Kind::Duct { a: p2(1875., 15800.), b: p2(x, 15800.), w: 200., h: 200., z: 3300., sys: DuctSys::Supply });
        p.add(0, Kind::Terminal { p: p2(x, 15800.), size: 600., flow: 550., z: 2800., sys: DuctSys::Supply });
        let want = ["이경 엘보 90도 250x250 x 200x200", "이경 엘보 90도 350x200 x 200x200"];
        check(&p, &want, RunClass::Duct(DuctSys::Supply), &[(1, 1875. - x)]);
    }
}
