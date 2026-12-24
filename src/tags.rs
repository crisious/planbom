//! Where room tags go in the plan: the middle of the room or, when ducts,
//! fixtures or equipment are there, the nearest spot where the tag covers least.
//! The screen and the exported DXF use the same spots.

use crate::app::App;
use crate::model::*;
use std::collections::HashMap;

/// A box in the plan: lower left and upper right corner (mm).
pub type Bx = (P2, P2);

/// How large writing is where the tags go.
pub struct Sheet {
    /// view scale, 100 for 1:100
    pub scale: f32,
    /// screen pixels per millimetre of the building; infinite on paper
    pub px: f32,
    /// diffusers have their name and flow beside them
    pub flows: bool,
}

impl Sheet {
    /// Height of writing (mm in the building). Zoomed out it keeps `min_px` on
    /// screen, and too far out it is not drawn at all.
    fn text(&self, paper: f32, min_px: f32) -> Option<f32> {
        let h = paper * self.scale;
        (h * self.px >= min_px * 0.36).then(|| h.max(min_px / self.px))
    }
    /// Height of the writing in a room tag.
    fn tag(&self) -> f32 {
        (2.6 * self.scale).max(8.5 / self.px)
    }
}

/// Rough width of a word, in heights of its letters.
pub fn letters(s: &str) -> f32 {
    s.chars().map(|c| if c.is_ascii() { 0.62 } else { 0.96 }).sum()
}

pub fn around(q: &[P2]) -> Bx {
    let mut b = (p2(f32::MAX, f32::MAX), p2(f32::MIN, f32::MIN));
    for p in q {
        b.0 = p2(b.0.x.min(p.x), b.0.y.min(p.y));
        b.1 = p2(b.1.x.max(p.x), b.1.y.max(p.y));
    }
    b
}

fn centred(c: P2, size: P2) -> Bx {
    (c - size * 0.5, c + size * 0.5)
}

/// Area two boxes have in common.
fn shared(a: &Bx, b: &Bx) -> f32 {
    (a.1.x.min(b.1.x) - a.0.x.max(b.0.x)).max(0.0) * (a.1.y.min(b.1.y) - a.0.y.max(b.0.y)).max(0.0)
}

/// Boxes around what an element shows in the plan.
fn busy(e: &Element, proj: &Project, joins: &Joins, sh: &Sheet, out: &mut Vec<Bx>) {
    let run = |a: P2, b: P2, w: f32, out: &mut Vec<Bx>| {
        // a slanted run in short pieces, or its box would fill the whole room
        let straight = (a.x - b.x).abs() < 1.0 || (a.y - b.y).abs() < 1.0;
        let n = if straight { 1 } else { (a.dist(b) / 400.0).ceil().clamp(1.0, 200.0) as usize };
        for i in 0..n {
            out.push(around(&band(a.lerp(b, i as f32 / n as f32), a.lerp(b, (i + 1) as f32 / n as f32), w, 0.0, 0.0)));
        }
    };
    let small = sh.text(1.8, 7.5);
    match &e.kind {
        Kind::Wall { a, b, t, .. } => run(*a, *b, *t, out),
        Kind::Duct { a, b, w, .. } | Kind::Tray { a, b, w, .. } => {
            let (ea, eb) = joins.ext.get(&e.id).copied().unwrap_or((0.0, 0.0));
            let u = (*b - *a).norm();
            run(*a - u * ea, *b + u * eb, *w, out);
        }
        Kind::Pipe { a, b, dia, .. } => run(*a, *b, *dia, out),
        Kind::Door { host, d, w, flip, .. } => {
            // the floor its leaves sweep
            if let Some((c, dir, th, _)) = proj.host_frame(*host, *d) {
                let n = if *flip { -dir.perp() } else { dir.perp() };
                let (p, q) = (c - dir * (w * 0.5) + n * (th * 0.5), c + dir * (w * 0.5) + n * (th * 0.5));
                let leaf = n * (w / door_leaves(*w) as f32);
                out.push(around(&[p, q, p + leaf, q + leaf]));
            }
        }
        Kind::Column { p, w, d, .. } => out.push(centred(*p, p2(*w, *d))),
        Kind::Terminal { p, size, sys, .. } => {
            let throw = if *sys == DuctSys::Supply { 2.0 } else { 1.0 };
            out.push(centred(*p, p2(size * throw, size * throw)));
            if let Some(ts) = small.filter(|_| sh.flows) {
                let c = *p + p2(size * 0.55, -size * 0.55);
                out.push((c - p2(0.0, ts * 2.5), c + p2(ts * 5.0, 0.0)));
            }
        }
        Kind::Light { p, w, d, rot, .. } => out.push(around(&rect_corners(*p, *w, *d, *rot))),
        Kind::Equip { p, w, d, rot, name, .. } | Kind::Panel { p, w, d, rot, name, .. } => {
            let b = around(&rect_corners(*p, *w, *d, *rot));
            out.push(b);
            // parts and panels have their name below, other equipment has it inside
            if !matches!(&e.kind, Kind::Equip { et, .. } if !matches!(et, EquipType::Custom(_))) {
                if let Some(ts) = sh.text(2.0, 7.5) {
                    out.push(centred(p2(p.x, b.0.y - ts * 0.7), p2(letters(name) * ts, ts * 1.2)));
                }
            }
        }
        Kind::Sprinkler { p, .. } => {
            let r = 110.0f32.max(2.5 / sh.px);
            out.push(centred(*p, p2(r * 2.0, r * 2.0)));
        }
        Kind::Dim { a, b, off } => {
            let n = (*b - *a).norm().perp() * *off;
            run(*a + n, *b + n, 0.0, out);
        }
        Kind::Text { p, s, size } => {
            let h = size * sh.scale;
            out.push(centred(*p, p2(letters(s) * h, h * 1.2)));
        }
        Kind::Window { .. } | Kind::Room { .. } | Kind::Grid { .. } => {}
    }
}

