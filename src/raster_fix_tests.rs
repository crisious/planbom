//! 5B-1 review fixes in the raster: faces at the same depth, and thin pieces cut by the box.
//! Expected values are worked out by hand in the comments.

use super::*;
use crate::nwd::{Geos, Rec, RecKind};
use crate::view3d::{v3, Face};

/// A rod lo..hi as one record of six quads.
fn rod(lo: [f32; 3], hi: [f32; 3]) -> Geos {
    let c = |i: usize| [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
    let quads = [[c(0), c(2), c(3), c(1)], [c(4), c(5), c(7), c(6)], [c(0), c(1), c(5), c(4)], [c(2), c(6), c(7), c(3)], [c(0), c(4), c(6), c(2)], [c(1), c(3), c(7), c(5)]];
    let (mut pos, mut idx) = (vec![], vec![]);
    for q in quads {
        let b = pos.len() as u32;
        pos.extend_from_slice(&q);
        idx.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
    }
    let rec = Rec { kind: RecKind::Tri, v0: 0, vn: pos.len() as u32, i0: 0, ino: idx.len() as u32, lo, hi, rgba: None };
    Geos { recs: vec![rec], nrm: vec![[0; 3]; pos.len()], pos, idx }
}

/// Top view, 0.1 px/mm: x = 0 mm is pixel 50, x = 1000 mm is pixel 150; y = 500 is row 100.
fn top() -> Shot {
    Shot { eye: Eye { right: v3(1.0, 0.0, 0.0), up: v3(0.0, 1.0, 0.0), dir: v3(0.0, 0.0, 1.0), target: v3(500.0, 500.0, 500.0), scale: 0.1 }, w: 200, h: 200, mid: [100.0; 2], ss: 1, style: Style::Consistent, dark: false, least: 0.0 }
}

/// The pixel columns on rows 99..=101 where the rod is drawn.
fn rod_columns(thick: f32, clip: Option<([f32; 3], [f32; 3])>) -> Vec<i32> {
    let part = Part { rec: 0, item: 0, rgba: [200, 100, 40, 255], m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3], class: BUILDING };
    let g = rod([0.0, 500.0 - thick / 2.0, 500.0 - thick / 2.0], [1000.0, 500.0 + thick / 2.0, 500.0 + thick / 2.0]);
    let b = Batch { geos: &g, parts: std::slice::from_ref(&part), shown: &[0], org: [0.0; 3], base: 1, slices: [Slice::ALL; 2], clip };
    let mut f = Frame::default();
    f.draw(&[b], &[], &top(), 1);
    (0..200).filter(|x| (99..=101).any(|y| f.id_at(*x as f32 + 0.5, y as f32 + 0.5) == 1)).collect()
}

/// Must 3: a rod 1000 mm long and thinner than a pixel (2, 5, 9 mm = 0.2, 0.5, 0.9 px) is
/// drawn as a line; with the box ending at x = 600 mm (pixel 50 + 60 = 110) the line stops
/// there instead of running on to pixel 150. Thicker rods (12, 20 mm) are cut as meshes.
/// Without the box a line ends on pixel 150 (x = 1000 mm is 150.0) and a mesh on 149 (the
/// samples are at the pixels' middles, and 150.5 is past its side).
#[test]
fn f3_a_thin_rod_stops_at_the_box() {
    let clip = Some(([-100.0, -100.0, -100.0], [600.0, 1100.0, 1100.0]));
    for thick in [2.0f32, 5.0, 9.0, 12.0, 20.0] {
        let all = rod_columns(thick, None);
        let end = if thick < 10.0 { 150 } else { 149 };
        assert_eq!((all.first(), all.last()), (Some(&50), Some(&end)), "{thick} mm without the box");
        let cut = rod_columns(thick, clip);
        let last = *cut.last().expect("drawn");
        assert!((109..=110).contains(&last), "{thick} mm: last pixel {last}, the box ends at 110");
        assert_eq!(cut.first(), Some(&50), "{thick} mm: starts at x = 0");
    }
}

/// Must 3: the middle of the rod (x = 500 mm) outside the box and its end inside: the part
/// in the box is drawn (box from x = 700 mm, pixel 120, to the end at 150).
#[test]
fn f3_a_thin_rod_with_its_middle_outside() {
    let clip = Some(([700.0, -100.0, -100.0], [1100.0, 1100.0, 1100.0]));
    for thick in [2.0f32, 9.0] {
        let cut = rod_columns(thick, clip);
        let (first, last) = (*cut.first().expect("drawn"), *cut.last().expect("drawn"));
        assert!((120..=121).contains(&first), "{thick} mm: first pixel {first}");
        assert_eq!(last, 150, "{thick} mm");
    }
    // all of it outside: nothing
    assert!(rod_columns(2.0, Some(([1100.0, -100.0, -100.0], [1500.0, 1100.0, 1100.0]))).is_empty());
}

