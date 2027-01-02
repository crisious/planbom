//! 5B V1, V2, V12: the faces of the 3D view and the section box that cuts them. Expected
//! values are worked out by hand (in the comments), not by calling the code again.

use super::*;
use crate::model::{p2, DuctSys, Kind, Project, WallType};

const RED: Color32 = Color32::from_rgb(200, 40, 40);

fn sb(min: [f32; 3], max: [f32; 3]) -> SectionBox {
    SectionBox { enabled: true, min_mm: min, max_mm: max }
}

fn area(f: &Face) -> f64 {
    let p: Vec<[f64; 3]> = f.pts.iter().map(|q| [q.x as f64, q.y as f64, q.z as f64]).collect();
    poly_area(&p)
}

/// Volume from the faces and their outward normals: the sum of (p . n) A / 3.
fn volume(faces: &[Face]) -> f64 {
    faces
        .iter()
        .map(|f| {
            let p = f.pts[0];
            let n = f.n;
            let l = ((n.x * n.x + n.y * n.y + n.z * n.z) as f64).sqrt();
            (p.x as f64 * n.x as f64 + p.y as f64 * n.y as f64 + p.z as f64 * n.z as f64) / l * area(f) / 3.0
        })
        .sum()
}

fn lid_area(faces: &[Face]) -> f64 {
    faces.iter().filter(|f| f.cut).map(area).sum()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= b.abs() * 0.001
}

fn cube(m: &mut Mesh3, lo: [f32; 3], size: f32, id: u64) {
    m.block(p2(lo[0] + size * 0.5, lo[1] + size * 0.5), size, size, 0.0, lo[2], lo[2] + size, RED, RED, id);
}

/// A closed solid from convex floor pieces and a closed outline (counter-clockwise), all one
/// solid: top and bottom are the pieces, the sides follow the outline.
fn extrude(pieces: &[Vec<[f32; 2]>], outline: &[Vec<[f32; 2]>], z0: f32, z1: f32, solid: u32, id: u64) -> Vec<Face> {
    let f = |pts: Vec<V3>, n: V3| Face { pts, n, color: RED, edge: RED, edges: ALL_EDGES, id, alpha: 255, lines: None, solid, cut: false };
    let mut v = vec![];
    for q in pieces {
        v.push(f(q.iter().map(|p| v3(p[0], p[1], z1)).collect(), v3(0.0, 0.0, 1.0)));
        v.push(f(q.iter().rev().map(|p| v3(p[0], p[1], z0)).collect(), v3(0.0, 0.0, -1.0)));
    }
    for ring in outline {
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let e = [b[0] - a[0], b[1] - a[1]];
            let l = (e[0] * e[0] + e[1] * e[1]).sqrt();
            // outward of a counter-clockwise ring is to the right of the edge
            v.push(f(vec![v3(a[0], a[1], z0), v3(b[0], b[1], z0), v3(b[0], b[1], z1), v3(a[0], a[1], z1)], v3(e[1] / l, -e[0] / l, 0.0)));
        }
    }
    v
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<[f32; 2]> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

/// test 1: a wall 4000 x 200 x 3000 cut at Z = 1200
#[test]
fn v2_wall_cut_at_1200() {
    let mut m = Mesh3::default();
    m.box_seg(p2(0.0, 0.0), p2(4000.0, 0.0), 200.0, 0.0, 3000.0, 0.0, 0.0, RED, RED, 7, 10_000.0);
    let out = clip_faces(&m.faces, &sb([-1000.0, -1000.0, -100.0], [5000.0, 1000.0, 1200.0]));
    assert!(out.iter().flat_map(|f| &f.pts).all(|p| p.z <= 1200.0), "nothing above the cut");
    // lid 4000 x 200 = 800,000; volume 4000 x 200 x 1200 = 960,000,000
    assert!(close(lid_area(&out), 800_000.0), "lid {}", lid_area(&out));
    assert!(close(volume(&out), 960_000_000.0), "volume {}", volume(&out));
    let lids: Vec<&Face> = out.iter().filter(|f| f.cut).collect();
    assert!(lids.iter().all(|f| f.n == v3(0.0, 0.0, 1.0) && f.id == 7 && f.edges == 0 && f.alpha == 255));
    // the outline of the lid goes with its first piece: the four sides, 2 x (4000 + 200)
    let outline: f32 = lids[0].lines.as_ref().unwrap().iter().map(|l| (l[1] - l[0]).len()).sum();
    assert!((outline - 8400.0).abs() < 0.5, "outline {outline}");
    // a side that was cut keeps its old edges and not the new one on the cut
    let side = out.iter().find(|f| !f.cut && f.n == v3(0.0, 1.0, 0.0) && f.pts.iter().any(|p| p.x == 0.0)).unwrap();
    for (k, p) in side.pts.iter().enumerate() {
        let q = side.pts[(k + 1) % side.pts.len()];
        if p.z == 1200.0 && q.z == 1200.0 {
            assert_eq!(side.edges & (1 << k), 0, "the new edge on the cut is not drawn");
        }
    }
}

