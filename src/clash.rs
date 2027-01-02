//! Interference check (간섭 검토): where ducts, pipes, trays and the rest run into each
//! other, into walls and columns, or into a linked Navisworks model, the way coordination
//! programs report it. What is joined on purpose (a branch on its main, a duct on its
//! diffuser or its air handler, a sprinkler on its pipe) is no clash.

use crate::app::App;
use crate::i18n::{is_english, t};
use crate::model::*;
use crate::nwlink::Kind as Nw;
use crate::nwview::Pick;
use crate::theme;
use eframe::egui::{self, Color32, RichText};
use std::collections::BTreeSet;

/// The groups that are checked against each other.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Group {
    Duct,
    Pipe,
    Tray,
    Equip,
    Fixture,
    Wall,
    Column,
    LinkBuilding,
    LinkServices,
    /// Pieces of a linked model of no known kind: often boxes for room to keep free or for
    /// where a crane reaches, so they are left out at first
    LinkOther,
}

impl Group {
    pub const ALL: [Group; 10] = [Group::Duct, Group::Pipe, Group::Tray, Group::Equip, Group::Fixture, Group::Wall, Group::Column, Group::LinkBuilding, Group::LinkServices, Group::LinkOther];

    pub fn is_link(self) -> bool {
        matches!(self, Group::LinkBuilding | Group::LinkServices | Group::LinkOther)
    }

    pub fn name(self) -> &'static str {
        match self {
            Group::Duct => t("덕트", "Ducts"),
            Group::Pipe => t("배관", "Pipes"),
            Group::Tray => t("케이블 트레이", "Cable trays"),
            Group::Equip => t("장비", "Equipment"),
            Group::Fixture => t("기구 (디퓨저·조명·스프링클러)", "Fixtures (diffusers, lights, sprinklers)"),
            Group::Wall => t("벽", "Walls"),
            Group::Column => t("기둥", "Columns"),
            Group::LinkBuilding => t("링크 모델: 건축·구조", "Linked model: building, structure"),
            Group::LinkServices => t("링크 모델: 설비", "Linked model: services"),
            Group::LinkOther => t("링크 모델: 기타 (종류를 모르는 것)", "Linked model: other (of no known kind)"),
        }
    }

    fn short(self) -> &'static str {
        match self {
            Group::LinkBuilding => t("링크(건축·구조)", "Link (building)"),
            Group::LinkServices => t("링크(설비)", "Link (services)"),
            Group::LinkOther => t("링크(기타)", "Link (other)"),
            Group::Fixture => t("기구", "Fixtures"),
            g => g.name(),
        }
    }

    fn of(c: Cat) -> Option<Group> {
        Some(match c {
            Cat::Duct => Group::Duct,
            Cat::Pipe => Group::Pipe,
            Cat::Tray => Group::Tray,
            Cat::Equip | Cat::Panel => Group::Equip,
            Cat::Terminal | Cat::Light | Cat::Sprinkler => Group::Fixture,
            Cat::Wall => Group::Wall,
            Cat::Column => Group::Column,
            _ => return None,
        })
    }
}

/// One of the two things that clash: an element of the project or of a linked model.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Who {
    Own(u64),
    Link(Pick),
}

/// What an element takes up: a footprint in the plan (a convex quadrilateral) between two
/// heights (mm from the project's zero).
#[derive(Clone, Debug)]
pub struct Solid {
    pub who: Who,
    pub group: Group,
    pub cat: Option<Cat>,
    pub level: Option<usize>,
    pub foot: [P2; 4],
    pub z: (f32, f32),
    /// A run (duct, pipe, tray, wall): its ends and half its width
    pub line: Option<(P2, P2, f32)>,
    /// A fixture or piece of equipment: its middle and how far from it a run joins it
    pub point: Option<(P2, f32)>,
    /// The air system of a duct or diffuser
    pub air: Option<DuctSys>,
    /// Made from a linked model (the link's name)
    pub from: Option<String>,
    /// A run's system (`service_key`): only pieces of one system join (2e 3.2)
    pub sys: Option<String>,
    /// A riser stub: it joins its system's pieces on the storeys next to its own
    pub riser: bool,
    /// What a piece of equipment is: which runs can be its own
    pub equip: Option<EquipType>,
}

impl Solid {
    fn bounds(&self) -> (P2, P2) {
        let mut lo = self.foot[0];
        let mut hi = self.foot[0];
        for p in &self.foot[1..] {
            lo = p2(lo.x.min(p.x), lo.y.min(p.y));
            hi = p2(hi.x.max(p.x), hi.y.max(p.y));
        }
        (lo, hi)
    }
}

/// The elements of the project that can clash; `skip` are hidden for now.
pub fn own_solids(proj: &Project, skip: &BTreeSet<u64>) -> Vec<Solid> {
    proj.elements.iter().filter(|e| !skip.contains(&e.id)).filter_map(|e| own_solid(proj, e)).collect()
}