fn face(pts: Vec<V3>, c: Color32) -> Face {
    Face { pts, n: v3(0.0, 0.0, 1.0), color: c, edge: c, edges: 0, id: 1, alpha: 255, lines: None, solid: 0, cut: false }
}

/// A view from above at an angle, so that the depth changes across the picture, 4 px/m.
fn slant() -> Shot {
    let d = v3(0.3, -0.5, 0.812).norm();
    let right = (v3(1.0, 0.0, 0.0) - d * d.x).norm();
    let up = v3(d.y * right.z - d.z * right.y, d.z * right.x - d.x * right.z, d.x * right.y - d.y * right.x);
    Shot { eye: Eye { right, up, dir: d, target: v3(25000.0, 25000.0, 0.0), scale: 0.004 }, w: 300, h: 300, mid: [150.0; 2], ss: 1, style: Style::Consistent, dark: false, least: 0.0 }
}

/// Counts of the samples in the middle 100 x 100 that show the first and the second face.
fn counts(faces: &[Face], shot: &Shot) -> (usize, usize) {
    let mut f = Frame::default();
    f.draw(&[], faces, shot, 1);
    let (mut a, mut b) = (0, 0);
    for y in 100..200 {
        for x in 100..200 {
            match f.id_at(x as f32 + 0.5, y as f32 + 0.5) {
                id if id == FACES => a += 1,
                id if id == FACES + 1 => b += 1,
                _ => {}
            }
        }
    }
    (a, b)
}

/// Must 2: two faces in the same plane (like two walls that meet): one wins everywhere, the
/// one drawn first, with no pattern of the two. Square 0..50 m split one way, and the same
/// square split by its other corners, both at z = 0 (the same plane, different triangles).
#[test]
fn f2_faces_at_the_same_depth_do_not_speckle() {
    let (red, blue) = (Color32::from_rgb(220, 40, 40), Color32::from_rgb(40, 40, 220));
    let sq = |z: f32| vec![v3(0.0, 0.0, z), v3(50000.0, 0.0, z), v3(50000.0, 50000.0, z), v3(0.0, 50000.0, z)];
    let turned = |z: f32| vec![v3(50000.0, 0.0, z), v3(50000.0, 50000.0, z), v3(0.0, 50000.0, z), v3(0.0, 0.0, z)];
    let shot = slant();
    assert_eq!(counts(&[face(sq(0.0), red), face(turned(0.0), blue)], &shot), (10_000, 0), "the first drawn wins all 100 x 100");
    assert_eq!(counts(&[face(turned(0.0), blue), face(sq(0.0), red)], &shot), (10_000, 0));
    // 0.1 mm apart is still the same place: no pattern either way
    assert_eq!(counts(&[face(sq(0.1), red), face(turned(0.0), blue)], &shot), (10_000, 0));
    assert_eq!(counts(&[face(sq(0.0), red), face(turned(0.1), blue)], &shot), (10_000, 0));
}

/// Must 2: a face really in front still wins, whatever the order: 1, 2 and 5 mm above, as a
/// pipe on a wall or a thin plate. The view looks down, so higher is nearer.
#[test]
fn f2_a_face_in_front_wins() {
    let (red, blue) = (Color32::from_rgb(220, 40, 40), Color32::from_rgb(40, 40, 220));
    let sq = |z: f32| vec![v3(0.0, 0.0, z), v3(50000.0, 0.0, z), v3(50000.0, 50000.0, z), v3(0.0, 50000.0, z)];
    let turned = |z: f32| vec![v3(50000.0, 0.0, z), v3(50000.0, 50000.0, z), v3(0.0, 50000.0, z), v3(0.0, 0.0, z)];
    let shot = slant();
    for gap in [1.0f32, 2.0, 5.0] {
        assert_eq!(counts(&[face(sq(0.0), red), face(turned(gap), blue)], &shot), (0, 10_000), "{gap} mm, in front and drawn second");
        assert_eq!(counts(&[face(turned(gap), blue), face(sq(0.0), red)], &shot), (10_000, 0), "{gap} mm, in front and drawn first");
    }
}

