//! Quantities from a linked drawing, and turning it into the model: counts symbols, circles
//! and labels, measures lines and areas by layer, puts chosen items into the BOM, and builds
//! walls, doors, windows, rooms, ducts, pipes and fixtures from what is drawn.

use crate::app::App;
use crate::cad::{layer_role, symbols, walls, CadDrawing, LayerRole, Shape as CadShape, NO_INS};
use crate::convert::{self, dist, Added, Run, Sizes, Spot, Target, FREE, SKIP, V};
use crate::i18n::t;
use crate::icons::Icon;
use crate::model::*;
use crate::theme;
use crate::underlay::Underlay;
use eframe::egui::{self, vec2, Color32, Painter, Pos2, Rect, RichText, Sense, Shape, Stroke};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// A quantity counted in a linked drawing and listed in the BOM.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CadQty {
    /// what was counted, e.g. "symbol|VAV_01"
    pub key: String,
    pub item: String,
    #[serde(default)]
    pub spec: String,
    pub unit: String,
    pub qty: f64,
    /// the drawing it was counted in
    pub from: String,
    pub level: usize,
    /// None on legacy and NWD rows. Zero means no unique source was known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qty_source_id: Option<u64>,
}

impl Project {
    /// A pre-ID selection identifies a placement only when the name is
    /// unique on its storey. Never infer a placement from list order.
    fn single_drawing(&self, name: &str, level: usize) -> Option<usize> {
        let mut it = self.underlays.iter().enumerate().filter(|(_, u)| u.name == name && u.level == level);
        let (i, _) = it.next()?;
        it.next().is_none().then_some(i)
    }

    // Retire an ambiguous identity as a group. A later reorder/unlink cannot
    // silently turn the last candidate into the owner of the old selections.
    pub(crate) fn separate_collision(&mut self, id: u64) {
        if id != 0 && self.underlays.iter().filter(|u| u.qty_source_id == Some(id)).count() < 2 { return; }
        for i in 0..self.underlays.len() {
            if self.underlays[i].qty_source_id == Some(id) {
                let fresh = self.fresh_drawing_id();
                self.underlays[i].qty_source_id = Some(fresh);
            }
        }
    }

    fn drawing_id(&mut self, i: usize) -> u64 {
        if let Some(id) = self.underlays[i].qty_source_id {
            if id != 0 && self.underlays.iter().filter(|u| u.qty_source_id == Some(id)).count() == 1 {
                return id;
            }
            self.separate_collision(id);
            return self.underlays[i].qty_source_id.unwrap();
        }
        let id = self.fresh_drawing_id();
        self.underlays[i].qty_source_id = Some(id);
        id
    }

    fn fresh_drawing_id(&self) -> u64 {
        // Keep detached selections reserved, even after unlinking a drawing.
        let used = |id| self.underlays.iter().any(|u| u.qty_source_id == Some(id))
            || self.cad_qty.iter().any(|q| q.qty_source_id == Some(id));
        loop {
            let id = crate::underlay::DrawingLink::next_id();
            if !used(id) { return id; }
        }
    }

    /// Freeze legacy ownership *before* the candidate list changes. Zero
    /// preserves an unresolved row in the BOM without selecting a new link.
    pub(crate) fn bind_old_quantities(&mut self, name: &str, level: usize) {
        let legacy = |q: &CadQty| q.qty_source_id.is_none() && q.level == level && q.from == name && !q.key.starts_with(crate::nwqty::NWD);
        if self.cad_qty.iter().any(legacy) {
            let id = self.single_drawing(name, level).map_or(0, |i| self.drawing_id(i));
            for q in &mut self.cad_qty {
                if legacy(q) { q.qty_source_id = Some(id); }
            }
        }
    }

    /// Repicking a file or changing its level moves just this placement's
    /// selections. The measured amounts and user item/spec edits stay intact.
    pub(crate) fn change_drawing_source(&mut self, i: usize, name: String, level: usize) {
        let (old, at) = (self.underlays[i].name.clone(), self.underlays[i].level);
        if old == name && at == level { return; }
        self.bind_old_quantities(&old, at);
        self.bind_old_quantities(&name, level);
        if self.underlays[i].qty_source_id.is_some() {
            let id = self.drawing_id(i);
            // Never move a held duplicate by guessing its owner. Keep its
            // backing receipt at the old source until an explicit decision.
            for k in 0..self.cad_qty.len() {
                let q = &self.cad_qty[k];
                if q.qty_source_id == Some(id) && q.level == at && q.from == old && !self.protects_hold(q) {
                    self.cad_qty[k].from = name.clone();
                    self.cad_qty[k].level = level;
                }
            }
        }
        self.underlays[i].name = name;
        self.underlays[i].level = level;
    }
}

/// One action may re-identify several placements and turn multiple previous
/// selections into unresolved rows. Store only the changed fields, not a project.
#[derive(Clone, Debug)]
pub struct QuantityEdit {
    rows: Vec<RowChange>,
    links: Vec<LinkChange>,
    source: Option<SourceChange>,
    released_hold: bool,
}

#[derive(Clone, Debug)]
struct RowChange {
    at: usize,
    current: Option<CadQty>,
    restore: Option<CadQty>,
}

#[derive(Clone, Debug)]
struct LinkChange {
    placement: Arc<()>,
    current: Option<u64>,
    restore: Option<u64>,
}

/// Only the fields affected by a move/relink belong to this step. A later
/// scale, offset or visibility change must stay with the same placement.
#[derive(Clone, Debug)]
struct SourceChange {
    placement: Arc<()>,
    current: (String, usize),
    restore: (String, usize),
    // A level-only edit never changes the uploaded bytes.
    files: Option<(SourceFile, SourceFile)>,
}

#[derive(Clone, Debug)]
struct SourceFile {
    path: String,
    origin: Arc<()>,
}

impl App {
    pub(crate) fn move_cad_level(&mut self, i: usize, level: usize) {
        let Some(u) = self.proj.underlays.get(i) else { return };
        if u.level == level || level >= self.proj.levels.len() { return; }
        self.edit_cad_source(i, u.name.clone(), level, None);
    }

    // A reassignment can change the evidence for a previously released row
    // even though that row is no longer in the project. Check both histories.
    pub(crate) fn edit_cad_source(&mut self, i: usize, name: String, level: usize, path: Option<String>) {
        let u = &self.proj.underlays[i];
        let file_changed = path.as_ref().is_some_and(|key| *key != u.path || name != u.name);
        if !file_changed && u.level == level && u.name == name { return; }
        let in_scope = |q: &CadQty| (q.from == u.name && q.level == u.level)
            || (q.from == name && q.level == level);
        let track = u.level != level || [&self.undo_stack, &self.redo_stack].into_iter().any(|stack| {
            stack.iter().rev().take_while(|s| !matches!(s, UndoEntry::Whole(..))).any(|step| {
                matches!(step, UndoEntry::Quantity(e) if
                    e.links.iter().any(|l| Arc::ptr_eq(&l.placement, &u.placement))
                    || e.rows.iter().any(|r| r.current.iter().chain(&r.restore).any(in_scope)))
            })
        });
        // An explicit level move is a step even if just the link or a peer
        // ID changes. Keep unrelated manual file reselections independent.
        // Manual replacements without a quantity step also lose the run's
        // ownership. Reselecting an unchanged key returned above.
        let file = path.map(|path| SourceFile { path, origin: Arc::new(()) });
        let edit = track.then(|| QuantityEdit::source(&self.proj, i, &name, level, file.as_ref()));
        self.proj.change_drawing_source(i, name, level);
        if let Some(file) = file {
            let u = &mut self.proj.underlays[i];
            u.path = file.path;
            u.origin = file.origin;
        }
        if let Some(edit) = edit {
            self.push_entry(edit.finish(&self.proj, false, None));
        }
        self.cadqty.pick = None;
        self.dirty = true;
        self.changed();
    }
}

impl QuantityEdit {
    fn source(p: &Project, i: usize, name: &str, level: usize, file: Option<&SourceFile>) -> Self {
        let u = &p.underlays[i];
        let source = SourceChange {
            placement: u.placement.clone(),
            current: (name.to_owned(), level),
            restore: (u.name.clone(), u.level),
            files: file.map(|new| (new.clone(), SourceFile { path: u.path.clone(), origin: u.origin.clone() })),
        };
        // Binding a legacy destination can split a collision with a third
        // drawing. Compare all IDs, but keep only the changes on the stack.
        let links = p.underlays.iter().map(|link| LinkChange {
            placement: link.placement.clone(), current: None, restore: link.qty_source_id,
        }).collect();
        let rows = p.cad_qty.iter().enumerate().filter(|(_, q)| {
            (q.level == u.level && q.from == u.name) || (q.level == level && q.from == name)
        }).map(|(at,q)| RowChange { at, current: None, restore: Some(q.clone()) }).collect();
        Self { rows, links, source: Some(source), released_hold: false }
    }

    pub(crate) fn upload_paths(&self) -> Option<(&str, &str)> {
        let (a, b) = self.source.as_ref()?.files.as_ref()?;
        Some((a.path.as_str(), b.path.as_str()))
    }

    // Besides the requested row, drawing_id and bind_old_quantities can change
    // other IDs. Rows keep their order within the operation (one deletion or
    // append at most); replay below also supports later reordering.
    fn begin(p: &Project, at: usize, which: Option<usize>) -> Self {
        let selected = which.and_then(|i| p.underlays.get(i));
        let group = selected.and_then(|u| u.qty_source_id);
        let rows = p.cad_qty.iter().enumerate().filter(|(i,q)| {
            *i == at || selected.is_some_and(|u| {
                (group.is_some() && q.qty_source_id == group)
                    || (q.from == u.name && q.level == u.level && q.qty_source_id.is_none())
            })
        }).map(|(i,q)| RowChange { at: i, current: None, restore: Some(q.clone()) }).collect();
        let links = p.underlays.iter().enumerate().filter(|(i,u)| {
            Some(*i) == which || (group.is_some() && u.qty_source_id == group)
        }).map(|(_,u)| LinkChange {
            placement: u.placement.clone(), current: None, restore: u.qty_source_id,
        }).collect();
        let released_hold = which.is_none() && p.cad_qty.get(at).is_some_and(|q| p.quantity_on_hold(q));
        Self { rows, links, source: None, released_hold }
    }

