//! Undo of a change to the model part (undo-spec 1): the one table of storey numbers, and
//! what a `Model` step puts back.
//!
//! Everything that names a storey by its number goes through [`LevelMap::get`]: the model
//! (`Project::renumber`), the run table (`RunTable::renumber`), the run record
//! (`RunRecord::without_level`) and the App's windows (`App::levels_moved`). Undo and redo
//! use the table of the change taken back.

use crate::model::{ModelSnap, Project, UndoEntry, UndoSide};
use crate::parts::PartDef;
use crate::underlay::DrawingLink;

/// `from` storeys became `to`: a block of them at `at` was added or removed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LevelMap {
    pub from: usize,
    pub to: usize,
    pub at: usize,
}

impl LevelMap {
    /// Storey `i` of `n` is removed.
    pub fn removed(n: usize, i: usize) -> LevelMap {
        LevelMap { from: n, to: n.saturating_sub(1), at: i }
    }

    /// The new number of storey `l`; `None`: it is gone. A number past the list (the
    /// storey a run would add on top) stays past it when a storey below goes or comes
    /// back, and stays as it is when storeys are added on top.
    pub fn get(&self, l: usize) -> Option<usize> {
        let (gone, new) = (self.from.saturating_sub(self.to), self.to.saturating_sub(self.from));
        if l < self.at || (new > 0 && self.at >= self.from) {
            Some(l)
        } else if l < self.at + gone {
            None
        } else {
            Some(l - gone + new)
        }
    }

    /// A deleted storey's issue must not become a global issue (226).
    pub fn move_issues(&self, issues: &mut Vec<crate::bimcheck::PipelineIssue>) {
        issues.retain_mut(|issue| match issue.level {
            None => true,
            Some(l) => {
                issue.level = self.get(l);
                issue.level.is_some()
            }
        });
    }

    /// Storey `l` of the new list is one the old list did not have.
    fn is_new(&self, l: usize) -> bool {
        LevelMap { from: self.to, to: self.from, at: self.at }.get(l).is_none()
    }
}

/// What a step itself put in or took out besides storeys and what is on them: the
/// drawings a run linked (1.4), the part definition that was deleted (1.7).
#[derive(Clone, Debug, Default)]
pub struct Own {
    /// `true`: this entry puts them back; `false`: it takes them out.
    pub put: bool,
    /// With their places in the project's lists.
    pub underlays: Vec<(usize, DrawingLink)>,
    pub parts: Vec<(usize, PartDef)>,
    // Expected IDs of the existing rows and links changed by the run.
    pub(crate) row_ids: Vec<(usize, Option<u64>)>,
    pub(crate) link_ids: Vec<(usize, Option<u64>)>,
}

/// Put items back at their places (past the end: at the end).
fn put<T>(v: &mut Vec<T>, items: impl IntoIterator<Item = (usize, T)>) {
    for (i, x) in items {
        v.insert(i.min(v.len()), x);
    }
}

impl Project {
    /// Everything outside the storey list that names a storey by number takes its new
    /// number; what is on a storey that is gone goes with it, a draft of it has none.
    pub(crate) fn renumber(&mut self, map: &LevelMap) {
        fn on<T>(v: &mut Vec<T>, map: &LevelMap, level: impl Fn(&mut T) -> &mut usize) {
            v.retain_mut(|x| {
                let l = level(x);
                map.get(*l).map(|n| *l = n).is_some()
            });
        }
        on(&mut self.elements, map, |e| &mut e.level);
        on(&mut self.views, map, |v| &mut v.level);
        on(&mut self.underlays, map, |u| &mut u.level);
        on(&mut self.cad_qty, map, |q| &mut q.level);
        if let Some(d) = self.bom_draft.as_mut() {
            d.level = d.level.and_then(|l| map.get(l));
        }
        self.run_table.renumber(map);
    }

    /// Which view the one at `i` is: its storey and its place among the storey's views
    /// (views come and go with their storey only).
    pub fn view_place(&self, i: usize) -> Option<(usize, usize)> {
        let l = self.views.get(i)?.level;
        Some((l, self.views[..i].iter().filter(|v| v.level == l).count()))
    }

    /// Where the view of [`Project::view_place`] is after the storeys were renumbered; the
    /// first view when it is gone.
    pub fn view_after(&self, place: Option<(usize, usize)>, map: &LevelMap) -> usize {
        let find = |(l, k): (usize, usize)| {
            let l = map.get(l)?;
            self.views.iter().enumerate().filter(|(_, v)| v.level == l).nth(k).map(|(i, _)| i)
        };
        place.and_then(find).unwrap_or(0)
    }