pub(crate) fn own_solid(proj: &Project, e: &crate::model::Element) -> Option<Solid> {
    let group = Group::of(e.cat())?;
    let elev = proj.levels.get(e.level).map_or(0.0, |l| l.elev);
    let run = |a: &P2, b: &P2, w: f32| (band(*a, *b, w, 0.0, 0.0), Some((*a, *b, w * 0.5)));
    let (foot, z, line, point, air) = match &e.kind {
        Kind::Duct { a, b, w, h, z, sys } => {
            let (f, l) = run(a, b, *w);
            (f, (elev + z - h * 0.5, elev + z + h * 0.5), l, None, Some(*sys))
        }
        Kind::Tray { a, b, w, h, z, .. } => {
            let (f, l) = run(a, b, *w);
            (f, (elev + z - h * 0.5, elev + z + h * 0.5), l, None, None)
        }
        // 2e 3.1: a pipe by its outer diameter
        Kind::Pipe { a, b, dia, z, .. } => {
            let od = crate::mepdim::steel_width(*dia);
            let (f, l) = run(a, b, od);
            (f, (elev + z - od * 0.5, elev + z + od * 0.5), l, None, None)
        }
        Kind::Wall { a, b, t, h, .. } => {
            let (f, l) = run(a, b, *t);
            (f, (elev, elev + h), l, None, None)
        }
        Kind::Column { p, w, d, h } => (rect_corners(*p, *w, *d, 0.0), (elev, elev + h), None, None, None),
        Kind::Equip { p, w, d, h, rot, et, .. } => (rect_corners(*p, *w, *d, *rot), (elev + et.base(), elev + et.base() + h), None, Some((*p, w.max(*d) * 0.5)), None),
        Kind::Panel { p, w, d, h, rot, .. } => (rect_corners(*p, *w, *d, *rot), (elev + 200.0, elev + 200.0 + h), None, Some((*p, w.max(*d) * 0.5)), None),
        Kind::Terminal { p, size, z, sys, .. } => (rect_corners(*p, *size, *size, 0.0), (elev + z, elev + z + 60.0), None, Some((*p, size * 0.75)), Some(*sys)),
        Kind::Light { p, w, d, z, rot } => (rect_corners(*p, *w, *d, *rot), (elev + z - 70.0, elev + z), None, Some((*p, w.max(*d) * 0.5)), None),
        Kind::Sprinkler { p, z } => (rect_corners(*p, 90.0, 90.0, 0.0), (elev + z, elev + z + 120.0), None, Some((*p, 150.0)), None),
        _ => return None,
    };
    // a run of no length takes up no room
    if line.is_some_and(|(a, b, _)| a.dist(b) < 1.0) {
        return None;
    }
    let from = e.note.strip_prefix("NWD ").and_then(|r| r.rsplit_once(" #").or_else(|| r.rsplit_once(" @"))).map(|(name, _)| name.to_string());
    let sys = matches!(e.kind, Kind::Duct { .. } | Kind::Pipe { .. } | Kind::Tray { .. }).then(|| crate::mepeng::service_key(&e.kind));
    let riser = sys.is_some() && e.note.starts_with("RISER ");
    let equip = match &e.kind {
        Kind::Equip { et, .. } => Some(*et),
        _ => None,
    };
    Some(Solid { who: Who::Own(e.id), group, cat: Some(e.cat()), level: Some(e.level), foot, z, line, point, air, from, sys, riser, equip })
}

/// Pieces of a linked model that join the elements made from it: their fittings, accessories
/// and insulation. They touch those elements on purpose.
fn joins_made(k: Nw) -> bool {
    matches!(k, Nw::DuctFitting | Nw::DuctAccessory | Nw::PipeFitting | Nw::PipeAccessory | Nw::TrayFitting | Nw::ConduitFitting | Nw::Insulation | Nw::Terminal)
}

/// Pieces of a linked model a run can end at: equipment, diffusers, fittings and valves.
fn run_ends_at(k: Nw) -> bool {
    matches!(k, Nw::Equip | Nw::Terminal | Nw::DuctFitting | Nw::DuctAccessory | Nw::PipeFitting | Nw::PipeAccessory | Nw::TrayFitting | Nw::ConduitFitting)
}

/// An end of a run inside the box around `o` (with half the run's width to spare): the run
/// starts or stops there.
fn ends_in(run: &Solid, o: &Solid) -> bool {
    let Some((a, b, half)) = run.line else { return false };
    let (lo, hi) = o.bounds();
    let r = half + 5.0;
    let inside = |p: P2| p.x >= lo.x - r && p.x <= hi.x + r && p.y >= lo.y - r && p.y <= hi.y + r;
    inside(a) || inside(b)
}

impl App {
    /// The elements of the linked models that are shown, by the boxes around them.
    pub fn link_solids(&self) -> Vec<(Solid, Nw, String)> {
        let mut out = vec![];
        for (k, l) in self.proj.nwlinks.iter().enumerate() {
            let Some(s) = self.nw.scene(k) else { continue };
            if !l.visible {
                continue;
            }
            for (i, it) in s.file.info.items.iter().enumerate() {
                if matches!(it.kind, Nw::Site | Nw::Room | Nw::Helper) || s.built.contains(&(i as u32)) || !s.shows(i) {
                    continue;
                }
                let (lo, hi) = s.boxes[i];
                if !(lo[0] <= hi[0] && lo[1] <= hi[1] && lo[2] <= hi[2]) {
                    continue;
                }
                let group = if it.kind == Nw::Other {
                    Group::LinkOther
                } else if it.kind.is_service() {
                    Group::LinkServices
                } else {
                    Group::LinkBuilding
                };
                let foot = [p2(lo[0], lo[1]), p2(hi[0], lo[1]), p2(hi[0], hi[1]), p2(lo[0], hi[1])];
                out.push((Solid { who: Who::Link((k, i as u32)), group, cat: None, level: None, foot, z: (lo[2], hi[2]), line: None, point: None, air: None, from: None, sys: None, riser: false, equip: None }, it.kind, l.name.clone()));
            }
        }
        out
    }
}

/// Two elements that clash.
#[derive(Clone, Debug)]
pub struct Clash {
    pub a: Who,
    pub b: Who,
    pub groups: (Group, Group),
    /// Where they overlap (mm)
    pub lo: [f32; 3],
    pub hi: [f32; 3],
    /// How far they run into each other (mm)
    pub depth: f32,
    /// The level of the project's element
    pub level: usize,
}

impl Clash {
    pub fn middle(&self) -> [f32; 3] {
        [0, 1, 2].map(|k| (self.lo[k] + self.hi[k]) * 0.5)
    }
}

/// How far two convex footprints run into each other (mm), or nothing when they are apart.
pub fn overlap(a: &[P2; 4], b: &[P2; 4]) -> Option<f32> {
    let mut least = f32::MAX;
    for poly in [a, b] {
        for i in 0..4 {
            let e = poly[(i + 1) % 4] - poly[i];
            if e.len() < 1e-3 {
                continue;
            }
            let n = e.perp().norm();
            let span = |q: &[P2; 4]| q.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.dot(n)), hi.max(p.dot(n))));
            let (a0, a1) = span(a);
            let (b0, b1) = span(b);
            let o = a1.min(b1) - a0.max(b0);
            if o <= 0.0 {
                return None;
            }
            least = least.min(o);
        }
    }
    (least < f32::MAX).then_some(least)
}

