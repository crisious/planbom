//! 5B-1 review fixes: the box opened by a BCF issue and by a linked element, the painter
//! order with the box on, and what the later fixes changed. Hand values are in the comments.

use super::*;
use crate::model::{p2, Kind, Project, WallType};
use crate::openbim::{BcfCamera, BcfImport, BcfTopic, BcfViewpoint};

fn headless() -> crate::app::App {
    let cc = eframe::CreationContext::_new_kittest(eframe::egui::Context::default());
    crate::app::App::new(&cc, Some("x.png".into()), None, None)
}

/// Wall A 0..5000 and wall B 20000..25000 along y = 0, 200 thick, 3000 high.
fn two_walls() -> (crate::app::App, u64, u64) {
    let mut p = Project::blank();
    let a = p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(5000.0, 0.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
    let b = p.add(0, Kind::Wall { a: p2(20000.0, 0.0), b: p2(25000.0, 0.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
    let mut app = headless();
    app.replace_project(p, None);
    app.all_levels_3d = true;
    (app, a, b)
}

fn issue(app: &mut crate::app::App, selection: Vec<String>, camera: Option<BcfCamera>) {
    let vp = BcfViewpoint { guid: "v".into(), selection, camera, ..Default::default() };
    let topic = BcfTopic { guid: "t".into(), title: "issue".into(), viewpoints: vec![vp], ..Default::default() };
    app.bcf.import = Some(BcfImport { topics: vec![topic], ..Default::default() });
}

fn drawn(app: &mut crate::app::App, id: u64) -> bool {
    let (_, faces) = app.shown_faces();
    faces.iter().any(|f| f.id == id)
}

/// Must 1: opening an issue whose element is outside the box opens the box to it.
/// The box fitted to wall A is -300..5300 x -300..300 x -400..3200 (wall and footing, 200 out).
/// Wall B's own solid (the footing is drawn with id 0, not as part of it) is 20000..25000 x
/// -100..100 x 0..3000, so 500 mm round it: x up to 25500, y -600..600, z -500..3500; the low
/// sides that are already lower stay (never shrinks).
#[test]
fn f1_bcf_issue_opens_the_box_to_its_element() {
    let (mut app, a, b) = two_walls();
    app.sel = [a].into_iter().collect();
    app.section_to_selection();
    app.section_box.min_mm = [-300.0, -300.0, -400.0];
    app.section_box.max_mm = [5300.0, 300.0, 3200.0];
    assert!(app.section_box.enabled);
    assert!(!drawn(&mut app, b), "wall B is outside the box");
    let g = crate::openbim::element_guid_of(&app.proj, b);
    issue(&mut app, vec![g], None);
    app.show_bcf_issue(0, 0);
    assert!(app.sel.contains(&b));
    assert_eq!(app.section_box.min_mm, [-300.0, -600.0, -500.0]);
    assert_eq!(app.section_box.max_mm, [25500.0, 600.0, 3500.0]);
    assert!(drawn(&mut app, b), "wall B is drawn after the issue is opened");
    // with the box off nothing changes
    app.section_box.enabled = false;
    app.section_box.max_mm = [5300.0, 300.0, 3200.0];
    app.show_bcf_issue(0, 0);
    assert_eq!(app.section_box.max_mm, [5300.0, 300.0, 3200.0]);
}

/// Must 1: an issue with a place and no element: the viewpoint's target comes into the box.
/// Camera at (30, 0, 1.5) m looking along -x; with no element the target is 10 m ahead,
/// (20000, 0, 1500) mm, so the box grows to x 20500, y -500..500; z 1000..2000 is inside.
#[test]
fn f1_bcf_issue_without_elements_opens_the_box_to_the_target() {
    let (mut app, _, _) = two_walls();
    app.section_box = SectionBox { enabled: true, min_mm: [-300.0, -300.0, -400.0], max_mm: [5300.0, 300.0, 3200.0] };
    let cam = BcfCamera::Perspective { pos: [30.0, 0.0, 1.5], dir: [-1.0, 0.0, 0.0], up: [0.0, 0.0, 1.0], fov_deg: 60.0 };
    issue(&mut app, vec![], Some(cam));
    app.show_bcf_issue(0, 0);
    let tg = app.cam3d.target;
    assert_eq!((tg.x, tg.y, tg.z), (20000.0, 0.0, 1500.0));
    assert_eq!(app.section_box.min_mm, [-300.0, -500.0, -400.0]);
    assert_eq!(app.section_box.max_mm, [20500.0, 500.0, 3200.0]);
    assert!(app.section_box.contains(tg));
    // no element and no camera: the box stays
    issue(&mut app, vec![], None);
    app.section_box.max_mm = [5300.0, 300.0, 3200.0];
    app.show_bcf_issue(0, 0);
    assert_eq!(app.section_box.max_mm, [5300.0, 300.0, 3200.0]);
}

/// Mutant 111: zooming to an element of a linked model opens the box 500 mm round its box.
#[test]
fn f1_nw_zoom_opens_the_box() {
    let mut app = headless();
    app.replace_project(Project::blank(), None);
    app.proj.nwlinks.push(serde_json::from_value(serde_json::json!({ "path": "builtin:coordination.nwd", "name": "c", "unit_mm": 1000.0, "offset": [0.0, 0.0, 0.0] })).expect("link"));
    app.nw.sync(&app.proj, app.rev);
    let s = app.nw.scene(0).expect("scene").clone();
    // the item furthest along x, and a small box at the other end of the model
    let (i, (lo, hi)) = s.boxes.iter().copied().enumerate().filter(|(_, (a, b))| a[0] <= b[0]).max_by(|x, y| x.1 .0[0].total_cmp(&y.1 .0[0])).expect("an item");
    let (slo, _) = s.boxes.iter().copied().filter(|(a, b)| a[0] <= b[0]).min_by(|x, y| x.0[0].total_cmp(&y.0[0])).expect("an item");
    assert!(lo[0] - slo[0] > 1000.0, "the model is longer than 1 m: {lo:?} {slo:?}");
    let start = SectionBox { enabled: true, min_mm: slo, max_mm: [slo[0] + 100.0, slo[1] + 100.0, slo[2] + 100.0] };
    app.section_box = start;
    app.nw_zoom_to((0, i as u32));
    for k in 0..3 {
        assert_eq!(app.section_box.min_mm[k], start.min_mm[k].min(lo[k] - 500.0), "axis {k}");
        assert_eq!(app.section_box.max_mm[k], start.max_mm[k].max(hi[k] + 500.0), "axis {k}");
    }
    assert!(app.section_box.max_mm[0] >= hi[0] + 500.0);
    // the box off: left as it was
    app.section_box = SectionBox { enabled: false, ..start };
    app.nw_zoom_to((0, i as u32));
    assert_eq!(app.section_box.max_mm, start.max_mm);
}

const RED: Color32 = Color32::from_rgb(200, 40, 40);

/// A closed solid: convex floor pieces and closed rings (outer counter-clockwise, holes
/// clockwise) extruded from z0 to z1.
fn extrude(pieces: &[Vec<[f32; 2]>], rings: &[Vec<[f32; 2]>], z0: f32, z1: f32) -> Vec<Face> {
    let f = |pts: Vec<V3>, n: V3| Face { pts, n, color: RED, edge: RED, edges: ALL_EDGES, id: 5, alpha: 255, lines: None, solid: 1, cut: false };
    let mut v = vec![];
    for q in pieces {
        v.push(f(q.iter().map(|p| v3(p[0], p[1], z1)).collect(), v3(0.0, 0.0, 1.0)));
        v.push(f(q.iter().rev().map(|p| v3(p[0], p[1], z0)).collect(), v3(0.0, 0.0, -1.0)));
    }
    for ring in rings {
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let e = [b[0] - a[0], b[1] - a[1]];
            let l = (e[0] * e[0] + e[1] * e[1]).sqrt();
            v.push(f(vec![v3(a[0], a[1], z0), v3(b[0], b[1], z0), v3(b[0], b[1], z1), v3(a[0], a[1], z1)], v3(e[1] / l, -e[0] / l, 0.0)));
        }
    }
    v
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<[f32; 2]> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

fn inside(pts: &[V3], x: f32, y: f32) -> bool {
    let mut c = false;
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        if (a.y > y) != (b.y > y) && x < a.x + (y - a.y) * (b.x - a.x) / (b.y - a.y) {
            c = !c;
        }
    }
    c
}

fn on_ring(rings: &[Vec<[f32; 2]>], x: f32, y: f32) -> bool {
    rings.iter().any(|r| {
        (0..r.len()).any(|i| {
            let (a, b) = (r[i], r[(i + 1) % r.len()]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let t = (((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            ((a[0] + dx * t - x).powi(2) + (a[1] + dy * t - y).powi(2)).sqrt() < 0.5
        })
    })
}

/// Later 9: the lid of a concave section and its outline, cut at z = 1500 of a solid
/// 0..3000 high. Hand values: the lid's area, the outline's length, the hollow points that
/// no lid piece covers, and every outline line on the solid's own sides (none across a hollow).
#[test]
fn f9_concave_lids_and_their_outline() {
    // U open to +y: 3000 x 3000 less the slot 1000..2000 x 1000..3000: 7,000,000 mm²,
    // outline 3000 + 3000 + 1000 + 2000 + 1000 + 2000 + 1000 + 3000 = 16,000
    let u = vec![[0.0, 0.0], [3000.0, 0.0], [3000.0, 3000.0], [2000.0, 3000.0], [2000.0, 1000.0], [1000.0, 1000.0], [1000.0, 3000.0], [0.0, 3000.0]];
    let u_pieces = vec![rect(0.0, 0.0, 3000.0, 1000.0), rect(0.0, 1000.0, 1000.0, 3000.0), rect(2000.0, 1000.0, 3000.0, 3000.0)];
    // ㄷ open to +x: 3000 x 3000 less 1000..3000 x 1000..2000: 7,000,000, outline 16,000
    let c = vec![[0.0, 0.0], [3000.0, 0.0], [3000.0, 1000.0], [1000.0, 1000.0], [1000.0, 2000.0], [3000.0, 2000.0], [3000.0, 3000.0], [0.0, 3000.0]];
    let c_pieces = vec![rect(0.0, 0.0, 3000.0, 1000.0), rect(0.0, 1000.0, 1000.0, 2000.0), rect(0.0, 2000.0, 3000.0, 3000.0)];
    // 5000 x 3000 with two square holes of 1000: 13,000,000, outline 16,000 + 2 x 4,000
    let outer = rect(0.0, 0.0, 5000.0, 3000.0);
    let hole = |x: f32| vec![[x, 1000.0], [x, 2000.0], [x + 1000.0, 2000.0], [x + 1000.0, 1000.0]];
    let h_pieces = vec![rect(0.0, 0.0, 5000.0, 1000.0), rect(0.0, 2000.0, 5000.0, 3000.0), rect(0.0, 1000.0, 1000.0, 2000.0), rect(2000.0, 1000.0, 3000.0, 2000.0), rect(4000.0, 1000.0, 5000.0, 2000.0)];
    // a lopsided V cut down from the top to (1200, 1500), 1000..2000 wide at the top, and
    // its mirror: 9,000,000 - 1000 x 1500 / 2 = 8,250,000; outline 3000 + 3000 + 1000 +
    // hypot(800, 1500) 1700 + hypot(200, 1500) 1513.27 + 1000 + 3000 = 14,213.27. Two sides
    // meet at the V's point, where a band starts: they must pair by where they go, not by
    // where they start.
    let v = vec![[0.0, 0.0], [3000.0, 0.0], [3000.0, 3000.0], [2000.0, 3000.0], [1200.0, 1500.0], [1000.0, 3000.0], [0.0, 3000.0]];
    let v_pieces = vec![rect(0.0, 0.0, 3000.0, 1500.0), vec![[0.0, 1500.0], [1200.0, 1500.0], [1000.0, 3000.0], [0.0, 3000.0]], vec![[1200.0, 1500.0], [3000.0, 1500.0], [3000.0, 3000.0], [2000.0, 3000.0]]];
    let mirror = |r: &Vec<[f32; 2]>| r.iter().rev().map(|p| [3000.0 - p[0], p[1]]).collect::<Vec<_>>();
    let w = mirror(&v);
    let w_pieces: Vec<Vec<[f32; 2]>> = v_pieces.iter().map(mirror).collect();
    let cases: Vec<(&str, Vec<Vec<[f32; 2]>>, Vec<Vec<[f32; 2]>>, f64, f32, Vec<([f32; 2], bool)>)> = vec![
        ("U", u_pieces, vec![u], 7_000_000.0, 16_000.0, vec![([1500.0, 2000.0], false), ([1500.0, 2999.0], false), ([500.0, 2000.0], true)]),
        ("ㄷ", c_pieces, vec![c], 7_000_000.0, 16_000.0, vec![([2000.0, 1500.0], false), ([2999.0, 1500.0], false), ([500.0, 1500.0], true)]),
        ("two holes", h_pieces, vec![outer, hole(1000.0), hole(3000.0)], 13_000_000.0, 24_000.0, vec![([1500.0, 1500.0], false), ([3500.0, 1500.0], false), ([2500.0, 1500.0], true)]),
        ("V", v_pieces, vec![v], 8_250_000.0, 14_213.27, vec![([1500.0, 2900.0], false), ([1500.0, 1400.0], true)]),
        ("V mirrored", w_pieces, vec![w], 8_250_000.0, 14_213.27, vec![([1500.0, 2900.0], false), ([1500.0, 1400.0], true)]),
    ];
    for (name, pieces, rings, want_area, want_outline, hollow) in cases {
        let faces = extrude(&pieces, &rings, 0.0, 3000.0);
        let out = clip_faces(&faces, &SectionBox { enabled: true, min_mm: [-100.0; 3], max_mm: [6000.0, 6000.0, 1500.0] });
        let lids: Vec<&Face> = out.iter().filter(|f| f.cut).collect();
        let area: f64 = lids.iter().map(|f| poly_area(&f.pts.iter().map(|p| [p.x as f64, p.y as f64, p.z as f64]).collect::<Vec<_>>())).sum();
        assert!((area - want_area).abs() < 1.0, "{name}: lid {area}");
        let lines: Vec<[V3; 2]> = lids.iter().flat_map(|f| f.lines.clone().unwrap_or_default()).collect();
        let len: f32 = lines.iter().map(|l| (l[1] - l[0]).len()).sum();
        assert!((len - want_outline).abs() < 0.5, "{name}: outline {len}");
        for l in &lines {
            for t in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                let p = l[0] + (l[1] - l[0]) * t;
                assert!(on_ring(&rings, p.x, p.y), "{name}: outline line {l:?} leaves the sides at {p:?}");
            }
        }
        for (h, solid) in hollow {
            assert_eq!(lids.iter().any(|f| inside(&f.pts, h[0], h[1])), solid, "{name}: {h:?}");
        }
        // the lid pieces do not overlap: their areas add up to the section's (above) and no
        // two cover one point
        for y in (50..3000).step_by(100) {
            for x in (50..5000).step_by(100) {
                let n = lids.iter().filter(|f| inside(&f.pts, x as f32, y as f32)).count();
                assert!(n <= 1, "{name}: {n} lid pieces at ({x}, {y})");
            }
        }
    }
}

/// Mutant 108: with a heatmap the view draws in the Consistent style whatever was chosen.
#[test]
fn f_heat_draws_consistent() {
    let (mut app, _, _) = two_walls();
    for st in [VisualStyle::Hidden, VisualStyle::Wireframe, VisualStyle::Shaded] {
        app.style3d = st;
        app.heatmap_mode = HeatmapMode::None;
        assert_eq!(app.style3d_drawn(), st);
        app.heatmap_mode = HeatmapMode::Cost;
        assert_eq!(app.style3d_drawn(), VisualStyle::Consistent, "{st:?}");
    }
}

/// Mutant 110: [Selection] is 500 mm round the faces of the selected wall (its footing has
/// id 0), 0..5000 x -100..100 x 0..3000: -500..5500 x -600..600 x -500..3500.
#[test]
fn f_selection_box_is_500_round() {
    let (mut app, a, _) = two_walls();
    app.sel = [a].into_iter().collect();
    app.section_to_selection();
    assert_eq!(app.section_box.min_mm, [-500.0, -600.0, -500.0]);
    assert_eq!(app.section_box.max_mm, [5500.0, 600.0, 3500.0]);
}

/// Mutant 124: [This level] runs to the next level, not to the level's own height.
/// Levels at 0 and 4000; the first 3000 high: Z 0..4000.
#[test]
fn f_this_level_runs_to_the_next() {
    let (mut app, _, _) = two_walls();
    assert!(app.proj.levels.len() >= 2 && app.proj.levels[1].elev == 4000.0, "{:?}", app.proj.levels.iter().map(|l| l.elev).collect::<Vec<_>>());
    app.proj.levels[0].height = 3000.0;
    assert!(app.fit_section_box());
    app.section_to_level();
    assert_eq!((app.section_box.min_mm[2], app.section_box.max_mm[2]), (0.0, 4000.0));
}

/// Mutant 114: the copilot's ghost of an element is cut by the box like the view.
/// Wall B (19900..25100 with its footing) in a box to x = 22000: nothing of it past 22000.
#[test]
fn f_copilot_ghost_is_cut() {
    let (mut app, _, b) = two_walls();
    let e = app.proj.get(b).cloned().expect("wall B");
    let all = app.ghost_faces(&app.proj, &e);
    assert!(all.iter().flat_map(|f| &f.pts).any(|p| p.x > 22000.0));
    app.section_box = SectionBox { enabled: true, min_mm: [-1000.0; 3], max_mm: [22000.0, 1000.0, 5000.0] };
    let cut = app.ghost_faces(&app.proj, &e);
    assert!(!cut.is_empty());
    assert!(cut.iter().flat_map(|f| &f.pts).all(|p| p.x <= 22000.0));
    assert!(cut.iter().any(|f| f.cut), "a lid where it is cut");
}

/// Mutant 116: a drag that starts on the view cube turns the view; a handle under it is not
/// taken. The cube is the 109.2 px square round (right - 72, top + 70).
#[test]
fn f_handles_under_the_cube_are_not_taken() {
    let (mut app, _, _) = two_walls();
    app.section_box = SectionBox { enabled: true, min_mm: [-1000.0; 3], max_mm: [1000.0; 3] };
    let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 640.0));
    let hs = app.box_handles(rect);
    let (ax, side, p, _) = hs[0];
    assert_eq!(app.handle_at(rect, p), Some((ax, side)), "a handle in the open is taken");
    // move the camera so that this handle lands under the cube
    let cube = pos2(rect.right() - 72.0, rect.top() + 70.0);
    let shift = cube - p;
    let (r, u) = (app.cam3d.right(), app.cam3d.up());
    app.cam3d.target = app.cam3d.target - r * (shift.x / app.cam3d.scale) + u * (shift.y / app.cam3d.scale);
    let q = app.box_handles(rect).into_iter().find(|h| (h.0, h.1) == (ax, side)).expect("the handle").2;
    assert!(q.distance(cube) < 1.0, "{q:?} is on the cube {cube:?}");
    assert_eq!(app.handle_at(rect, q), None);
}

/// Mutant 122 and must 2: with the box on, a small model is drawn as one picture with depth
/// (the cut faces need it); with the box off it is drawn as shapes.
#[test]
fn f_box_on_draws_with_depth() {
    let (mut app, _, _) = two_walls();
    let ctx = app_ctx(&mut app);
    let pic = |app: &mut crate::app::App| {
        let mut big = false;
        for _ in 0..3 {
            let input = eframe::egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 640.0))), ..Default::default() };
            let out = ctx.run(input, |ctx| {
                eframe::egui::CentralPanel::default().show(ctx, |ui| {
                    let rect = ui.max_rect();
                    app.view3d(ui, rect);
                });
            });
            big |= out.textures_delta.set.iter().any(|(_, d)| matches!(&d.image, eframe::egui::ImageData::Color(i) if i.size[0] > 400));
        }
        big
    };
    assert!(!pic(&mut app), "box off: shapes");
    assert!(app.fit_section_box());
    assert!(pic(&mut app), "box on: one picture");
}

