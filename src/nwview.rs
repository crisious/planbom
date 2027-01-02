//! Linked Navisworks models in the 3D view and in the plans: drawing, picking and snapping.
//!
//! Such models have up to millions of triangles, far too many for the painter that draws the
//! program's own elements. They are drawn by `raster` into a picture, which is kept until
//! something changes. In the 3D view the own elements are drawn into the same picture, so
//! that everything hides what is behind it; the plans get the models as a layer below the
//! own elements, cut open at the height people look at.

use crate::app::App;
use crate::i18n::t;
use crate::model::*;
use crate::nwd::{Fx, RecKind};
use crate::nwlink::{Kind as NwKind, Scene};
use crate::raster::{self, Batch, Eye, Frame, Shot, Slice, Style, FACES};
use crate::theme;
use crate::underlay::CadSnap;
use crate::view3d::{v3, Face, VisualStyle, V3};
use eframe::egui::{self, pos2, vec2, Color32, Painter, Pos2, Rect, Vec2};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// An element of a linked model: number of the link, number of the element in its file.
pub type Pick = (usize, u32);

/// What is under the cursor in the 3D view.
pub enum Under {
    Nothing,
    /// One of the program's own faces
    Own(usize),
    Model(Pick),
}

#[derive(Default)]
pub struct NwView {
    pub sel: BTreeSet<Pick>,
    /// Under the cursor in the 3D view and in the plan
    pub hover: [Option<Pick>; 2],
    three: Picture,
    plan: Picture,
}

type Tint = Option<([u8; 3], f32)>;

/// A picture that is only drawn again when it has to be.
#[derive(Default)]
struct Picture {
    frame: Frame,
    /// What is picked, drawn alone: it shows faintly through what stands in front of it
    ghost: Frame,
    tex: Option<egui::TextureHandle>,
    /// What the frame shows, and since when
    seen: Option<(Shot, u64)>,
    since: f64,
    fine: bool,
    tint: u64,
    /// While the view moves on slow computers, smaller pieces than this are left out
    least: f32,
    /// Milliseconds the last fine picture took
    cost: f64,
    /// Top left corner in pixels, and pixels per point
    min: Vec2,
    ppp: f32,
    /// First number of the elements of each link in the picture
    ids: Vec<(usize, u32)>,
}

/// A view as pixels.
struct Canvas {
    shot: Shot,
    min: Vec2,
    ppp: f32,
}

impl Canvas {
    fn new(ctx: &egui::Context, rect: Rect, eye: Eye, style: Style, dark: bool) -> Canvas {
        let ppp = ctx.pixels_per_point();
        let min = (rect.min.to_vec2() * ppp).floor();
        let max = (rect.max.to_vec2() * ppp).ceil();
        let c = rect.center().to_vec2() * ppp - min;
        let (w, h) = ((max.x - min.x).clamp(1.0, 8192.0) as usize, (max.y - min.y).clamp(1.0, 8192.0) as usize);
        let shot = Shot { eye: Eye { scale: eye.scale * ppp, ..eye }, w, h, mid: [c.x, c.y], ss: 0, style, dark, least: 0.0 };
        Canvas { shot, min, ppp }
    }
}

