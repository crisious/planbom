//! 5B V4: linked models cut on all six sides of the section box. Expected values are worked
//! out by hand in the comments.

use super::*;
use crate::nwd::{Geos, Rec, RecKind};
use crate::view3d::v3;

const RGB: [u8; 3] = [200, 100, 40];

/// A closed mesh of quads (corners counter-clockwise seen from outside) as one record.
fn mesh(quads: &[[[f32; 3]; 4]]) -> Geos {
    let mut pos = vec![];
    let mut idx = vec![];
    for q in quads {
        let b = pos.len() as u32;
        pos.extend_from_slice(q);
        idx.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
    }
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in &pos {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let n = pos.len() as u32;
    let rec = Rec { kind: RecKind::Tri, v0: 0, vn: n, i0: 0, ino: idx.len() as u32, lo, hi, rgba: None };
    Geos { recs: vec![rec], nrm: vec![[0; 3]; pos.len()], pos, idx }
}

/// An axis-aligned box lo..hi.
fn block(lo: [f32; 3], hi: [f32; 3]) -> Vec<[[f32; 3]; 4]> {
    let c = |i: usize| [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
    vec![
        [c(0), c(2), c(3), c(1)],
        [c(4), c(5), c(7), c(6)],
        [c(0), c(1), c(5), c(4)],
        [c(2), c(6), c(7), c(3)],
        [c(0), c(4), c(6), c(2)],
        [c(1), c(3), c(7), c(5)],
    ]
}

fn part() -> Part {
    Part { rec: 0, item: 0, rgba: [RGB[0], RGB[1], RGB[2], 255], m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3], class: BUILDING }
}

fn shot(dir: V3, right: V3, up: V3, target: V3, scale: f32, size: usize) -> Shot {
    Shot { eye: Eye { right, up, dir, target, scale }, w: size, h: size, mid: [size as f32 * 0.5; 2], ss: 1, style: Style::Consistent, dark: false, least: 0.0 }
}

fn draw(g: &Geos, clip: Option<([f32; 3], [f32; 3])>, s: &Shot) -> Frame {
    let parts = [part()];
    let b = Batch { geos: g, parts: &parts, shown: &[0], org: [0.0; 3], base: 1, slices: [Slice::ALL; 2], clip };
    let mut f = Frame::default();
    f.draw(&[b], &[], s, 1);
    f
}

/// The colour of a cut in the Consistent style: 0.72 of the base.
fn cut_rgb() -> [u8; 3] {
    shaded(RGB, 0.72)
}

/// test 8: a linked cube 0..1000 with the box's X max at 500
#[test]
fn v4_cube_cut_at_x_500() {
    let g = mesh(&block([0.0; 3], [1000.0; 3]));
    let clip = Some(([-100.0, -100.0, -100.0], [500.0, 1100.0, 1100.0]));
    // from above, 0.1 px/mm round the middle (500, 500): x = 250 is pixel 75, x = 750 pixel 125
    let top = shot(v3(0.0, 0.0, 1.0), v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(500.0, 500.0, 500.0), 0.1, 200);
    let f = draw(&g, clip, &top);
    assert_eq!(f.id_at(75.5, 100.5), 1, "x = 250 is the part");
    assert_eq!(f.id_at(125.5, 100.5), 0, "x = 750 is cut away");
    let whole = draw(&g, None, &top);
    assert_eq!(whole.id_at(125.5, 100.5), 1);
    // from +X: nearness is x - 500; 500 before the cut, 0 on the lid
    let side = shot(v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0), v3(500.0, 500.0, 500.0), 0.1, 200);
    let before = draw(&g, None, &side).near_at(100.5, 100.5).unwrap();
    let f = draw(&g, clip, &side);
    let after = f.near_at(100.5, 100.5).unwrap();
    assert!((before - 500.0).abs() < 0.5 && after.abs() < 0.5, "{before} -> {after}");
    let img = f.image(&|_| None, 1);
    let c = img[100 * 200 + 100];
    assert_eq!([c.r(), c.g(), c.b()], cut_rgb(), "the lid is drawn as a cut");
}