/// Centre for a tag of `size` in the room `lo`..`hi`. `busy` should stay visible.
fn place(lo: P2, hi: P2, size: P2, busy: &[Bx]) -> P2 {
    let mid = lo.lerp(hi, 0.5);
    let near: Vec<&Bx> = busy.iter().filter(|b| b.0.x < hi.x && b.1.x > lo.x && b.0.y < hi.y && b.1.y > lo.y).collect();
    // how much of the tag lies on something
    let covers = |c: P2| near.iter().map(|b| shared(&centred(c, size), b)).sum::<f32>() / (size.x * size.y);
    if covers(mid) <= 0.0 {
        return mid;
    }
    // as far as the tag can go each way and stay in the room
    let r = p2(((hi.x - lo.x - size.x) * 0.5).max(0.0), ((hi.y - lo.y - size.y) * 0.5).max(0.0));
    let steps = |r: f32| (r / (size.y * 0.25)).ceil().clamp(0.0, 12.0) as i32;
    let (nx, ny) = (steps(r.x), steps(r.y));
    let far = r.len().max(1.0);
    let mut best = (f32::MAX, mid);
    for j in (-ny..=ny).rev() {
        for i in -nx..=nx {
            let o = p2(r.x * i as f32 / nx.max(1) as f32, r.y * j as f32 / ny.max(1) as f32);
            let cost = covers(mid + o) + 0.25 * o.len() / far;
            if cost < best.0 - 1e-4 {
                best = (cost, mid + o);
            }
        }
    }
    best.1
}

/// For every room that is shown: from its middle to the middle line of its tag.
/// `words` are boxes around writing in linked drawings.
pub fn room_tags(proj: &Project, joins: &Joins, sh: &Sheet, words: Vec<Bx>, show: &dyn Fn(&Element) -> bool) -> HashMap<u64, P2> {
    let els: Vec<&Element> = proj.elements.iter().filter(|e| show(e)).collect();
    if !els.iter().any(|e| e.cat() == Cat::Room) {
        return HashMap::new();
    }
    let ts = sh.tag();
    let mut boxes = words;
    for e in &els {
        busy(e, proj, joins, sh, &mut boxes);
    }
    // a little air around everything
    let air = p2(ts * 0.15, ts * 0.15);
    for b in &mut boxes {
        *b = (b.0 - air, b.1 + air);
    }
    els.iter()
        .filter_map(|e| {
            let Kind::Room { a, b, name, .. } = &e.kind else { return None };
            let (lo, hi) = around(&[*a, *b]);
            let c = place(lo, hi, tag_size(name, ts), &boxes);
            // the number stands a little above the middle of the tag
            Some((e.id, c + p2(0.0, ts * 0.33) - lo.lerp(hi, 0.5)))
        })
        .collect()
}

/// Name, number and area below each other.
fn tag_size(name: &str, ts: f32) -> P2 {
    p2(letters(name).max(4.6) * ts + ts * 0.5, ts * 3.5)
}

/// Spots for the current view, worked out again when something changed.
#[derive(Default)]
pub struct RoomTags {
    at: HashMap<u64, P2>,
    stamp: String,
}

impl App {
    pub fn ensure_room_tags(&mut self) {
        // while something is dragged the tags stay put
        if self.drag.is_some() && !self.room_tags.at.is_empty() {
            return;
        }
        let v = self.view();
        let scale = v.scale as f32;
        // Zoomed in, writing grows with the building and the spots never change.
        // Zoomed out, it keeps its size on screen: go down in steps, so tags
        // do not jump with every turn of the wheel.
        let full = 7.5 / (1.8 * scale);
        let step = ((self.plan_cam.scale / full).ln() / 1.25f32.ln()).floor().clamp(-12.0, 0.0);
        let sh = Sheet { scale, px: full * 1.25f32.powf(step), flows: self.tags_on && v.detail == Detail::Fine };
        let stamp = format!("{}|{}|{}|{:?}|{:?}|{}|{}|{}|{}", self.rev, self.cur_view, v.scale, v.detail, v.hidden, self.temp_hidden.len(), self.tags_on, step, self.underlay_stamp());
        if stamp != self.room_tags.stamp {
            let at = room_tags(&self.proj, &self.joins, &sh, self.underlay_words(sh.px), &|e| self.visible_in_plan(e));
            self.room_tags = RoomTags { at, stamp };
        }
    }