fn app_ctx(app: &mut crate::app::App) -> eframe::egui::Context {
    let ctx = eframe::egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let p = app.proj.clone();
    *app = crate::app::App::new(&cc, Some("x.png".into()), None, None);
    app.replace_project(p, None);
    app.all_levels_3d = true;
    ctx
}

// ---------------------------------------------------------------------------
// v3-fix2 (review 2): a viewpoint far from the model, or not a number
// ---------------------------------------------------------------------------

/// A camera at `pos` (m) looking along -x: with no element its target is 10 m ahead.
fn look_back(pos: [f64; 3]) -> BcfCamera {
    BcfCamera::Perspective { pos, dir: [-1.0, 0.0, 0.0], up: [0.0, 0.0, 1.0], fov_deg: 60.0 }
}

const FAR_NOTE: &str = "시점의 목표점이 모델 밖이라 단면 상자를 넓히지 않음";
const SCREEN_NOTE: &str = "이 시점에서는 모델이 화면에 들어오지 않아 화면을 옮기지 않음";
const HIDDEN_NOTE: &str = "시점의 목표점이 지금 보이는 요소 밖에 있음";
const CAM_NOTE: &str = "시점 카메라 값이 숫자가 아니라 화면을 옮기지 않음";

fn k(b: &SectionBox) -> (bool, [f32; 3], [f32; 3]) {
    (b.enabled, b.min_mm, b.max_mm)
}