impl Picture {
    /// Bring the picture up to date and paint it. `now` draws it finely at once.
    #[allow(clippy::too_many_arguments)]
    fn show(&mut self, painter: &Painter, name: &str, cv: Canvas, stamp: u64, tints: u64, now: bool, draw: &dyn Fn(&mut Frame, &Shot), tint: &(dyn Fn(u32) -> Tint + Sync), ghost: Option<&dyn Fn(&mut Frame, &Shot)>) {
        let ctx = painter.ctx();
        let time = ctx.input(|i| i.time);
        let wait = std::time::Duration::from_millis(160);
        let shot = cv.shot;
        // very fine screens need no extra samples
        let fine = Shot { ss: if shot.w * shot.h > 2_600_000 { 1 } else { 2 }, ..shot };
        let mut job = None;
        if self.seen != Some((shot, stamp)) {
            self.seen = Some((shot, stamp));
            self.since = time;
            job = Some(if now || self.cost < 30.0 { fine } else { Shot { ss: 1, least: self.least, ..shot } });
        } else if !self.fine {
            if now || time - self.since > 0.15 {
                job = Some(fine);
            } else {
                ctx.request_repaint_after(wait);
            }
        }
        if let Some(s) = &job {
            let start = crate::platform::millis();
            draw(&mut self.frame, s);
            let ms = crate::platform::millis() - start;
            self.fine = s.ss == fine.ss && s.least == 0.0;
            if self.fine {
                self.cost = ms;
            } else {
                if ms > 45.0 {
                    self.least = (self.least * 1.6).clamp(1.5, 12.0);
                } else if ms < 15.0 {
                    self.least *= 0.7;
                }
                ctx.request_repaint_after(wait);
            }
        }
        if job.is_some() || self.tint != tints || self.tex.is_none() {
            self.tint = tints;
            let mut pixels = self.frame.image(tint, raster::threads());
            if let Some(g) = ghost {
                g(&mut self.ghost, &Shot { ss: 1, least: 0.0, ..shot });
                self.frame.shine(&self.ghost, &mut pixels, rgb(theme::SEL), 0.35);
            }
            let img = egui::ColorImage { size: [shot.w, shot.h], pixels };
            match &mut self.tex {
                Some(t) => t.set(img, egui::TextureOptions::NEAREST),
                None => self.tex = Some(ctx.load_texture(name, img, egui::TextureOptions::NEAREST)),
            }
        }
        self.min = cv.min;
        self.ppp = cv.ppp;
        if let Some(t) = &self.tex {
            let r = Rect::from_min_size((cv.min / cv.ppp).to_pos2(), vec2(shot.w as f32, shot.h as f32) / cv.ppp);
            painter.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
    }

    fn id_at(&self, p: Pos2) -> u32 {
        let q = p.to_vec2() * self.ppp - self.min;
        self.frame.id_at(q.x, q.y)
    }

    fn model_at(&self, id: u32) -> Option<Pick> {
        if id == 0 || id >= FACES {
            return None;
        }
        let i = self.ids.partition_point(|x| x.1 <= id);
        let (link, base) = *self.ids.get(i.wrapping_sub(1))?;
        Some((link, id - base))
    }
}

/// Number the elements of all links one after the other, from 1.
fn number(scenes: &[(usize, Arc<Scene>)]) -> Vec<(usize, u32)> {
    let mut at = 1u32;
    scenes
        .iter()
        .map(|(i, s)| {
            let b = at;
            at = at.saturating_add(s.file.info.items.len() as u32).min(FACES - 1);
            (*i, b)
        })
        .collect()
}

fn find(ids: &[(usize, u32)], id: u32) -> Option<Pick> {
    let i = ids.partition_point(|x| x.1 <= id);
    let (link, base) = *ids.get(i.wrapping_sub(1))?;
    Some((link, id - base))
}

fn rgb(c: Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

/// The category whose visibility in a plan also counts for this kind.
pub fn plan_cat(k: NwKind) -> Option<Cat> {
    Some(match k {
        NwKind::Duct | NwKind::DuctFitting | NwKind::DuctAccessory => Cat::Duct,
        NwKind::Terminal => Cat::Terminal,
        NwKind::Pipe | NwKind::PipeFitting | NwKind::PipeAccessory => Cat::Pipe,
        NwKind::Sprinkler => Cat::Sprinkler,
        NwKind::Tray | NwKind::TrayFitting | NwKind::Conduit | NwKind::ConduitFitting => Cat::Tray,
        NwKind::Equip => Cat::Equip,
        NwKind::Panel | NwKind::Device => Cat::Panel,
        NwKind::Light => Cat::Light,
        NwKind::Wall | NwKind::Curtain => Cat::Wall,
        NwKind::Door => Cat::Door,
        NwKind::Window => Cat::Window,
        NwKind::Column => Cat::Column,
        _ => return None,
    })
}

/// Things one does not mean when clicking into a plan.
fn is_ground(k: NwKind) -> bool {
    matches!(k, NwKind::Floor | NwKind::Ceiling | NwKind::Roof | NwKind::Site | NwKind::Room | NwKind::Helper | NwKind::Foundation)
}

impl App {
    /// Load and place the linked models (once per frame, before anything is painted).
    pub fn nw_prepare(&mut self) {
        if self.proj.nwlinks.is_empty() && self.nw.scenes.is_empty() {
            return;
        }
        let news = self.nw.sync(&self.proj, self.rev);
        if !news.is_empty() {
            self.nwd_news(news);
        }
        let nw = &self.nw;
        let there = |p: &Pick| nw.scene(p.0).is_some_and(|s| s.shows(p.1 as usize));
        self.nwv.sel.retain(there);
        self.nwv.hover = self.nwv.hover.map(|h| h.filter(there));
    }

    /// Put the picked elements of linked models out of sight for a while, or everything else.
    pub fn nw_hide_sel(&mut self, others: bool) {
        let sel = &self.nwv.sel;
        if sel.is_empty() {
            return;
        }
        for (i, l) in self.proj.nwlinks.iter().enumerate() {
            let Some(s) = self.nw.scene(i) else { continue };
            let n = s.file.info.items.len() as u32;
            let gone: Vec<u32> = (0..n).filter(|k| sel.contains(&(i, *k)) != others).collect();
            if !gone.is_empty() {
                self.nw.hide_for_now(&l.name, gone);
            }
        }
        self.status = t("NWD 부재를 임시로 숨겼습니다. 상태 막대의 전구로 다시 표시합니다.", "NWD elements are hidden for now. Use the light bulb to show them again.").into();
    }

    /// Pick the elements of linked models inside a rectangle of the plan; `touch` also takes
    /// those that are only partly in it.
    pub fn nw_box_select(&mut self, lo: P2, hi: P2, touch: bool, add: bool, take: bool) {
        let mut hit: BTreeSet<Pick> = BTreeSet::new();
        let hides = self.nw_plan_hides();
        for (i, s) in self.nw_shown(true) {
            let [b, m] = self.nw_slices_plan(self.proj.nwlinks[i].cut);
            for (k, it) in s.file.info.items.iter().enumerate() {
                let (a, z) = s.boxes[k];
                let sl = if it.kind.is_service() { m } else { b };
                let within = a[0] >= lo.x && z[0] <= hi.x && a[1] >= lo.y && z[1] <= hi.y;
                let meets = a[0] <= hi.x && z[0] >= lo.x && a[1] <= hi.y && z[1] >= lo.y;
                if (within || touch && meets) && a[2] < sl.hi && z[2] > sl.lo && !is_ground(it.kind) && !hides.contains(&it.kind) && s.shows(k) {
                    hit.insert((i, k as u32));
                }
            }
        }
        let sel = &mut self.nwv.sel;
        if take {
            sel.retain(|p| !hit.contains(p));
            return;
        }
        if !add {
            sel.clear();
        }
        sel.extend(hit);
    }

    /// Links whose models are shown, in 3D or in the plans.
    fn nw_shown(&self, plan: bool) -> Vec<(usize, Arc<Scene>)> {
        let mut v = vec![];
        for (i, l) in self.proj.nwlinks.iter().enumerate() {
            if l.visible && (l.plan || !plan) {
                v.extend(self.nw.scene(i).filter(|s| !s.is_empty()).map(|s| (i, s.clone())));
            }
        }
        v
    }

    /// Does the 3D view show a linked model?
    pub fn nw_in_3d(&self) -> bool {
        self.proj.nwlinks.iter().enumerate().any(|(i, l)| l.visible && self.nw.scene(i).is_some_and(|s| !s.is_empty()))
    }

    /// Floor heights of a level and of the storey above it (mm). Levels close above a floor,
    /// like the ceiling, do not start a new storey.
    pub fn nw_storey(&self, level: usize) -> (f32, f32) {
        let ls = &self.proj.levels;
        let z = ls.get(level).map(|l| l.elev).unwrap_or(0.0);
        let next = ls.iter().filter(|l| !crate::nwqty::no_storey(&l.name)).map(|l| l.elev).filter(|e| *e >= z + 2000.0).fold(f32::MAX, f32::min);
        (z, next)
    }

    /// Does a linked model that is shown in 3D have floors?
    pub fn nw_has_floors(&self) -> bool {
        self.proj.nwlinks.iter().enumerate().any(|(i, l)| l.visible && !l.hides(NwKind::Floor) && self.nw.scene(i).is_some_and(|s| !s.is_empty() && s.file.info.kinds.contains_key(&NwKind::Floor)))
    }

    /// Heights drawn in the 3D view.
    fn nw_slice_3d(&self) -> Slice {
        if self.all_levels_3d {
            return Slice::ALL;
        }
        let (z, next) = self.nw_storey(self.level());
        let lowest = self.proj.levels.iter().all(|l| l.elev >= z);
        Slice { lo: if lowest { f32::MIN } else { z - 300.0 }, hi: if next == f32::MAX { next } else { next - 300.0 }, lift: 0.0, on: true }
    }

    /// Heights drawn in the plan: the building is cut at `cut` above the floor, ducts and
    /// pipes are shown up to the floor above and lie on top. With a single storey, like a plant
    /// whose pipe racks, trays and equipment stand at all heights, they are shown at all of them.
    fn nw_slices_plan(&self, cut: f32) -> [Slice; 2] {
        let (z, next) = self.nw_storey(self.level());
        let lowest = self.proj.levels.iter().all(|l| l.elev >= z);
        let lo = if lowest { z - 1500.0 } else { z - 350.0 };
        let (low, top) = match (next == f32::MAX, lowest) {
            (false, _) => (lo, next - 300.0),
            (true, true) => (f32::MIN, f32::MAX),
            (true, false) => (lo, z + 6000.0),
        };
        [Slice { lo, hi: z + cut, lift: 0.0, on: true }, Slice { lo: low, hi: top.max(z + cut), lift: 1.0e5, on: true }]
    }

    /// The 3D view with linked models: everything in one picture. `made_of` stands for what the
    /// faces were made from, if known: then they need not be looked at one by one to tell
    /// whether the picture is still right.
    pub fn nw_paint_3d(&mut self, painter: &Painter, rect: Rect, faces: &[Face], made_of: Option<u64>) {
        let cam = self.cam3d;
        // 5B V8: a heatmap is drawn in its own colours
        let style = match self.style3d_drawn() {
            VisualStyle::Wireframe => Style::Wire,
            VisualStyle::Hidden => Style::Hidden,
            VisualStyle::Shaded => Style::Shaded,
            VisualStyle::Consistent => Style::Consistent,
        };
        let eye = Eye { right: cam.right(), up: cam.up(), dir: cam.eye(), target: cam.target, scale: cam.scale };
        let cv = Canvas::new(painter.ctx(), rect, eye, style, false);
        let scenes = self.nw_shown(false);
        let ids = number(&scenes);
        let slices = [self.nw_slice_3d(); 2];
        // the section box cuts the linked models on all six sides
        let sb = self.section_box;
        let clip = sb.enabled.then_some((sb.min_mm, sb.max_mm));

        let mut h = Fx::default();
        for ((_, s), (i, b)) in scenes.iter().zip(&ids) {
            (s.serial, i, b).hash(&mut h);
        }
        (slices[0].lo.to_bits(), slices[0].hi.to_bits(), faces.len()).hash(&mut h);
        if let Some((lo, hi)) = clip {
            for v in lo.iter().chain(&hi) {
                v.to_bits().hash(&mut h);
            }
        }

        match made_of {
            Some(k) => k.hash(&mut h),
            None => {
                for f in faces {
                    (f.color, f.alpha).hash(&mut h);
                    for p in &f.pts {
                        (p.x.to_bits(), p.y.to_bits(), p.z.to_bits()).hash(&mut h);
                    }
                }
            }
        }
        let stamp = h.finish();

        let tints = self.nw_tints();
        let heat = self.heatmap_mode != crate::view3d::HeatmapMode::None;
        let now = self.shot.is_some();
        let mut pic = std::mem::take(&mut self.nwv.three);

        let (picked, over) = (&self.nwv.sel, self.nwv.hover);
        let (own, own_over) = (&self.sel, [self.hover3d, self.hover]);
        // what is picked is often behind walls
        let ghost = |f: &mut Frame, shot: &Shot| {
            let lists: Vec<Vec<u32>> = scenes
                .iter()
                .map(|(i, s)| {
                    let items = &s.file.info.items;
                    let parts = picked.range((*i, 0)..=(*i, u32::MAX)).filter_map(|p| items.get(p.1 as usize)).flat_map(|it| it.first..it.first + it.count);
                    parts.filter(|p| s.shown.binary_search(p).is_ok()).collect()
                })
                .collect();
            let b: Vec<Batch> = (0..scenes.len())
                .map(|k| {
                    let s = &scenes[k].1;
                    Batch { geos: &s.file.m.geos, parts: &s.parts, shown: &lists[k], org: s.org, base: ids[k].1, slices, clip }
                })
                .collect();
            // the numbers of the faces have to stay the same
            let mine: Vec<Face> = if own.is_empty() { vec![] } else { faces.iter().map(|f| if own.contains(&f.id) { f.clone() } else { Face { pts: vec![], lines: None, ..f.clone() } }).collect() };
            f.draw(&b, &mine, shot, raster::threads());
        };
        let some = !picked.is_empty() || !own.is_empty();
        pic.show(
            painter,
            "nw3d",
            cv,
            stamp,
            tints,
            now,
            &|f, shot| {
                let b: Vec<Batch> = scenes.iter().zip(&ids).map(|((_, s), (_, base))| Batch { geos: &s.file.m.geos, parts: &s.parts, shown: &s.shown, org: s.org, base: *base, slices, clip }).collect();
                f.draw(&b, faces, shot, raster::threads());
            },
            &|id| {
                let (sel, hov) = if id >= FACES {
                    let e = faces.get((id - FACES) as usize)?.id;
                    (e != 0 && own.contains(&e), e != 0 && own_over.contains(&Some(e)))
                } else {
                    let p = find(&ids, id)?;
                    (picked.contains(&p), over.contains(&Some(p)))
                };
                if sel {
                    Some((rgb(theme::SEL), 0.5))
                } else if hov {
                    Some((rgb(theme::HOVER), 0.25))
                } else {
                    // 5B V8: the heatmap does not judge linked models
                    (heat && id < FACES).then_some(([0xB8, 0xBE, 0xC6], 0.7))
                }
            },
            if some { Some(&ghost) } else { None },
        );
        pic.ids = ids;
        self.nwv.three = pic;
    }

    /// Changes when something else is selected or under the cursor.
    fn nw_tints(&self) -> u64 {
        let mut h = Fx::default();
        (self.nwv.sel.len(), self.nwv.hover, self.hover3d, self.hover, self.sel.len(), self.heatmap_mode as u8).hash(&mut h);
        for p in &self.nwv.sel {
            p.hash(&mut h);
        }
        for p in &self.sel {
            p.hash(&mut h);
        }
        h.finish()
    }

    /// What the 3D view shows at a point of the screen.
    pub fn nw_under(&self, p: Pos2) -> Under {
        let pic = &self.nwv.three;
        match pic.id_at(p) {
            0 => Under::Nothing,
            id if id >= FACES => Under::Own((id - FACES) as usize),
            id => pic.model_at(id).map_or(Under::Nothing, Under::Model),
        }
    }

    /// Kinds that the current plan does not show.
    fn nw_plan_hides(&self) -> HashSet<NwKind> {
        let v = self.view();
        NwKind::ALL
            .into_iter()
            .filter(|k| match plan_cat(*k) {
                Some(c) => !v.shows(c),
                // coats, bars and space take the sight of what is inside
                None => match k {
                    NwKind::Insulation | NwKind::Rebar | NwKind::Room | NwKind::Helper => true,
                    NwKind::Ceiling => !v.ceiling,
                    _ => false,
                },
            })
            .collect()
    }

    /// Paint the linked models into the plan, below the program's own elements.
    pub fn nw_paint_plan(&mut self, painter: &Painter, rect: Rect) {
        let scenes = self.nw_shown(true);
        if scenes.is_empty() {
            self.nwv.plan = Default::default();
            return;
        }
        let cam = self.plan_cam;
        let eye = Eye { right: v3(1.0, 0.0, 0.0), up: v3(0.0, 1.0, 0.0), dir: v3(0.0, 0.0, 1.0), target: v3(cam.center.x, cam.center.y, 0.0), scale: cam.scale };
        let cv = Canvas::new(painter.ctx(), rect, eye, Style::Plan, !self.view().is_halftone(Cat::Wall));
        let ids = number(&scenes);
        let slices: Vec<[Slice; 2]> = scenes.iter().map(|(i, _)| self.nw_slices_plan(self.proj.nwlinks[*i].cut)).collect();
        let hides = self.nw_plan_hides();

        let mut h = Fx::default();
        for (((_, s), (i, b)), sl) in scenes.iter().zip(&ids).zip(&slices) {
            (s.serial, i, b, sl[0].lo.to_bits(), sl[0].hi.to_bits(), sl[1].lo.to_bits(), sl[1].hi.to_bits()).hash(&mut h);
        }
        for k in NwKind::ALL {
            hides.contains(&k).hash(&mut h);
        }
        let stamp = h.finish();
        let tints = self.nw_tints();
        let now = self.shot.is_some();
        let mut pic = std::mem::take(&mut self.nwv.plan);
        let (picked, over) = (&self.nwv.sel, self.nwv.hover);
        pic.show(
            painter,
            "nwplan",
            cv,
            stamp,
            tints,
            now,
            &|f, shot| {
                let lists: Vec<Vec<u32>> = scenes
                    .iter()
                    .map(|(_, s)| {
                        let items = &s.file.info.items;
                        s.shown.iter().copied().filter(|p| !hides.contains(&items[s.parts[*p as usize].item as usize].kind)).collect()
                    })
                    .collect();
                let b: Vec<Batch> = (0..scenes.len())
                    .map(|k| {
                        let s = &scenes[k].1;
                        Batch { geos: &s.file.m.geos, parts: &s.parts, shown: &lists[k], org: s.org, base: ids[k].1, slices: slices[k], clip: None }
                    })
                    .collect();
                f.draw(&b, &[], shot, raster::threads());
            },
            &|id| {
                let p = find(&ids, id)?;
                if picked.contains(&p) {
                    Some((rgb(theme::SEL), 0.45))
                } else {
                    over.contains(&Some(p)).then_some((rgb(theme::HOVER), 0.3))
                }
            },
            None,
        );
        pic.ids = ids;
        self.nwv.plan = pic;

        // a plan at a height where the model has nothing looks like a mistake
        let (z, _) = self.nw_storey(self.level());
        let (mut lo, mut hi, mut any) = (f32::MAX, f32::MIN, false);
        for ((_, s), sl) in scenes.iter().zip(&slices) {
            lo = lo.min(s.lo[2]);
            hi = hi.max(s.hi[2]);
            any |= s.lo[2] < sl[1].hi && s.hi[2] > sl[1].lo;
        }
        if !any && lo <= hi {
            let m = |v: f32| format!("{:.1}", v as f64 / 1000.0 + 0.0);
            let s = if crate::i18n::is_english() {
                format!("The linked NWD model has nothing at the height of this level ({} m). It stands between {} and {} m.", m(z), m(lo), m(hi))
            } else {
                format!("이 레벨 높이({} m)에는 링크된 NWD 모델의 내용이 없습니다. 모델은 {}~{} m 높이에 있습니다.", m(z), m(lo), m(hi))
            };
            let g = painter.layout_no_wrap(s, theme::font(12.0), Color32::from_rgb(0x9A, 0x5A, 0x00));
            let r = Rect::from_min_size(pos2(rect.left() + 12.0, rect.top() + 10.0), g.size()).expand2(vec2(6.0, 3.0));
            painter.rect_filled(r, 2.0, Color32::from_rgb(0xFF, 0xF6, 0xE0));
            painter.galley(r.min + vec2(6.0, 3.0), g, Color32::BLACK);
        }
    }

    /// The element of a linked model at a point of the plan: things standing on the floor and
    /// ducts and pipes, not the floor itself.
    pub fn nw_pick_plan(&self, p: Pos2) -> Option<Pick> {
        let pic = &self.nwv.plan;
        if pic.ids.is_empty() {
            return None;
        }
        // the middle first, then rings around it: thin things are hard to hit
        let mut found = None;
        for (r, n) in [(0.0f32, 1), (1.2, 6), (2.4, 10), (3.8, 14)] {
            for k in 0..n {
                let a = k as f32 / n as f32 * std::f32::consts::TAU;
                let Some(x) = pic.model_at(pic.id_at(p + vec2(a.cos(), a.sin()) * r)) else { continue };
                let Some(kind) = self.nw_item(x).map(|(s, i)| s.file.info.items[i].kind) else { continue };
                if kind.is_service() {
                    return Some(x);
                }
                if !is_ground(kind) && found.is_none() {
                    found = Some(x);
                }
            }
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// The scene and the number of a picked element.
    pub fn nw_item(&self, p: Pick) -> Option<(&Arc<Scene>, usize)> {
        let s = self.nw.scene(p.0)?;
        (s.file.info.items.len() > p.1 as usize).then_some((s, p.1 as usize))
    }

    /// "Ducts : Rectangular Duct : 600×400 (Supply Air)"
    pub fn nw_describe(&self, p: Pick) -> String {
        let Some((s, i)) = self.nw_item(p) else { return String::new() };
        let it = &s.file.info.items[i];
        let sys = s.file.text(it.system);
        let more = if sys.is_empty() { String::new() } else { format!(" ({sys})") };
        format!("{} : {}{more}\n{}", it.kind.name(), s.file.label(i), s.link.name)
    }

    /// Click on an element of a linked model, or beside everything (`None`).
    pub fn nw_click(&mut self, p: Option<Pick>, mods: egui::Modifiers) {
        let sel = &mut self.nwv.sel;
        match p {
            Some(p) if mods.shift => {
                sel.remove(&p);
            }
            Some(p) if mods.ctrl => {
                if !sel.insert(p) {
                    sel.remove(&p);
                }
            }
            Some(p) => {
                sel.clear();
                sel.insert(p);
                self.sel.clear();
            }
            None if !mods.ctrl && !mods.shift => sel.clear(),
            None => {}
        }
    }

    /// Box around the linked models in 3D (mm), as far as the view shows them.
    pub fn nw_bounds_3d(&self) -> Option<(V3, V3)> {
        let sl = self.nw_slice_3d();
        self.nw_bounds(false, sl.lo, sl.hi).map(|(a, b)| (v3(a[0], a[1], a[2].max(sl.lo)), v3(b[0], b[1], b[2].min(sl.hi))))
    }

    /// Box around the linked models in the plan of a level.
    pub fn nw_bounds_plan(&self) -> Option<(P2, P2)> {
        let [a, b] = self.nw_slices_plan(1200.0);
        let r = self.nw_bounds(true, a.lo, b.hi).or_else(|| self.nw_bounds(true, f32::MIN, f32::MAX));
        r.map(|(a, b)| (p2(a[0], a[1]), p2(b[0], b[1])))
    }

    /// 5B-1 (review 3): around the linked models shown, at all heights (not only this level's).
    pub(crate) fn nw_bounds_all(&self) -> Option<([f32; 3], [f32; 3])> {
        self.nw_bounds(false, f32::MIN, f32::MAX)
    }

    fn nw_bounds(&self, plan: bool, lo: f32, hi: f32) -> Option<([f32; 3], [f32; 3])> {
        // the ground around a building would make it small: only when there is nothing else
        for ground in [false, true] {
            let mut boxes = vec![];
            for (_, s) in self.nw_shown(plan) {
                for (i, it) in s.file.info.items.iter().enumerate() {
                    let (a, b) = s.boxes[i];
                    if !ground && matches!(it.kind, NwKind::Site | NwKind::Room | NwKind::Helper) || a[2] >= hi || b[2] <= lo || a[0] > b[0] || !s.shows(i) {
                        continue;
                    }
                    boxes.push((a.map(f64::from), b.map(f64::from)));
                }
            }
            // and so would a stray object far away
            if let Some((a, b)) = crate::nwlink::main_part(&boxes, crate::nwlink::STRAY) {
                return Some((a.map(|v| v as f32), b.map(|v| v as f32)));
            }
        }
        None
    }

    /// Bring an element of a linked model into the middle of both views.
    pub fn nw_zoom_to(&mut self, p: Pick) {
        let Some((s, i)) = self.nw_item(p) else { return };
        let (lo, hi) = s.boxes[i];
        let mid = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
        let size = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2]).max(1500.0);
        // a plan of the storey it stands in
        let (cur, next) = self.nw_storey(self.level());
        if mid[2] < cur - 350.0 || mid[2] > next {
            let best = (0..self.proj.levels.len()).filter(|l| self.proj.levels[*l].elev <= mid[2] + 350.0).max_by(|a, b| self.proj.levels[*a].elev.total_cmp(&self.proj.levels[*b].elev));
            if let Some(l) = best {
                let disc = self.view().disc;
                let views = &self.proj.views;
                if let Some(v) = views.iter().position(|v| v.level == l && !v.ceiling && v.disc == disc).or_else(|| views.iter().position(|v| v.level == l && !v.ceiling)) {
                    self.cur_view = v;
                }
            }
        }
        let r = self.plan_rect;
        let px = if r.is_positive() { r.width().min(r.height()) } else { 500.0 };
        self.plan_cam = crate::plan::PlanCam { center: p2(mid[0], mid[1]), scale: (px * 0.3 / size).clamp(0.0005, 5.0) };
        self.plan_cam_init = true;
        self.cam3d.target = v3(mid[0], mid[1], mid[2]);
        self.cam3d.scale = (px * 0.3 / size).clamp(0.0002, 5.0);
        self.cam3d_init = true;
        // 5B V7: the section box opens far enough to show it
        if self.section_box.enabled {
            self.section_box.grow_to(lo, hi);
        }

    }

    /// Corners and lines of the linked models near a point of the plan, for drawing on them.
    pub fn nw_snaps(&self, w: P2, tol: f32) -> Vec<(P2, CadSnap, Option<(P2, P2)>)> {
        let mut out = vec![];
        let hides = self.nw_plan_hides();
        for (i, s) in self.nw_shown(true) {
            let cut = self.proj.nwlinks[i].cut;
            let [b, m] = self.nw_slices_plan(cut);
            for (k, it) in s.file.info.items.iter().enumerate() {
                let (lo, hi) = s.boxes[k];
                if w.x < lo[0] - tol || w.x > hi[0] + tol || w.y < lo[1] - tol || w.y > hi[1] + tol || is_ground(it.kind) || hides.contains(&it.kind) || !s.shows(k) {
                    continue;
                }
                if it.kind.is_service() {
                    if hi[2] < m.lo || lo[2] > m.hi {
                        continue;
                    }
                    match crate::nwqty::axis(&s, k) {
                        Some(a) if a.runs() => {
                            let (p, q) = (p2(a.a.x, a.a.y), p2(a.b.x, a.b.y));
                            out.push((p, CadSnap::End, None));
                            out.push((q, CadSnap::End, None));
                            out.push((p.lerp(q, 0.5), CadSnap::Mid, None));
                            out.push((seg_closest(w, p, q).0, CadSnap::Near, Some((p, q))));
                        }
                        _ => out.push((p2((lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5), CadSnap::Center, None)),
                    }
                } else if lo[2] < b.hi && hi[2] > b.hi {
                    for (p, q) in section(&s, k, b.hi, w, tol) {
                        out.push((seg_closest(w, p, q).0, CadSnap::Near, Some((p, q))));
                    }
                    for p in corners(&section(&s, k, b.hi, w, tol)) {
                        out.push((p, CadSnap::End, None));
                    }
                }
            }
        }
        out.retain(|x| x.0.dist(w) <= tol);
        out
    }
}

/// A small picture of a whole model, seen from the front left above.
pub fn portrait(f: &Arc<crate::nwlink::Loaded>, w: usize, h: usize) -> egui::ColorImage {
    let mut link = crate::nwlink::NwLink::new("", "", f.unit_mm());
    let mut s = Scene::build(&link, f, Default::default(), None, 0);
    // the ground around a building would make it small
    link.show_kind(NwKind::Site, false);
    let bare = Scene::build(&link, f, Default::default(), None, 0);
    if !bare.is_empty() {
        s = bare;
    }
    let c = crate::view3d::Cam3d::home();
    let (r, u) = (c.right(), c.up());
    // the building, without what lies far away from it
    let b = f.body();
    let (lo, hi) = (link.to_world(b.0).map(|v| v as f32), link.to_world(b.1).map(|v| v as f32));
    let d = [0, 1, 2].map(|k| hi[k] - lo[k]);
    let across = |v: V3| ((v.x * d[0]).abs() + (v.y * d[1]).abs() + (v.z * d[2]).abs()).max(1.0);
    let scale = (w as f32 * 0.92 / across(r)).min(h as f32 * 0.92 / across(u));
    let mid = v3((lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5);
    let shot = Shot { eye: Eye { right: r, up: u, dir: c.eye(), target: mid, scale }, w, h, mid: [w as f32 * 0.5, h as f32 * 0.5], ss: 2, style: Style::Shaded, dark: false, least: 0.0 };
    let mut fr = Frame::default();
    fr.draw(&[Batch { geos: &f.m.geos, parts: &s.parts, shown: &s.shown, org: s.org, base: 1, slices: [Slice::ALL; 2], clip: None }], &[], &shot, raster::threads());
    egui::ColorImage { size: [w, h], pixels: fr.image(&|_| None, raster::threads()) }
}

/// Where the surfaces of an element meet a height, as lines near a point of the plan.
pub fn section(s: &Scene, item: usize, z: f32, w: P2, tol: f32) -> Vec<(P2, P2)> {
    let mut out = vec![];
    let it = &s.file.info.items[item];
    let geos = &s.file.m.geos;
    let at = (z as f64 - s.org[2]) as f32;
    let org = p2(s.org[0] as f32, s.org[1] as f32);
    for p in &s.parts[it.first as usize..(it.first + it.count) as usize] {
        let r = &geos.recs[p.rec as usize];
        if r.kind != RecKind::Tri {
            continue;
        }
        let pos = geos.verts(r);
        let world = |i: u32| {
            let v = pos.get(i as usize).copied().unwrap_or_default();
            [0, 1, 2].map(|k| p.m[0][k] * v[0] + p.m[1][k] * v[1] + p.m[2][k] * v[2] + p.t[k])
        };
        for t in geos.index(r).chunks_exact(3) {
            let c = [world(t[0]), world(t[1]), world(t[2])];
            let mut cross = [P2::default(); 2];
            let mut n = 0;
            for k in 0..3 {
                let (a, b) = (c[k], c[(k + 1) % 3]);
                if (a[2] > at) != (b[2] > at) && n < 2 {
                    // from below to above, so that neighbours agree
                    let (a, b) = if a[2] < b[2] { (a, b) } else { (b, a) };
                    let f = (at - a[2]) / (b[2] - a[2]);
                    cross[n] = org + p2(a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f);
                    n += 1;
                }
            }
            if n == 2 && cross[0].dist(cross[1]) > 0.5 && seg_dist(w, cross[0], cross[1]) <= tol {
                out.push((cross[0], cross[1]));
            }
        }
    }
    out
}

/// Ends of lines where they do not simply go on.
fn corners(segs: &[(P2, P2)]) -> Vec<P2> {
    let mut at: HashMap<(i64, i64), (P2, Vec<P2>)> = HashMap::new();
    for (a, b) in segs {
        for (p, q) in [(a, b), (b, a)] {
            let key = ((p.x as f64 / 2.0).round() as i64, (p.y as f64 / 2.0).round() as i64);
            at.entry(key).or_insert((*p, vec![])).1.push((*q - *p).norm());
        }
    }
    at.into_values().filter(|(_, d)| !(d.len() >= 2 && d.iter().all(|v| v.cross(d[0]).abs() < 0.03))).map(|(p, _)| p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_where_a_line_goes_on_is_no_corner() {
        let p = |x: f32, y: f32| p2(x, y);
        // two sides of a wall; the longer one is made of two pieces
        let segs = [(p(0.0, 0.0), p(1000.0, 0.0)), (p(1000.0, 0.0), p(3000.0, 0.0)), (p(3000.0, 0.0), p(3000.0, 200.0))];
        let mut c = corners(&segs);
        c.sort_by(|a, b| (a.x + a.y).total_cmp(&(b.x + b.y)));
        assert_eq!(c, vec![p(0.0, 0.0), p(3000.0, 0.0), p(3000.0, 200.0)]);
    }

    #[test]
    fn the_numbers_in_a_picture_lead_back_to_the_element() {
        let ids = [(0usize, 1u32), (2, 11), (3, 11), (5, 40)];
        assert_eq!(find(&ids, 0), None);
        assert_eq!(find(&ids, 1), Some((0, 0)));
        assert_eq!(find(&ids, 10), Some((0, 9)));
        // a link without elements lies in between
        assert_eq!(find(&ids, 11), Some((3, 0)));
        assert_eq!(find(&ids, 41), Some((5, 1)));
    }
}