    fn finish(mut self, p: &Project, append: bool, removed: Option<usize>) -> UndoEntry {
        for row in &mut self.rows {
            if removed != Some(row.at) {
                let index = row.at - usize::from(removed.is_some_and(|i| i < row.at));
                row.current = Some(p.cad_qty[index].clone());
            }
        }
        self.rows.retain(|r| r.current != r.restore);
        if append {
            self.rows.push(RowChange { at: p.cad_qty.len() - 1, current: p.cad_qty.last().cloned(), restore: None });
        }
        if self.source.is_some() {
            // No insert, reorder or unlink between source() and finish().
            for (link, u) in self.links.iter_mut().zip(p.underlays.iter()) {
                debug_assert!(Arc::ptr_eq(&link.placement, &u.placement));
                link.current = u.qty_source_id;
            }
        } else {
            for link in &mut self.links {
                link.current = p.underlays.iter().find(|u| Arc::ptr_eq(&link.placement, &u.placement))
                    .and_then(|u| u.qty_source_id);
            }
        }
        let target = self.source.as_ref();
        self.links.retain(|l| l.current != l.restore
            || target.is_some_and(|s| Arc::ptr_eq(&s.placement, &l.placement)));
        UndoEntry::Quantity(Box::new(self))
    }

    fn affects(&self, u: &crate::underlay::DrawingLink, key: &str) -> bool {
        self.links.iter().any(|l| Arc::ptr_eq(&l.placement, &u.placement))
            || self.rows.iter().any(|r| r.current.iter().chain(&r.restore).any(|q| {
                q.key == key && ((q.from == u.name && q.level == u.level)
                    || (q.qty_source_id.is_some() && q.qty_source_id == u.qty_source_id))
            }))
    }

    pub(crate) fn swap(&mut self, p: &mut Project) -> bool {
        // Preflight the complete write set. A missing peer must not leave a
        // half-restored collision. Identical rows are matched at most once.
        let mut occupied = std::collections::HashSet::new();
        let mut changes = Vec::new();
        for row in &self.rows {
            let Some(q) = &row.current else {
                // Restoring a previously held row without the matching receipt
                // would silently bill it a second time.
                if self.released_hold && !row.restore.as_ref().is_some_and(|q| p.quantity_on_hold(q)) {
                    return false;
                }
                changes.push(row.at);
                continue;
            };
            if self.released_hold && !p.quantity_on_hold(q) { return false; }
            let matches = |i: usize| !occupied.contains(&i) && p.cad_qty.get(i) == Some(q);
            let at = if matches(row.at) { row.at }
                else if let Some(i) = (0..p.cad_qty.len()).find(|&i| matches(i)) { i }
                else { return false };
            occupied.insert(at);
            changes.push(at);
        }
        let target = if let Some(s) = &self.source {
            let Some(i) = p.underlays.iter().position(|u| Arc::ptr_eq(&u.placement, &s.placement)) else { return false };
            let u = &p.underlays[i];
            if u.name != s.current.0 || u.level != s.current.1 || s.restore.1 >= p.levels.len()
                || s.files.as_ref().is_some_and(|(expected, _)| {
                    u.path != expected.path || !Arc::ptr_eq(&u.origin, &expected.origin)
                }) {
                return false;
            }
            Some(i)
        } else { None };
        // Never undo just the surviving part of an ID collision or let a new
        // upload at the old position inherit a missing placement's identity.
        let mut placements = Vec::new();
        for link in &self.links {
            let Some(i) = p.underlays.iter().position(|u| Arc::ptr_eq(&u.placement, &link.placement)) else {
                return false;
            };
            if p.underlays[i].qty_source_id != link.current { return false; }
            placements.push((i, link.restore));
        }
        // No writes to the project or the history entry until all checks pass.
        if let (Some(i), Some(s)) = (target, &mut self.source) {
            let u = &mut p.underlays[i];
            u.name.clone_from(&s.restore.0);
            u.level = s.restore.1;
            std::mem::swap(&mut s.current, &mut s.restore);
            if let Some((current, restore)) = &mut s.files {
                u.restore_file(&restore.path, &restore.origin);
                std::mem::swap(current, restore);
            }
        }

        for (i, id) in placements { p.underlays[i].qty_source_id = id; }
        for link in &mut self.links { std::mem::swap(&mut link.current, &mut link.restore); }
        let mut splice = None;
        for (row, at) in self.rows.iter_mut().zip(changes) {
            row.at = at;
            if let Some(q) = &mut row.restore {
                if self.source.is_none() && q.qty_source_id.is_none() && p.single_drawing(&q.from, q.level).is_some()
                    && row.current.as_ref().is_none_or(|v| v.qty_source_id.is_some()) {
                    q.qty_source_id = Some(0);
                }
            }
            match (&row.current, &row.restore) {
                (Some(_), Some(q)) => p.cad_qty[at] = q.clone(),
                _ => splice = Some((at, row.restore.clone())),
            }
            std::mem::swap(&mut row.current, &mut row.restore);
        }
        if let Some((at, value)) = splice {
            if let Some(q) = value { p.cad_qty.insert(at.min(p.cad_qty.len()), q); }
            else { p.cad_qty.remove(at); }
        }
        true
    }
}

impl Project {
    fn unassigned_quantity(&self, q: &CadQty) -> bool {
        if q.key.starts_with(crate::nwqty::NWD) { return false; }
        match q.qty_source_id {
            Some(0) => true,
            Some(_) => false,
            None => {
                let mut matches = self.underlays.iter().filter(|u| u.name == q.from && u.level == q.level);
                if matches.next().is_some() {
                    matches.next().is_some()
                } else {
                    // Manually entered and imported non-CAD quantities also have no ID.
                    matches!(q.key.split('|').next(), Some("symbol" | "circle" | "line" | "area" | "label"))
                }
            }
        }
    }

    // Keep a confirmed measurement in the BOM after unlink. Its saved source
    // still exists, even when the drawing bytes or the placement no longer do.
    fn disconnected(&self, q: &CadQty) -> bool {
        if q.key.starts_with(crate::nwqty::NWD) { return false; }
        let Some(id) = q.qty_source_id.filter(|&id| id != 0) else { return false };
        let mut owners = self.underlays.iter().filter(|u| u.qty_source_id == Some(id));
        !owners.next().is_some_and(|u| u.name == q.from && u.level == q.level) || owners.next().is_some()
    }

    fn needs_decision(&self, q: &CadQty) -> bool {
        self.unassigned_quantity(q) || self.disconnected(q)
    }

    pub(crate) fn quantity_on_hold(&self, q: &CadQty) -> bool {
        self.unassigned_quantity(q) && self.cad_qty.iter().any(|other| {
            q.same_measure(other) && other.qty_source_id.is_some_and(|id| id != 0)
        })
    }

    // Do not silently turn an unresolved duplicate into a billable amount by
    // removing its only confirmed peer. The held row has explicit controls.
    fn protects_hold(&self, q: &CadQty) -> bool {
        q.qty_source_id.is_some_and(|id| id > 0)
            && self.cad_qty.iter().any(|other| q.same_measure(other) && self.unassigned_quantity(other))
            && self.cad_qty.iter().filter(|other| q.same_measure(other) && other.qty_source_id.is_some_and(|id| id > 0)).count() == 1
    }

    fn pending_quantity(&self, which: usize, key: &str) -> bool {
        let Some(u) = self.underlays.get(which) else { return false };
        self.cad_qty.iter().any(|q| q.level == u.level && q.from == u.name && q.key == key && self.needs_decision(q))
    }
}

impl App {
    // The scan identifies the destination, never the amount to overwrite.
    fn transfer_item(&self, q: &CadQty) -> Option<&Item> {
        let u = self.proj.underlays.get(self.cadqty.which)?;
        if u.name != q.from || u.level != q.level || self.cadqty.err.is_some() { return None; }
        // A detached receipt must be resolved first. A collision on the
        // selected link is repaired by this same transfer.
        if self.proj.quantity_on_hold(q) && self.proj.cad_qty.iter().any(|other| {
            q.same_measure(other) && self.proj.disconnected(other) && other.qty_source_id != u.qty_source_id
        }) { return None; }
        let it = self.cadqty.scan.items.iter().find(|i| i.key == q.key && i.unit == q.unit)?;
        self.cad_qty_saved(it).is_none().then_some(it)
    }

    pub(crate) fn resolve_quantity(&mut self, at: usize, transfer: bool) {
        let Some(row) = self.proj.cad_qty.get(at).cloned() else { return };
        if !self.proj.needs_decision(&row) { return; }
        let edit;
        if transfer {
            self.cad_qty_refresh();
            if self.transfer_item(&row).is_none() { return; }
            let which = self.cadqty.which;
            edit = QuantityEdit::begin(&self.proj, at, Some(which));
            let prior = self.proj.underlays[which].qty_source_id;
            let id = self.proj.drawing_id(which);
            // When the user resolves this measurement, the other row carrying
            // a collided ID cannot be billed as a second independent placement.
            if prior.is_some_and(|old| old != id && old > 0) {
                for q in &mut self.proj.cad_qty {
                    if q.qty_source_id == prior && row.same_measure(q) { q.qty_source_id = Some(0); }
                }
            }
            self.proj.cad_qty[at].qty_source_id = Some(id);
        } else {
            if self.proj.protects_hold(&row) { return; }
            edit = QuantityEdit::begin(&self.proj, at, None);
            self.proj.cad_qty.remove(at);
        }
        self.push_entry(edit.finish(&self.proj, false, (!transfer).then_some(at)));
        self.cadqty.pick = None;
        self.cadqty.msg.clear();
        self.changed();
    }

    fn follows_resolution(&self, which: usize, key: &str) -> bool {
        let Some(u) = self.proj.underlays.get(which) else { return false };
        [&self.undo_stack, &self.redo_stack].into_iter().any(|stack| {
            stack.iter().rev().take_while(|s| !matches!(s, UndoEntry::Whole(..)))
                .any(|s| matches!(s, UndoEntry::Quantity(e) if e.affects(u, key)))
        })
    }
}

impl CadQty {
    fn same_measure(&self, other: &Self) -> bool {
        self.level == other.level && self.from == other.from && self.key == other.key && self.unit == other.unit
    }

    pub fn price_key(&self) -> String {
        match crate::nwqty::row_key(self).and_then(|k| k.0.split('|').next()) {
            // a floor and a roof of the same type are no one thing: the kind belongs to it
            Some(kind) => format!("{}{kind}|{}|{}|{}", crate::nwqty::PRICE, self.item, self.spec, self.unit),
            None => format!("cad:{}|{}|{}", self.item, self.spec, self.unit),
        }
    }
}

// ---------------------------------------------------------------------------
// counting
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Src {
    Symbol,
    Circle,
    Line,
    Area,
    Label,
}