fn user_box() -> SectionBox {
    SectionBox { enabled: true, min_mm: [-300.0, -300.0, -400.0], max_mm: [5300.0, 300.0, 3200.0] }
}

/// A place 300 km off (geo coordinates, the review's case): the box stays as the user set
/// it. v3-fix3 (review 3): the model is not in that picture, so both cameras stay too, and
/// the status says so once (it used to move the camera there, to an empty view).
#[test]
fn g_far_viewpoint_leaves_the_box() {
    let (mut app, _, _) = two_walls();
    app.section_box = user_box();
    let cams = |app: &crate::app::App| format!("{:?} {:?} {}", app.cam3d, app.plan_cam.center, app.plan_cam.scale);
    let before = cams(&app);
    issue(&mut app, vec![], Some(look_back([300_000.0, 4_000_000.0, 1.5])));
    app.show_bcf_issue(0, 0);
    assert_eq!(k(&app.section_box), k(&user_box()));
    assert_eq!(cams(&app), before, "both cameras stay");
    assert!(app.status.contains(SCREEN_NOTE), "{}", app.status);
    assert_eq!(app.bcf.notes, [SCREEN_NOTE]);
    // the box off: nothing said about the box, nothing changed
    app.section_box.enabled = false;
    app.show_bcf_issue(0, 0);
    assert!(!app.status.contains(FAR_NOTE));
    assert_eq!(cams(&app), before);
    assert_eq!(k(&app.section_box), k(&SectionBox { enabled: false, ..user_box() }));
}

