//! 07e: two straight through pairs whose sections have equal areas (400x200 against
//! 200x400) were told apart by member ID, so renumbering the model changed the fitting.
//! The dimensions decide now: the wider section is the through run. Checked under
//! renumbering, order, direction, translation and rotation (`check` of 07c).
use super::tests07c::check;
use crate::mepnet::RunClass;
use crate::model::{p2, DuctSys, Kind, Project};

/// Four ducts from (0,0): north and south `ns`, west and east `we` (w, h), 2500 mm long
/// (not a multiple of the 1.2 m flange pitch).
fn cross(ns: [(f32, f32); 2], we: [(f32, f32); 2]) -> Project {
    let mut p = Project::blank();
    for (b, (w, h)) in [((0., 2500.), ns[0]), ((0., -2500.), ns[1]), ((-2500., 0.), we[0]), ((2500., 0.), we[1])] {
        p.add(0, Kind::Duct { a: p2(0., 0.), b: p2(b.0, b.1), w, h, z: 3300., sys: DuctSys::Supply });
    }
    p
}

/// By hand: 400x200 through and 200x400 branches give a cross 400x200 x 200x400, whichever
/// pair is drawn north-south or numbered lower.
#[test]
fn rank07e_equal_areas_are_decided_by_the_dimensions() {
    let class = RunClass::Duct(DuctSys::Supply);
    let want = ["크로스 400x200 x 200x400"];
    check(&cross([(400., 200.), (400., 200.)], [(200., 400.), (200., 400.)]), &want, class, &[]);
    check(&cross([(200., 400.), (200., 400.)], [(400., 200.), (400., 200.)]), &want, class, &[]);
    // A square 300x300 pair (90,000 mm2) against a 450x200 pair (90,000 mm2): the wider
    // 450x200 runs through.
    let want = ["크로스 450x200 x 300x300"];
    check(&cross([(300., 300.), (300., 300.)], [(450., 200.), (450., 200.)]), &want, class, &[]);
    check(&cross([(450., 200.), (450., 200.)], [(300., 300.), (300., 300.)]), &want, class, &[]);
}