/// test 2: a cube 0..1000 cut by three sides at once
#[test]
fn v2_cube_cut_by_three_sides() {
    let mut m = Mesh3::default();
    cube(&mut m, [0.0, 0.0, 0.0], 1000.0, 1);
    let out = clip_faces(&m.faces, &sb([-100.0, -100.0, -100.0], [600.0, 700.0, 800.0]));
    let by = |n: V3| out.iter().filter(|f| f.cut && f.n == n).map(area).sum::<f64>();
    // x: 700 x 800, y: 600 x 800, z: 600 x 700
    assert!(close(by(v3(1.0, 0.0, 0.0)), 560_000.0), "x {}", by(v3(1.0, 0.0, 0.0)));
    assert!(close(by(v3(0.0, 1.0, 0.0)), 480_000.0), "y {}", by(v3(0.0, 1.0, 0.0)));
    assert!(close(by(v3(0.0, 0.0, 1.0)), 420_000.0), "z {}", by(v3(0.0, 0.0, 1.0)));
    // all six sides of the 600 x 700 x 800 box: 2 x 1,460,000
    let all: f64 = out.iter().map(area).sum();
    assert!(close(all, 2_920_000.0), "surface {all}");
    assert!(close(volume(&out), 336_000_000.0), "volume {}", volume(&out));
}

/// test 3: a DN100 pipe in two chunks of 3000, cut where the chunks meet
#[test]
fn v2_pipe_cut_at_a_chunk_end() {
    let mut m = Mesh3::default();
    m.prism(p2(0.0, 0.0), p2(6000.0, 0.0), 0.0, 100.0, 0.0, 0.0, RED, RED, 3);
    let out = clip_faces(&m.faces, &sb([-100.0, -500.0, -500.0], [3000.0, 500.0, 500.0]));
    // regular octagon with corners 50 from the axis: 2 sqrt(2) 50^2 = 7,071.07; x 3000
    assert!(close(lid_area(&out), 7_071.07), "lid {}", lid_area(&out));
    assert!(close(volume(&out), 21_213_203.0), "volume {}", volume(&out));
    assert!(out.iter().flat_map(|f| &f.pts).all(|p| p.x <= 3000.0));
}

/// test 4: equipment 1000 x 1000 x 2000 turned 45 degrees, cut through its middle
#[test]
fn v2_turned_equipment_cut_through_the_middle() {
    let mut m = Mesh3::default();
    m.block(p2(0.0, 0.0), 1000.0, 1000.0, std::f32::consts::FRAC_PI_4, 0.0, 2000.0, RED, RED, 4);
    let out = clip_faces(&m.faces, &sb([-2000.0, -2000.0, -100.0], [0.0, 2000.0, 2100.0]));
    // diagonal 1000 sqrt(2) = 1414.21 x 2000; half of 1000 x 1000 x 2000
    assert!(close(lid_area(&out), 2_828_427.0), "lid {}", lid_area(&out));
    assert!(close(volume(&out), 1_000_000_000.0), "volume {}", volume(&out));
}