/// An infinite or not-a-number place: the box and both cameras stay; the status says the
/// camera is not a number; the view still draws.
#[test]
fn g_infinite_and_nan_viewpoints_change_nothing() {
    for pos in [[f64::INFINITY, 0.0, 1.5], [f64::NAN, 0.0, 1.5], [30.0, f64::NEG_INFINITY, 1.5]] {
        let (mut app, _, _) = two_walls();
        app.section_box = user_box();
        let (c3, pc) = (app.cam3d, (app.plan_cam.center.x, app.plan_cam.center.y, app.plan_cam.scale));
        issue(&mut app, vec![], Some(look_back(pos)));
        app.show_bcf_issue(0, 0);
        assert_eq!(k(&app.section_box), k(&user_box()), "{pos:?}");
        assert_eq!(format!("{:?}", app.cam3d), format!("{c3:?}"), "{pos:?}");
        assert_eq!((app.plan_cam.center.x, app.plan_cam.center.y, app.plan_cam.scale), pc, "{pos:?}");
        assert!(app.status.contains(CAM_NOTE), "{}", app.status);
        assert!(!app.status.contains(FAR_NOTE));
        let (_, faces) = app.shown_faces();
        assert!(!faces.is_empty());
        assert!(faces.iter().flat_map(|f| &f.pts).all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()));
    }
    // a direction that is not a number
    let (mut app, _, _) = two_walls();
    app.section_box = user_box();
    let c3 = app.cam3d;
    let cam = BcfCamera::Perspective { pos: [30.0, 0.0, 1.5], dir: [f64::NAN, 0.0, 0.0], up: [0.0, 0.0, 1.0], fov_deg: 60.0 };
    issue(&mut app, vec![], Some(cam));
    app.show_bcf_issue(0, 0);
    assert_eq!(k(&app.section_box), k(&user_box()));
    assert_eq!(format!("{:?}", app.cam3d), format!("{c3:?}"));
    assert!(app.status.contains(CAM_NOTE));
}