impl Src {
    pub const ALL: [Src; 5] = [Src::Symbol, Src::Line, Src::Area, Src::Circle, Src::Label];
    pub fn name(self) -> &'static str {
        match self {
            Src::Symbol => t("심볼", "Symbols"),
            Src::Circle => t("원", "Circles"),
            Src::Line => t("길이", "Lengths"),
            Src::Area => t("면적", "Areas"),
            Src::Label => t("글자", "Labels"),
        }
    }
    fn key(self) -> &'static str {
        match self {
            Src::Symbol => "symbol",
            Src::Circle => "circle",
            Src::Line => "line",
            Src::Area => "area",
            Src::Label => "label",
        }
    }
}

/// One countable thing in the drawing.
#[derive(Clone, Debug)]
pub struct Item {
    pub src: Src,
    pub key: String,
    pub name: String,
    pub layer: String,
    pub spec: String,
    pub unit: &'static str,
    pub qty: f64,
    pub prims: Vec<u32>,
    pub spots: Vec<Spot>,
    /// title blocks, dimensions, hatches: listed apart
    pub noise: bool,
    pub target: Option<Target>,
    /// what a symbol looks like
    pub pic: symbols::Pic,
}

#[derive(Clone, Debug, Default)]
pub struct Scan {
    pub items: Vec<Item>,
    pub own: Vec<u32>,
    pub mm: f64,
    pub wall_layers: Vec<bool>,
    /// no layer is named after walls: the one above was picked by how its lines run
    pub guess: bool,
    pub rooms: Vec<(String, V)>,
}

fn size_text(w: f64, h: f64) -> String {
    let r = |v: f64| if v >= 100.0 { format!("{:.0}", (v / 5.0).round() * 5.0) } else { format!("{:.0}", v) };
    format!("{}×{}", r(w), r(h))
}

/// Count everything that is shown in the drawing. Lengths in metres, areas in square metres.
pub fn scan(d: &CadDrawing, mm: f64, hidden: &[String]) -> Scan {
    let own = convert::owners(d);
    let show: Vec<bool> = d.layers.iter().map(|l| l.on && !hidden.iter().any(|h| h == &l.name)).collect();
    let role: Vec<LayerRole> = d.layers.iter().map(|l| layer_role(&l.name)).collect();
    let lname = |i: u32| d.layers[i as usize].name.clone();
    let real = d.paper.is_none() || mm > 5.0;
    let mut items: Vec<Item> = vec![];

    // symbols: lines by the symbol they belong to
    let mut parts: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut lines: BTreeMap<u32, (f64, Vec<u32>)> = BTreeMap::new();
    let mut areas: BTreeMap<u32, (f64, Vec<u32>)> = BTreeMap::new();
    let mut circles: BTreeMap<(u32, i64), Vec<u32>> = BTreeMap::new();
    for (i, p) in d.prims.iter().enumerate() {
        if !show[p.layer as usize] {
            continue;
        }
        match convert::owner_of(&own, p.ins) {
            SKIP => {}
            FREE => match p.shape {
                CadShape::Aux => {}
                CadShape::Circle => circles.entry((p.layer, (p.r * 2.0 * mm * 10.0).round() as i64)).or_default().push(i as u32),
                _ if p.closed && p.pts.len() >= 3 => {
                    let e = areas.entry(p.layer).or_default();
                    e.0 += crate::cad::area(&p.pts) * mm * mm;
                    e.1.push(i as u32);
                }
                _ => {
                    let e = lines.entry(p.layer).or_default();
                    e.0 += p.len * mm;
                    e.1.push(i as u32);
                }
            },
            root => parts.entry(root).or_default().push(i as u32),
        }
    }
    let size = d.size();
    let mut groups: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    for (i, e) in d.inserts.iter().enumerate() {
        if own[i] == i as u32 && show[e.layer as usize] {
            groups.entry(e.name.clone()).or_default().push(i as u32);
        }
    }
    // Every variant of a dynamic block has a number instead of a name: the ones that look the
    // same are one symbol (or a named one, when only one looks like it).
    let mut words: HashMap<u32, Vec<String>> = HashMap::new();
    for x in &d.texts {
        let o = convert::owner_of(&own, x.ins);
        if o != FREE && o != SKIP {
            words.entry(o).or_default().push(x.s.trim().to_string());
        }
    }
    let mut bodies: HashMap<String, Vec<u32>> = HashMap::new();
    let mut looks: Vec<(String, symbols::Look)> = vec![];
    for (name, ids) in &groups {
        let b = symbols::body(d, parts.get(&ids[0]).map_or(&[], |v| v.as_slice()));
        looks.push((name.clone(), symbols::Look::new(d, &b, words.get(&ids[0]).cloned().unwrap_or_default())));
        bodies.insert(name.clone(), b);
    }
    let mut kept: Vec<usize> = vec![];
    for i in 0..looks.len() {
        let (name, look) = &looks[i];
        if !name.starts_with('*') || look.strokes() == 0 {
            continue;
        }
        let named: Vec<&String> = if look.strokes() >= 5 { looks.iter().filter(|o| !o.0.starts_with('*') && o.1.same(look)).map(|o| &o.0).collect() } else { vec![] };
        let into = match named[..] {
            [one] => Some(one),
            _ => kept.iter().map(|k| &looks[*k]).find(|o| o.1.same(look)).map(|o| &o.0),
        };
        match into.cloned() {
            Some(to) => {
                let ids = groups.remove(name).unwrap_or_default();
                groups.entry(to).or_default().extend(ids);
            }
            None => kept.push(i),
        }
    }
    let mut unnamed = 0;
    for (name, ids) in groups {
        let pic = bodies.get(&name).map(|b| symbols::picture(d, b)).unwrap_or_default();
        let mut prims = vec![];
        let mut spots = vec![];
        for &i in &ids {
            let e = &d.inserts[i as usize];
            let mine = parts.get(&i).map(|v| v.as_slice()).unwrap_or(&[]);
            // box along the symbol's own axes
            let (s, c) = e.rot.sin_cos();
            let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
            for q in mine.iter().flat_map(|k| d.prims[*k as usize].pts.iter()) {
                let v = [q[0] - e.p[0], q[1] - e.p[1]];
                let v = [v[0] * c + v[1] * s, -v[0] * s + v[1] * c];
                lo = [lo[0].min(v[0]), lo[1].min(v[1])];
                hi = [hi[0].max(v[0]), hi[1].max(v[1])];
            }
            if lo[0] > hi[0] {
                (lo, hi) = ([0.0; 2], [0.0; 2]);
            }
            let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
            let m = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
            // the insertion point, unless the block is drawn beside it
            let m = if m[0].hypot(m[1]) < w.max(h) * 0.12 { [0.0, 0.0] } else { m };
            let p = [e.p[0] + m[0] * c - m[1] * s, e.p[1] + m[0] * s + m[1] * c];
            spots.push(Spot { p: [p[0] * mm, p[1] * mm], rot: e.rot, w: w * mm, h: h * mm });
            prims.extend_from_slice(mine);
        }
        let first = &d.inserts[ids[0] as usize];
        let layer = lname(first.layer);
        let one = spots.iter().all(|s| (s.w - spots[0].w).abs() <= spots[0].w * 0.02 && (s.h - spots[0].h).abs() <= spots[0].h * 0.02);
        let fits = (30.0..=20_000.0).contains(&spots[0].w.max(spots[0].h));
        let wide = (first.hi[0] - first.lo[0]) > size[0] * 0.7 && (first.hi[1] - first.lo[1]) > size[1] * 0.7;
        let noise = wide || convert::is_frame_name(&name) || layer_role(&name) == LayerRole::Note;
        let shown = if name.starts_with('*') {
            unnamed += 1;
            format!("{} {}", t("이름 없는 블록", "Unnamed block"), unnamed)
        } else {
            name.clone()
        };
        items.push(Item {
            src: Src::Symbol,
            key: format!("symbol|{name}"),
            target: convert::suggest(&name, &layer, false),
            name: shown,
            layer,
            spec: if real && one && fits { size_text(spots[0].w, spots[0].h) } else { String::new() },
            unit: "EA",
            qty: ids.len() as f64,
            prims,
            spots,
            noise,
            pic,
        });
    }
    for ((layer, d10), ids) in circles {
        let ly = lname(layer);
        let dia = d10 as f64 / 10.0;
        let target = convert::suggest("", &ly, false).filter(|x| matches!(x, Target::Sprinkler | Target::Column | Target::Terminal(_)));
        if ids.len() < 2 && target.is_none() {
            continue;
        }
        let spots = ids.iter().filter_map(|i| d.prims[*i as usize].center).map(|c| Spot { p: [c[0] * mm, c[1] * mm], rot: 0.0, w: dia, h: dia }).collect();
        items.push(Item {
            src: Src::Circle,
            key: format!("circle|{ly}|{dia}"),
            name: ly.clone(),
            layer: ly,
            spec: format!("Ø{}", if dia >= 10.0 { format!("{:.0}", dia) } else { format!("{dia}") }),
            unit: "EA",
            qty: ids.len() as f64,
            prims: ids,
            spots,
            noise: role[layer as usize] == LayerRole::Note,
            pic: Default::default(),
            target,
        });
    }
    for (layer, (len, ids)) in lines {
        let ly = lname(layer);
        items.push(Item {
            src: Src::Line,
            key: format!("line|{ly}"),
            target: convert::suggest("", &ly, true),
            name: ly.clone(),
            layer: ly,
            spec: String::new(),
            unit: "m",
            qty: len / 1000.0,
            prims: ids,
            spots: vec![],
            noise: role[layer as usize] == LayerRole::Note,
            pic: Default::default(),
        });
    }
    for (layer, (a, ids)) in areas {
        let ly = lname(layer);
        // a closed outline of a column, a diffuser...: its own box
        let mut spots = vec![];
        for i in &ids {
            let (lo, hi) = crate::cad::bounds(&d.prims[*i as usize].pts);
            spots.push(Spot { p: [(lo[0] + hi[0]) * 0.5 * mm, (lo[1] + hi[1]) * 0.5 * mm], rot: 0.0, w: (hi[0] - lo[0]) * mm, h: (hi[1] - lo[1]) * mm });
        }
        let target = match role[layer as usize] {
            LayerRole::Column => Some(Target::Column),
            // a run drawn as closed outlines
            LayerRole::Duct | LayerRole::Tray => convert::suggest("", &ly, true),
            _ => None,
        };
        items.push(Item {
            src: Src::Area,
            key: format!("area|{ly}"),
            name: ly.clone(),
            layer: ly,
            spec: format!("{} {}", ids.len(), t("곳", "shapes")),
            unit: "m²",
            qty: a / 1.0e6,
            prims: ids,
            spots,
            noise: role[layer as usize] == LayerRole::Note,
            pic: Default::default(),
            target,
        });
    }
    // writing in title blocks and dimensions names nothing; writing in a symbol is counted with it
    let mut quiet = vec![false; d.inserts.len()];
    for (i, e) in d.inserts.iter().enumerate() {
        let up = e.parent != NO_INS && quiet[e.parent as usize];
        quiet[i] = up || own[i] != FREE || convert::is_frame_name(&e.name) || layer_role(&e.name) == LayerRole::Note;
    }
    let mut labels: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, x) in d.texts.iter().enumerate() {
        let s = x.s.trim();
        let n = s.chars().count();
        if !show[x.layer as usize] || (x.ins != NO_INS && quiet[x.ins as usize]) {
            continue;
        }
        if (1..=24).contains(&n) && s.chars().any(|c| c.is_alphabetic()) && role[x.layer as usize] != LayerRole::Note {
            labels.entry(s.to_string()).or_default().push(i);
        }
    }
    for (s, ids) in labels {
        if ids.len() < 2 {
            continue;
        }
        let spots = ids.iter().map(|i| &d.texts[*i]).map(|x| Spot { p: [x.p[0] * mm, x.p[1] * mm], rot: x.rot, w: x.h * mm * s.chars().count() as f64 * 0.7, h: x.h * mm }).collect();
        items.push(Item {
            src: Src::Label,
            key: format!("label|{s}"),
            noise: crate::cad::is_measure(&s),
            name: s,
            layer: lname(d.texts[ids[0]].layer),
            spec: String::new(),
            unit: "EA",
            qty: ids.len() as f64,
            prims: vec![],
            spots,
            target: None,
            pic: Default::default(),
        });
    }
    items.sort_by(|a, b| a.noise.cmp(&b.noise).then(a.target.is_none().cmp(&b.target.is_none())).then(a.src.cmp(&b.src)).then(b.qty.total_cmp(&a.qty)));
    let (mut wall_layers, guess) = convert::wall_layers(d, mm, &own);
    for (w, s) in wall_layers.iter_mut().zip(&show) {
        *w &= *s;
    }
    let rooms = convert::room_names(d, mm);
    Scan { items, own, mm, wall_layers, guess, rooms }
}