    /// A reverted file replacement restores the run's original link, but
    /// not its request token. Never take an independent manual replacement
    /// or a reimport, even if all serialized fields are identical.
    fn take_own(&mut self, own: &Own) -> Own {
        let mut out = Own { put: true, ..Own::default() };
        for (_, u) in &own.underlays {
            if let Some(k) = self.underlays.iter().position(|x| x.same_run_link(u)) {
                out.underlays.push((k, self.underlays.remove(k)));
            }
        }
        // Indices are relative to the list at each removal. Undo in reverse.
        out.underlays.reverse();
        for (_, p) in &own.parts {
            if let Some(k) = self.parts.iter().position(|x| x.id == p.id) {
                out.parts.push((k, self.parts.remove(k)));
            }
        }
        out
    }
}

impl ModelSnap {

    // Only IDs actually changed while appending a run's links belong to the step.
    // The other side of each pair is already in the model snapshot.
    pub(crate) fn capture_run_ids(&mut self, p: &Project) {
        if self.own.underlays.is_empty() { return; }
        self.own.row_ids = self.cad_qty.iter().zip(&p.cad_qty).enumerate()
            .filter(|(_, (a,b))| a.qty_source_id != b.qty_source_id)
            .map(|(i, (_, q))| (i, q.qty_source_id)).collect();
        if self.own.row_ids.is_empty() { return; }
        self.own.link_ids = self.underlays.iter().zip(p.underlays.iter()).enumerate()
            .filter(|(_, (a,b))| a.qty_source_id != b.qty_source_id)
            .map(|(i, (_, u))| (i, u.qty_source_id)).collect();
    }

    // The run links are out of the list in both directions here. A new manual
    // candidate must never inherit a missing ID. Keep a later selection intact.
    fn restore_run_ids(&self, p: &mut Project, back: &mut Self) -> bool {
        if self.own.row_ids.is_empty() { return true; }
        if self.own.underlays.len() != back.own.underlays.len() { return false; }
        for &(i, id) in &self.own.row_ids {
            let mut expected = self.cad_qty[i].clone();
            expected.qty_source_id = id;
            if p.cad_qty.get(i) != Some(&expected) { return false; }
            let candidate = |u: &&DrawingLink| u.name == expected.from && u.level == expected.level;
            let mut now = p.underlays.iter().filter(candidate);
            for (k, old) in self.underlays.iter().enumerate().filter(|(_, u)| candidate(u)) {
                let Some(u) = now.next() else { return false };
                if !u.same_run_link(old) || (u.qty_source_id != old.qty_source_id
                    && !self.own.link_ids.iter().any(|&(j, _)| j == k)) { return false; }
            }
            if now.next().is_some() { return false; }
        }
        for &(i, id) in &self.own.link_ids {
            let old = &self.underlays[i];
            let Some(u) = p.underlays.get(i) else { return false };
            if !old.same_run_link(u) || u.qty_source_id != id { return false; }
            // Do not remove a generated ID that a later quantity now uses.
            if id.is_some_and(|n| n > 0) && p.cad_qty.iter().enumerate().any(|(k, q)|
                q.qty_source_id == id && self.cad_qty.get(k) != Some(q)
                && self.own.row_ids.binary_search_by_key(&k, |&(j, _)| j).is_err()) { return false; }
        }
        for &(i, _) in &self.own.row_ids { p.cad_qty[i].qty_source_id = self.cad_qty[i].qty_source_id; }
        for &(i, _) in &self.own.link_ids { p.underlays[i].qty_source_id = self.underlays[i].qty_source_id; }
        back.capture_run_ids(p);
        true
    }

    /// The table for putting this entry back into `p`.
    pub fn map(&self, p: &Project) -> LevelMap {
        LevelMap { from: p.levels.len(), to: self.levels.len(), at: self.at }
    }