/// test 5: a closed part with a hole, 1000 outside, 600 inside, 500 high, cut at Z 250
#[test]
fn v2_lid_keeps_the_hole_open() {
    let pieces = vec![
        rect(-500.0, -500.0, 500.0, -300.0),
        rect(-500.0, 300.0, 500.0, 500.0),
        rect(-500.0, -300.0, -300.0, 300.0),
        rect(300.0, -300.0, 500.0, 300.0),
    ];
    let outer = rect(-500.0, -500.0, 500.0, 500.0);
    let inner: Vec<[f32; 2]> = rect(-300.0, -300.0, 300.0, 300.0).into_iter().rev().collect();
    let faces = extrude(&pieces, &[outer, inner], 0.0, 500.0, 1, 5);
    let (out, rep) = clip_faces_report(&faces, &sb([-600.0, -600.0, -100.0], [600.0, 600.0, 250.0]));
    // 1000^2 - 600^2 = 640,000
    assert!(close(lid_area(&out), 640_000.0), "lid {}", lid_area(&out));
    assert!(close(volume(&out), 160_000_000.0), "volume 640,000 x 250: {}", volume(&out));
    assert_eq!(rep.open, 0);
    // v at -500, -300, 300, 500: three bands, two pieces in the middle one
    assert_eq!(out.iter().filter(|f| f.cut).count(), 4);
    let middle = |f: &Face| {
        let (x0, x1) = f.pts.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.x), a.1.max(p.x)));
        let (y0, y1) = f.pts.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.y), a.1.max(p.y)));
        x0 < 0.0 && x1 > 0.0 && y0 < 0.0 && y1 > 0.0
    };
    assert!(!out.iter().filter(|f| f.cut).any(middle), "the hole stays open");
}

/// A concave wall (a U of three arms), cut across both arms and along its height.
#[test]
fn v2_concave_wall() {
    // U: bottom 0..3000 x 0..200, arms 0..200 and 2800..3000 up to y = 2000
    let pieces = vec![rect(0.0, 0.0, 3000.0, 200.0), rect(0.0, 200.0, 200.0, 2000.0), rect(2800.0, 200.0, 3000.0, 2000.0)];
    let outline = vec![vec![[0.0, 0.0], [3000.0, 0.0], [3000.0, 2000.0], [2800.0, 2000.0], [2800.0, 200.0], [200.0, 200.0], [200.0, 2000.0], [0.0, 2000.0]]];
    let faces = extrude(&pieces, &outline, 0.0, 3000.0, 1, 9);
    // across both arms at y = 1000: two lids 200 x 3000
    let (out, rep) = clip_faces_report(&faces, &sb([-100.0, -100.0, -100.0], [3100.0, 1000.0, 3100.0]));
    assert!(close(lid_area(&out), 1_200_000.0), "lid {}", lid_area(&out));
    // 3000 x 200 + 2 x 200 x 800 = 920,000 floor, x 3000
    assert!(close(volume(&out), 2_760_000_000.0), "volume {}", volume(&out));
    assert_eq!(rep.open, 0);
    // at Z 1500: the U itself, 3000 x 200 + 2 x 200 x 1800 = 1,320,000
    let out = clip_faces(&faces, &sb([-100.0, -100.0, -100.0], [3100.0, 2100.0, 1500.0]));
    assert!(close(lid_area(&out), 1_320_000.0), "lid {}", lid_area(&out));
    assert!(close(volume(&out), 1_980_000_000.0), "volume {}", volume(&out));
}

/// test 6: a cube that only touches the box
#[test]
fn v2_solid_touching_the_box() {
    let mut m = Mesh3::default();
    cube(&mut m, [0.0, 0.0, 0.0], 1000.0, 1);
    let a = clip_faces(&m.faces, &sb([-10.0, -10.0, -10.0], [1010.0, 1010.0, 1000.0]));
    assert_eq!(a.len(), 6);
    assert!(a.iter().zip(&m.faces).all(|(x, y)| x.pts == y.pts && !x.cut));
    let (b, rep) = clip_faces_report(&m.faces, &sb([-10.0, -10.0, 1000.0], [1010.0, 1010.0, 2000.0]));
    assert!(b.is_empty());
    assert_eq!((rep.hidden, rep.cut), (1, 0), "left out whole, not cut");
}

/// A face that lies in a side of the box: the wall's top at Z max 3000, cut in X
#[test]
fn v2_face_on_a_side_of_the_box() {
    let mut m = Mesh3::default();
    m.box_seg(p2(0.0, 0.0), p2(4000.0, 0.0), 200.0, 0.0, 3000.0, 0.0, 0.0, RED, RED, 7, 1800.0);
    let out = clip_faces(&m.faces, &sb([-100.0, -500.0, 0.0], [2000.0, 500.0, 3000.0]));
    // only the X cut gets a lid: 200 x 3000
    assert!(out.iter().filter(|f| f.cut).all(|f| f.n == v3(1.0, 0.0, 0.0)));
    assert!(close(lid_area(&out), 600_000.0), "lid {}", lid_area(&out));
    assert!(close(volume(&out), 1_200_000_000.0), "volume 2000 x 200 x 3000: {}", volume(&out));
}

