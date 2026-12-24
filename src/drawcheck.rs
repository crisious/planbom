//! What a frame gives the graphics card to draw: how many points (vertices), and from which
//! part of the window. A frame with tens of millions of them takes seconds, and past the size
//! of the card's buffers (wgpu's usual one is 256 MB, and egui doubles its buffer when it grows)
//! the program stops. `guard` keeps every frame below a budget; PLANBOM_DRAWSTATS=1 prints the
//! parts of frames with very many points.

use eframe::egui;
use egui::epaint::{ClippedShape, Primitive, Shape};
use egui::layers::ShapeIdx;
use egui::{LayerId, Rect};

/// The most points a frame may have: 120 MB of them, so that egui's buffer, doubled once more,
/// still fits into 256 MB. The views draw far fewer: small things become dots.
pub const BUDGET: usize = 6_000_000;

/// The layers of a frame: the areas, and the background the panels are drawn on.
fn layers(ctx: &egui::Context) -> Vec<LayerId> {
    let mut layers: Vec<LayerId> = ctx.memory(|m| m.layer_ids().collect());
    if !layers.contains(&LayerId::background()) {
        layers.insert(0, LayerId::background());
    }
    layers
}

/// Points egui puts around a circle of this radius (the first comes again at the end); a
/// quarter of it has a quarter of them, and one more.
fn circle_points(r: f32) -> usize {
    1 + if r <= 2.0 {
        8
    } else if r <= 5.0 {
        16
    } else if r < 18.0 {
        32
    } else if r < 50.0 {
        64
    } else {
        128
    }
}

/// About how many points a shape becomes, at most (egui smooths edges with a ring of extra
/// points). Shapes outside their clip rectangle become none. `ppp`: pixels per point.
pub fn estimate(shape: &Shape, clip: Rect, ppp: f32) -> usize {
    let ring = |n: usize, fill: bool, stroke: bool| if fill { 2 * n } else { 0 } + if stroke { 4 * n } else { 0 };
    match shape {
        Shape::Noop | Shape::Callback(_) => 0,
        Shape::Vec(v) => v.iter().map(|s| estimate(s, clip, ppp)).sum(),
        s if !clip.intersects(s.visual_bounding_rect()) => 0,
        Shape::Circle(c) => {
            let (fill, stroke) = (c.fill.a() > 0, c.stroke.width > 0.0 && c.stroke.color.a() > 0);
            // small dots are pictures of discs: one square
            let disc = fill && c.radius * ppp * 2.0f32.powf(0.25) <= 8.0;
            if disc && !stroke {
                4
            } else {
                4 * disc as usize + ring(circle_points(c.radius), fill && !disc, stroke)
            }
        }
        Shape::Ellipse(e) => ring(circle_points(e.radius.max_elem()), e.fill.a() > 0, e.stroke.width > 0.0),
        Shape::LineSegment { .. } => 8,
        Shape::Path(p) => ring(p.points.len(), p.closed && p.fill.a() > 0, p.stroke.width > 0.0),
        Shape::Rect(r) => {
            // rounded corners are drawn finer than circles of their size
            let round = r.corner_radius.nw.max(r.corner_radius.ne).max(r.corner_radius.sw).max(r.corner_radius.se) as f32;
            let corner = if round <= 0.0 { 1 } else { circle_points(round * 3.0) / 4 + 2 };
            ring(4 * corner, r.fill.a() > 0, r.stroke.width > 0.0)
        }
        Shape::Text(t) => t.galley.num_vertices,
        Shape::Mesh(m) => m.vertices.len(),
        Shape::QuadraticBezier(_) | Shape::CubicBezier(_) => 200,
    }
}

/// Keep the frame below `BUDGET` points: when it has more, the shapes that come last in the
/// parts that draw the most are left out. Gives the points the frame had, and whether some
/// were left out.
pub fn guard(ctx: &egui::Context) -> (usize, bool) {
    // (layer, clip rectangle, points, the shapes and their points)
    let mut parts: Vec<(LayerId, Rect, usize, Vec<(usize, usize)>)> = vec![];
    let mut all = 0usize;
    let ppp = ctx.pixels_per_point();
    for l in layers(ctx) {
        ctx.graphics(|g| {
            let Some(list) = g.get(l) else { return };
            for (i, s) in list.all_entries().enumerate() {
                let n = estimate(&s.shape, s.clip_rect, ppp);
                if n == 0 {
                    continue;
                }
                all += n;
                let k = match parts.iter().rposition(|p| p.0 == l && p.1 == s.clip_rect) {
                    Some(k) => k,
                    None => {
                        parts.push((l, s.clip_rect, 0, vec![]));
                        parts.len() - 1
                    }
                };
                parts[k].2 += n;
                parts[k].3.push((i, n));
            }
        });
    }
    if all <= BUDGET {
        return (all, false);
    }
    // take from the largest parts until the rest fits
    parts.sort_by_key(|p| std::cmp::Reverse(p.2));
    let mut over = all - BUDGET;
    for (l, _, _, shapes) in &parts {
        if over == 0 {
            break;
        }
        ctx.graphics_mut(|g| {
            let Some(list) = g.get_mut(*l) else { return };
            for (i, n) in shapes.iter().rev() {
                if over == 0 {
                    break;
                }
                list.reset_shape(ShapeIdx(*i));
                over = over.saturating_sub(*n);
            }
        });
    }
    (all, true)
}