impl Scan {
    /// Places where a line may be interrupted by a symbol: (centre, radius).
    fn gaps(&self) -> Vec<(V, f64)> {
        self.items.iter().filter(|i| matches!(i.src, Src::Symbol | Src::Circle) && !i.noise).flat_map(|i| i.spots.iter()).filter(|s| s.w.max(s.h) > 5.0 && s.w.max(s.h) < 3000.0).map(|s| (s.p, s.w.max(s.h) * 0.5)).collect()
    }

    pub fn runs(&self, d: &CadDrawing, it: &Item, to: Target) -> convert::Runs {
        convert::runs(d, self.mm, &it.prims, &self.gaps(), to)
    }
}

/// The usual size of a run when the drawing does not say.
pub fn default_sizes(dflt: &crate::app::Defaults, to: Target) -> Sizes {
    match to {
        Target::Duct(_) => Sizes { w: dflt.duct_w, h: dflt.duct_h, z: dflt.duct_z },
        Target::Pipe(_) => Sizes { w: dflt.pipe_dia, h: 0.0, z: dflt.pipe_z },
        Target::Tray => Sizes { w: dflt.tray_w, h: dflt.tray_h, z: dflt.tray_z },
        _ => Sizes { w: dflt.wall_type.thickness(), h: 0.0, z: 0.0 },
    }
}

/// Turn one item into model elements. Returns what was added and a note, if any.
pub fn convert_item(proj: &mut Project, u: &Underlay, d: &CadDrawing, sc: &Scan, it: &Item, to: Target, dflt: &crate::app::Defaults) -> (Added, Option<String>) {
    let level = u.level;
    if Target::LINES.contains(&to) {
        let r = sc.runs(d, it, to);
        if r.too_many {
            return (Added::default(), Some(format!("{}: {}", it.name, t("선이 너무 많아 변환하지 않았습니다.", "too many lines to convert."))));
        }
        let a = convert::add_runs(proj, level, u, &r.runs, to, default_sizes(dflt, to));
        return (a, None);
    }
    (convert::add_spots(proj, level, u, d, &it.spots, to, dflt), None)
}

/// What building the model from a drawing did.
#[derive(Clone, Debug, Default)]
pub struct Built {
    /// new elements per category
    pub made: Vec<(Cat, usize)>,
    /// already in the model
    pub skipped: usize,
    pub notes: Vec<String>,
    /// categories that were looked for
    pub cats: Vec<Cat>,
}

impl Built {
    pub(crate) fn count(&mut self, c: Cat, n: usize) {
        match self.made.iter_mut().find(|x| x.0 == c) {
            Some(x) => x.1 += n,
            None => self.made.push((c, n)),
        }
    }
}

/// Build the model from a scanned drawing. `on` tells which parts to build ("walls",
/// "openings", "rooms" or an item's key), `target` what an item becomes.
pub fn build_model(proj: &mut Project, u: &Underlay, d: &CadDrawing, sc: &Scan, found: &walls::Found, on: &dyn Fn(&str) -> bool, target: &dyn Fn(&Item) -> Option<Target>, dflt: &crate::app::Defaults) -> Built {
    let mut b = Built::default();
    if on("walls") && !found.walls.is_empty() {
        let a = convert::add_walls(proj, u.level, u, found, on("openings"));
        b.count(Cat::Wall, a.walls);
        b.count(Cat::Door, a.doors);
        b.count(Cat::Window, a.windows);
        b.skipped += a.skipped;
        b.cats.extend([Cat::Wall, Cat::Door, Cat::Window]);
    }
    let new_walls = on("walls") && !found.walls.is_empty();
    if on("rooms") && (new_walls || !sc.rooms.is_empty()) {
        let a = convert::add_rooms(proj, u.level, u, &sc.rooms, found.single, new_walls);
        b.count(Cat::Room, a.rooms);
        b.skipped += a.skipped;
        b.cats.push(Cat::Room);
    }
    for it in &sc.items {
        let Some(to) = target(it).filter(|_| on(&it.key)) else { continue };
        let (a, note) = convert_item(proj, u, d, sc, it, to, dflt);
        b.count(to.cat(), a.other);
        b.skipped += a.skipped;
        b.notes.extend(note);
        b.cats.push(to.cat());
    }
    b
}

// ---------------------------------------------------------------------------
// window
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct CadQtyUi {
    pub open: bool,
    /// 0 = make the model, 1 = count quantities
    pub tab: usize,
    /// linked drawing (index into `Project::underlays`)
    pub which: usize,
    /// what the scan below was made from
    stamp: String,
    pub drawing: Option<Arc<CadDrawing>>,
    pub scan: Scan,
    pub err: Option<String>,
    pub found: walls::Found,
    /// rooms between those walls, for the list and the preview
    pub rooms: Vec<convert::RoomSpot>,
    /// layers the walls are on, as chosen
    layers: Vec<bool>,
    /// thickness of walls drawn as one line (mm), 0 = the wall tool's
    pub single_t: f32,
    /// targets the person chose, by item key
    targets: HashMap<String, Option<Target>>,
    /// things left out of "make the model", by item key ("walls", "openings", "rooms" too)
    off: Vec<String>,
    pub no_preview: bool,
    /// the model has just been built: the preview would only cover it
    pub built: bool,
    pub pick: Option<usize>,
    kind: Option<Src>,
    search: String,
    noise: bool,
    at: usize,
    item: String,
    spec: String,
    pub msg: String,
}

impl CadQtyUi {
    pub fn target(&self, it: &Item) -> Option<Target> {
        self.targets.get(&it.key).copied().unwrap_or(it.target)
    }
    /// Show only names with this in them.
    pub fn search_for(&mut self, s: &str) {
        self.search = s.into();
    }
    /// Is what was found drawn over the plan?
    pub fn preview(&self) -> bool {
        !self.no_preview && !self.built
    }
    fn is_on(&self, key: &str) -> bool {
        !self.off.iter().any(|k| k == key)
    }
    fn set_on(&mut self, key: &str, on: bool) {
        self.built = false;
        self.off.retain(|k| k != key);
        if !on {
            self.off.push(key.to_string());
        }
    }
    /// Walls on the chosen layers, and the rooms between them.
    fn find_walls(&mut self, d: &CadDrawing, u: &Underlay) {
        self.built = false;
        self.found =convert::find_walls(d, u.unit_mm, &self.scan.own, &self.layers, self.single_t as f64);
        // rooms are boxes along the axes: none in a drawing that is turned
        self.rooms = if (u.rot_deg / 90.0 - (u.rot_deg / 90.0).round()).abs() < 1e-6 { convert::found_rooms(&self.found, &self.scan.rooms) } else { vec![] };
    }
}

/// What an item looks like in the drawing: the symbol itself, or a sign for its kind.
fn draw_look(p: &Painter, r: Rect, it: &Item, col: Color32) {
    let s = Stroke::new(1.0, col);
    let c = r.center();
    match it.src {
        Src::Symbol => {
            let z = vec2(it.pic.size[0], it.pic.size[1]);
            let k = (r.width() / z.x.max(0.02)).min(r.height() / z.y.max(0.02));
            let o = c - z * k * 0.5;
            for [a, b] in &it.pic.lines {
                p.line_segment([o + vec2(a[0], a[1]) * k, o + vec2(b[0], b[1]) * k], s);
            }
        }
        Src::Circle => {
            p.circle_stroke(c, r.height() * 0.36, s);
        }
        Src::Line => {
            p.line_segment([egui::pos2(r.left() + 4.0, c.y), egui::pos2(r.right() - 4.0, c.y)], Stroke::new(1.6, col));
        }
        Src::Area => {
            let b = Rect::from_center_size(c, vec2(r.height() * 1.1, r.height() * 0.72));
            p.rect(b, 0.0, col.gamma_multiply(0.16), s, egui::StrokeKind::Inside);
        }
        Src::Label => {
            p.text(c, egui::Align2::CENTER_CENTER, t("가", "Aa"), theme::font(13.0), col);
        }
    }
}

fn count_text(n: usize, ko: &str, en: &str) -> String {
    if crate::i18n::is_english() {
        format!("{n} {en}")
    } else {
        format!("{ko} {n}개")
    }
}