/// Joined on purpose, so no clash: runs of one kind and system that meet (end to end, or a
/// branch on its main) after the height check, on one storey or through a riser stub (2e
/// 3.2); a run that ends at a fixture of its storey or at a piece of equipment; a
/// sprinkler on its pipe.
pub(crate) fn joined(x: &Solid, y: &Solid) -> bool {
    match (x.line, y.line) {
        (Some((a, b, hx)), Some((c, d, hy))) => {
            let storeys = x.level == y.level || x.riser || y.riser;
            x.cat == y.cat && x.sys == y.sys && storeys && (seg_dist(a, c, d) <= hy + 5.0 || seg_dist(b, c, d) <= hy + 5.0 || seg_dist(c, a, b) <= hx + 5.0 || seg_dist(d, a, b) <= hx + 5.0)
        }
        (Some(l), None) => ends_at(x, l, y),
        (None, Some(l)) => ends_at(y, l, x),
        _ => false,
    }
}

fn ends_at(run: &Solid, (a, b, half): (P2, P2, f32), o: &Solid) -> bool {
    let Some((p, r)) = o.point else { return false };
    // 2e 3.1: a fixture of another storey is never a run's own
    let same_storey = run.level == o.level;
    match (run.cat, o.cat) {
        (Some(Cat::Duct | Cat::Pipe), Some(Cat::Terminal | Cat::Sprinkler | Cat::Light)) if !same_storey => false,
        // a diffuser at the end of its duct, or under it
        (Some(Cat::Duct), Some(Cat::Terminal)) => run.air == o.air && (a.dist(p) <= r + half * 2.0 || b.dist(p) <= r + half * 2.0 || seg_dist(p, a, b) <= half + r),
        (Some(Cat::Pipe), Some(Cat::Sprinkler)) => seg_dist(p, a, b) <= half + r,
        // 2e 3.1: a run of its storey and of a service it takes that ends inside a piece
        // of equipment or touches it (10 mm)
        (Some(c @ (Cat::Duct | Cat::Pipe | Cat::Tray)), Some(oc @ (Cat::Equip | Cat::Panel))) => {
            let takes = match (c, oc) {
                (Cat::Duct, Cat::Equip) => matches!(o.equip, Some(EquipType::Ahu | EquipType::Fcu | EquipType::Fan | EquipType::Custom(_))),
                (Cat::Pipe, Cat::Equip) | (Cat::Tray, _) => true,
                _ => false,
            };
            let near = |q: P2| overlap(&o.foot, &rect_corners(q, 20.0, 20.0, 0.0)).is_some();
            same_storey && takes && (near(a) || near(b))
        }
        _ => false,
    }
}

/// The most clashes that are kept; the count goes on.
pub const LIMIT: usize = 100_000;

/// Minimum penetration for service clashes and runs embedded in walls.
pub(crate) const CONTACT_MM: f32 = 10.0;

/// Hard clashes of a pipe, duct or tray before committing a change, without the report limit.
pub(crate) fn run_partners(p: &Project, id: u64, tolerance: f32) -> std::collections::BTreeMap<u64, [f32;2]> {
    let Some(x) = p.get(id).and_then(|e| own_solid(p,e)) else { return Default::default() };
    let tol = tolerance.max(CONTACT_MM);
    p.elements.iter().filter(|e| e.id != id).filter_map(|e| {
        let y = own_solid(p,e)?;
        if y.group == Group::Wall || (y.group == Group::Fixture && x.level == y.level) { return None; }
        let z = x.z.1.min(y.z.1) - x.z.0.max(y.z.0);
        let xy = overlap(&x.foot,&y.foot)?;
        (z > tol && xy > tol && !joined(&x,&y)).then_some((e.id,[xy,z]))
    }).collect()
}

/// Every clash between an element in groups `a` and one in groups `b` that run into each
/// other by more than `tol` (mm). Elements of linked models are only checked against the
/// project's. Gives the clashes (the deepest first on each level) and how many there were.
pub fn find(own: &[Solid], link: &[(Solid, Nw, String)], a: &BTreeSet<Group>, b: &BTreeSet<Group>, tol: f32) -> (Vec<Clash>, usize) {
    let all: Vec<&Solid> = own.iter().chain(link.iter().map(|l| &l.0)).collect();
    let kind = |i: usize| (i >= own.len()).then(|| (link[i - own.len()].1, link[i - own.len()].2.as_str()));
    let in_b: Vec<usize> = (0..all.len()).filter(|i| b.contains(&all[*i].group)).collect();
    let grid = BoxGrid::new(&in_b.iter().map(|i| all[*i].bounds()).collect::<Vec<_>>());
    let mut seen = vec![u32::MAX; in_b.len()];
    let mut near = vec![];
    let mut out = vec![];
    let mut total = 0;
    for (xi, x) in all.iter().enumerate() {
        if !a.contains(&x.group) {
            continue;
        }
        let (lo, hi) = x.bounds();
        grid.near_box(lo, hi, &mut near);
        for &k in &near {
            let k = k as usize;
            if seen[k] == xi as u32 {
                continue;
            }
            seen[k] = xi as u32;
            let yi = in_b[k];
            let y = all[yi];
            // each pair once, and never two pieces of linked models
            if yi == xi || (a.contains(&y.group) && b.contains(&x.group) && yi < xi) || (xi >= own.len() && yi >= own.len()) {
                continue;
            }
            let oz = x.z.1.min(y.z.1) - x.z.0.max(y.z.0);
            if oz <= tol {
                continue;
            }
            let Some(o2) = overlap(&x.foot, &y.foot) else { continue };
            let depth = oz.min(o2);
            if depth <= tol || joined(x, y) {
                continue;
            }
            // an element made from a model touches that model's fittings on purpose, and the
            // pieces of it that were left in the link (pipes that stand or bend) where it ends;
            // any run can end at a model's equipment, diffusers and fittings
            let joins = |s: &Solid, other: usize| {
                kind(other).is_some_and(|(k, name)| {
                    let same = s.from.as_deref() == Some(name);
                    (same && joins_made(k)) || ((same || run_ends_at(k)) && ends_in(s, all[other]))
                })
            };
            if joins(x, yi) || joins(y, xi) {
                continue;
            }
            total += 1;
            if out.len() >= LIMIT {
                continue;
            }
            let ((xl, xh), (yl, yh)) = (x.bounds(), y.bounds());
            let level = x.level.or(y.level).unwrap_or(0);
            // the one checked first (the left-hand groups), then what it runs into
            let (first, second) = (*x, y);
            out.push(Clash {
                a: first.who,
                b: second.who,
                groups: (first.group, second.group),
                lo: [xl.x.max(yl.x), xl.y.max(yl.y), x.z.0.max(y.z.0)],
                hi: [xh.x.min(yh.x), xh.y.min(yh.y), x.z.1.min(y.z.1)],
                depth,
                level,
            });
        }
    }
    out.sort_by(|p, q| p.level.cmp(&q.level).then(q.depth.total_cmp(&p.depth)));
    (out, total)
}