/// The points of this frame so far, by layer and clip rectangle, the most first:
/// (layer, clip rectangle, shapes, points). Exact, and slow: it draws the frame once more.
pub fn points(ctx: &egui::Context) -> Vec<(LayerId, Rect, usize, usize)> {
    let ppp = ctx.pixels_per_point();
    let mut out = vec![];
    for l in layers(ctx) {
        let shapes: Vec<ClippedShape> = ctx.graphics(|g| g.get(l).map(|p| p.all_entries().cloned().collect()).unwrap_or_default());
        let mut groups: Vec<(Rect, Vec<ClippedShape>)> = vec![];
        for s in shapes {
            match groups.iter_mut().rfind(|g| g.0 == s.clip_rect) {
                Some(g) => g.1.push(s),
                None => groups.push((s.clip_rect, vec![s])),
            }
        }
        for (r, list) in groups {
            let n = list.len();
            let v = ctx.tessellate(list, ppp).iter().map(|p| if let Primitive::Mesh(m) = &p.primitive { m.vertices.len() } else { 0 }).sum();
            out.push((l, r, n, v));
        }
    }
    out.sort_by_key(|x| std::cmp::Reverse(x.3));
    out
}

/// Print where the points of a frame come from, when there are more than a million
/// (and every 60 frames), if PLANBOM_DRAWSTATS is set.
pub fn report(ctx: &egui::Context, frame: u64) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("PLANBOM_DRAWSTATS").is_some()) {
        return;
    }
    let p = points(ctx);
    let all: usize = p.iter().map(|x| x.3).sum();
    if all > 1_000_000 || frame % 60 == 0 {
        eprintln!("frame {frame}: {all} points ({} MB)", all * std::mem::size_of::<egui::epaint::Vertex>() >> 20);
        for (l, r, n, v) in p.iter().take(5) {
            eprintln!("  {v:9} points, {n:7} shapes, {:?} {:?} in {:.0},{:.0} .. {:.0},{:.0}", l.order, l.id, r.min.x, r.min.y, r.max.x, r.max.y);
        }
    }
}