    /// Put this state back and return the one it replaced. Elements, storeys, the run
    /// table and record are the saved ones. Views, drawings and CAD quantities on storeys
    /// both sides have stay as they are now, with the storey's number of this side; those
    /// on a storey only this side has come back with it (2, undo-0, undo-5).
    pub(crate) fn swap(mut self, p: &mut Project, side: UndoSide) -> ModelSnap {
        let map = self.map(p);
        let seen = p.view_place(*side.cur_view);
        let taken = if self.own.put { Own::default() } else { p.take_own(&self.own) };
        let mut back = ModelSnap {
            elements: std::mem::take(&mut p.elements),
            levels: std::mem::replace(&mut p.levels, std::mem::take(&mut self.levels)),
            next_id: std::mem::replace(&mut p.next_id, self.next_id),
            views: p.views.clone(),
            underlays: p.underlays.clone(),
            cad_qty: p.cad_qty.clone(),
            run: std::mem::replace(side.run, self.run.take()),
            table: std::mem::take(&mut p.run_table),
            at: self.at,
            own: if self.own.put { Own {
                underlays: self.own.underlays.clone(), parts: self.own.parts.clone(), ..Own::default()
            } } else { taken },
        };
        let restored = self.restore_run_ids(p, &mut back);
        if self.own.put && !restored {
            // A manual change after undo may already have frozen a different ID.
            for (_, u) in &self.own.underlays {
                let mut existing = p.underlays.iter().filter(|v| u.level == v.level && u.name == v.name);
                if existing.nth(1).is_none() { p.bind_old_quantities(&u.name, u.level); }
            }
            back.capture_run_ids(p);
        }
        p.renumber(&map);
        p.elements = self.elements;
        p.run_table = self.table;
        // the views there were, each as it is now when it is still there
        let mut now = std::mem::take(&mut p.views);
        p.views = self.views.into_iter().map(|v| now.iter().position(|x| x.level == v.level).map_or(v, |k| now.remove(k))).collect();
        put(&mut p.underlays, self.underlays.into_iter().enumerate().filter(|(_, u)| map.is_new(u.level)));
        put(&mut p.cad_qty, self.cad_qty.into_iter().enumerate().filter(|(_, q)| map.is_new(q.level)));
        if self.own.put {
            put(&mut p.underlays, self.own.underlays);
            put(&mut p.parts, self.own.parts);
        }
        *side.cur_view = p.view_after(seen, &map);
        back
    }
}

impl UndoEntry {
    /// The table for putting this entry back into `p` (a whole project has its own).
    pub fn map(&self, p: &Project) -> LevelMap {
        match self {
            UndoEntry::Model(s) => s.map(p),
            _ => LevelMap { from: p.levels.len(), to: p.levels.len(), at: p.levels.len() },
        }
    }

    /// The step deleted this part.
    pub fn holds_part(&self, id: u64) -> bool {
        matches!(self, UndoEntry::Model(s) if s.own.parts.iter().any(|(_, p)| p.id == id))
    }

    /// Push this entry as a new step: the list keeps 200, nothing can be redone any more.
    /// Return whether an entry that could hold drawing data was discarded.
    pub fn push_on(self, undo: &mut Vec<UndoEntry>, redo: &mut Vec<UndoEntry>) -> bool {
        undo.push(self);
        let evicted = undo.len() > 200 && !matches!(undo.remove(0), UndoEntry::Elements(..));
        let branched = !redo.is_empty();
        redo.clear();
        evicted || branched
    }
}

/// The last edit of a field (Properties palette, Levels window): an edit joins it as one
/// step only when it is of the same field of the same things and nothing else happened in
/// between (undo-spec 1.3).
#[derive(Clone, Debug, PartialEq)]
pub struct EditMark {
    pub field: String,
    /// Element ids, or the storeys' cells.
    pub ids: Vec<u64>,
    /// The step number (`App::undo_seq`) after the edit.
    pub seq: u64,
    /// What is not an undo step ([`beside_steps`]).
    pub beside: u64,
    /// Seconds.
    pub time: f64,
}

impl EditMark {
    /// `next`, made before its edit, goes on with this edit.
    pub fn joins(&self, next: &EditMark) -> bool {
        next.time - self.time < 1.5 && EditMark { time: next.time, ..self.clone() } == *next
    }
}

/// A number for everything in the project that changes without an undo step (prices,
/// drawings, links, names, views, parts); a draft that follows the model is left out.
pub fn beside_steps(p: &Project) -> u64 {
    use std::hash::{Hash, Hasher};
    let Project { name, web_file: _, levels: _, views, elements: _, next_id: _, underlays, prices, example_prices, parts, bom_draft, cad_qty, nwlinks, ifc_assumed_heights, run_table: _, guid, ifc_guids, cobie } = p;
    let draft = bom_draft.as_ref().filter(|d| !d.follows_model());
    let mut h = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(&(name, views, underlays, prices, example_prices, parts, draft, cad_qty, nwlinks, ifc_assumed_heights, guid, ifc_guids, cobie)).unwrap_or_default().hash(&mut h);
    h.finish()
}