/// The window's settings and what the last check found.
pub struct ClashUi {
    pub open: bool,
    pub a: BTreeSet<Group>,
    pub b: BTreeSet<Group>,
    /// Overlaps up to this are let pass (mm)
    pub tol: f32,
    pub found: Vec<Clash>,
    pub total: usize,
    /// What the model was like at the check (`None`: not checked yet)
    pub stamp: Option<u64>,
    pub picked: Option<usize>,
    /// How long the check took (ms)
    pub took: f64,
    /// Where each element was in the project at the check (id → place), to name them quickly
    pub at: std::collections::HashMap<u64, usize>,
}

impl Default for ClashUi {
    fn default() -> Self {
        ClashUi {
            open: false,
            a: [Group::Duct, Group::Pipe, Group::Tray].into_iter().collect(),
            b: [Group::Duct, Group::Pipe, Group::Tray, Group::Equip, Group::Column, Group::LinkBuilding, Group::LinkServices].into_iter().collect(),
            tol: 10.0,
            found: vec![],
            total: 0,
            stamp: None,
            picked: None,
            took: 0.0,
            at: Default::default(),
        }
    }
}

impl App {
    /// What the check depends on: the model, what is hidden and the linked models.
    pub(crate) fn clash_stamp(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.rev, self.hidden_stamp(), self.clash.tol.to_bits()).hash(&mut h);

