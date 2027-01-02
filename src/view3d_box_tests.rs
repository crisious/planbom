//! 5B V5-V7: the section box panel and handles, the stale and empty box, clashes in the box.
//! Expected values are worked out by hand in the comments.

use super::*;
use crate::clash::{Clash, Group, Who};
use crate::model::{p2, Kind, Project, WallType};

fn headless() -> crate::app::App {
    let cc = eframe::CreationContext::_new_kittest(eframe::egui::Context::default());
    crate::app::App::new(&cc, Some("x.png".into()), None, None)
}

fn wall_app() -> crate::app::App {
    let mut p = Project::blank();
    p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(5000.0, 0.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
    let mut app = headless();
    app.replace_project(p, None);
    app
}

fn bx(lo: [f32; 3], hi: [f32; 3]) -> SectionBox {
    SectionBox { enabled: true, min_mm: lo, max_mm: hi }
}

/// test 11: a handle moves by the drag along the axis as it shows, over the scale
#[test]
fn v5_drag_mm() {
    // 30 px along an axis drawn full length, 0.1 px/mm: 300 mm
    assert_eq!(drag_mm(Vec2::new(30.0, 0.0), Vec2::new(1.0, 0.0), 0.1), Some(300.0));
    // an axis drawn half as long: 30 x 0.5 / (0.1 x 0.25) = 600 mm
    assert_eq!(drag_mm(Vec2::new(30.0, 0.0), Vec2::new(0.5, 0.0), 0.1), Some(600.0));
    // across the axis: nothing
    assert_eq!(drag_mm(Vec2::new(0.0, 30.0), Vec2::new(1.0, 0.0), 0.1), Some(0.0));
    // an axis pointing at the viewer (0.1 x sqrt 2 = 0.141 < 0.15): only the numbers move it
    assert_eq!(drag_mm(Vec2::new(30.0, 0.0), Vec2::new(0.1, 0.1), 0.1), None);
    assert!(drag_mm(Vec2::new(30.0, 0.0), Vec2::new(0.15, 0.0), 0.1).is_some());
}

/// A side is rounded to whole mm, stays in range and 50 mm from the other side.
#[test]
fn v5_set_keeps_gap_and_range() {
    let bounds = ([-5000.0; 3], [5000.0; 3]);
    let mut b = bx([0.0; 3], [1000.0; 3]);
    b.set(0, 1, 2345.6, bounds);
    assert_eq!(b.max_mm[0], 2346.0);
    b.set(0, 0, 2330.4, bounds);
    assert_eq!(b.min_mm[0], 2296.0, "2346 - 50");
    b.set(0, 1, -9000.0, bounds);
    assert_eq!(b.max_mm[0], 2346.0, "-5000 is below the low side + 50");
    b.set(0, 0, -9000.0, bounds);
    assert_eq!(b.min_mm[0], -5000.0);
    b.set(2, 1, 9000.0, bounds);
    assert_eq!(b.max_mm[2], 5000.0);
    assert_eq!((b.min_mm[1], b.max_mm[1]), (0.0, 1000.0), "other axes stay");
}

#[test]
fn v5_box_helpers() {
    let mut b = bx([0.0; 3], [1000.0, 2000.0, 3000.0]);
    assert!(b.overlaps([1000.0, 0.0, 0.0], [1500.0, 10.0, 10.0]), "a touching side counts");
    assert!(!b.overlaps([1000.5, 0.0, 0.0], [1500.0, 10.0, 10.0]));
    assert_eq!(b.pull_in([1500.0, -3.0, 20.0]), [1000.0, 0.0, 20.0]);
    let h = b.handles();
    assert_eq!((h[1].0, h[1].1), (0, 1));
    assert_eq!((h[1].2.x, h[1].2.y, h[1].2.z), (1000.0, 1000.0, 1500.0));
    assert_eq!((h[4].2.x, h[4].2.y, h[4].2.z), (500.0, 1000.0, 0.0));
    // grows to 500 mm round, never shrinks
    b.grow_to([100.0, 100.0, 2800.0], [200.0, 200.0, 3600.0]);
    assert_eq!(b.min_mm, [-400.0, -400.0, 0.0]);
    assert_eq!(b.max_mm, [1000.0, 2000.0, 4100.0]);
}

/// V6: with nothing to fit, the box stays off and says so.
#[test]
fn v6_fit_with_nothing() {
    let mut app = headless();
    app.replace_project(Project::blank(), None);
    let before = app.section_box;
    assert!(!app.fit_section_box());
    assert!(!app.section_box.enabled);
    assert_eq!(app.section_box.max_mm, before.max_mm);
    assert_eq!(app.status, t("맞출 요소가 없습니다.", "There is nothing to fit the box to."));
}

/// V6: fitted round the wall 0..5000 x -100..100 x 0..3000 and its footing (drawn with the
/// wall, t/2 = 100 past each end and 200 deep: -100..5100 x -100..100 x -200..0), 200 mm out.
#[test]
fn v6_fit_and_level() {
    let mut app = wall_app();
    assert!(app.fit_section_box());
    assert!(app.section_box.enabled);
    assert_eq!(app.section_box.min_mm, [-300.0, -300.0, -400.0]);
    assert_eq!(app.section_box.max_mm, [5300.0, 300.0, 3200.0]);
    // level 1 at 0, level 2 at 4000: Z 0..4000, the rest kept
    app.section_box.max_mm[2] = 1234.0;
    app.section_to_level();
    assert_eq!((app.section_box.min_mm[2], app.section_box.max_mm[2]), (0.0, 4000.0));
    assert_eq!(app.section_box.max_mm[0], 5300.0);
}

/// V6: the level, and the box when it is on.
#[test]
fn v6_in_view() {
    let mut app = wall_app();
    app.all_levels_3d = false;
    let p = v3(100.0, 0.0, 100.0);
    assert!(app.in_view_3d(p, Some(0)));
    assert!(!app.in_view_3d(p, Some(1)));
    app.all_levels_3d = true;
    assert!(app.in_view_3d(p, Some(1)));
    app.section_box = bx([0.0; 3], [50.0, 50.0, 50.0]);
    assert!(!app.in_view_3d(p, Some(0)));
    app.section_box.enabled = false;
    assert!(app.in_view_3d(p, None));
}

/// V5: a slow cut waits for the handle to be let go; a quick one follows it.
#[test]
fn v5_slow_cut_waits() {
    let mut app = wall_app();
    app.section_box = bx([0.0; 3], [1000.0; 3]);
    let moved = bx([0.0; 3], [800.0, 1000.0, 1000.0]);
    app.box_ui.clip_ms = SLOW_CLIP_MS + 1.0;
    app.box_to(moved, true);
    assert_eq!(app.section_box.max_mm[0], 1000.0, "not cut yet");
    assert_eq!(app.box_drawn().max_mm[0], 800.0, "the outline follows");
    app.box_to(moved, false);
    assert_eq!(app.section_box.max_mm[0], 800.0);
    assert!(app.box_ui.pending.is_none());
    app.box_ui.clip_ms = SLOW_CLIP_MS - 1.0;
    app.box_to(bx([0.0; 3], [700.0, 1000.0, 1000.0]), true);
    assert_eq!(app.section_box.max_mm[0], 700.0);
    assert!(app.box_ui.pending.is_none());
}

fn clash(level: usize, lo: [f32; 3], hi: [f32; 3]) -> Clash {
    Clash { a: Who::Own(1), b: Who::Own(2), groups: (Group::Duct, Group::Pipe), lo, hi, depth: 50.0, level }
}

/// test 18: clash marks inside the box only, moved into it; those outside are counted.
#[test]
fn v7_clash_marks_in_the_box() {
    let mut app = wall_app();
    app.all_levels_3d = false;
    app.clash.found = vec![clash(0, [0.0, 0.0, 2800.0], [200.0, 200.0, 3600.0]), clash(1, [0.0, 0.0, 6000.0], [200.0, 200.0, 6400.0])];
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::pos2(0.0, 0.0), eframe::egui::vec2(800.0, 600.0));
    app.cam3d.target = v3(100.0, 100.0, 3000.0);
    app.cam3d.scale = 0.1;
    // box off: the first, at its middle (100, 100, 3200); the second is on a hidden level
    let (s, out) = app.clash_spots_3d(rect);
    assert_eq!((s.len(), out), (1, 0));
    assert_eq!(s[0].1, app.cam3d.project(rect, v3(100.0, 100.0, 3200.0)));
    // Z up to 2500: below the clash (2800); the second is not counted, its level is hidden
    app.section_box = bx([-1000.0, -1000.0, 0.0], [1000.0, 1000.0, 2500.0]);
    let (s, out) = app.clash_spots_3d(rect);
    assert_eq!((s.len(), out), (0, 1));
    app.all_levels_3d = true;
    assert_eq!(app.clash_spots_3d(rect).1, 2);
    app.all_levels_3d = false;
    // Z up to 3000: the mark is pulled in to 3000
    app.section_box.max_mm[2] = 3000.0;
    let (s, out) = app.clash_spots_3d(rect);
    assert_eq!((s.len(), out), (1, 0));
    assert_eq!(s[0].1, app.cam3d.project(rect, v3(100.0, 100.0, 3000.0)));
    // showing a clash grows the box round it: Z to 3600 + 500
    app.section_box.max_mm[2] = 2500.0;
    app.show_clash(0);
    assert!(app.section_box.enabled);
    assert_eq!(app.section_box.max_mm[2], 4100.0);
    assert_eq!(app.section_box.min_mm, [-1000.0, -1000.0, 0.0]);
}

/// test 19: a box and colours of another project go with it.
#[test]
fn v6_new_project_resets_the_box() {
    let mut app = wall_app();
    app.fit_section_box();
    app.heatmap_mode = HeatmapMode::DuctVelocity;
    app.box_ui.pending = Some(bx([0.0; 3], [1.0; 3]));
    app.box_ui.clip_ms = 99.0;
    app.swap_project(Project::blank(), None);
    let d = SectionBox::default();
    assert!(!app.section_box.enabled);
    assert_eq!((app.section_box.min_mm, app.section_box.max_mm), (d.min_mm, d.max_mm));
    assert!(app.heatmap_mode == HeatmapMode::None);
    assert!(app.box_ui.pending.is_none() && app.box_ui.clip_ms == 0.0);
}