/// test 9: a square tube, 1000 outside, 600 inside, 2000 long, cut across its middle and
/// looked at along its axis at 0.1 px/mm: the lid has a hole.
#[test]
fn v4_hollow_tube_lid() {
    let (o, i) = (500.0f32, 300.0f32);
    let mut q = vec![];
    let (x0, x1) = (0.0f32, 2000.0f32);
    // outer sides (outward), inner sides (toward the axis), two end rings of 4 quads
    let ring = |r: f32| [[-r, -r], [r, -r], [r, r], [-r, r]];
    let (ro, ri) = (ring(o), ring(i));
    for k in 0..4 {
        let (a, b) = (ro[k], ro[(k + 1) % 4]);
        q.push([[x0, a[0], a[1]], [x0, b[0], b[1]], [x1, b[0], b[1]], [x1, a[0], a[1]]]);
        let (a, b) = (ri[k], ri[(k + 1) % 4]);
        q.push([[x0, b[0], b[1]], [x0, a[0], a[1]], [x1, a[0], a[1]], [x1, b[0], b[1]]]);
        for x in [x0, x1] {
            q.push([[x, ro[k][0], ro[k][1]], [x, ro[(k + 1) % 4][0], ro[(k + 1) % 4][1]], [x, ri[(k + 1) % 4][0], ri[(k + 1) % 4][1]], [x, ri[k][0], ri[k][1]]]);
        }
    }
    let g = mesh(&q);
    let clip = Some(([-100.0, -600.0, -600.0], [1000.0, 600.0, 600.0]));
    let s = shot(v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0), v3(1000.0, 0.0, 0.0), 0.1, 160);
    let f = draw(&g, clip, &s);
    // pixel centres on the lid (nearness 0, the cut at x = 1000): the outer square is pixels
    // 30..130, the hole 50..110, so 100 x 100 - 60 x 60 = 6,400
    let mut lid = 0;
    for y in 0..160 {
        for x in 0..160 {
            if f.near_at(x as f32 + 0.5, y as f32 + 0.5).is_some_and(|z| z.abs() < 0.5) {
                lid += 1;
            }
        }
    }
    assert!((6_300..=6_500).contains(&lid), "{lid} lid pixels");
    let img = f.image(&|_| None, 1);
    let c = img[40 * 160 + 80];
    assert_eq!([c.r(), c.g(), c.b()], cut_rgb(), "the ring is drawn as a cut");
    assert_eq!(img[80 * 160 + 80].a(), 0, "nothing in the hole");

}