        for (k, l) in self.proj.nwlinks.iter().enumerate() {
            (l.visible, self.nw.scene(k).map(|s| s.serial)).hash(&mut h);
        }
        for g in self.clash.a.iter().chain(&self.clash.b) {
            (*g as u8).hash(&mut h);
        }
        h.finish()
    }

    pub fn open_clash(&mut self) {
        self.clash.open = true;
        self.run_clash();
    }

    /// Check the model now.
    pub fn run_clash(&mut self) {
        let t0 = crate::platform::millis();
        let own = own_solids(&self.proj, &self.temp_hidden);
        let link = self.link_solids();
        let (found, total) = find(&own, &link, &self.clash.a, &self.clash.b, self.clash.tol);
        self.clash.took = crate::platform::millis() - t0;
        self.clash.found = found;
        self.clash.total = total;
        self.clash.at = self.proj.elements.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
        self.clash.picked = None;
        self.clash.stamp = Some(self.clash_stamp());
        self.status = if total == 0 {
            t("간섭이 없습니다.", "No clashes.").into()
        } else if is_english() {
            format!("{total} clashes found. They are marked in red in the plan and the 3D view.")
        } else {
            format!("간섭 {total}건을 찾았습니다. 평면과 3D 뷰에 빨간 원으로 표시합니다.")
        };
    }

    /// "Duct 600x400 (Supply Air)", or what a linked model calls it.
    pub fn who_text(&self, w: Who) -> String {
        match w {
            Who::Own(id) => {
                // where it was at the check, unless the model changed since
                let e = self.clash.at.get(&id).and_then(|i| self.proj.elements.get(*i)).filter(|e| e.id == id).or_else(|| self.proj.get(id));
                e.map(|e| e.describe()).unwrap_or_else(|| t("(지운 요소)", "(deleted)").into())
            }
            Who::Link(p) => {
                let d = self.nw_describe(p);
                let mut lines = d.lines();
                let first = lines.next().unwrap_or("").to_string();
                match lines.next() {
                    Some(name) => format!("{first} [{name}]"),
                    None => first,
                }
            }
        }
    }

    /// Select the two elements of a clash and bring it into the middle of both views.
    pub fn show_clash(&mut self, i: usize) {
        let Some(c) = self.clash.found.get(i).cloned() else { return };
        self.clash.picked = Some(i);
        self.sel.clear();
        self.nwv.sel.clear();
        for w in [c.a, c.b] {
            match w {
                Who::Own(id) => {
                    self.sel.insert(id);
                }
                Who::Link(p) => {
                    self.nwv.sel.insert(p);
                }
            }
        }
        // a plan of its level
        if self.level() != c.level {
            let disc = self.view().disc;
            let views = &self.proj.views;
            if let Some(v) = views.iter().position(|v| v.level == c.level && !v.ceiling && v.disc == disc).or_else(|| views.iter().position(|v| v.level == c.level && !v.ceiling)) {
                self.cur_view = v;
            }
        }
        let mid = c.middle();
        let size = (0..3).map(|k| c.hi[k] - c.lo[k]).fold(0.0f32, f32::max).max(2500.0);
        let r = self.plan_rect;
        let px = if r.is_positive() { r.width().min(r.height()) } else { 500.0 };
        self.plan_cam = crate::plan::PlanCam { center: p2(mid[0], mid[1]), scale: (px * 0.25 / size).clamp(0.0005, 5.0) };
        self.plan_cam_init = true;
        self.cam3d.target = crate::view3d::v3(mid[0], mid[1], mid[2]);
        self.cam3d.scale = (px * 0.25 / size).clamp(0.0002, 5.0);
        self.cam3d_init = true;
        // 5B V7: the section box opens far enough to show it
        if self.section_box.enabled {
            self.section_box.grow_to(c.lo, c.hi);
        }

        self.status = format!("{} ↔ {}", self.who_text(c.a), self.who_text(c.b));
    }

    fn clash_csv(&self) -> String {
        let esc = |s: String| if s.contains(',') || s.contains('"') { format!("\"{}\"", s.replace('"', "\"\"")) } else { s };
        let mut out = String::from("\u{FEFF}");
        out += &[t("번호", "No."), t("요소 1", "Element 1"), t("요소 2", "Element 2"), t("레벨", "Level"), t("겹침 (mm)", "Overlap (mm)"), "X (m)", "Y (m)", "Z (m)"].join(",");
        out.push('\n');
        for (i, c) in self.clash.found.iter().enumerate() {
            let m = c.middle();
            let level = self.proj.levels.get(c.level).map(|l| l.name.clone()).unwrap_or_default();
            out += &[(i + 1).to_string(), esc(self.who_text(c.a)), esc(self.who_text(c.b)), esc(level), format!("{:.0}", c.depth), format!("{:.2}", m[0] / 1000.0), format!("{:.2}", m[1] / 1000.0), format!("{:.2}", m[2] / 1000.0)].join(",");
            out.push('\n');
        }
        out
    }

    pub fn clash_window(&mut self, ctx: &egui::Context) {
        if !self.clash.open {
            return;
        }
        let mut open = true;
        let mut run = false;
        let mut goto = None;
        let mut save = false;
        let mut save_bcf = false;
        let stale = self.clash.stamp.is_some_and(|s| s != self.clash_stamp());
        let has_links = (0..self.proj.nwlinks.len()).any(|k| self.nw.scene(k).is_some());
        egui::Window::new(t("간섭 검토", "Interference Check")).id(egui::Id::new("clash_win")).open(&mut open).default_pos([200.0, 140.0]).default_width(540.0).resizable(true).show(ctx, |ui| {
            ui.label(RichText::new(t("왼쪽 묶음의 요소가 오른쪽 묶음의 요소와 부딪히는 곳을 찾습니다. 이어진 덕트·배관, 덕트 끝의 디퓨저와 장비, 배관의 스프링클러는 간섭으로 보지 않습니다.", "Finds where elements on the left run into elements on the right. Joined ducts and pipes, and diffusers, equipment and sprinklers on their runs, are not clashes.")).color(theme::TEXT_DIM));
            ui.add_space(4.0);
            ui.columns(2, |cols| {
                for (side, ui) in cols.iter_mut().enumerate() {
                    ui.label(RichText::new(if side == 0 { t("검토할 요소", "Check") } else { t("부딪히는 상대", "Against") }).strong());
                    for g in Group::ALL {
                        let link = g.is_link();
                        if link && side == 0 {
                            continue;
                        }
                        let set = if side == 0 { &mut self.clash.a } else { &mut self.clash.b };
                        let mut on = set.contains(&g);
                        if ui.add_enabled(!link || has_links, egui::Checkbox::new(&mut on, g.name())).changed() {
                            if on {
                                set.insert(g);
                            } else {
                                set.remove(&g);
                            }
                        }
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(t("허용 겹침", "Tolerance"));
                ui.add(egui::DragValue::new(&mut self.clash.tol).range(0.0..=500.0).speed(1.0).max_decimals(0).suffix(" mm"));
                let label = if self.clash.stamp.is_none() { t("검토 시작", "Run Check") } else { t("다시 검토", "Check Again") };
                let r = ui.button(RichText::new(label).strong());
                self.marks.insert("clash_run", r.rect);
                run = r.clicked();
                if ui.add_enabled(!self.clash.found.is_empty(), egui::Button::new(t("CSV로 저장", "Save CSV"))).clicked() {
                    save = true;
                }
                // stage 5 O9: the clashes as BCF issues, each with a viewpoint on it
                if ui.add_enabled(!self.clash.found.is_empty(), egui::Button::new(t("BCF로 저장", "Save BCF"))).clicked() {
                    save_bcf = true;
                }
            });
            ui.separator();
            if self.clash.stamp.is_none() {
                return;
            }
            if stale {
                ui.label(RichText::new(t("모델이나 설정이 바뀌었습니다. '다시 검토'를 누르세요.", "The model or the settings changed. Press 'Check Again'.")).color(Color32::from_rgb(0xC0, 0x60, 0x00)));
            }
            let total = self.clash.total;
            if total == 0 {
                ui.label(RichText::new(t("✔ 간섭이 없습니다.", "✔ No clashes.")).color(Color32::from_rgb(0x1E, 0x8E, 0x3E)));
                return;
            }
            // how many of each pair of groups
            let mut by: Vec<((Group, Group), usize)> = vec![];
            for c in &self.clash.found {
                let key = (c.groups.0.min(c.groups.1), c.groups.0.max(c.groups.1));
                match by.iter_mut().find(|b| b.0 == key) {
                    Some(b) => b.1 += 1,
                    None => by.push((key, 1)),
                }
            }
            by.sort_by(|p, q| q.1.cmp(&p.1));
            let parts: Vec<String> = by.iter().take(6).map(|((g, h), n)| format!("{} ↔ {} {n}", g.short(), h.short())).collect();
            let head = if is_english() { format!("{total} clashes: {}", parts.join(", ")) } else { format!("간섭 {total}건: {}", parts.join(", ")) };
            ui.label(RichText::new(head).strong());
            if total > self.clash.found.len() {
                ui.label(RichText::new(if is_english() { format!("The list shows the first {}.", self.clash.found.len()) } else { format!("목록에는 앞의 {}건만 보입니다.", self.clash.found.len()) }).color(theme::TEXT_DIM));
            }
            ui.label(RichText::new(t("줄을 누르면 두 요소를 선택하고 그 자리로 갑니다. 평면과 3D 뷰에 빨간 원으로 표시됩니다.", "Click a row to select both elements and go there. Clashes are red circles in the plan and the 3D view.")).color(theme::TEXT_DIM));
            ui.add_space(2.0);
            let row_h = 20.0;
            let picked = self.clash.picked;
            egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show_rows(ui, row_h, self.clash.found.len(), |ui, range| {
                // one line a row (the list only lays out the rows in view); the whole on hover
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                for i in range {
                    let c = &self.clash.found[i];
                    let level = self.proj.levels.get(c.level).map(|l| l.name.as_str()).unwrap_or("");
                    let text = format!("{:>4}.  {}  ↔  {}   · {level} · {:.0} mm", i + 1, self.who_text(c.a), self.who_text(c.b), c.depth);
                    let r = ui.add(egui::SelectableLabel::new(picked == Some(i), RichText::new(&text).size(12.0))).on_hover_text(text);
                    if i == 0 {
                        self.marks.insert("clash_row0", r.rect);
                    }
                    if r.clicked() {
                        goto = Some(i);
                    }
                }
            });
            ui.label(RichText::new(if is_english() { format!("Checked in {:.0} ms. Linked models are compared by the boxes around their elements.", self.clash.took) } else { format!("{:.0} ms 걸렸습니다. 링크 모델은 부재를 둘러싼 상자 크기로 견줍니다.", self.clash.took) }).small().color(theme::TEXT_DIM));
        });
        if run {
            self.run_clash();
        }
        if let Some(i) = goto {
            self.show_clash(i);
        }
        if save_bcf {
            self.proj.ensure_guid();
            let name = crate::parts::safe_file_name(&self.proj.name);
            let issues = crate::openbim::issues_from_clashes(&self.proj, &self.clash.found, &format!("{name}.ifc"));
            match crate::openbim::export_bcf_zip(&issues) {
                Ok(zip) => {
                    self.save_file(t("간섭 BCF 저장", "Save the clashes as BCF"), &format!("{name}-clash.bcfzip"), ("BCF", &["bcfzip", "bcf"]), &zip);
                }
                Err(e) => self.status = format!("{} {e}", t("BCF 파일을 만들지 못함:", "Could not make the BCF file:")),
            }
            if let Some(c) = crate::openbim::bcf_cut_note(self.clash.total.max(self.clash.found.len())) {
                self.status = format!("{} ({c})", self.status);
            }
        }
        if save {
            let csv = self.clash_csv();
            self.save_file(t("간섭 목록 저장", "Save the clash list"), &format!("{}.csv", t("간섭 검토", "Interference check")), ("CSV", &["csv"]), csv.as_bytes());
        }
        if !open {
            self.clash.open = false;
            self.clash.picked = None;
        }
    }

    /// Red circles where the clashes of this level are, in the plan.
    pub fn paint_clashes_plan(&self, painter: &egui::Painter, rect: egui::Rect) {
        if !self.clash.open || self.clash.found.is_empty() {
            return;
        }
        let lvl = self.level();
        let spots: Vec<(usize, egui::Pos2)> = self
            .clash
            .found
            .iter()
            .enumerate()
            .filter(|(_, c)| c.level == lvl)
            .map(|(i, c)| {
                let m = c.middle();
                (i, self.plan_cam.w2s(rect, p2(m[0], m[1])))
            })
            .filter(|(_, sp)| rect.expand(20.0).contains(*sp))
            .collect();
        self.marks_at(painter, &spots);
    }

    /// The same in the 3D view.
    pub fn paint_clashes_3d(&self, painter: &egui::Painter, rect: egui::Rect) {
        if !self.clash.open || self.clash.found.is_empty() {
            return;
        }
        let (spots, outside) = self.clash_spots_3d(rect);
        self.marks_at(painter, &spots);
        if outside > 0 {
            let txt = format!("{} {outside}{}", t("간섭", "Clashes:"), t("건은 단면 상자 밖", " outside the section box"));
            painter.text(egui::pos2(rect.right() - 10.0, rect.bottom() - 10.0), egui::Align2::RIGHT_BOTTOM, txt, crate::theme::font(11.0), Color32::from_rgb(0xB0, 0x20, 0x20));
        }
    }

    /// Where the clashes of the shown levels show in the 3D view, and how many of them the
    /// section box leaves out. The 50,000 marks are counted after this.
    pub fn clash_spots_3d(&self, rect: egui::Rect) -> (Vec<(usize, egui::Pos2)>, usize) {
        let sb = self.section_box;
        let mut outside = 0;
        let spots: Vec<(usize, egui::Pos2)> = self
            .clash
            .found
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                // a shown level, and the box: the mark goes to the part of the clash inside it
                if sb.enabled && !sb.overlaps(c.lo, c.hi) {
                    // counted when its level is shown
                    if self.all_levels_3d || c.level == self.level() {
                        outside += 1;
                    }
                    return None;
                }

                let m = if sb.enabled { sb.pull_in(c.middle()) } else { c.middle() };
                let p = crate::view3d::v3(m[0], m[1], m[2]);
                self.in_view_3d(p, Some(c.level)).then(|| (i, self.cam3d.project(rect, p)))
            })
            .filter(|(_, sp)| rect.contains(*sp))
            .collect();
        (spots, outside)
    }


    /// Circles where the clashes are; when there are very many, small dots, so that the model
    /// still shows under them. The one picked in the list is always a circle.
    fn marks_at(&self, painter: &egui::Painter, spots: &[(usize, egui::Pos2)]) {
        let many = spots.len() > 400;
        let red = Color32::from_rgb(0xE0, 0x20, 0x20);
        for &(i, sp) in spots.iter().take(50_000) {
            if Some(i) == self.clash.picked {
                continue;
            }
            if many {
                painter.circle_filled(sp, 2.5, red);
            } else {
                mark(painter, sp, false);
            }
        }
        if let Some(&(_, sp)) = spots.iter().find(|s| Some(s.0) == self.clash.picked) {
            mark(painter, sp, true);
        }
    }
}