// ---------------------------------------------------------------------------
// v3-fix2 (review 2): turned rods, short rods, lids and see-through parts
// ---------------------------------------------------------------------------

/// A box lo..hi as one mesh record (in the units of the part) added to a Geos being built.
fn boxmesh(recs: &mut Vec<Rec>, pos: &mut Vec<[f32; 3]>, idx: &mut Vec<u32>, lo: [f32; 3], hi: [f32; 3]) -> u32 {
    let c = |i: usize| [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
    let quads = [[c(0), c(2), c(3), c(1)], [c(4), c(5), c(7), c(6)], [c(0), c(1), c(5), c(4)], [c(2), c(6), c(7), c(3)], [c(0), c(4), c(6), c(2)], [c(1), c(3), c(7), c(5)]];
    let (v0, i0) = (pos.len() as u32, idx.len() as u32);
    for q in quads {
        let b = pos.len() as u32 - v0;
        pos.extend_from_slice(&q);
        idx.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
    }
    recs.push(Rec { kind: RecKind::Tri, v0, vn: pos.len() as u32 - v0, i0, ino: idx.len() as u32 - i0, lo, hi, rgba: None });
    recs.len() as u32 - 1
}

/// Review 2, mutants 206 and 221: rods 2 mm thick (0.2 px) built along x in their record
/// and turned and moved by their part, as in a linked model. The box ends at x = 600 and
/// y = 600. No sample may lie more than 10 mm (1 px) past the box. The same cases as the
/// review's probe `rv6_rods`. A rod along x = 600.5 (outside, along a side) draws nothing;
/// one along x = 599.5 (inside) is drawn. The rod "across both sides" only touches the
/// box's corner (x = 550 + 850 t, y = -200 + 1700 t meets x = 600 and y = -100 at t = 1/17).
#[test]
fn g_turned_rods_stop_at_the_box() {
    let sh = top();
    let clip = Some(([-100.0f32, -100.0, -100.0], [600.0f32, 600.0, 1100.0]));
    let cases: [(&str, [f32; 2], [f32; 2]); 8] = [
        ("slant 30 deg across x = 600", [300.0, 100.0], [1100.0, 561.9]),
        ("slant 60 deg across x = 600", [450.0, 100.0], [750.0, 619.6]),
        ("across the corner", [200.0, 200.0], [1000.0, 1000.0]),
        ("across both sides, middle outside", [550.0, -200.0], [1400.0, 1500.0]),
        ("ends on x = 600", [0.0, 300.0], [600.0, 300.0]),
        ("starts on x = 600, outside", [600.0, 300.0], [1200.0, 300.0]),
        ("outside, along x = 600.5", [600.5, -50.0], [600.5, 550.0]),
        ("inside, along x = 599.5", [599.5, -50.0], [599.5, 550.0]),
    ];
    for (name, a, b) in cases {
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        let (cs, sn) = ((b[0] - a[0]) / len, (b[1] - a[1]) / len);
        let (mut recs, mut pos, mut idx) = (vec![], vec![], vec![]);
        let r = boxmesh(&mut recs, &mut pos, &mut idx, [0.0, -1.0, -1.0], [len, 1.0, 1.0]);
        let g = Geos { nrm: vec![[0; 3]; pos.len()], recs, pos, idx };
        let p = Part { rec: r, item: 0, rgba: [200, 100, 40, 255], m: [[cs, sn, 0.0], [-sn, cs, 0.0], [0.0, 0.0, 1.0]], t: [a[0], a[1], 500.0], class: BUILDING };
        let bt = Batch { geos: &g, parts: std::slice::from_ref(&p), shown: &[0], org: [0.0; 3], base: 1, slices: [Slice::ALL; 2], clip };
        let mut f = Frame::default();
        f.draw(&[bt], &[], &sh, 1);
        let (mut drawn, mut beyond) = (0, 0);
        for y in 0..200 {
            for x in 0..200 {
                if f.id_at(x as f32 + 0.5, y as f32 + 0.5) == 0 {
                    continue;
                }
                drawn += 1;
                // pixel middle to the world (0.1 px/mm, x to the right, y up)
                let wx = 500.0 + (x as f32 + 0.5 - 100.0) / 0.1;
                let wy = 500.0 - (y as f32 + 0.5 - 100.0) / 0.1;
                if (wx - 600.0).max(wy - 600.0) > 10.0 {
                    beyond += 1;
                }
            }
        }
        assert_eq!(beyond, 0, "{name}: {beyond} of {drawn} samples more than 1 px past the box");
        match name {
            "outside, along x = 600.5" => assert_eq!(drawn, 0, "{name}"),
            "starts on x = 600, outside" => {}
            // review 3: this one only touches the corner (600, -100) of the box, so at most
            // the sample or two at that corner is drawn
            "across both sides, middle outside" => assert!(drawn <= 2, "{name}: {drawn}"),
            _ => assert!(drawn > 20, "{name}: {drawn}"),
        }
    }
}

/// The pixel columns on rows 99..=101 of a 2 mm rod x0..x1 along y = 500.
fn short_columns(x0: f32, x1: f32, clip: Option<([f32; 3], [f32; 3])>) -> Vec<i32> {
    let part = Part { rec: 0, item: 0, rgba: [200, 100, 40, 255], m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3], class: BUILDING };
    let g = rod([x0, 499.0, 499.0], [x1, 501.0, 501.0]);
    let b = Batch { geos: &g, parts: std::slice::from_ref(&part), shown: &[0], org: [0.0; 3], base: 1, slices: [Slice::ALL; 2], clip };
    let mut f = Frame::default();
    f.draw(&[b], &[], &top(), 1);
    (0..200).filter(|x| (99..=101).any(|y| f.id_at(*x as f32 + 0.5, y as f32 + 0.5) == 1)).collect()
}