/// Two overlapping solids of one element (a diffuser's face and neck) are cut one by one:
/// taken together the overlap would be even and show as a hole.
#[test]
fn v2_overlapping_solids_of_one_element() {
    let mut m = Mesh3::default();
    // face 600 x 600, z 0..60; neck 240 x 240 reaching into it, z 30..260
    m.block(p2(0.0, 0.0), 600.0, 600.0, 0.0, 0.0, 60.0, RED, RED, 11);
    m.block(p2(0.0, 0.0), 240.0, 240.0, 0.0, 30.0, 260.0, RED, RED, 11);
    let out = clip_faces(&m.faces, &sb([-400.0, -400.0, -10.0], [400.0, 400.0, 45.0]));
    // 360,000 + 57,600
    assert!(close(lid_area(&out), 417_600.0), "lid {}", lid_area(&out));
    let inside = |f: &Face| f.pts.iter().all(|p| p.x.abs() <= 120.0 && p.y.abs() <= 120.0);
    assert!(out.iter().any(|f| f.cut && inside(f)), "the neck has a lid of its own");
}

/// The diffuser as the 3D view builds it, cut down its middle: face 600 x 60 and neck
/// 240 x 200.
#[test]
fn v2_diffuser_cut_down_the_middle() {
    let mut p = Project::blank();
    p.add(0, Kind::Terminal { p: p2(1000.0, 1000.0), size: 600.0, flow: 300.0, z: 2700.0, sys: DuctSys::Supply });
    let mut app = headless();
    app.replace_project(p, None);
    let faces = app.build_faces();
    let t: Vec<Face> = faces.into_iter().filter(|f| f.id != 0).collect();
    let out = clip_faces(&t, &sb([0.0, 0.0, 0.0], [1000.0, 3000.0, 5000.0]));
    // 600 x 60 + 240 x 200 = 36,000 + 48,000
    assert!(close(lid_area(&out), 84_000.0), "lid {}", lid_area(&out));
    // half of 600 x 600 x 60 + 240 x 240 x 200
    assert!(close(volume(&out), 0.5 * (21_600_000.0 + 11_520_000.0)), "volume {}", volume(&out));
}