fn mark(painter: &egui::Painter, sp: egui::Pos2, picked: bool) {
    let red = Color32::from_rgb(0xE0, 0x20, 0x20);
    let r = if picked { 11.0 } else { 7.0 };
    painter.circle_stroke(sp, r, egui::Stroke::new(if picked { 3.0 } else { 2.0 }, red));
    let d = r * 0.5;
    painter.line_segment([sp + egui::vec2(-d, -d), sp + egui::vec2(d, d)], egui::Stroke::new(1.5, red));
    painter.line_segment([sp + egui::vec2(-d, d), sp + egui::vec2(d, -d)], egui::Stroke::new(1.5, red));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups(g: &[Group]) -> BTreeSet<Group> {
        g.iter().copied().collect()
    }

    fn check(p: &Project, a: &[Group], b: &[Group]) -> Vec<(Cat, Cat)> {
        let own = own_solids(p, &BTreeSet::new());
        let (found, total) = find(&own, &[], &groups(a), &groups(b), 10.0);
        assert_eq!(found.len(), total);
        let cat = |w: Who| match w {
            Who::Own(id) => p.get(id).unwrap().cat(),
            _ => unreachable!(),
        };
        found.iter().map(|c| (cat(c.a), cat(c.b))).collect()
    }

    const RUNS: [Group; 3] = [Group::Duct, Group::Pipe, Group::Tray];
    const ALL: [Group; 7] = [Group::Duct, Group::Pipe, Group::Tray, Group::Equip, Group::Fixture, Group::Wall, Group::Column];

    #[test]
    fn footprints_overlap_by_how_far_they_run_into_each_other() {
        let a = rect_corners(p2(0.0, 0.0), 1000.0, 1000.0, 0.0);
        assert_eq!(overlap(&a, &rect_corners(p2(900.0, 0.0), 1000.0, 1000.0, 0.0)), Some(100.0));
        assert_eq!(overlap(&a, &rect_corners(p2(1100.0, 0.0), 1000.0, 1000.0, 0.0)), None);
        // a square turned by 45° beside a corner: apart, though the boxes around them meet
        let d = rect_corners(p2(1150.0, 1150.0), 1000.0, 1000.0, std::f32::consts::FRAC_PI_4);
        assert_eq!(overlap(&a, &d), None);
        // nearer, they run into each other across the diagonal: by 500√2 - (1400/√2 - 500) ≈ 217 mm
        let close = rect_corners(p2(700.0, 700.0), 1000.0, 1000.0, std::f32::consts::FRAC_PI_4);
        let o = overlap(&a, &close).unwrap();
        assert!((o - (500.0 * std::f32::consts::SQRT_2 - (1400.0 / std::f32::consts::SQRT_2 - 500.0))).abs() < 0.5, "{o}");
    }

    #[test]
    fn crossing_runs_at_one_height_clash_and_joined_ones_do_not() {
        let mut p = Project::blank();
        // a supply main with a branch on it and a duct going on from its end
        p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), w: 600.0, h: 400.0, z: 2800.0, sys: DuctSys::Supply });
        p.add(0, Kind::Duct { a: p2(5000.0, 0.0), b: p2(5000.0, 4000.0), w: 300.0, h: 250.0, z: 2800.0, sys: DuctSys::Supply });
        p.add(0, Kind::Duct { a: p2(10_000.0, 0.0), b: p2(14_000.0, 0.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
        // a diffuser at the branch's end
        p.add(0, Kind::Terminal { p: p2(5000.0, 4000.0), size: 600.0, flow: 500.0, z: 2500.0, sys: DuctSys::Supply });
        // a pipe across the main at its height: a clash
        p.add(0, Kind::Pipe { a: p2(2000.0, -2000.0), b: p2(2000.0, 2000.0), dia: 100.0, z: 2800.0, sys: PipeSys::ColdWater });
        // and one below it: none
        p.add(0, Kind::Pipe { a: p2(3000.0, -2000.0), b: p2(3000.0, 2000.0), dia: 100.0, z: 2400.0, sys: PipeSys::ColdWater });
        // a tray through the branch: a clash
        p.add(0, Kind::Tray { a: p2(3000.0, 2000.0), b: p2(7000.0, 2000.0), w: 300.0, h: 100.0, z: 2850.0, sys: crate::model::TraySys::Power });
        // a column the main passes through: a clash (only when columns are checked)
        p.add(0, Kind::Column { p: p2(8000.0, 0.0), w: 500.0, d: 500.0, h: 4000.0 });
        // an air handler the main starts at: none
        p.add(0, Kind::Equip { p: p2(-1000.0, 0.0), w: 2000.0, d: 1200.0, h: 3500.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() });
        // a unit the main runs through without ending at it, and one beside it that it runs
        // into: both clashes (2e 3.1: only a run that ends at a unit is joined to it)
        p.add(0, Kind::Equip { p: p2(6500.0, 0.0), w: 300.0, d: 700.0, h: 500.0, rot: 0.0, et: EquipType::Fcu, name: "FCU-1".into() });
        p.add(0, Kind::Equip { p: p2(7000.0, 450.0), w: 600.0, d: 600.0, h: 500.0, rot: 0.0, et: EquipType::Fcu, name: "FCU-2".into() });
        let runs = check(&p, &RUNS, &RUNS);
        assert_eq!(runs.len(), 2, "{runs:?}");
        assert!(runs.contains(&(Cat::Duct, Cat::Pipe)));
        assert!(runs.contains(&(Cat::Duct, Cat::Tray)));
        let all = check(&p, &RUNS, &ALL);
        assert_eq!(all.len(), 5, "{all:?}");
        assert!(all.contains(&(Cat::Duct, Cat::Column)));
        assert_eq!(all.iter().filter(|c| **c == (Cat::Duct, Cat::Equip)).count(), 2);
        // the same pair once, from either side
        assert_eq!(check(&p, &ALL, &ALL).len(), 5);
    }

    #[test]
    fn a_large_plant_is_checked_quickly() {
        // what building a large plant model leaves: much small equipment and many short pipes,
        // here a row of pipes run through the pumps' tops, off their middles
        let mut p = Project::blank();
        for i in 0..100_000u32 {
            let at = p2((i % 400) as f32 * 120.0, (i / 400) as f32 * 120.0);
            p.add(0, Kind::Equip { p: at, w: 80.0, d: 80.0, h: 80.0, rot: 0.0, et: EquipType::Pump, name: String::new() });
        }
        for i in 0..20_000u32 {
            let s = p2((i % 100) as f32 * 480.0, (i / 100) as f32 * 120.0 + 25.0);
            p.add(0, Kind::Pipe { a: s + p2(60.0, 0.0), b: s + p2(420.0, 0.0), dia: 25.0, z: 2800.0, sys: PipeSys::ColdWater });
        }
        for e in p.elements.iter_mut().skip(100_000).step_by(2) {
            if let Kind::Pipe { z, .. } = &mut e.kind {
                *z = EquipType::Pump.base() + 60.0;
            }
        }
        let t = std::time::Instant::now();
        let own = own_solids(&p, &BTreeSet::new());
        let (_, runs) = find(&own, &[], &groups(&RUNS), &groups(&ALL), 10.0);
        let (_, all) = find(&own, &[], &groups(&ALL), &groups(&ALL), 10.0);
        let took = t.elapsed().as_secs_f32();
        // each lowered pipe runs through the three pumps it passes; its ends stop 20 mm short
        // of the next two, so it joins none (2e 3.1: an end inside or within 10 mm)
        assert_eq!(runs, 30_000);
        assert_eq!(all, runs);
        assert!(took < 5.0, "{took} s");
    }

    #[test]
    fn a_run_made_from_a_model_joins_what_was_left_of_it() {
        let mut p = Project::blank();
        let id = p.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(3000.0, 0.0), dia: 100.0, z: 2000.0, sys: PipeSys::ColdWater });
        p.get_mut(id).unwrap().note = "NWD S.nwd #12".into();
        let own = own_solids(&p, &BTreeSet::new());
        let standing = |x: f32, kind: Nw, name: &str| {
            let foot = [p2(x - 50.0, -50.0), p2(x + 50.0, -50.0), p2(x + 50.0, 50.0), p2(x - 50.0, 50.0)];
            (Solid { who: Who::Link((0, 3)), group: Group::LinkServices, cat: None, level: None, foot, z: (0.0, 4000.0), line: None, point: None, air: None, from: None, sys: None, riser: false, equip: None }, kind, name.to_string())
        };
        let svc = groups(&[Group::LinkServices]);
        let count = |l| find(&own, &[l], &groups(&RUNS), &svc, 10.0).1;
        // a standing pipe of the model it was made from, where it ends: joined
        assert_eq!(count(standing(3000.0, Nw::Pipe, "S.nwd")), 0);
        // one it runs through: a clash
        assert_eq!(count(standing(1500.0, Nw::Pipe, "S.nwd")), 1);
        // a standing pipe of another model where it ends: a clash as well
        assert_eq!(count(standing(3000.0, Nw::Pipe, "M.nwd")), 1);
        // but any run can end at a model's valve or equipment
        assert_eq!(count(standing(3000.0, Nw::PipeAccessory, "M.nwd")), 0);
        assert_eq!(count(standing(1500.0, Nw::PipeAccessory, "M.nwd")), 1);
    }

    #[test]
    fn levels_keep_their_heights() {
        let mut p = Project::blank();
        // a duct on level 1 at 2.8 m, a pipe on level 2 at 0.2 m (4.2 m up): apart
        p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(4000.0, 0.0), w: 600.0, h: 400.0, z: 2800.0, sys: DuctSys::Supply });
        p.add(1, Kind::Pipe { a: p2(2000.0, -2000.0), b: p2(2000.0, 2000.0), dia: 100.0, z: 200.0, sys: PipeSys::ColdWater });
        assert!(check(&p, &RUNS, &RUNS).is_empty());
        // at 3.0 m under level 2 (level 2 at 4 m, offset -1 m): it runs through the duct
        p.elements[1].kind = Kind::Pipe { a: p2(2000.0, -2000.0), b: p2(2000.0, 2000.0), dia: 100.0, z: -1200.0, sys: PipeSys::ColdWater };
        assert_eq!(check(&p, &RUNS, &RUNS).len(), 1);
    }

    #[test]
    fn a_linked_beam_clashes_with_a_duct_under_it() {
        let mut p = Project::blank();
        p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(6000.0, 0.0), w: 600.0, h: 400.0, z: 3300.0, sys: DuctSys::Supply });
        let own = own_solids(&p, &BTreeSet::new());
        let beam = |z0: f32| {
            let foot = [p2(2800.0, -3000.0), p2(3200.0, -3000.0), p2(3200.0, 3000.0), p2(2800.0, 3000.0)];
            (Solid { who: Who::Link((0, 7)), group: Group::LinkBuilding, cat: None, level: None, foot, z: (z0, z0 + 600.0), line: None, point: None, air: None, from: None, sys: None, riser: false, equip: None }, Nw::Beam, "S.nwd".to_string())
        };
        let (found, _) = find(&own, &[beam(3400.0)], &groups(&RUNS), &groups(&[Group::LinkBuilding]), 10.0);
        assert_eq!(found.len(), 1);
        assert!(matches!(found[0].b, Who::Link((0, 7))));
        assert!((found[0].depth - 100.0).abs() < 0.5, "{}", found[0].depth);
        // a beam above it is no clash
        let (found, _) = find(&own, &[beam(3600.0)], &groups(&RUNS), &groups(&[Group::LinkBuilding]), 10.0);
        assert!(found.is_empty());
    }
}