impl App {
    /// Open the window for the linked drawing of the current level (or any).
    pub fn open_cad_qty(&mut self, tab: usize) {
        let lvl = self.level();
        if let Some(i) = self.proj.underlays.iter().position(|u| u.level == lvl && u.visible).or_else(|| (!self.proj.underlays.is_empty()).then_some(0)) {
            self.cadqty.which = i;
        }
        self.cadqty.open = true;
        self.cadqty.built = false;
        self.cadqty.tab = tab;
        self.cadqty.msg.clear();
        self.cad_qty_refresh();
    }

    /// Count again when the drawing, its unit or its layers changed.
    pub fn cad_qty_refresh(&mut self) {
        let Some(u) = self.proj.underlays.get(self.cadqty.which).or_else(|| self.proj.underlays.first()).cloned() else {
            self.cadqty.drawing = None;
            self.cadqty.scan = Scan::default();
            self.cadqty.found = Default::default();
            self.cadqty.rooms.clear();
            self.cadqty.stamp.clear();
            return;
        };
        self.cadqty.which = self.cadqty.which.min(self.proj.underlays.len() - 1);
        let stamp = format!("{}|{}|{}|{:?}|{}", u.path, u.unit_mm, u.rot_deg, u.hidden_layers, crate::i18n::is_english());
        if stamp == self.cadqty.stamp && self.cadqty.err.is_none() {
            return;
        }
        let same_file = self.cadqty.stamp.split('|').next() == Some(u.path.as_str());
        let r = self.cad.drawing(&u.path);
        let ui = &mut self.cadqty;
        ui.stamp = stamp;
        ui.pick = None;
        if !same_file {
            ui.targets.clear();
            ui.off.clear();
        }
        if ui.single_t <= 0.0 {
            ui.single_t = self.defaults.wall_type.thickness();
        }
        match r {
            Ok(d) => {
                ui.err = None;
                ui.scan = scan(&d, u.unit_mm, &u.hidden_layers);
                ui.layers = ui.scan.wall_layers.clone();
                ui.find_walls(&d, &u);
                // lines that only look like walls: the person decides
                if !same_file && ui.scan.guess && ui.found.holes.is_empty() && ui.scan.rooms.is_empty() {
                    ui.off.push("walls".into());
                }
                ui.drawing = Some(d);
            }
            Err(e) => {
                ui.err = Some(e);
                ui.drawing = None;
                ui.scan = Scan::default();
                ui.found = Default::default();
                ui.rooms.clear();
            }
        }
    }

    /// Build the model from the linked drawing: everything that is ticked in the window.
    pub fn cad_to_model(&mut self) {
        let Some(u) = self.proj.underlays.get(self.cadqty.which).cloned() else { return };
        let Some(d) = self.cadqty.drawing.clone() else { return };
        let before = crate::model::UndoEntry::Elements(self.proj.elements.clone(), self.proj.next_id);
        let ui = &self.cadqty;
        let b = build_model(&mut self.proj, &u, &d, &ui.scan, &ui.found, &|k| ui.is_on(k), &|it| ui.target(it), &self.defaults);
        self.cadqty.built = b.skipped > 0 || b.made.iter().any(|a| a.1 > 0);
        self.after_convert(&u, b, before);
    }

    /// Turn only the picked item into the model.
    pub fn cad_item_to_model(&mut self, i: usize) {
        let Some(u) = self.proj.underlays.get(self.cadqty.which).cloned() else { return };
        let Some(d) = self.cadqty.drawing.clone() else { return };
        let Some(it) = self.cadqty.scan.items.get(i).cloned() else { return };
        let Some(to) = self.cadqty.target(&it) else { return };
        let before = crate::model::UndoEntry::Elements(self.proj.elements.clone(), self.proj.next_id);
        let (a, note) = convert_item(&mut self.proj, &u, &d, &self.cadqty.scan, &it, to, &self.defaults);
        self.after_convert(&u, Built { made: vec![(to.cat(), a.other)], skipped: a.skipped, notes: note.into_iter().collect(), cats: vec![to.cat()] }, before);
    }

    fn after_convert(&mut self, u: &Underlay, b: Built, before: crate::model::UndoEntry) {
        let made: usize = b.made.iter().map(|a| a.1).sum();
        // nothing changed: the undo and redo lists stay as they are (undo-9)
        if made > 0 {
            self.push_entry(before);
        }
        self.changed();
        // show what was made, on the level it was made on
        if self.level() != u.level {
            if let Some(v) = self.proj.views.iter().position(|v| v.level == u.level && !v.ceiling) {
                self.cur_view = v;
            }
        }
        let vi = self.cur_view;
        self.proj.views[vi].hidden.retain(|c| !b.cats.contains(c));
        self.cam3d_init = false;
        let list = b.made.iter().filter(|a| a.1 > 0).map(|a| format!("{} {}", a.0.name(), a.1)).collect::<Vec<_>>().join(" · ");
        let mut msg = if made > 0 {
            format!("{} {}", t("모델로 만들었습니다:", "Built in the model:"), list)
        } else {
            t("새로 만들 것이 없습니다.", "Nothing new to build.").to_string()
        };
        if b.skipped > 0 {
            msg += &format!(" ({} {})", t("이미 있어 건너뜀", "already there, skipped:"), b.skipped);
        }
        for n in b.notes {
            msg += &format!(" {n}");
        }
        if made > 0 {
            msg += t(" · Ctrl+Z로 되돌리기", " · Ctrl+Z to undo");
        }
        self.cadqty.msg = msg.clone();
        self.status = msg;
    }

    /// Put an item into the BOM, or take it out.
    pub fn cad_qty_toggle(&mut self, i: usize, on: bool) {
        let Some(it) = self.cadqty.scan.items.get(i) else { return };
        let which = self.cadqty.which;
        let Some(u) = self.proj.underlays.get(which) else { return };
        if on && self.proj.pending_quantity(which, &it.key) { return; }
        let saved = self.cad_qty_saved(it);
        if !on && saved.is_some_and(|k| self.proj.protects_hold(&self.proj.cad_qty[k])) { return; }
        let collision = u.qty_source_id.is_some_and(|id| id == 0 ||
            self.proj.underlays.iter().filter(|other| other.qty_source_id == Some(id)).count() > 1);
        let track = collision || self.follows_resolution(which, &it.key);
        let edit = track.then(|| QuantityEdit::begin(&self.proj, saved.unwrap_or(self.proj.cad_qty.len()), Some(which)));
        match (saved, on) {
            (None, true) => {
                let (from, level) = (u.name.clone(), u.level);
                self.proj.bind_old_quantities(&from, level);
                let qty_source_id = Some(self.proj.drawing_id(which));
                self.proj.cad_qty.push(CadQty {
                    key: it.key.clone(), item: it.name.clone(), spec: it.spec.clone(),
                    unit: it.unit.into(), qty: (it.qty * 100.0).round() / 100.0, from, level, qty_source_id,
                });
            }
            (Some(k), false) => {
                self.proj.cad_qty.remove(k);
            }
            _ => return,
        }
        if let Some(edit) = edit { self.push_entry(edit.finish(&self.proj, on, saved)); }
        self.dirty = true;
        self.changed();
    }

    pub(crate) fn cad_qty_saved(&self, it: &Item) -> Option<usize> {
        let u = self.proj.underlays.get(self.cadqty.which)?;
        self.proj.cad_qty.iter().position(|q| q.key == it.key && q.level == u.level && match q.qty_source_id {
            Some(0) => false,
            Some(id) => u.qty_source_id == Some(id) && !self.proj.disconnected(q),
            None => q.from == u.name && self.proj.single_drawing(&u.name, u.level) == Some(self.cadqty.which),
        })
    }