    /// Where the tag of a room is (its number; the name is above, the area below).
    pub fn room_tag_at(&self, id: u64, a: P2, b: P2) -> P2 {
        a.lerp(b, 0.5) + self.room_tags.at.get(&id).copied().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper() -> Sheet {
        Sheet { scale: 100.0, px: f32::INFINITY, flows: true }
    }
    /// Share of the tag that lies on something.
    fn covered(c: P2, size: P2, busy: &[Bx]) -> f32 {
        busy.iter().map(|b| shared(&centred(c, size), b)).sum::<f32>() / (size.x * size.y)
    }

    #[test]
    fn a_tag_stays_in_the_middle_until_something_is_there() {
        let (lo, hi, size) = (p2(0.0, 0.0), p2(6000.0, 5000.0), p2(1300.0, 900.0));
        assert_eq!(place(lo, hi, size, &[]), p2(3000.0, 2500.0));
        // a duct along the wall does not matter
        let side = around(&band(p2(300.0, 0.0), p2(300.0, 5000.0), 300.0, 0.0, 0.0));
        assert_eq!(place(lo, hi, size, &[side]), p2(3000.0, 2500.0));
        // one straight through the middle does: the tag goes beside it, no further than needed
        let duct = around(&band(p2(3000.0, 0.0), p2(3000.0, 5000.0), 400.0, 0.0, 0.0));
        let c = place(lo, hi, size, &[side, duct]);
        assert_eq!(covered(c, size, &[side, duct]), 0.0, "{c:?}");
        assert!((c.x - 3000.0).abs() < 1200.0 && (c.y - 2500.0).abs() < 1.0, "{c:?}");
        assert!(c.x - size.x * 0.5 >= 0.0 && c.x + size.x * 0.5 <= 6000.0);
    }

    #[test]
    fn a_tag_never_leaves_its_room() {
        // everything is taken: it still stays inside
        let all = [(p2(-1000.0, -1000.0), p2(9000.0, 9000.0))];
        let (lo, hi) = (p2(1000.0, 2000.0), p2(4000.0, 3500.0));
        let size = p2(1300.0, 900.0);
        let c = place(lo, hi, size, &all);
        assert!(c.x - size.x * 0.5 >= lo.x - 1.0 && c.x + size.x * 0.5 <= hi.x + 1.0 && c.y - size.y * 0.5 >= lo.y - 1.0 && c.y + size.y * 0.5 <= hi.y + 1.0, "{c:?}");
        // a room smaller than its tag: the middle
        assert_eq!(place(p2(0.0, 0.0), p2(800.0, 600.0), size, &all), p2(400.0, 300.0));
    }

    #[test]
    fn a_slanted_duct_does_not_take_the_whole_room() {
        let mut p = Project::blank();
        p.elements.clear();
        let l = 0;
        let room = p.add(l, Kind::Room { a: p2(0.0, 0.0), b: p2(6000.0, 6000.0), name: "교실".into(), num: "101".into() });
        p.add(l, Kind::Duct { a: p2(0.0, 0.0), b: p2(6000.0, 6000.0), w: 400.0, h: 300.0, z: 2700.0, sys: DuctSys::Supply });
        let j = compute_joins(&p);
        let o = room_tags(&p, &j, &paper(), vec![], &|_| true)[&room];
        // off the diagonal by at least the half duct and half the tag's height
        assert!((o.x - o.y).abs() * std::f32::consts::FRAC_1_SQRT_2 > 600.0, "{o:?}");
    }

    #[test]
    fn tags_in_the_examples_keep_ducts_and_fixtures_visible() {
        for (i, p) in [crate::sample::sample_project(), crate::examples::office_project()].into_iter().enumerate() {
            let j = compute_joins(&p);
            for px in [f32::INFINITY, 0.02, 0.0145] {
                let sh = Sheet { scale: 100.0, px, flows: true };
                let show = |e: &Element| e.level == 0;
                let (ts, spots) = (sh.tag(), room_tags(&p, &j, &sh, vec![], &show));
                let mut boxes = vec![];
                for e in p.elements.iter().filter(|e| show(e)) {
                    busy(e, &p, &j, &sh, &mut boxes);
                }
                let (mut before, mut after, mut n) = (0.0, 0.0, 0);
                for e in p.elements.iter().filter(|e| show(e)) {
                    let Kind::Room { a, b, name, .. } = &e.kind else { continue };
                    let (mid, size) = (a.lerp(*b, 0.5), tag_size(name, ts));
                    before += covered(mid, size, &boxes);
                    after += covered(mid + spots[&e.id] - p2(0.0, ts * 0.33), size, &boxes);
                    n += 1;
                }
                eprintln!("example {i}, {px} px/mm: {n} rooms, covered {before:.2} -> {after:.2}");
                assert!(n >= 3 && after <= before * 0.5 + 0.02 * n as f32, "example {i}, {px} px/mm: {before} -> {after}");
            }
        }
    }
}