/// The edge of the model: what is shown 500 mm round. Just inside the box opens, 1 mm
/// further it does not.
#[test]
fn g_model_edge_just_inside_and_outside() {
    let (mut app, _, _) = two_walls();
    let (_, hi) = app.view_bounds_3d().expect("walls");
    let edge = hi[0] + 500.0;
    for (x, opens) in [(edge, true), (edge + 1.0, false)] {
        app.section_box = user_box();
        issue(&mut app, vec![], Some(look_back([(x as f64 + 10_000.0) / 1000.0, 0.0, 1.5])));
        app.show_bcf_issue(0, 0);
        assert_eq!(app.cam3d.target.x, x);
        assert_eq!(app.in_model_range([x, 0.0, 1500.0]), opens, "x {x}");
        if opens {
            assert_eq!(app.section_box.max_mm[0], x + 500.0);
            assert!(!app.status.contains(FAR_NOTE));
        } else {
            assert_eq!(k(&app.section_box), k(&user_box()));
            assert!(app.status.contains(FAR_NOTE));
        }
    }
    // the other axes too: a point over the top and one below the bottom
    let (lo, hi) = app.view_bounds_3d().unwrap();
    assert!(app.in_model_range([1000.0, 0.0, hi[2] + 500.0]));
    assert!(!app.in_model_range([1000.0, 0.0, hi[2] + 501.0]));
    assert!(app.in_model_range([1000.0, lo[1] - 500.0, 0.0]));
    assert!(!app.in_model_range([1000.0, lo[1] - 501.0, 0.0]));
    assert!(!app.in_model_range([f32::NAN, 0.0, 0.0]));
    assert!(!app.in_model_range([f32::INFINITY, 0.0, 0.0]));
}

/// A project with nothing of its own but a linked model: the linked model is the model.
/// With nothing at all there is no model, and the box stays.
#[test]
fn g_linked_model_only() {
    let mut app = headless();
    app.replace_project(Project::blank(), None);
    let c3 = |p: [f32; 3]| look_back([(p[0] as f64 + 10_000.0) / 1000.0, p[1] as f64 / 1000.0, p[2] as f64 / 1000.0]);
    let start = SectionBox { enabled: true, min_mm: [0.0; 3], max_mm: [100.0; 3] };
    // no model at all
    app.section_box = start;
    issue(&mut app, vec![], Some(c3([50.0, 50.0, 50.0])));
    app.show_bcf_issue(0, 0);
    assert_eq!(k(&app.section_box), k(&start));
    assert!(app.status.contains(FAR_NOTE));
    app.proj.nwlinks.push(serde_json::from_value(serde_json::json!({ "path": "builtin:coordination.nwd", "name": "c", "unit_mm": 1000.0, "offset": [0.0, 0.0, 0.0] })).expect("link"));
    app.nw.sync(&app.proj, app.rev);
    let (lo, hi) = app.view_bounds_3d().expect("the linked model");
    let mid = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
    // a point in the linked model: the box opens to it
    app.section_box = start;
    issue(&mut app, vec![], Some(c3(mid)));
    app.show_bcf_issue(0, 0);
    let tg = app.cam3d.target;
    assert!(app.section_box.contains(tg), "{tg:?} {:?}", app.section_box);
    assert!(!app.status.contains(FAR_NOTE));
    // 10 m past the linked model: it stays
    app.section_box = start;
    issue(&mut app, vec![], Some(c3([hi[0] + 10_000.0, mid[1], mid[2]])));
    app.show_bcf_issue(0, 0);
    assert_eq!(k(&app.section_box), k(&start));
    assert!(app.status.contains(FAR_NOTE));
}