/// test 10: a triangle whose corners are all outside and which crosses all six sides: the
/// plane x + y + z = 1500 meets the box 0..1000 in a regular hexagon with sides 1000/sqrt 2,
/// area 3 sqrt 3 / 2 x 500,000 = 1,299,038 mm2.
#[test]
fn v4_triangle_across_six_sides() {
    let w = [[3000.0f32, -750.0, -750.0], [-750.0, 3000.0, -750.0], [-750.0, -750.0, 3000.0]];
    let vx = |p: [f32; 3]| Vx { x: p[0], y: p[1], z: p[2], a: 0.0, b: 0.0, e: 0.0 };
    let c = [vx(w[0]), vx(w[1]), vx(w[2])];
    let sx = Six { lo: [0.0; 3], hi: [1000.0; 3], lids: [None; 3] };
    let mut out = [(Vx::default(), [0f32; 3]); 10];
    let n = clip6(&c, &w, &sx, &mut out);
    assert!((3..=9).contains(&n), "{n} corners");
    assert_eq!(n, 6);
    let mut a = [0.0f64; 3];
    for k in 0..n {
        let (p, q) = (out[k].1.map(|v| v as f64), out[(k + 1) % n].1.map(|v| v as f64));
        a[0] += (p[1] - q[1]) * (p[2] + q[2]);
        a[1] += (p[2] - q[2]) * (p[0] + q[0]);
        a[2] += (p[0] - q[0]) * (p[1] + q[1]);
    }
    let area = 0.5 * (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    assert!((area - 1_299_038.1).abs() < 1_299.0, "area {area}");
    assert!(out[..n].iter().all(|p| p.1.iter().all(|v| (-0.01..=1000.01).contains(v))));
}

/// Without a box nothing changes; with one fully round the part nothing is cut.
#[test]
fn v4_box_round_everything_changes_nothing() {
    let g = mesh(&block([0.0; 3], [1000.0; 3]));
    let s = shot(v3(0.6, -0.5, 0.62).norm(), v3(0.64, 0.77, 0.0).norm(), v3(-0.48, 0.4, 0.78).norm(), v3(500.0, 500.0, 500.0), 0.12, 180);
    let a = draw(&g, None, &s).image(&|_| None, 1);
    let b = draw(&g, Some(([-10.0; 3], [1010.0; 3])), &s).image(&|_| None, 1);
    assert!(a == b);
}

/// Lines are cut at the box; points outside go.
#[test]
fn v4_lines_and_points() {
    let pos = vec![[0.0, 500.0, 500.0], [1000.0, 500.0, 500.0], [900.0, 200.0, 500.0]];
    let lines = Rec { kind: RecKind::Line, v0: 0, vn: 2, i0: 0, ino: 2, lo: [0.0, 500.0, 500.0], hi: [1000.0, 500.0, 500.0], rgba: None };
    let pts = Rec { kind: RecKind::Point, v0: 2, vn: 1, i0: 2, ino: 0, lo: [900.0, 200.0, 500.0], hi: [900.0, 200.0, 500.0], rgba: None };
    let g = Geos { recs: vec![lines, pts], nrm: vec![[0; 3]; 3], pos, idx: vec![0, 1] };
    let parts = [part(), Part { rec: 1, item: 1, ..part() }];
    let top = shot(v3(0.0, 0.0, 1.0), v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(500.0, 500.0, 500.0), 0.1, 200);
    let clip = Some(([-10.0, 100.0, 0.0], [500.0, 900.0, 1000.0]));
    let b = Batch { geos: &g, parts: &parts, shown: &[0, 1], org: [0.0; 3], base: 1, slices: [Slice::ALL; 2], clip };
    let mut f = Frame::default();
    f.draw(&[b], &[], &top, 1);
    // the line runs along pixel row 100 from x = 50 (0 mm) to 150 (1000 mm); cut at 500 mm (pixel 100)
    assert_eq!(f.id_at(75.5, 100.5), 1);
    assert_eq!(f.id_at(125.5, 100.5), 0, "the line stops at the box");
    // the point at x = 900 mm is outside
    assert_eq!(f.id_at(140.5, 70.5), 0);
}

/// The lid stops at the other sides of the box: the cube 0..1000 cut at X 500 and Y 500, seen
/// from +X (right is +Y): y = 250 is pixel 75, on the lid; y = 750 is pixel 125, cut away.
#[test]
fn v4_lid_stops_at_the_other_sides() {
    let g = mesh(&block([0.0; 3], [1000.0; 3]));
    let clip = Some(([-100.0, -100.0, -100.0], [500.0, 500.0, 1100.0]));
    let side = shot(v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0), v3(500.0, 500.0, 500.0), 0.1, 200);
    let f = draw(&g, clip, &side);
    assert!(f.near_at(75.5, 100.5).is_some_and(|z| z.abs() < 0.5), "on the lid at x = 500");
    assert_eq!(f.id_at(125.5, 100.5), 0, "nothing past y = 500");
    // seen from +Y the Y lid is the near one: nearness y - 500 = 0 at x = 250 (right is -X there)
    let back = shot(v3(0.0, 1.0, 0.0), v3(-1.0, 0.0, 0.0), v3(0.0, 0.0, 1.0), v3(500.0, 500.0, 500.0), 0.1, 200);
    let f = draw(&g, clip, &back);
    assert!(f.near_at(125.5, 100.5).is_some_and(|z| z.abs() < 0.5));
    assert_eq!(f.id_at(75.5, 100.5), 0, "x = 750 is cut away");
}