thread_local! {
    static LAPS: std::cell::RefCell<(f64, Vec<(&'static str, f64)>, u32)> = const { std::cell::RefCell::new((0.0, vec![], 0)) };
}

/// Time spent in parts of a frame, if PLANBOM_FRAMETIME is set: `lap("x")` ends part "x".
/// `lap("")` starts a frame; every 30 frames the parts are printed (ms per frame).
pub fn lap(name: &'static str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("PLANBOM_FRAMETIME").is_some()) {
        return;
    }
    let now = crate::platform::millis();
    LAPS.with(|l| {
        let mut l = l.borrow_mut();
        if name.is_empty() {
            // from the end of the last frame: egui makes its points and the card draws them
            if l.0 > 0.0 {
                let t = now - l.0;
                match l.1.iter_mut().find(|x| x.0 == "egui, card") {
                    Some(x) => x.1 += t,
                    None => l.1.push(("egui, card", t)),
                }
            }
            l.2 += 1;
            if l.2 % 30 == 0 {
                let s: Vec<String> = l.1.iter().map(|(n, t)| format!("{n} {:.1}", t / 30.0)).collect();
                eprintln!("ms per frame: {}", s.join(", "));
                l.1.clear();
            }
        } else {
            let t = now - l.0;
            match l.1.iter_mut().find(|x| x.0 == name) {
                Some(x) => x.1 += t,
                None => l.1.push((name, t)),
            }
        }
        l.0 = now;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Color32, Stroke};

    /// A frame of the program's own window, with `paint` drawn in the middle.
    fn frame(paint: impl Fn(&egui::Painter)) -> (usize, bool, usize) {
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 900.0))), ..Default::default() };
        let mut cut = false;
        let mut before = 0;
        let out = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| paint(ui.painter()));
            before = points(ctx).iter().map(|p| p.3).sum();
            cut = guard(ctx).1;
        });
        let after = ctx.tessellate(out.shapes, 1.0).iter().map(|p| if let Primitive::Mesh(m) = &p.primitive { m.vertices.len() } else { 0 }).sum();
        (before, cut, after)
    }

    #[test]
    fn estimates_are_not_below_what_egui_makes() {
        let ctx = egui::Context::default();
        // the fonts (and the pictures of small discs) are made in the first frame
        let _ = ctx.run(Default::default(), |_| {});
        let clip = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let shapes = [
            Shape::convex_polygon(vec![pos2(10.0, 10.0), pos2(60.0, 12.0), pos2(55.0, 70.0), pos2(8.0, 50.0)], Color32::LIGHT_BLUE, Stroke::new(1.4, Color32::DARK_GREEN)),
            Shape::line_segment([pos2(10.0, 10.0), pos2(300.0, 200.0)], Stroke::new(2.0, Color32::RED)),
            Shape::line_segment([pos2(10.0, 10.0), pos2(300.0, 200.0)], Stroke::new(0.7, Color32::RED)),
            Shape::circle_filled(pos2(40.0, 40.0), 3.0, Color32::RED),
            Shape::circle_filled(pos2(40.0, 40.0), 12.0, Color32::RED),
            Shape::Circle(egui::epaint::CircleShape { center: pos2(40.0, 40.0), radius: 4.0, fill: Color32::WHITE, stroke: Stroke::new(1.2, Color32::RED) }),
            Shape::circle_stroke(pos2(140.0, 40.0), 30.0, Stroke::new(1.0, Color32::RED)),
            Shape::rect_filled(Rect::from_min_size(pos2(5.0, 5.0), vec2(40.0, 20.0)), 0.0, Color32::GRAY),
            Shape::rect_filled(Rect::from_min_size(pos2(5.0, 5.0), vec2(40.0, 20.0)), 2.0, Color32::GRAY),
            Shape::rect_stroke(Rect::from_min_size(pos2(5.0, 5.0), vec2(40.0, 20.0)), 6.0, Stroke::new(1.0, Color32::GRAY), egui::StrokeKind::Inside),
            Shape::line(vec![pos2(0.0, 0.0), pos2(20.0, 5.0), pos2(40.0, 0.0), pos2(60.0, 9.0)], Stroke::new(1.0, Color32::BLACK)),
            ctx.fonts(|f| Shape::text(f, pos2(20.0, 20.0), egui::Align2::LEFT_TOP, "P-101 / 400x250", egui::FontId::proportional(11.0), Color32::BLACK)),
        ];
        for s in shapes {
            let made: usize = ctx.tessellate(vec![ClippedShape { clip_rect: clip, shape: s.clone() }], 1.0).iter().map(|p| if let Primitive::Mesh(m) = &p.primitive { m.vertices.len() } else { 0 }).sum();
            let e = estimate(&s, clip, 1.0);
            assert!(e >= made, "{s:?}: estimate {e} < {made}");
            // and not far above it
            assert!(e <= made * 3 + 8, "{s:?}: estimate {e} >> {made}");
        }
        // nothing for what lies outside
        let far = Shape::rect_filled(Rect::from_min_size(pos2(2000.0, 5.0), vec2(40.0, 20.0)), 0.0, Color32::GRAY);
        assert_eq!(estimate(&far, clip, 1.0), 0);
    }

    #[test]
    fn a_frame_with_too_much_to_draw_is_cut_to_the_budget() {
        // half a million small outlined boxes: about 8 million points
        let (before, cut, after) = frame(|p| {
            for i in 0..500_000u32 {
                let (x, y) = ((i % 1500) as f32, ((i / 1500) % 850) as f32);
                p.add(Shape::convex_polygon(vec![pos2(x, y), pos2(x + 6.0, y), pos2(x + 6.0, y + 6.0), pos2(x, y + 6.0)], Color32::LIGHT_GREEN, Stroke::new(1.4, Color32::DARK_GREEN)));
            }
        });
        assert!(before > BUDGET, "{before}");
        assert!(cut);
        assert!(after <= BUDGET, "{after}");
        assert!(after > BUDGET / 2, "{after}");
    }

    #[test]
    fn a_usual_frame_is_left_as_it_is() {
        let (before, cut, after) = frame(|p| {
            for i in 0..20_000u32 {
                let (x, y) = ((i % 150) as f32 * 10.0, (i / 150) as f32 * 6.0);
                p.add(Shape::convex_polygon(vec![pos2(x, y), pos2(x + 6.0, y), pos2(x + 6.0, y + 6.0), pos2(x, y + 6.0)], Color32::LIGHT_GREEN, Stroke::new(1.4, Color32::DARK_GREEN)));
                p.text(pos2(x, y), egui::Align2::LEFT_TOP, "P-101", egui::FontId::proportional(9.0), Color32::BLACK);
            }
        });
        assert!(!cut);
        assert_eq!(before, after);
    }
}