/// `grow_to` (the clash, NWD and BCF paths): a box that is not a number, infinite or
/// inside out leaves the box; a good one grows it as before.
#[test]
fn g_grow_to_refuses_bad_boxes() {
    let b0 = user_box();
    let bad: [([f32; 3], [f32; 3]); 6] = [
        ([f32::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]),
        ([0.0, 0.0, 0.0], [1.0, f32::NAN, 1.0]),
        ([f32::NEG_INFINITY, 0.0, 0.0], [1.0, 1.0, 1.0]),
        ([0.0, 0.0, 0.0], [1.0, 1.0, f32::INFINITY]),
        ([10.0, 0.0, 0.0], [1.0, 1.0, 1.0]),
        ([0.0, 0.0, 5.0], [1.0, 1.0, 1.0]),
    ];
    for (lo, hi) in bad {
        let mut b = b0;
        assert!(!b.grow_to(lo, hi), "{lo:?} {hi:?}");
        assert_eq!(k(&b), k(&b0));
    }
    let mut b = b0;
    assert!(b.grow_to([9000.0, 0.0, 0.0], [9000.0, 0.0, 0.0]));
    assert_eq!((b.min_mm, b.max_mm), ([-300.0, -500.0, -500.0], [9500.0, 500.0, 3200.0]));
}

/// An issue whose element has no number for a place (a wall from a broken file), and a
/// clash with one: the box stays finite.
#[test]
fn g_element_and_clash_paths_stay_finite() {
    let (mut app, a, _) = two_walls();
    app.section_box = user_box();
    if let Some(e) = app.proj.elements.iter_mut().find(|e| e.id == a) {
        if let Kind::Wall { b, .. } = &mut e.kind {
            b.x = f32::NAN;
        }
    }
    app.rev += 1;
    let guid = crate::openbim::element_guid_of(&app.proj, a);
    issue(&mut app, vec![guid], None);
    app.show_bcf_issue(0, 0);
    assert!(app.section_box.min_mm.iter().chain(&app.section_box.max_mm).all(|v| v.is_finite()), "{:?}", app.section_box);
}

/// Review 2, mutants 208 and 209: an issue with two elements opens the box round both of
/// them, not only the first; and its camera does not also pull the box to its target.
/// The box starts small inside wall A; wall B is at x 20000..25000. The camera at
/// (30, 3, 1.5) m looks along -x, so its target is at y = 3000, outside the walls.
#[test]
fn g_issue_with_two_elements() {
    let (mut app, a, b) = two_walls();
    let start = SectionBox { enabled: true, min_mm: [1000.0, -50.0, 0.0], max_mm: [2000.0, 50.0, 100.0] };
    app.section_box = start;
    let guids = vec![crate::openbim::element_guid_of(&app.proj, a), crate::openbim::element_guid_of(&app.proj, b)];
    issue(&mut app, guids, Some(look_back([30.0, 3.0, 1.5])));
    app.show_bcf_issue(0, 0);
    assert!((app.cam3d.target.y - 3000.0).abs() < 1.0, "{:?}", app.cam3d.target);
    let (lo, hi) = crate::openbim::bcf_elements_box(&app.proj, &[a, b]).expect("both");
    assert!(lo[0] <= 0.0 && hi[0] >= 25000.0, "{lo:?} {hi:?}");
    for k in 0..3 {
        assert_eq!(app.section_box.min_mm[k], start.min_mm[k].min(lo[k] - 500.0), "axis {k}");
        assert_eq!(app.section_box.max_mm[k], start.max_mm[k].max(hi[k] + 500.0), "axis {k}");
    }
    assert!(app.section_box.max_mm[1] < 3000.0);
    assert!(drawn(&mut app, a) && drawn(&mut app, b));
}

// ---------------------------------------------------------------------------
// v3-fix3 (review 3): the model is every level's elements; the picture decides the camera
// ---------------------------------------------------------------------------