/// Review 2, mutant 207: a short thin rod, 50 mm (5 px) long, from x = 570 to 620 across
/// the side x = 600 (pixel 110). Its middle (595) is in the box, yet it is cut at the side
/// like a long one: only a piece shorter than a pixel is judged by its middle. Without
/// the box it ends on pixel 112 (x = 620).
#[test]
fn g_a_short_thin_rod_is_cut_too() {
    let clip = Some(([-100.0f32, -100.0, -100.0], [600.0f32, 1100.0, 1100.0]));
    assert_eq!(short_columns(570.0, 620.0, None).last(), Some(&112));
    let cut = short_columns(570.0, 620.0, clip);
    assert_eq!(cut.first(), Some(&107));
    let last = *cut.last().expect("drawn");
    assert!((109..=110).contains(&last), "last pixel {last}, the box ends at 110");
    // 0.5 px long, middle inside: drawn whole as a dot; middle outside: not drawn
    assert!(!short_columns(597.0, 602.0, clip).is_empty());
    assert!(short_columns(601.0, 606.0, clip).is_empty());
}

/// Review 2, mutant 201: the lid of a linked part is drawn where it is nearer, even by
/// 0.1 mm: a plate of the same model 0.1 mm behind the lid (drawn before it) does not show
/// through. Seen from above: the lid at z = 500, the plate's top at 499.9. Both lids: the
/// section box's (its top at 500) and the storey cut's (a slice up to 500, no box).
#[test]
fn g_a_lid_in_front_by_a_little_wins() {
    let (mut recs, mut pos, mut idx) = (vec![], vec![], vec![]);
    let plate = boxmesh(&mut recs, &mut pos, &mut idx, [0.0, 0.0, 499.0], [1000.0, 1000.0, 499.9]);
    let cube = boxmesh(&mut recs, &mut pos, &mut idx, [200.0, 200.0, 0.0], [800.0, 800.0, 1000.0]);
    let g = Geos { nrm: vec![[0; 3]; pos.len()], recs, pos, idx };
    let one = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let parts = [
        Part { rec: plate, item: 0, rgba: [40, 40, 220, 255], m: one, t: [0.0; 3], class: BUILDING },
        Part { rec: cube, item: 1, rgba: [220, 40, 40, 255], m: one, t: [0.0; 3], class: BUILDING },
    ];
    let sh = Shot { eye: Eye { target: v3(500.0, 500.0, 0.0), ..top().eye }, ..top() };
    let upto = Slice { lo: f32::MIN, hi: 500.0, lift: 0.0, on: true };
    for (name, clip, slices) in [("box", Some(([-100.0f32, -100.0, -100.0], [1100.0f32, 1100.0, 500.0])), [Slice::ALL; 2]), ("storey cut", None, [upto; 2])] {
        let b = Batch { geos: &g, parts: &parts, shown: &[0, 1], org: [0.0; 3], base: 1, slices, clip };
        let mut f = Frame::default();
        f.draw(&[b], &[], &sh, 1);
        // pixel (100, 100) is (500, 500): inside the cube, so the lid; (65, 100) is (150, 500),
        // the plate beside the cube
        assert_eq!(f.id_at(100.5, 100.5), 2, "{name}: the lid of the cube");
        assert_eq!(f.near_at(100.5, 100.5), Some(500.0), "{name}");
        assert_eq!(f.id_at(65.5, 100.5), 1, "{name}: the plate");
        assert_eq!(f.near_at(65.5, 100.5), Some(499.9), "{name}");
    }
}