/// A wall with a window, cut at Z 1500 through the window: the pieces beside it get lids,
/// the opening stays open, the glass gets its own lid.
#[test]
fn v2_wall_with_an_opening() {
    let mut p = Project::blank();
    let w = p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(5000.0, 0.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
    p.add(0, Kind::Window { host: w, d: 2500.0, w: 1000.0, h: 1200.0, sill: 900.0 });
    let mut app = headless();
    app.replace_project(p, None);
    let faces: Vec<Face> = app.build_faces().into_iter().filter(|f| f.id != 0).collect();
    let out = clip_faces(&faces, &sb([-500.0, -500.0, -100.0], [5500.0, 500.0, 1500.0]));
    let wall: Vec<Face> = out.iter().filter(|f| f.id == w).cloned().collect();
    // two pieces 2000 x 200 beside the opening
    assert!(close(lid_area(&wall), 800_000.0), "wall lid {}", lid_area(&wall));
    // 2 x 2000 x 200 x 1500 + 1000 x 200 x 900 below the sill
    assert!(close(volume(&wall), 1_200_000_000.0 + 180_000_000.0), "wall volume {}", volume(&wall));
    let glass: f64 = out.iter().filter(|f| f.cut && f.id != w).map(area).sum();
    assert!(close(glass, 30_000.0), "glass 1000 x 30: {glass}");
    let hole = out.iter().filter(|f| f.cut && f.id == w).any(|f| f.pts.iter().any(|p| p.x > 2000.5 && p.x < 2999.5));
    assert!(!hole, "nothing over the opening");
}

/// Two kilometres out, where f32 steps are 0.125 mm: the lids still close.
#[test]
fn v2_far_from_the_origin() {
    let (x, y) = (2_000_000.0f32, 1_500_000.0f32);
    let mut m = Mesh3::default();
    cube(&mut m, [x, y, 0.0], 1000.0, 1);
    let (out, rep) = clip_faces_report(&m.faces, &sb([x - 10.0, y + 300.0, -10.0], [x + 400.0, y + 2000.0, 700.0]));
    // 400 x 700 x 700
    assert!(close(volume(&out), 196_000_000.0), "volume {}", volume(&out));
    // x: 700 x 700, y: 400 x 700, z: 400 x 700
    assert!(close(lid_area(&out), 490_000.0 + 280_000.0 + 280_000.0), "lid {}", lid_area(&out));
    assert_eq!(rep.open, 0);
}

/// test 7: the fitted box (200 mm round everything) cuts nothing in the first floor of the
/// office design.
#[test]
fn v2_fitted_box_cuts_nothing() {
    let b = crate::autobim::BimProgramBrief::from_preset(crate::autobim::BriefPreset::OfficeStandard);
    let rb = crate::brief::ResolvedBrief { brief: b, ..Default::default() };
    let res = crate::autobim::run_autonomous_bim_loop(&Project::blank(), &rb, &crate::autobim::AutoBimConfig { offline_mode: true, ..Default::default() }, None);
    let mut app = headless();
    app.replace_project(res.project, None);
    app.ensure_joins();
    let faces = app.build_faces();
    assert!(faces.len() > 1000, "{}", faces.len());
    let mut b = SectionBox::default();
    b.fit_to_faces(&faces);
    b.enabled = true;
    let (out, rep) = clip_faces_report(&faces, &b);
    assert_eq!(out.len(), faces.len());
    assert!(out.iter().zip(&faces).all(|(a, b)| a.pts == b.pts && a.edges == b.edges));
    assert_eq!((rep.cut, rep.hidden), (0, 0));
}

/// Solid numbers: one for each call, the chunks of one box share it.
#[test]
fn v2_one_solid_number_for_each_call() {
    let mut m = Mesh3::default();
    m.box_seg(p2(0.0, 0.0), p2(6000.0, 0.0), 200.0, 0.0, 3000.0, 0.0, 0.0, RED, RED, 1, 1800.0);
    let n = m.faces.len();
    m.prism(p2(0.0, 0.0), p2(6000.0, 0.0), 0.0, 100.0, 0.0, 0.0, RED, RED, 1);
    let k = m.faces.len();
    cube(&mut m, [0.0, 0.0, 0.0], 100.0, 1);
    m.slab(p2(0.0, 0.0), p2(4000.0, 4000.0), -200.0, 0.0, RED, RED);
    assert!(m.faces[..n].iter().all(|f| f.solid == 1), "four chunks, one solid");
    assert!(m.faces[n..k].iter().all(|f| f.solid == 2));
    assert!(m.faces[k..k + 6].iter().all(|f| f.solid == 3));
    assert!(m.faces[k + 6..].iter().all(|f| f.solid == 4));
    // the slab's tiles are one closed solid: cut down the middle it gets one whole lid
    let slab: Vec<Face> = m.faces[k + 6..].to_vec();
    let out = clip_faces(&slab, &sb([-10.0, -10.0, -300.0], [2000.0, 4010.0, 10.0]));
    assert!(close(lid_area(&out), 800_000.0), "4000 x 200: {}", lid_area(&out));
}

/// A triangle whose corners are all outside and whose sides cross all six sides of the box:
/// nothing is lost (a part's face with no solid of its own).
#[test]
fn v2_triangle_across_six_sides() {
    let f = Face { pts: vec![v3(-500.0, 500.0, 500.0), v3(1500.0, -500.0, 500.0), v3(500.0, 1500.0, 500.0)], n: v3(0.0, 0.0, 1.0), color: RED, edge: RED, edges: 7, id: 1, alpha: 255, lines: None, solid: 0, cut: false };
    // tilt it so that it crosses z too
    let mut f = f;
    f.pts[0].z = -500.0;
    f.pts[1].z = 1500.0;
    let out = clip_faces(&[f.clone()], &sb([0.0, 0.0, 0.0], [1000.0, 1000.0, 1000.0]));
    assert_eq!(out.len(), 1);
    assert!(out[0].pts.len() <= 9, "{}", out[0].pts.len());
    assert!(out[0].pts.iter().all(|p| (0.0..=1000.0).contains(&p.x) && (0.0..=1000.0).contains(&p.y) && (0.0..=1000.0).contains(&p.z)));
    assert!(!out[0].cut);
}

/// V12: cutting 280,000 faces (46,667 blocks; those inside X and Y are all across the Z sides).
#[test]
fn v12_time_to_cut_280000_faces() {
    let mut m = Mesh3::default();
    let n = 46_667;
    for i in 0..n {
        let (x, y) = ((i % 300) as f32 * 1000.0, (i / 300) as f32 * 1000.0);
        m.block(p2(x, y), 600.0, 600.0, 0.3, 0.0, 3000.0, RED, RED, i as u64 + 1);
    }
    assert_eq!(m.faces.len(), 280_002);
    let b = sb([-1000.0, -1000.0, 1000.0], [200_000.0, 100_000.0, 2000.0]);
    let t = crate::platform::millis();
    let (out, rep) = clip_faces_report(&m.faces, &b);
    let ms = crate::platform::millis() - t;
    eprintln!("V12: cut {} faces in {ms:.1} ms: {} solids cut, {} hidden, {} faces out", m.faces.len(), rep.cut, rep.hidden, out.len());
    // columns x = 0..=200 m and rows y = 0..=100 m stand across Z 1000..2000: 201 x 101
    assert_eq!(rep.cut, 20_301);
    assert!(ms < 1000.0 * if cfg!(debug_assertions) { 4.0 } else { 1.0 }, "{ms} ms");
}

fn headless() -> crate::app::App {
    let cc = eframe::CreationContext::_new_kittest(eframe::egui::Context::default());
    crate::app::App::new(&cc, Some("x.png".into()), None, None)
}

/// V1 test 12: one number for what the 3D view shows; each input changes it, the camera does not.
#[test]
fn v1_shown_faces_key() {
    let mut p = Project::blank();
    p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(5000.0, 0.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
    p.add(0, Kind::Duct { a: p2(0.0, 2000.0), b: p2(3000.0, 2000.0), w: 400.0, h: 300.0, z: 2700.0, sys: DuctSys::Supply });
    let mut app = headless();
    app.replace_project(p, None);
    // off: the faces of faces_3d themselves, no copy
    let (k0, base) = app.faces_3d();
    let (k, f) = app.shown_faces();
    assert_eq!(k, k0);
    assert!(std::sync::Arc::ptr_eq(&f, &base));
    app.section_box.fit_to_faces(&base);
    app.section_box.enabled = true;
    let mut keys = vec![];
    keys.push(app.shown_faces().0.unwrap());
    app.heatmap_mode = HeatmapMode::DuctVelocity;
    keys.push(app.shown_faces().0.unwrap());
    app.heatmap_mode = HeatmapMode::Cost;
    keys.push(app.shown_faces().0.unwrap());
    app.section_box.max_mm[2] += 1.0;
    let (k4, f4) = app.shown_faces();
    keys.push(k4.unwrap());
    app.cam3d.yaw += 0.3;
    app.cam3d.target = app.cam3d.target + v3(500.0, 0.0, 0.0);
    let (k5, f5) = app.shown_faces();
    assert_eq!(k5, k4);
    assert!(std::sync::Arc::ptr_eq(&f4, &f5), "the camera alone makes nothing again");
    for i in 0..keys.len() {
        for j in 0..i {
            assert_ne!(keys[i], keys[j], "steps {j} and {i}");
        }
    }
    assert_eq!(app.shown3d_info.made, 4);
    // a price is an input of the cost colours
    app.proj.prices.insert("DUCT".into(), 1.0);
    assert_ne!(app.shown_faces().0.unwrap(), k4.unwrap());
}

/// The lids draw as cuts in the picture of the linked-model path.
#[test]
fn v2_lids_are_drawn_as_cuts() {
    let mut m = Mesh3::default();
    cube(&mut m, [0.0, 0.0, 0.0], 1000.0, 1);
    let out = clip_faces(&m.faces, &sb([-10.0, -10.0, -10.0], [500.0, 1010.0, 1010.0]));
    let shot = |dir: V3, right: V3, up: V3, style| crate::raster::Shot {
        eye: crate::raster::Eye { right, up, dir, target: v3(500.0, 500.0, 500.0), scale: 0.1 },
        w: 200,
        h: 200,
        mid: [100.0, 100.0],
        ss: 1,
        style,
        dark: false,
        least: 0.0,
    };
    // from +X: the middle is the lid, drawn at the 0.72 of the Consistent style
    let s = shot(v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0), crate::raster::Style::Consistent);
    let mut fr = crate::raster::Frame::default();
    fr.draw(&[], &out, &s, 1);
    let img = fr.image(&|_| None, 1);
    let c = img[100 * 200 + 100];
    assert_eq!((c.r(), c.g(), c.b()), ((200.0f32 * 0.72 + 0.5) as u8, (40.0f32 * 0.72 + 0.5) as u8, (40.0f32 * 0.72 + 0.5) as u8));
    // 500 nearer than without the box: nearness is x - target.x, 1000 - 500 then 500 - 500
    assert!(fr.near_at(100.0, 100.0).unwrap().abs() < 0.01);
    let id = fr.id_at(100.0, 100.0);
    assert!(id >= crate::raster::FACES && out[(id - crate::raster::FACES) as usize].cut);
}

/// Three kilometres out f32 steps are 0.25 mm: a cube one step outside a side counts as
/// touching it (EPS = 3,000,000 x 2.4e-7 = 0.72 mm) and is not cut into a sliver.
#[test]
fn v2_one_f32_step_outside_is_touching() {
    let x = 3_000_000.0f32;
    let mut m = Mesh3::default();
    cube(&mut m, [x, 0.0, 0.0], 1000.0, 1);
    let lo = x + 0.25;
    assert!(lo > x && lo - x <= 0.25, "one f32 step");
    let (out, rep) = clip_faces_report(&m.faces, &sb([lo, -10.0, -10.0], [x + 2000.0, 1010.0, 1010.0]));
    assert_eq!((out.len(), rep.cut), (6, 0));
    assert!(out.iter().zip(&m.faces).all(|(a, b)| a.pts == b.pts));
}

/// Points on a cut carry the limit itself, so that the lid and the sides meet exactly.
#[test]
fn v2_points_on_the_cut_are_the_limit() {
    let mut m = Mesh3::default();
    for i in 0..40 {
        let a = i as f32 * 0.137;
        m.block(p2(2_000_000.0 + i as f32 * 3000.0, 1_000_000.0), 1234.5, 987.6, a, 0.0, 2000.0, RED, RED, i + 1);
    }
    let lim = 1_000_123.37f32;
    let out = clip_faces(&m.faces, &sb([0.0, 0.0, -10.0], [3_000_000.0, lim, 3000.0]));
    let lids: Vec<&Face> = out.iter().filter(|f| f.cut).collect();
    assert_eq!(lids.len(), 40);
    assert!(lids.iter().flat_map(|f| &f.pts).all(|p| p.y == lim));
    // every corner of a lid is a corner of a cut side
    let corners: std::collections::HashSet<[u32; 3]> = out.iter().filter(|f| !f.cut).flat_map(|f| f.pts.iter().map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])).collect();
    assert!(lids.iter().flat_map(|f| &f.pts).all(|p| corners.contains(&[p.x.to_bits(), p.y.to_bits(), p.z.to_bits()])));
}