    /// Look at the next place of the picked item.
    fn cad_qty_goto(&mut self, i: usize) {
        let Some(u) = self.proj.underlays.get(self.cadqty.which).cloned() else { return };
        let Some(it) = self.cadqty.scan.items.get(i) else { return };
        let k = 1.0 / u.unit_mm;
        let (p, w) = if let Some(s) = it.spots.get(self.cadqty.at % it.spots.len().max(1)) {
            (u.to_world([s.p[0] * k, s.p[1] * k]), s.w.max(s.h).max(600.0))
        } else if let (Some(d), Some(q)) = (&self.cadqty.drawing, it.prims.get(self.cadqty.at % it.prims.len().max(1))) {
            let (lo, hi) = crate::cad::bounds(&d.prims[*q as usize].pts);
            (u.to_world([(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5]), (dist(lo, hi) * u.unit_mm).max(1500.0))
        } else {
            return;
        };
        self.cadqty.at += 1;
        self.plan_cam.center = p;
        let r = self.plan_rect;
        if r.is_positive() {
            let want = r.width().min(r.height()) / (w as f32 * 8.0);
            self.plan_cam.scale = self.plan_cam.scale.max(want.clamp(0.0005, 2.0));
        }
        self.plan_cam_init = true;
    }

    /// What the window is about, drawn over the plan.
    pub fn draw_cad_qty(&self, painter: &Painter, rect: Rect) {
        let ui = &self.cadqty;
        if !ui.open {
            return;
        }
        let Some(u) = self.proj.underlays.get(ui.which).filter(|u| u.level == self.level()) else { return };
        let Some(d) = &ui.drawing else { return };
        let at = |q: V| self.plan_cam.w2s(rect, u.to_world([q[0] / u.unit_mm, q[1] / u.unit_mm]));
        let px = self.plan_cam.scale;
        let shown = |a: Pos2, b: Pos2| Rect::from_two_pos(a, b).expand(60.0).intersects(rect);
        if ui.tab == 0 {
            if !ui.preview() {
                return;
            }
            let wall = Color32::from_rgb(0xE8, 0x7A, 0x10);
            if ui.is_on("walls") {
                for w in &ui.found.walls {
                    let (a, b) = (at(w.a), at(w.b));
                    if shown(a, b) {
                        painter.line_segment([a, b], Stroke::new((w.t as f32 * px).clamp(2.0, 60.0), wall.gamma_multiply(0.42)));
                    }
                }
                if ui.is_on("openings") {
                    for h in &ui.found.holes {
                        let w = &ui.found.walls[h.wall];
                        let l = dist(w.a, w.b).max(1.0);
                        let q = |s: f64| at([w.a[0] + (w.b[0] - w.a[0]) * s / l, w.a[1] + (w.b[1] - w.a[1]) * s / l]);
                        let (a, b) = (q(h.d - h.w * 0.5), q(h.d + h.w * 0.5));
                        let c = if h.kind == walls::Opening::Door { Color32::from_rgb(0x1E, 0x9A, 0x4A) } else { Color32::from_rgb(0x1E, 0x7A, 0xD8) };
                        if shown(a, b) {
                            painter.line_segment([a, b], Stroke::new((w.t as f32 * px).clamp(3.0, 60.0), c.gamma_multiply(0.85)));
                        }
                    }
                }
            }
            if ui.is_on("rooms") {
                let col = Color32::from_rgb(0x8A, 0x3A, 0xC8);
                for r in &ui.rooms {
                    let b = Rect::from_two_pos(at(r.lo), at(r.hi)).shrink(2.0);
                    if !b.intersects(rect) {
                        continue;
                    }
                    painter.rect(b, 0.0, col.gamma_multiply(0.10), Stroke::new(1.0, col.gamma_multiply(0.55)), egui::StrokeKind::Inside);
                    let area = (r.hi[0] - r.lo[0]) * (r.hi[1] - r.lo[1]) / 1.0e6;
                    // name and area, or the area alone in a small room
                    let area = format!("{area:.1} m²");
                    for s in [format!("{} {area}", r.name.as_deref().unwrap_or(t("방", "Room"))), area] {
                        let g = painter.layout_no_wrap(s, theme::font(11.0), col);
                        if g.size().x + 8.0 < b.width() && g.size().y + 6.0 < b.height() {
                            // in the lower corner: the middle is where the drawing has its own name
                            painter.galley(egui::pos2(b.left() + 4.0, b.bottom() - g.size().y - 3.0), g, col);
                            break;
                        }
                    }
                }
            }
            for it in ui.scan.items.iter().filter(|i| ui.target(i).is_some() && ui.is_on(&i.key)) {
                self.mark_item(painter, rect, u, d, it, Color32::from_rgb(0xD8, 0x2A, 0x8A));
            }
        } else if let Some(it) = ui.pick.and_then(|i| ui.scan.items.get(i)) {
            self.mark_item(painter, rect, u, d, it, Color32::from_rgb(0xF0, 0x6A, 0x00));
        }
    }

    fn mark_item(&self, painter: &Painter, rect: Rect, u: &Underlay, d: &CadDrawing, it: &Item, col: Color32) {
        let at = |q: V| self.plan_cam.w2s(rect, u.to_world(q));
        for i in it.prims.iter().take(40_000) {
            let p = &d.prims[*i as usize];
            let (lo, hi) = crate::cad::bounds(&p.pts);
            if !Rect::from_two_pos(at(lo), at(hi)).expand(4.0).intersects(rect) {
                continue;
            }
            let mut v: Vec<Pos2> = p.pts.iter().map(|q| at(*q)).collect();
            if p.closed {
                v.push(v[0]);
            }
            painter.add(Shape::line(v, Stroke::new(2.2, col)));
        }
        if it.src != Src::Line && it.src != Src::Area {
            for s in &it.spots {
                let c = at([s.p[0] / u.unit_mm, s.p[1] / u.unit_mm]);
                if rect.expand(10.0).contains(c) {
                    let r = (s.w.max(s.h) as f32 * 0.5 * self.plan_cam.scale + 4.0).clamp(6.0, 200.0);
                    painter.circle_stroke(c, r, Stroke::new(1.4, col));
                }
            }
        }
    }

    pub fn cad_qty_window(&mut self, ctx: &egui::Context) {
        if !self.cadqty.open {
            return;
        }
        self.cad_qty_refresh();
        enum Act {
            Link,
            Build,
            BuildOne(usize),
            Toggle(usize, bool),
            Resolve(usize, bool),
            Goto(usize),
            Walls,
            Rename(usize),
            Bom,
            Csv,
            Draw(usize),
        }
        let mut act: Option<Act> = None;
        let mut open = true;
        let names: Vec<String> = self.proj.underlays.iter().enumerate().map(|(i, u)| {
            let mut label = format!("{} · {}", u.label(), self.proj.level_name(u.level));
            if self.proj.single_drawing(&u.name, u.level).is_none() {
                label.push_str(&format!(" #{}", i + 1));
            }
            label
        }).collect();
        let unassigned: Vec<_> = self.proj.cad_qty.iter().enumerate().filter(|(_, q)| self.proj.needs_decision(q)).map(|(at, q)| {
            let state = if self.proj.quantity_on_hold(q) {
                t("확정 항목과 겹쳐 합계 보류", "On hold: overlaps a checked item")
            } else if self.proj.disconnected(q) {
                t("연결 없음·ID 중복 / BOM 포함", "Missing or duplicate link / In BOM")
            } else {
                t("BOM 포함", "In BOM")
            };
            let state = match q.qty_source_id.filter(|_| self.proj.disconnected(q)) {
                Some(id) => format!("{} #{}", state, id),
                None => state.to_string(),
            };
            let detail = format!("[{}] {} · {} · {} · {} {} · {} {}", state, self.proj.level_name(q.level), q.from, q.key, q.item, q.spec, q.qty, q.unit);
            let candidate = self.transfer_item(q).map(|i| (names[self.cadqty.which].clone(), format!("{:.2} {}", i.qty, i.unit)));
            (at, detail, candidate, self.proj.protects_hold(q))
        }).collect();
        let blocked: Vec<_> = self.cadqty.scan.items.iter().map(|i| {
            !unassigned.is_empty() && self.cad_qty_saved(i).map_or_else(
                || self.proj.pending_quantity(self.cadqty.which, &i.key),
                |k| self.proj.protects_hold(&self.proj.cad_qty[k]),
            )
        }).collect();
        // Saved amounts can differ from a new scan, particularly after a transfer.
        let saved: Vec<Option<(String, String, f64)>> = self.cadqty.scan.items.iter().map(|i| self.cad_qty_saved(i).map(|k| (self.proj.cad_qty[k].item.clone(), self.proj.cad_qty[k].spec.clone(), self.proj.cad_qty[k].qty))).collect();
        let n_saved = self.proj.cad_qty.iter().filter(|q| !q.key.starts_with(crate::nwqty::NWD) && !self.proj.quantity_on_hold(q)).count();
        let screen = ctx.screen_rect();
        let mut marks: Vec<(&'static str, Rect)> = vec![];
        let at = self.beside_plan(616.0);
        let st = &mut self.cadqty;
        egui::Window::new(t("도면 물량 · 모델 만들기", "Drawing quantities · build model"))
            .id(egui::Id::new("cad_qty"))
            .open(&mut open)
            .default_pos(at)
            .default_width(600.0)
            .default_height((screen.height() - 320.0).clamp(300.0, 620.0))
            .show(ctx, |ui| {
                if !unassigned.is_empty() {
                    ui.label(RichText::new(t("배치 미확정 · 저장된 배치 ID로 구분할 수 없습니다.", "Unassigned · no unique saved placement ID.")).strong());
                    ui.label(t("아래 도면을 골라 기존값을 이전하거나 해제하세요. 같은 항목의 새 체크는 잠깁니다.", "Select a drawing below to transfer the saved value, or remove it. New checks are blocked."));
                    egui::ScrollArea::vertical().id_salt("legacy_qty").max_height(132.0).show(ui, |ui| {
                        for (at, detail, candidate, protected) in &unassigned {
                            ui.label(detail);
                            ui.horizontal_wrapped(|ui| {
                                if let Some((name, measured)) = candidate {
                                    ui.label(format!("{} · {} {}", name, t("실측", "Measured"), measured));
                                    if ui.button(t("기존값 이전", "Transfer saved value")).clicked() {
                                        act = Some(Act::Resolve(*at, true));
                                    }
                                } else {
                                    ui.label(t("같은 층·도면명·항목·단위의 미선택 배치만 이전 가능", "Choose an unchecked match on this floor (file name, key and unit)."));
                                }
                                if *protected {
                                    ui.label(t("보류 항목부터 처리", "Resolve held row first"));
                                } else if ui.button(t("기존값 해제", "Remove saved value")).clicked() {
                                    act = Some(Act::Resolve(*at, false));
                                }
                            });
                        }
                    });
                    ui.separator();
                }
                if names.is_empty() {
                    ui.label(t("먼저 DWG/DXF 도면을 링크해 주세요. 도면의 벽·문·창·덕트·기구를 읽어 모델과 물량으로 바꿉니다.", "Link a DWG/DXF drawing first. Its walls, doors, windows, ducts and fixtures are read and turned into a model and quantities."));
                    if crate::aibom::icon_button(ui, Icon::LinkCad, true, t("CAD 도면 링크...", "Link CAD drawing..."), true, vec2(0.0, 28.0)).clicked() {
                        act = Some(Act::Link);
                    }
                    return;
                }
                ui.horizontal(|ui| {
                    ui.label(t("도면", "Drawing"));
                    egui::ComboBox::from_id_salt("cadqty_pick").selected_text(names.get(st.which).cloned().unwrap_or_default()).width(300.0).show_ui(ui, |ui| {
                        for (i, n) in names.iter().enumerate() {
                            if ui.selectable_label(i == st.which, n).clicked() {
                                act = Some(Act::Draw(i));
                            }
                        }
                    });
                    if let Some(d) = &st.drawing {
                        let z = d.size();
                        ui.label(RichText::new(format!("{:.2} × {:.2} m", z[0] * st.scan.mm / 1000.0, z[1] * st.scan.mm / 1000.0)).color(theme::TEXT_DIM));
                    }
                });
                if let Some(e) = &st.err {
                    ui.label(RichText::new(e).color(Color32::from_rgb(0xB0, 0x20, 0x20)));
                    return;
                }
                ui.horizontal(|ui| {
                    let a = ui.selectable_label(st.tab == 0, RichText::new(t("모델로 만들기", "Build the model")).strong());
                    let b = ui.selectable_label(st.tab == 1, RichText::new(t("물량 세기", "Count quantities")).strong());
                    marks.push(("cadqty_tab0", a.rect));
                    marks.push(("cadqty_tab1", b.rect));
                    if a.clicked() {
                        st.tab = 0;
                    }
                    if b.clicked() {
                        st.tab = 1;
                    }
                });
                ui.separator();
                if st.tab == 0 {
                    ui.label(RichText::new(t("도면에서 찾은 것입니다. 만들 것만 켜 두고 누르세요. 평면에 색으로 미리 보입니다.", "Found in the drawing. Keep what you want ticked, then build. The plan shows a coloured preview.")).color(theme::TEXT_DIM));
                    ui.add_space(4.0);
                    let row = |ui: &mut egui::Ui, st: &mut CadQtyUi, key: &str, icon: Icon, text: String, dim: String, some: bool| {
                        ui.horizontal(|ui| {
                            let mut on = st.is_on(key) && some;
                            if ui.add_enabled(some, egui::Checkbox::new(&mut on, "")).changed() {
                                st.set_on(key, on);
                            }
                            let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                            crate::icons::draw(ui.painter(), r, icon, some);
                            ui.label(RichText::new(text).strong());
                            ui.label(RichText::new(dim).color(theme::TEXT_DIM));
                        });
                    };
                    let len: f64 = st.found.walls.iter().map(|w| w.len()).sum::<f64>() / 1000.0 + 0.0;
                    let nd = st.found.holes.iter().filter(|h| h.kind == walls::Opening::Door).count();
                    let nw = st.found.holes.len() - nd;
                    let (n_wall, n_room) = (st.found.walls.len(), st.rooms.len());
                    let room_m2: f64 = st.rooms.iter().map(|r| (r.hi[0] - r.lo[0]) * (r.hi[1] - r.lo[1]) / 1.0e6).sum::<f64>() + 0.0;
                    let named = st.rooms.iter().filter(|r| r.name.is_some()).count();
                    egui::ScrollArea::vertical().id_salt("cadqty_make").max_height((ui.available_height() - 110.0).max(140.0)).auto_shrink([false, true]).show(ui, |ui| {
                        let wl: Vec<String> = st.layers.iter().enumerate().filter(|(_, on)| **on).filter_map(|(i, _)| st.drawing.as_ref().map(|d| d.layers[i].name.clone())).collect();
                        let how = if st.scan.guess && n_wall > 0 { t(" (추정한 레이어 - 미리보기로 확인하세요)", " (guessed layer - check the preview)") } else { "" };
                        row(ui, st, "walls", Icon::Wall, count_text(n_wall, Cat::Wall.name(), "walls"), format!("{:.1} m · {}{}", len, wl.join(", "), how), n_wall > 0);
                        if st.found.single {
                            ui.horizontal(|ui| {
                                ui.add_space(28.0);
                                ui.label(t("한 줄로 그린 벽입니다. 두께", "Walls drawn as one line. Thickness"));
                                if ui.add(egui::DragValue::new(&mut st.single_t).speed(5.0).range(50.0..=600.0).max_decimals(0).suffix(" mm")).changed() {
                                    act = Some(Act::Walls);
                                }
                            });
                        }
                        row(ui, st, "openings", Icon::Door, format!("{} · {}", count_text(nd, Cat::Door.name(), "doors"), count_text(nw, Cat::Window.name(), "windows")), String::new(), nd + nw > 0);
                        let dim = if n_room == 0 { t("벽으로 둘러싸인 곳이 없습니다", "nothing is enclosed by walls").to_string() } else { format!("{room_m2:.1} m² · {} {named}", t("이름이 적힌 곳", "with a name:")) };
                        row(ui, st, "rooms", Icon::Room, count_text(n_room, Cat::Room.name(), "rooms"), dim, n_room > 0);
                        let items: Vec<(String, Target, String, String)> = st
                            .scan
                            .items
                            .iter()
                            .filter_map(|i| {
                                let x = st.target(i)?;
                                // outlines that become things are counted, not measured
                                let n = if i.unit == "EA" || (i.src == Src::Area && Target::PLACES.contains(&x)) { format!("{} EA", i.spots.len()) } else { format!("{:.1} {}", i.qty, i.unit) };
                                Some((i.key.clone(), x, format!("{} · {n}", x.name()), format!("{} ({})", i.name, i.src.name())))
                            })
                            .collect();
                        for (key, to, text, dim) in items {
                            row(ui, st, &key, crate::panels::cat_icon(to.cat()), text, dim, true);
                        }
                        let layers: Vec<(String, bool)> = st.drawing.as_ref().map(|d| d.layers.iter().map(|l| (l.name.clone(), l.on)).collect()).unwrap_or_default();
                        egui::CollapsingHeader::new(t("벽이 그려진 레이어 바꾸기", "Change the wall layers")).id_salt("cadqty_layers").show(ui, |ui| {
                            ui.label(RichText::new(t("벽은 나란한 두 선(두께 5.5~62cm)으로 찾습니다. 벽이 안 잡히면 벽이 그려진 레이어를 골라 주세요.", "Walls are found as two parallel lines 5.5 to 62 cm apart. If none are found, pick the layer they are drawn on.")).small().color(theme::TEXT_DIM));
                            for (i, (n, on)) in layers.iter().enumerate() {
                                if !*on || i >= st.layers.len() {
                                    continue;
                                }
                                if ui.checkbox(&mut st.layers[i], n).changed() {
                                    act = Some(Act::Walls);
                                }
                            }
                        });
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        let any = (st.is_on("walls") && n_wall > 0) || st.scan.items.iter().any(|i| st.target(i).is_some() && st.is_on(&i.key));
                        let b = crate::aibom::icon_button(ui, Icon::CadModel, any, t("모델로 만들기", "Build the model"), true, vec2(150.0, 30.0));
                        marks.push(("cadqty_build", b.rect));
                        if b.clicked() {
                            act = Some(Act::Build);
                        }
                        let mut p = st.preview();
                        if ui.checkbox(&mut p, t("평면에 미리보기", "Preview in the plan")).changed() {
                            st.no_preview = !p;
                            st.built = false;
                        }
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        if ui.selectable_label(st.kind.is_none(), t("전체", "All")).clicked() {
                            st.kind = None;
                        }
                        for s in Src::ALL {
                            let n = st.scan.items.iter().filter(|i| i.src == s && (st.noise || !i.noise)).count();
                            if n > 0 && ui.selectable_label(st.kind == Some(s), format!("{} {}", s.name(), n)).clicked() {
                                st.kind = Some(s);
                            }
                        }
                        ui.checkbox(&mut st.noise, t("치수·도곽도 보기", "Show dimensions, frames"));
                        let r = ui.add(egui::TextEdit::singleline(&mut st.search).hint_text(t("이름 찾기", "Find a name")).desired_width(120.0));
                        marks.push(("cadqty_search", r.rect));
                    });
                    let q = st.search.trim().to_lowercase();
                    let list: Vec<usize> = (0..st.scan.items.len())
                        .filter(|i| {
                            let it = &st.scan.items[*i];
                            (st.noise || !it.noise) && st.kind.map_or(true, |k| k == it.src) && (q.is_empty() || it.name.to_lowercase().contains(&q) || it.layer.to_lowercase().contains(&q))
                        })
                        .collect();
                    let detail = if st.pick.is_some() { 118.0 } else { 40.0 };
                    egui::ScrollArea::vertical().id_salt("cadqty_list").max_height((ui.available_height() - detail - 50.0).max(120.0)).auto_shrink([false, true]).show(ui, |ui| {
                        egui::Grid::new("cadqty_grid").num_columns(7).striped(true).spacing([10.0, 3.0]).show(ui, |ui| {
                            for h in [t("BOM", "BOM"), t("모양", "Looks"), t("종류", "Kind"), t("이름", "Name"), t("규격", "Size"), t("수량", "Quantity"), t("모델로", "In the model")] {
                                ui.label(RichText::new(h).strong().color(Color32::from_rgb(0x1E, 0x3E, 0x70)));
                            }
                            ui.end_row();
                            for (row, &i) in list.iter().take(400).enumerate() {
                                let it = &st.scan.items[i];
                                let mine = saved.get(i).and_then(|s| s.as_ref());
                                let mut on = mine.is_some();
                                let c = ui.add_enabled(!blocked[i], egui::Checkbox::new(&mut on, ""))
                                    .on_disabled_hover_text(t("배치 미확정 항목부터 처리하세요.", "Resolve the unassigned items first."))
                                    .on_hover_text(t("켜면 물량표(BOM)에 들어갑니다", "Tick to list it in the BOM"));
                                if row == 0 {
                                    marks.push(("cadqty_first", c.rect));
                                }
                                if c.changed() {
                                    act = Some(Act::Toggle(i, on));
                                }
                                let (pr, _) = ui.allocate_exact_size(vec2(40.0, 24.0), Sense::hover());
                                draw_look(ui.painter(), pr.shrink2(vec2(2.0, 1.0)), it, theme::TEXT);
                                ui.label(RichText::new(it.src.name()).color(theme::TEXT_DIM));
                                let name = mine.map_or(&it.name, |m| &m.0);
                                let short: String = if name.chars().count() > 28 { name.chars().take(27).chain(['…']).collect() } else { name.clone() };
                                let r = ui.selectable_label(st.pick == Some(i), short).on_hover_text(format!("{}\n{}: {}", it.name, t("레이어", "Layer"), it.layer));
                                if row == 0 {
                                    marks.push(("cadqty_first_name", r.rect));
                                }
                                if r.clicked() {
                                    st.pick = Some(i);
                                    st.at = 0;
                                    (st.item, st.spec) = mine.map(|m| (m.0.clone(), m.1.clone())).unwrap_or_else(|| (it.name.clone(), it.spec.clone()));
                                }
                                ui.label(mine.map_or(&it.spec, |m| &m.1));
                                let qty = mine.map_or(it.qty, |m| m.2);
                                let label = if (qty - it.qty).abs() > 0.005 {
                                    format!("BOM {} {} · {} {:.2}", qty, it.unit, t("실측", "Measured"), it.qty)
                                } else if it.unit == "EA" { format!("{:.0} EA", qty) } else { format!("{:.2} {}", qty, it.unit) };
                                ui.label(RichText::new(label).strong());
                                ui.label(RichText::new(st.target(it).map(|x| x.name()).unwrap_or_else(|| "-".into())).color(theme::TEXT_DIM));
                                ui.end_row();
                            }
                        });
                        if list.is_empty() {
                            ui.label(RichText::new(t("해당하는 항목이 없습니다.", "Nothing matches.")).color(theme::TEXT_DIM));
                        } else if list.len() > 400 {
                            ui.label(RichText::new(format!("{} {}", list.len() - 400, t("개 더 있습니다. 이름으로 찾아 보세요.", "more; search by name."))).color(theme::TEXT_DIM));
                        }
                    });
                    ui.separator();
                    if let Some(i) = st.pick.filter(|i| *i < st.scan.items.len()) {
                        let it = st.scan.items[i].clone();
                        ui.horizontal(|ui| {
                        if it.src == Src::Symbol {
                            // the picked symbol, larger
                            let (pr, _) = ui.allocate_exact_size(vec2(62.0, 50.0), Sense::hover());
                            ui.painter().rect(pr, 2.0, Color32::WHITE, Stroke::new(1.0, theme::GRID_LINE), egui::StrokeKind::Inside);
                            draw_look(ui.painter(), pr.shrink(5.0), &it, Color32::from_rgb(0xD0, 0x58, 0x00));
                        }
                        ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(t("품목명", "Item"));
                            let a = ui.add(egui::TextEdit::singleline(&mut st.item).desired_width(190.0));
                            marks.push(("cadqty_item", a.rect));
                            ui.label(t("규격", "Size"));
                            let b = ui.add(egui::TextEdit::singleline(&mut st.spec).desired_width(100.0));
                            if a.changed() || b.changed() {
                                act = Some(Act::Rename(i));
                            }
                            if ui.button(t("찾아가기 →", "Go to →")).on_hover_text(t("누를 때마다 다음 위치를 평면에 보여 줍니다", "Shows the next one in the plan each time")).clicked() {
                                act = Some(Act::Goto(i));
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(t("모델로 바꿀 종류", "Becomes"));
                            let now = st.target(&it);
                            let list: Vec<Target> = match it.src {
                                Src::Line => Target::LINES.to_vec(),
                                Src::Area => [Target::PLACES.to_vec(), Target::LINES.to_vec()].concat(),
                                _ => Target::PLACES.to_vec(),
                            };
                            egui::ComboBox::from_id_salt("cadqty_target").selected_text(now.map(|x| x.name()).unwrap_or_else(|| t("바꾸지 않음", "Nothing").into())).width(200.0).show_ui(ui, |ui| {
                                if ui.selectable_label(now.is_none(), t("바꾸지 않음", "Nothing")).clicked() {
                                    st.targets.insert(it.key.clone(), None);
                                }
                                for x in list {
                                    if ui.selectable_label(now == Some(x), x.name()).clicked() {
                                        st.targets.insert(it.key.clone(), Some(x));
                                    }
                                }
                            });
                            if crate::aibom::icon_button(ui, Icon::CadModel, now.is_some(), t("이것만 모델로", "Build this only"), false, vec2(0.0, 22.0)).clicked() {
                                act = Some(Act::BuildOne(i));
                            }
                        });
                        });
                        });
                    } else {
                        ui.label(RichText::new(t("이름을 누르면 평면에 표시됩니다. BOM 칸을 켜면 물량표에 들어갑니다.", "Click a name to see it in the plan. Tick BOM to list it in the bill of materials.")).color(theme::TEXT_DIM));
                    }
                    ui.horizontal(|ui| {
                        if ui.button(format!("⬇ {}", t("실측 CSV", "Scan CSV"))).on_hover_text(t("선택한 도면의 실측값입니다. 저장한 물량은 물량표에서 내보내세요.", "Raw scan of this drawing. Export the BOM for saved amounts.")).clicked() {
                            act = Some(Act::Csv);
                        }
                        if crate::aibom::icon_button(ui, Icon::Schedule, true, t("물량표(BOM) 열기", "Open the BOM"), false, vec2(0.0, 22.0)).clicked() {
                            act = Some(Act::Bom);
                        }
                        ui.label(RichText::new(format!("{} {}", t("BOM에 넣은 도면 항목", "Drawing items in the BOM:"), n_saved)).color(theme::TEXT_DIM));
                    });
                }
                if !st.msg.is_empty() {
                    ui.add_space(2.0);
                    ui.label(RichText::new(&st.msg).color(Color32::from_rgb(0x1E, 0x7A, 0x3A)));
                }
            });
        for (k, r) in marks {
            self.marks.insert(k, r);
        }
        if !open {
            self.cadqty.open = false;
        }
        match act {
            None => {}
            Some(Act::Link) => self.link_cad(),
            Some(Act::Draw(i)) => {
                self.cadqty.which = i;
                self.cadqty.pick = None;
                self.cadqty.built = false;
                self.cadqty.msg.clear();
                self.cad_qty_refresh();
            }
            Some(Act::Build) => self.cad_to_model(),
            Some(Act::BuildOne(i)) => self.cad_item_to_model(i),
            Some(Act::Resolve(at, transfer)) => self.resolve_quantity(at, transfer),
            Some(Act::Toggle(i, on)) => self.cad_qty_toggle(i, on),
            Some(Act::Goto(i)) => self.cad_qty_goto(i),
            Some(Act::Walls) => {
                if let (Some(d), Some(u)) = (self.cadqty.drawing.clone(), self.proj.underlays.get(self.cadqty.which)) {
                    self.cadqty.find_walls(&d, u);
                }
            }
            Some(Act::Rename(i)) => {
                if saved.get(i).map_or(true, |s| s.is_none()) {
                    self.cad_qty_toggle(i, true);
                }
                let k = self.cadqty.scan.items.get(i).and_then(|it| self.cad_qty_saved(it));
                if let Some(k) = k {
                    let before = self.proj.cad_qty[k].clone();
                    // an item without a name keeps the one from the drawing
                    let name = self.cadqty.item.trim();
                    self.proj.cad_qty[k].item = if name.is_empty() { self.cadqty.scan.items[i].name.clone() } else { name.to_string() };
                    self.proj.cad_qty[k].spec = self.cadqty.spec.trim().to_string();
                    if self.follows_resolution(self.cadqty.which, &before.key) && before != self.proj.cad_qty[k] {
                        let edit = QuantityEdit { rows: vec![RowChange { at: k, current: Some(self.proj.cad_qty[k].clone()), restore: Some(before) }], links: vec![], source: None, released_hold: false };
                        self.push_entry(UndoEntry::Quantity(Box::new(edit)));
                    }
                    self.dirty = true;
                    self.changed();
                }
            }
            Some(Act::Bom) => self.schedule = Some(crate::schedule::Sched::Bom),
            Some(Act::Csv) => {
                let csv = self.cad_qty_csv();
                self.save_file(t("CSV로 내보내기", "Export CSV"), t("도면 물량.csv", "Drawing quantities.csv"), ("CSV", &["csv"]), csv.as_bytes());
            }
        }
    }

    /// Everything counted in the drawing, as a table.
    pub fn cad_qty_csv(&self) -> String {
        let esc = |s: &str| if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() };
        let mut out = String::from("\u{FEFF}");
        out += &[t("종류", "Kind"), t("이름", "Name"), t("레이어", "Layer"), t("규격", "Size"), t("수량", "Quantity"), t("단위", "Unit")].join(",");
        out.push('\n');
        for i in self.cadqty.scan.items.iter().filter(|i| !i.noise) {
            let q = if i.unit == "EA" { format!("{:.0}", i.qty) } else { format!("{:.2}", i.qty) };
            out += &[i.src.name(), &i.name, &i.layer, &i.spec, &q, i.unit].iter().map(|c| esc(c)).collect::<Vec<_>>().join(",");
            out.push('\n');
        }
        out
    }
}