/// Review 2, mutant 202: a see-through part of a linked model 0.1 mm in front of a face is
/// seen (its colour is mixed in); it does not wait for 0.2 mm like a solid one.
#[test]
fn g_glass_a_little_in_front_is_seen() {
    let wall = face(vec![v3(0.0, 0.0, 0.0), v3(1000.0, 0.0, 0.0), v3(1000.0, 1000.0, 0.0), v3(0.0, 1000.0, 0.0)], Color32::from_rgb(220, 220, 220));
    let sh = Shot { eye: Eye { target: v3(500.0, 500.0, 0.0), ..top().eye }, ..top() };
    let colour = |glass: bool| {
        let (mut recs, mut pos, mut idx) = (vec![], vec![], vec![]);
        let r = boxmesh(&mut recs, &mut pos, &mut idx, [0.0, 0.0, -0.5], [1000.0, 1000.0, 0.1]);
        let g = Geos { nrm: vec![[0; 3]; pos.len()], recs, pos, idx };
        let p = Part { rec: r, item: 0, rgba: [20, 60, 240, 100], m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3], class: BUILDING };
        let b = Batch { geos: &g, parts: std::slice::from_ref(&p), shown: &[0], org: [0.0; 3], base: 1, slices: [Slice::ALL; 2], clip: None };
        let mut f = Frame::default();
        f.draw(if glass { std::slice::from_ref(&b) } else { &[] }, std::slice::from_ref(&wall), &sh, 1);
        f.image(&|_| None, 1)[100 * 200 + 100]
    };
    let (plain, with) = (colour(false), colour(true));
    assert_ne!(plain, with, "the glass 0.1 mm in front shows");
    assert!(with.b() > with.r(), "bluer: {with:?}");
}

/// Review 2, mutant 222: thin rods cut by the box are drawn alike whether the picture is
/// drawn in one band or split between threads in bands of rows (the job's rows must cover
/// the whole line). 2 mm rods at many slopes through the box's side x = 600.
#[test]
fn g_cut_rods_the_same_in_bands() {
    let sh = top();
    let clip = Some(([-100.0f32, -100.0, -100.0], [600.0f32, 1100.0, 1100.0]));
    let mut parts = vec![];
    let (mut recs, mut pos, mut idx) = (vec![], vec![], vec![]);
    for i in 0..24u32 {
        let ang = 0.1 + i as f32 * 0.13;
        let (cs, sn) = (ang.cos(), ang.sin());
        let len = 350.0 + 17.0 * i as f32;
        let r = boxmesh(&mut recs, &mut pos, &mut idx, [0.0, -1.0, -1.0], [len, 1.0, 1.0]);
        let a = [600.0 - cs * len * 0.5, 500.0 - sn * len * 0.5 + (i as f32 - 12.0) * 7.0];
        parts.push(Part { rec: r, item: i, rgba: [200, 100, 40, 255], m: [[cs, sn, 0.0], [-sn, cs, 0.0], [0.0, 0.0, 1.0]], t: [a[0], a[1], 500.0], class: BUILDING });
    }
    let g = Geos { nrm: vec![[0; 3]; pos.len()], recs, pos, idx };
    let shown: Vec<u32> = (0..parts.len() as u32).collect();
    let b = Batch { geos: &g, parts: &parts, shown: &shown, org: [0.0; 3], base: 1, slices: [Slice::ALL; 2], clip };
    let ids = |threads: usize| {
        let mut f = Frame::default();
        f.draw(std::slice::from_ref(&b), &[], &sh, threads);
        (0..200 * 200).map(|i| f.id_at((i % 200) as f32 + 0.5, (i / 200) as f32 + 0.5)).collect::<Vec<u32>>()
    };
    let one = ids(1);
    // 480 samples of the 24 rods are drawn (the parts inside the box)
    let n = one.iter().filter(|i| **i != 0).count();
    assert_eq!(n, 480);
    for threads in [2, 3, 4, 8] {
        let many = ids(threads);
        let differ = (0..one.len()).filter(|i| one[*i] != many[*i]).count();
        assert_eq!(differ, 0, "{threads} threads");
    }
}