/// A side of an L lies in the cut while the rest of the L goes on: the lid takes its place,
/// it is not kept as well.
#[test]
fn v2_face_in_the_cut_gives_way_to_the_lid() {
    let pieces = vec![rect(0.0, 0.0, 2000.0, 1000.0), rect(0.0, 1000.0, 1000.0, 2000.0)];
    let outline = vec![vec![[0.0, 0.0], [2000.0, 0.0], [2000.0, 1000.0], [1000.0, 1000.0], [1000.0, 2000.0], [0.0, 2000.0]]];
    let faces = extrude(&pieces, &outline, 0.0, 500.0, 1, 3);
    let out = clip_faces(&faces, &sb([-10.0, -10.0, -10.0], [2010.0, 1000.0, 510.0]));
    assert!(!out.iter().any(|f| !f.cut && f.pts.iter().all(|p| p.y == 1000.0)), "no side left in the cut");
    // the box 2000 x 1000 x 500: 2 x (2,000,000 + 1,000,000 + 500,000)
    let all: f64 = out.iter().map(area).sum();
    assert!(close(all, 7_000_000.0), "surface {all}");
    assert!(close(lid_area(&out), 1_000_000.0), "lid 2000 x 500: {}", lid_area(&out));
}

/// An edge met twice on the cut (by two faces that only touch it) cancels; once it stays.
#[test]
fn v2_twice_met_edges_cancel() {
    let a = [[0.0, 0.0, 0.0], [0.0, 1000.0, 0.0]];
    let b = [[500.0, 0.0, 0.0], [500.0, 1000.0, 0.0]];
    let back = [b[1], b[0]];
    assert_eq!(dedup_segs(&[a, b, back], 0.05), vec![a]);
    assert_eq!(dedup_segs(&[a, b], 0.05), vec![a, b]);
}