/// Five levels 3000 apart (0, 3000, .. 12000), a wall 0..5000 along y = 0 on each, 3000
/// high; the 3D view shows level 0 only (not all levels).
fn five_levels() -> crate::app::App {
    let mut p = Project::blank();
    p.levels = (0..5).map(|i| crate::model::Level { name: format!("L{i}"), elev: 3000.0 * i as f32, height: 3000.0 }).collect();
    p.make_default_views();
    for i in 0..5 {
        p.add(i, Kind::Wall { a: p2(0.0, 0.0), b: p2(5000.0, 0.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
    }
    let mut app = headless();
    app.replace_project(p, None);
    app.all_levels_3d = false;
    app.cur_view = app.proj.views.iter().position(|w| w.level == 0 && !w.ceiling).expect("a level 0 view");
    app
}

fn level_view(app: &crate::app::App, level: usize) -> usize {
    app.proj.views.iter().position(|w| w.level == level && !w.ceiling).expect("a view")
}

/// A box inside level 0's wall.
fn small_box() -> SectionBox {
    SectionBox { enabled: true, min_mm: [1000.0, -50.0, 0.0], max_mm: [2000.0, 50.0, 100.0] }
}

/// Review 3, item 1: level 0 shown, the target on level 4's wall (z 13500, the middle of
/// 12000..15000). What is shown ends near 3000, but the model (every level) goes to 15000:
/// the box opens to the target, nothing says "outside the model", and the status says the
/// target is away from what is shown. With all levels shown it is not, and nothing is said.
#[test]
fn g_target_on_a_hidden_level() {
    let mut app = five_levels();
    let (_, shown_hi) = app.view_bounds_3d().expect("level 0");
    assert!(shown_hi[2] < 6000.0, "{shown_hi:?}");
    let (lo, hi) = app.model_bounds_all().expect("the model");
    assert!(lo[2] <= 0.0 && hi[2] >= 15000.0, "{lo:?} {hi:?}");
    // a camera 10 m south of the wall on level 4, looking north: its target is on the wall
    let cam = BcfCamera::Perspective { pos: [2.5, -10.0, 13.5], dir: [0.0, 1.0, 0.0], up: [0.0, 0.0, 1.0], fov_deg: 60.0 };
    app.section_box = small_box();
    issue(&mut app, vec![], Some(cam.clone()));
    app.show_bcf_issue(0, 0);
    let tg = app.cam3d.target;
    assert!((tg.x - 2500.0).abs() < 1.0 && tg.y.abs() < 1.0 && (tg.z - 13500.0).abs() < 1.0, "{tg:?}");
    assert!(app.section_box.contains(tg), "{:?}", app.section_box);
    assert_eq!(app.section_box.max_mm[2], tg.z + 500.0);
    assert_eq!(app.bcf.notes, [HIDDEN_NOTE]);
    assert!(app.status.contains(HIDDEN_NOTE) && !app.status.contains(FAR_NOTE), "{}", app.status);
    // all levels shown: the same box, nothing said
    app.all_levels_3d = true;
    app.section_box = small_box();
    app.show_bcf_issue(0, 0);
    assert!(app.section_box.contains(app.cam3d.target));
    assert!(app.bcf.notes.is_empty(), "{:?}", app.bcf.notes);
    assert!(!app.status.contains(HIDDEN_NOTE) && !app.status.contains(FAR_NOTE), "{}", app.status);
}

/// Review 3, item 1: a viewpoint exported on level 4 (the view's own camera, looking at
/// level 4's wall) and opened again on level 0: its target comes back, the box opens to
/// it, and the status says it is away from what is shown.
#[test]
fn g_viewpoint_from_level_4_opened_on_level_0() {
    let mut app = five_levels();
    app.cur_view = level_view(&app, 4);
    app.cam3d = crate::view3d::Cam3d { yaw: 0.6, pitch: 0.5, target: crate::view3d::v3(2500.0, 0.0, 13500.0), scale: 0.05 };
    let cam = crate::openbim::bcf_camera_of_view(&app.cam3d, 600.0);
    app.cur_view = level_view(&app, 0);
    app.cam3d = crate::view3d::Cam3d::home();
    app.section_box = small_box();
    issue(&mut app, vec![], Some(cam));
    app.show_bcf_issue(0, 0);
    assert_eq!(app.level(), 0);
    let tg = app.cam3d.target;
    assert!((tg.x - 2500.0).abs() < 1.0 && tg.y.abs() < 1.0 && (tg.z - 13500.0).abs() < 1.0, "{tg:?}");
    assert!(app.section_box.contains(tg), "{:?}", app.section_box);
    assert_eq!(app.bcf.notes, [HIDDEN_NOTE]);
}

/// Review 3, item 2: places from which the model is off the screen, 300 km off (geo
/// coordinates), 1e30 m off and 2 km east looking north: the box and both cameras stay,
/// and one note says why. The last has an element: the box still opens to it.
#[test]
fn g_model_off_the_screen_moves_nothing() {
    let cams = |app: &crate::app::App| format!("{:?} {:?} {}", app.cam3d, app.plan_cam.center, app.plan_cam.scale);
    let north = |x: f64| BcfCamera::Perspective { pos: [x, -10.0, 1.5], dir: [0.0, 1.0, 0.0], up: [0.0, 0.0, 1.0], fov_deg: 60.0 };
    for cam in [look_back([300_000.0, 4_000_000.0, 1.5]), look_back([1e30, 1e30, 1.5]), north(2000.0)] {
        let (mut app, _, _) = two_walls();
        app.section_box = user_box();
        let before = cams(&app);
        issue(&mut app, vec![], Some(cam.clone()));
        app.show_bcf_issue(0, 0);
        assert_eq!(k(&app.section_box), k(&user_box()), "{cam:?}");
        assert_eq!(cams(&app), before, "{cam:?}");
        assert_eq!(app.bcf.notes, [SCREEN_NOTE], "{cam:?}");
        assert_eq!(app.status.matches(SCREEN_NOTE).count(), 1, "{}", app.status);
        assert!(!app.status.contains(FAR_NOTE), "{}", app.status);
    }
    // an issue with wall B and that camera 2 km east: the box opens to the wall, the
    // cameras stay for the same reason
    let (mut app, _, b) = two_walls();
    app.section_box = small_box();
    let before = cams(&app);
    let guid = crate::openbim::element_guid_of(&app.proj, b);
    issue(&mut app, vec![guid], Some(north(2000.0)));
    app.show_bcf_issue(0, 0);
    assert_eq!(cams(&app), before);
    assert_eq!(app.bcf.notes, [SCREEN_NOTE]);
    let (lo, hi) = crate::openbim::bcf_elements_box(&app.proj, &[b]).expect("wall B");
    assert_eq!(app.section_box.max_mm[0], hi[0] + 500.0);
    assert_eq!(app.section_box.min_mm[0], small_box().min_mm[0].min(lo[0] - 500.0));
}

/// Review 3, item 2: a perspective view from 30 m east of the building (x 55 m; the walls
/// end at 25 m) looking west, into it. Its target, 10 m ahead at x 45 m, is outside the
/// model, but the model is in the picture: the camera moves there, the box stays and the
/// status says the target is outside the model.
#[test]
fn g_view_from_outside_looking_in() {
    let (mut app, a, b) = two_walls();
    app.section_box = user_box();
    issue(&mut app, vec![], Some(look_back([55.0, 0.0, 1.5])));
    app.show_bcf_issue(0, 0);
    assert_eq!(app.cam3d.target.x, 45_000.0);
    let (lo, hi) = app.model_bounds_all().expect("walls");
    let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
    assert!(crate::view3d::sees_box(&app.cam3d, r, lo, hi));
    assert_eq!((app.plan_cam.center.x, app.plan_cam.center.y), (45_000.0, 0.0));
    assert_eq!(k(&app.section_box), k(&user_box()));
    assert_eq!(app.bcf.notes, [FAR_NOTE]);
    app.section_box.enabled = false;
    assert!(drawn(&mut app, a) && drawn(&mut app, b));
}

/// Review 3, item 2: the edge of the screen. Looking along x (yaw 0, pitch 0) at the
/// origin with 0.125 px/mm (exact in f32) in an 800 x 600 view, y = 3200 is the right edge
/// (400 + 400) and 1 px is 8 mm. A box from y = 3192 is 1 px on the screen; from 3200 it
/// only touches the edge and from 3208 it is 1 px off. Down the screen z = -2400 is the
/// bottom edge the same way. A box that is not a number is not on the screen.
#[test]
fn g_model_at_the_screen_edge() {
    let cam = crate::view3d::Cam3d { yaw: 0.0, pitch: 0.0, target: crate::view3d::v3(0.0, 0.0, 0.0), scale: 0.125 };
    let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
    let sees = |lo: [f32; 3], hi: [f32; 3]| crate::view3d::sees_box(&cam, r, lo, hi);
    assert!(sees([0.0, 3192.0, 0.0], [1000.0, 5000.0, 1000.0]));
    assert!(!sees([0.0, 3200.0, 0.0], [1000.0, 5000.0, 1000.0]));
    assert!(!sees([0.0, 3208.0, 0.0], [1000.0, 5000.0, 1000.0]));
    assert!(sees([0.0, -5000.0, 0.0], [1000.0, -3192.0, 1000.0]));
    assert!(!sees([0.0, -5000.0, 0.0], [1000.0, -3200.0, 1000.0]));
    assert!(!sees([0.0, -5000.0, 0.0], [1000.0, -3208.0, 1000.0]));
    assert!(sees([0.0, 0.0, -5000.0], [1000.0, 1000.0, -2392.0]));
    assert!(!sees([0.0, 0.0, -5000.0], [1000.0, 1000.0, -2400.0]));
    assert!(!sees([0.0, 0.0, -5000.0], [1000.0, 1000.0, -2408.0]));
    assert!(!sees([0.0, 0.0, 2400.0], [1000.0, 1000.0, 5000.0]));
    assert!(!sees([0.0, 0.0, 2408.0], [1000.0, 1000.0, 5000.0]));
    // the far side along x does not count: depth is not on the screen
    assert!(sees([-1e9, 0.0, 0.0], [-1e9 + 1.0, 1.0, 1.0]));
    assert!(!sees([f32::NAN, 0.0, 0.0], [1000.0, 1000.0, 1000.0]));
    assert!(!sees([0.0, 0.0, 0.0], [1000.0, f32::INFINITY, 1000.0]));
    // a camera 300 km off, the box 300 km off too and 1 px in: still on the screen (f64)
    let far = crate::view3d::Cam3d { target: crate::view3d::v3(3e8, 0.0, 0.0), ..cam };
    assert!(crate::view3d::sees_box(&far, r, [3e8, 3192.0, 0.0], [3e8 + 1000.0, 5000.0, 1000.0]));
    assert!(!crate::view3d::sees_box(&far, r, [3e8, 3208.0, 0.0], [3e8 + 1000.0, 5000.0, 1000.0]));
}

/// Review 3, mutant 302: looking straight down with an up that is not a number. The yaw
/// then comes from the up and is not a number: the box and both cameras stay and the
/// status says the camera is not a number.
#[test]
fn g_straight_down_with_nan_up() {
    let (mut app, _, _) = two_walls();
    app.section_box = user_box();
    let before = format!("{:?} {:?} {}", app.cam3d, app.plan_cam.center, app.plan_cam.scale);
    let cam = BcfCamera::Perspective { pos: [2.5, 0.0, 20.0], dir: [0.0, 0.0, -1.0], up: [f64::NAN, 0.0, 0.0], fov_deg: 60.0 };
    issue(&mut app, vec![], Some(cam));
    app.show_bcf_issue(0, 0);
    assert_eq!(format!("{:?} {:?} {}", app.cam3d, app.plan_cam.center, app.plan_cam.scale), before);
    assert_eq!(k(&app.section_box), k(&user_box()));
    assert_eq!(app.bcf.notes, [CAM_NOTE]);
}

/// Review 3, item 1: one element with a place that is not a number or infinite (wall A's
/// end) does not break the model's bounds: they are still wall B's, finite, and a point by
/// wall B is in the model, one 15 m past it is not.
#[test]
fn g_nan_element_keeps_the_model_bounds() {
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let (mut app, a, _) = two_walls();
        if let Some(e) = app.proj.elements.iter_mut().find(|e| e.id == a) {
            if let Kind::Wall { b, .. } = &mut e.kind {
                b.x = bad;
            }
        }
        app.rev += 1;
        let (lo, hi) = app.model_bounds_all().expect("wall B");
        assert!(lo.iter().chain(&hi).all(|v| v.is_finite()), "{bad}: {lo:?} {hi:?}");
        assert!(lo[0] <= 20000.0 && hi[0] >= 25000.0, "{bad}: {lo:?} {hi:?}");
        assert!(app.in_model_range([22000.0, 0.0, 1500.0]), "{bad}");
        assert!(!app.in_model_range([40000.0, 0.0, 1500.0]), "{bad}");
    }
    // a column at an infinite place: its box is infinite (not a number in a wall, where the
    // ends are taken from each other), and it is left out the same way
    let (mut app, _, _) = two_walls();
    app.proj.add(0, Kind::Column { p: p2(f32::INFINITY, 0.0), w: 300.0, d: 300.0, h: 3000.0 });
    app.rev += 1;
    let (lo, hi) = app.model_bounds_all().expect("the walls");
    assert!(lo.iter().chain(&hi).all(|v| v.is_finite()), "{lo:?} {hi:?}");
    assert!(!app.in_model_range([40000.0, 0.0, 1500.0]));
}