/// Total length of some runs (m).
pub fn run_length(r: &[Run]) -> f64 {
    r.iter().map(|q| dist(q.a, q.b)).sum::<f64>() / 1000.0 + 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prints what is counted in the drawings of a folder (PLANBOM_SAMPLES).
    #[test]
    fn count_samples() {
        let Some(dir) = std::env::var_os("PLANBOM_SAMPLES") else {
            eprintln!("PLANBOM_SAMPLES not set; skipping");
            return;
        };
        let only = std::env::var("PLANBOM_ONLY").unwrap_or_default();
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
        files.sort();
        for p in files {
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            let low = name.to_lowercase();
            if !(low.ends_with(".dwg") || low.ends_with(".dxf")) || !name.contains(&only) {
                continue;
            }
            let Ok(d) = crate::cad::load(&p) else { continue };
            let t0 = std::time::Instant::now();
            let s = scan(&d, d.unit.mm, &[]);
            let t1 = t0.elapsed().as_millis();
            let f = convert::find_walls(&d, d.unit.mm, &s.own, &s.wall_layers, 200.0);
            let t2 = t0.elapsed().as_millis() - t1;
            let rooms = convert::found_rooms(&f, &s.rooms);
            let t3 = t0.elapsed().as_millis() - t1 - t2;
            eprintln!("ROOMS {name}: {} in {t3} ms, {:.2} m²", rooms.len(), rooms.iter().map(|r| (r.hi[0] - r.lo[0]) * (r.hi[1] - r.lo[1]) / 1.0e6).sum::<f64>());
            for r in rooms.iter().take(40) {
                eprintln!("      room {:?} {:.0}x{:.0} at {:.0},{:.0}", r.name, r.hi[0] - r.lo[0], r.hi[1] - r.lo[1], r.lo[0], r.lo[1]);
            }
            let z = d.size();
            let n = |k: walls::Opening| f.holes.iter().filter(|h| h.kind == k).count();
            eprintln!(
                "COUNT {name}: {:.2}x{:.2} m, {} prims, {} blocks | scan {t1} ms, walls {t2} ms | walls {} ({:.1} m) on {:?}, doors {}, windows {}, rooms {:?}",
                z[0] * d.unit.mm / 1000.0,
                z[1] * d.unit.mm / 1000.0,
                d.prims.len(),
                d.inserts.len(),
                f.walls.len(),
                f.walls.iter().map(|w| w.len()).sum::<f64>() / 1000.0,
                s.wall_layers.iter().zip(&d.layers).filter(|x| *x.0).map(|x| x.1.name.as_str()).collect::<Vec<_>>(),
                n(walls::Opening::Door),
                n(walls::Opening::Window),
                s.rooms.iter().map(|r| r.0.as_str()).take(12).collect::<Vec<_>>(),
            );
            let far = std::env::var_os("PLANBOM_DEBUG").is_some();
            if far {
                // blocks taken for groups of other things
                for (i, e) in d.inserts.iter().enumerate().filter(|(i, _)| s.own[*i] == FREE) {
                    let kids = d.inserts.iter().filter(|k| k.parent == i as u32).count();
                    let own = d.prims.iter().filter(|p| p.ins == i as u32).count();
                    eprintln!("      group {} [{}] kids {kids} lines {own} size {:.2} x {:.2} at {:.3},{:.3}", e.name, d.layers[e.layer as usize].name, (e.hi[0] - e.lo[0]) / z[0], (e.hi[1] - e.lo[1]) / z[1], (e.lo[0] - d.lo[0]) / z[0], (e.lo[1] - d.lo[1]) / z[1]);
                }
            }
            for i in s.items.iter().filter(|i| !i.noise).take(if far { 400 } else { 14 }) {
                eprintln!("      {:?} {} [{}] {} = {:.2} {} -> {:?}", i.src, i.name, i.layer, i.spec, i.qty, i.unit, i.target);
                if far && i.src == Src::Symbol {
                    // where they are, in parts of the drawing
                    let at: Vec<String> = i.spots.iter().take(12).map(|q| format!("{:.3},{:.3}", (q.p[0] / s.mm - d.lo[0]) / z[0], (q.p[1] / s.mm - d.lo[1]) / z[1])).collect();
                    eprintln!("         {} at {}", i.key, at.join("  "));
                }
            }
        }
    }
}
