//! Undo (undo-spec 0): two properties over random edits with fixed seeds, on an App with
//! no window. A walk takes a few of the kinds of edits (so a common defect does not hide
//! a rare one), stops at the first thing that is wrong and names it.
//!
//! 1 `undo_gives_back_every_step`: undo and redo bring back exactly what a step changed,
//!   leave everything else as it is now, and there are as many steps as edits.
//! 2 `every_storey_number_names_its_storey`: everything that holds a storey number names
//!   the same storey after storeys are added, removed, undone and redone.
//!
//! After them the inputs of the review with their values (ids in brackets).

use super::*;
use crate::autobim::{ExternalObstacle, RunRecord};
use crate::bimcheck::PipelineIssue;
use crate::cadqty::CadQty;
use crate::model::{p2, Level, PipeSys, Storeys, UndoEntry, WallType};
use crate::panels::PVal;
use crate::runtable::{Building, LogEntry, Row, RunTable, Share};
use crate::underlay::Underlay;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// xorshift64*, fixed seeds.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 8) as usize % n.max(1)
    }
    fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.below(v.len())]
    }
}

// ---------------------------------------------------------------------------------
// What the windows and tools do

fn headless() -> App {
    let cc = eframe::CreationContext::_new_kittest(eframe::egui::Context::default());
    App::new(&cc, Some("x.png".into()), None, None)
}

/// A saved project just opened, nothing to undo.
fn open(app: &mut App, p: Project) {
    app.replace_project(p, None);
    app.aibom.level = None;
    app.sched_level = None;
}

fn script(app: &mut App, s: &str) {
    let r = crate::planscript::apply_script(app, s, crate::planscript::EchoSource::User, "test");
    assert_eq!(r.err_count, 0, "{s}: {:?}", r.outcomes.iter().map(|o| &o.message).collect::<Vec<_>>());
}

/// The reply to one MCP call on the App, with its error.
fn ask(app: &mut App, tool: &str, args: Value) -> Value {
    let raw = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": tool, "arguments": args } }).to_string();
    serde_json::from_str(&app.bridge_request(&raw).expect("reply")).unwrap()
}

/// The text of the answer to an MCP call that must work.
fn bridge(app: &mut App, tool: &str, args: Value) -> String {
    let v = ask(app, tool, args);
    assert!(v.get("error").is_none(), "{tool}: {v}");
    v["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

/// One frame's change of a storey in the Levels window.
fn level_edit(app: &mut App, f: impl FnOnce(&mut Vec<Level>)) {
    let before = (app.proj.levels.clone(), app.proj.views.clone());
    f(&mut app.proj.levels);
    app.record_level_edit(before.0, before.1, false);
}

/// The Levels window's add button.
fn add_storey(app: &mut App, name: &str) {
    let before = (app.proj.levels.clone(), app.proj.views.clone());
    app.record_level_edit(before.0, before.1, true);
    app.proj.push_level(name.to_string(), 4_000.0);
}

fn wall(x: f32, h: f32) -> Kind {
    Kind::Wall { a: p2(x, 0.0), b: p2(x, 5_000.0), t: 200.0, h, wt: WallType::Int200 }
}

fn underlay(path: &str, level: usize) -> Underlay {
    Underlay { path: path.into(), name: path.into(), level, unit_mm: 1.0, offset: [0.0, 0.0], rot_deg: 0.0, visible: true, halftone: true, snap: true, hidden_layers: vec![] }
}

fn qty(item: &str, level: usize, qty: f64) -> CadQty {
    CadQty { key: format!("symbol|{item}"), item: item.into(), spec: String::new(), unit: "EA".into(), qty, from: "도면".into(), level, qty_source_id: None }
}

fn link(path: &str) -> crate::nwlink::NwLink {
    serde_json::from_value(json!({ "path": path, "name": path, "unit_mm": 1.0, "offset": [0.0, 0.0, 0.0] })).expect("link")
}

/// A folder of its own for one test, deleted when it is dropped.
struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("planbom-undo-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The brief of a run on the open model at storey `level` with a reference drawing.
fn run_args(level: usize, dxf: &Path) -> Value {
    json!({ "preset": "office", "level": level, "floor_height_mm": 4000, "include_tray": false, "underlay_path": dxf.to_string_lossy() })
}

/// A run from the automatic BIM window, its result applied to the open model or
/// (`current` false) as a new one.
fn window_run(app: &mut App, brief: &Value, current: bool) {
    let start = app.proj.clone();
    let mut rb = crate::brief::brief_from_value(brief).expect("brief");
    rb.base = Some(if current { crate::brief::BriefBase::Current } else { crate::brief::BriefBase::New });
    crate::brief::finish_references(&mut rb, None, Some(&start)).expect("references");
    // Match AutoBimUi::start_run: a new run starts from a blank model even if
    // there are drawings on storeys outside the new model (seed 2520).
    let blank = Project::blank();
    let base = if current { &start } else { &blank };
    let res = crate::autobim::run_autonomous_bim_loop(base, &rb, &crate::autobim::AutoBimConfig { offline_mode: true, ..Default::default() }, None);
    assert!(res.built, "{:?}", res.issues);
    if !current {
        assert_eq!(res.project.underlays.iter().map(|u| &u.drawing).collect::<Vec<_>>(), rb.underlays.iter().collect::<Vec<_>>());
    }
    let rec = Arc::new(RunRecord::of(&res, None, &crate::bimcheck::BimCheckConfig::default()));
    app.apply_run_result(res.project, current, Some(&start), rec).expect("applied");
}

/// What was wrong, by kind, with how often and the first case.
#[derive(Default)]
struct Found(BTreeMap<String, (usize, String)>);
impl Found {
    fn add(&mut self, what: String, case: String) {
        self.0.entry(what).or_insert((0, case)).0 += 1;
    }
    fn report(&self, walks: usize, ops: usize) -> String {
        let mut s = format!("걸음 {walks}개, 편집 {ops}번에서 문제 {}가지\n", self.0.len());
        for (k, (n, case)) in &self.0 {
            s += &format!("- [{k}] {n}번. 처음: {case}\n");
        }
        s
    }
}

// ---------------------------------------------------------------------------------
// Property 1

/// What undo is for: elements, storeys, which views there are, the run table and record.
#[derive(Clone)]
struct Undone {
    v: Value,
    run: Option<Arc<RunRecord>>,
}

impl Undone {
    fn of(app: &App) -> Undone {
        let p = &app.proj;
        let v = json!({ "요소": p.elements, "층": p.levels, "다음 번호": p.next_id, "실행 표": p.run_table, "뷰 목록": p.views.iter().map(|v| v.level).collect::<Vec<_>>() });
        Undone { v, run: app.run_record.clone() }
    }
    fn diff(&self, now: &Undone) -> Vec<String> {
        let (a, b) = (self.v.as_object().unwrap(), now.v.as_object().unwrap());
        let mut out: Vec<String> = a.keys().filter(|k| a[*k] != b[*k]).cloned().collect();
        let same = match (&self.run, &now.run) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            out.push("실행 기록".into());
        }
        out
    }
}

/// What undo leaves alone, outside the storeys.
fn settings(app: &App) -> BTreeMap<&'static str, Value> {
    let p = &app.proj;
    [("단가", json!(p.prices)), ("이름", json!(p.name)), ("링크", json!(p.nwlinks)), ("경로", json!(app.file)), ("부품", json!(p.parts))].into_iter().collect()
}

/// What sits on one storey and is not undone by itself: views with their settings,
/// drawings, counted quantities (without the storey's number).
#[derive(Clone, Default, Debug, PartialEq)]
struct OnStorey {
    views: Vec<Value>,
    underlays: Vec<Value>,
    qty: Vec<Value>,
}

type ByStorey = BTreeMap<u32, OnStorey>;

fn by_storey(app: &App, ids: &[u32]) -> ByStorey {
    fn bare<T: serde::Serialize>(x: &T) -> Value {
        let mut v = serde_json::to_value(x).unwrap();
        v.as_object_mut().unwrap().remove("level");
        v
    }
    let mut out: ByStorey = ids.iter().map(|i| (*i, OnStorey::default())).collect();
    // a storey number past the list is storey 0 of nothing: seen as a missing item
    let mut at = |l: usize, f: &mut dyn FnMut(&mut OnStorey)| f(out.entry(ids.get(l).copied().unwrap_or(u32::MAX)).or_default());
    app.proj.views.iter().for_each(|x| at(x.level, &mut |s| s.views.push(bare(x))));
    app.proj.underlays.iter().for_each(|x| at(x.level, &mut |s| s.underlays.push(bare(x))));
    app.proj.cad_qty.iter().for_each(|x| at(x.level, &mut |s| s.qty.push(bare(x))));
    out
}

/// The view shown: its storey and which of the storey's views it is.
fn shown(app: &App, ids: &[u32]) -> (u32, usize) {
    let v = &app.proj.views[app.cur_view];
    (ids[v.level], app.proj.views[..app.cur_view].iter().filter(|x| x.level == v.level).count())
}

/// One step as it should be: both sides of the change.
struct Step {
    what: String,
    /// The whole project was replaced.
    whole: bool,
    side: [Side; 2],
    /// The drawing a run linked: its storey and the drawing as it was last seen.
    drawing: Option<(u32, Value)>,
    /// The part definition the step deleted.
    part: Option<Value>,
}

#[derive(Clone)]
struct Side {
    undone: Undone,
    ids: Vec<u32>,
    all: Option<(Value, Option<PathBuf>)>,
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    /// A step of its own.
    Step,
    /// The whole project replaced: a step of its own.
    Whole,
    /// Nothing changed: no step, nothing redone is lost.
    Nothing,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Op {
    Wall,
    McpWall,
    Delete,
    Drag,
    Field,
    AddStorey,
    DelStorey,
    LevelField,
    LevelCmd,
    Riser,
    CadNothing,
    Part,
    DelPart,
    RunWindow,
    RunMcp,
    RunNew,
    Ifc,
    OpenMcp,
    SameFile,
    OpenFile,
    Price,
    Drawing,
    DrawingSet,
    Qty,
    ViewSet,
    ShowView,
    Name,
    Link,
    SaveAs,
}

struct Walk<'a> {
    app: &'a mut App,
    dir: &'a Dir,
    dxf: PathBuf,
    ids: Vec<u32>,
    next_id: u32,
    steps: Vec<Step>,
    pos: usize,
    /// What was on a storey that is gone, when it went.
    parked: ByStorey,
    clock: f64,
    /// The last edit of a field: which, on what, when; `true`: something that changes
    /// nothing came after it, so a step of its own and a merged one are both right.
    last: Option<(String, Vec<u64>, f64, bool)>,
    /// The storey's cell edited last (storey, field): picked again often.
    cell: (usize, usize),
    n: usize,
    log: Vec<String>,
    wrong: Vec<String>,
}

impl Walk<'_> {
    fn side(&self, whole: bool) -> Side {
        Side { undone: Undone::of(self.app), ids: self.ids.clone(), all: whole.then(|| (json!(self.app.proj), self.app.file.clone())) }
    }
    fn say(&mut self, when: &str, what: &str) {
        let s = format!("{when}: {what}");
        if !self.wrong.contains(&s) {
            self.wrong.push(s);
        }
    }
    fn new_ids(&mut self, n: usize) -> Vec<u32> {
        (0..n).map(|_| { self.next_id += 1; self.next_id }).collect()
    }
    fn lens(&mut self, when: &str) {
        let (u, r) = (self.app.undo_stack.len(), self.app.redo_stack.len());
        let want = (self.pos, self.steps.len() - self.pos);
        if (u, r) != want {
            let what = match (u, want.0) {
                (0, w) if w > 1 => "단계가 모두 사라짐",
                (u, w) if u < w => "단계가 앞의 것에 합쳐지거나 없음",
                (u, w) if u > w => "단계가 더 생김",
                _ => "다시 실행할 것이 사라짐",
            };
            self.say(when, what);
            self.log.push(format!("(취소, 다시) 목록이 ({u}, {r}), 맞는 값 {want:?}"));
        }
    }
    /// What is on the storeys both sides have is as it was; what comes back is as it went.
    fn on_storeys(&mut self, when: &str, before: ByStorey, new_ok: bool, fix: Option<(u32, Value, bool)>) {
        let now = by_storey(self.app, &self.ids);
        for (id, got) in &now {
            let Some(mut want) = before.get(id).or(self.parked.get(id)).cloned() else {
                if !new_ok {
                    self.say(when, "모르는 층에 붙은 것");
                }
                continue;
            };
            let mut got = got.clone();
            if let Some((at, u, put)) = &fix {
                // on a storey that comes back it was parked with the storey
                if at == id && before.contains_key(id) {
                    if *put { want.underlays.push(u.clone()) } else { want.underlays.retain(|x| x != u) }
                }
            }
            for s in [&mut want.underlays, &mut got.underlays] {
                s.sort_by_key(|v| v.to_string());
            }
            if want.views.len() != got.views.len() {
                // (undo: looked at with the storeys; a storey `LEVEL` made has no views and
                // gets the usual ones when it is the only one left)
                if new_ok && !want.views.is_empty() {
                    self.say(when, "뷰 목록");
                }
            } else if want.views != got.views {
                self.say(when, "뷰의 이름, 축척, 표시");
            }
            if want.underlays != got.underlays {
                self.say(when, "밑그림");
            }
            if want.qty != got.qty {
                self.say(when, "CAD 물량");
            }
        }
        for (id, b) in before {
            if !now.contains_key(&id) {
                self.parked.insert(id, b);
            }
        }
    }
    fn view_shown(&mut self, when: &str, was: (u32, usize)) {
        let want = self.ids.iter().position(|i| *i == was.0).and_then(|l| self.app.proj.views.iter().enumerate().filter(|(_, v)| v.level == l).nth(was.1)).map_or(0, |x| x.0);
        if self.app.cur_view != want {
            self.say(when, "보던 뷰");
        }
    }

    /// An edit that makes one step (or none, `Nothing`); `f` returns the storeys after it
    /// when they changed.
    fn edit(&mut self, what: &str, how: How, f: impl FnOnce(&mut Self) -> Option<Vec<u32>>) {
        self.edit_with(what, how, None, None, f);
    }
    fn edit_with(&mut self, what: &str, how: How, field: Option<(String, Vec<u64>)>, drawing: Option<usize>, f: impl FnOnce(&mut Self) -> Option<Vec<u32>>) {
        self.log.push(what.to_string());
        let before = self.side(how == How::Whole);
        let (was, set) = (by_storey(self.app, &self.ids), settings(self.app));
        let view = shown(self.app, &self.ids);
        let depth = self.app.undo_stack.len();
        if let Some(ids) = f(self) {
            self.ids = ids;
        }
        let when = what.split(' ').next().unwrap().to_string();
        // the same field of the same things right after the last change: one step
        let mut merged = false;
        if let Some((key, on)) = &field {
            let t = if key.starts_with("층") { 0.0 } else { self.clock };
            merged = matches!(&self.last, Some((k, o, at, loose)) if k == key && o == on && t - at < 1.5 && (!loose || self.app.undo_stack.len() == depth));
            self.last = Some((key.clone(), on.clone(), t, false));
        } else if how == How::Nothing {
            if let Some(l) = self.last.as_mut() {
                l.3 = true;
            }
        } else {
            self.last = None;
        }
        if how == How::Nothing {
            let d = before.undone.diff(&Undone::of(self.app));
            if !d.is_empty() {
                self.say(&when, &format!("바뀜 {d:?}"));
            }
            self.lens(&when);
            return;
        }
        if !merged {
            self.steps.truncate(self.pos);
            self.pos += 1;
            let after = self.side(how == How::Whole);
            self.steps.push(Step { what: when.clone(), whole: how == How::Whole, side: [before, after], drawing: None, part: None });
        }
        self.lens(&when);
        if !self.app.dirty && when != "MCP로열기" {
            self.say(&when, "저장할 것 표시가 없음");
        }
        if how == How::Whole {
            return;
        }
        let fix = drawing.map(|l| {
            let path = self.dxf.display().to_string();
            let mut u = json!(underlay(&path, 0));
            u.as_object_mut().unwrap().remove("level");
            u["name"] = json!(crate::underlay::display_name(&path));
            let got = self.app.proj.underlays.iter().find(|x| x.path == path && x.level == l).map(|x| x.unit_mm);
            u["unit_mm"] = json!(got.unwrap_or(1.0));
            (self.ids[l], u, true)
        });
        if let (Some((at, u, _)), Some(s)) = (&fix, self.steps.last_mut()) {
            s.drawing = Some((*at, u.clone()));
            // a new storey has nothing else on it
            if !was.contains_key(at) && by_storey(self.app, &self.ids)[at].underlays.is_empty() {
                self.say(&when, "밑그림");
            }
        }
        let run = drawing.is_some();
        self.on_storeys(&when, was, true, fix);
        for (k, v) in settings(self.app) {
            if v != set[k] && !(k == "부품" && when == "부품삭제") {
                self.say(&when, k);
            }
        }
        if !run {
            self.view_shown(&when, if when=="층명령"{(*self.ids.last().unwrap(),0)}else{view});
        }
    }

    /// A change that is not a step: undo must leave it alone.
    fn aside(&mut self, what: &str, f: impl FnOnce(&mut Self)) {
        self.log.push(what.to_string());
        f(self);
        self.last = None;
        self.lens(what.split(' ').next().unwrap());
    }

    fn turn(&mut self, undo: bool, mcp: bool) {
        if (undo && self.pos == 0) || (!undo && self.pos == self.steps.len()) {
            return;
        }
        let k = if undo { self.pos - 1 } else { self.pos };
        let (from, to) = if undo { (1, 0) } else { (0, 1) };
        let when = format!("{} 뒤 {}", self.steps[k].what, if undo { "취소" } else { "다시" });
        self.log.push(format!("{}{}", if undo { "취소" } else { "다시" }, if mcp { "(MCP)" } else { "" }));
        let whole = self.steps[k].whole;
        self.steps[k].side[from] = self.side(whole);
        let (was, set) = (by_storey(self.app, &self.ids), settings(self.app));
        let view = shown(self.app, &self.ids);
        // the run's drawing as it is now goes with the run
        let path = self.dxf.display().to_string();
        let fix = self.steps[k].drawing.clone().map(|(at, u)| {
            let now = was.get(&at).and_then(|s| s.underlays.iter().rev().find(|x| x["path"] == json!(path)).cloned());
            (at, if undo { now.unwrap_or(u) } else { u }, !undo)
        });
        if let (Some((at, u, _)), true) = (&fix, undo) {
            self.steps[k].drawing = Some((*at, u.clone()));
        }
        self.last = None;
        match (undo, mcp) {
            (true, false) => self.app.undo(),
            (false, false) => self.app.redo(),
            (_, true) => drop(bridge(self.app, if undo { "undo" } else { "redo" }, json!({}))),
        }
        self.pos = if undo { k } else { k + 1 };
        self.ids = self.steps[k].side[to].ids.clone();
        self.lens(&when);
        let want = self.steps[k].side[to].clone();
        for d in want.undone.diff(&Undone::of(self.app)) {
            self.say(&when, &d);
        }
        if !self.app.dirty {
            self.say(&when, "저장할 것 표시가 없음");
        }
        if let Some((p, file)) = &want.all {
            if *p != json!(self.app.proj) {
                self.say(&when, "프로젝트 전체");
            }
            if *file != self.app.file {
                self.say(&when, "경로");
            }
            return;
        }
        if !self.wrong.is_empty() && self.ids.len() != self.app.proj.levels.len() {
            return;
        }
        self.on_storeys(&when, was, false, fix);
        for (k2, v) in settings(self.app) {
            let mut want = set[k2].clone();
            if let (true, Some(part)) = (k2 == "부품", &self.steps[k].part) {
                let list = want.as_array_mut().unwrap();
                if undo { list.push(part.clone()) } else { list.retain(|p| p != part) }
            }
            let key = |v: &Value| { let mut l: Vec<String> = v.as_array().map(|a| a.iter().map(|x| x.to_string()).collect()).unwrap_or_default(); l.sort(); l };
            if v != want && !(k2 == "부품" && key(&v) == key(&want)) {
                self.say(&when, k2);
            }
        }
        self.view_shown(&when, view);
    }

    fn walls(&self) -> Vec<u64> {
        self.app.proj.elements.iter().filter(|e| matches!(e.kind, Kind::Wall { .. })).map(|e| e.id).collect()
    }

    fn step(&mut self, op: Op, rng: &mut Rng) {
        self.n += 1;
        self.clock += rng.pick(&[0.2, 0.5, 2.0]);
        let n = self.app.proj.levels.len();
        let k = self.n;
        match op {
            Op::Wall => self.edit(&format!("벽 {k}"), How::Step, |w| {
                script(w.app, &format!("WALL p1=({k},0) p2=({k},4000)"));
                None
            }),
            Op::McpWall => self.edit(&format!("MCP벽 {k}"), How::Step, |w| {
                bridge(w.app, "run_planscript", json!({ "script": format!("WALL p1=({k},0) p2=({k},4000)") }));
                None
            }),
            Op::Delete => {
                let Some(id) = Some(self.app.proj.elements.len()).filter(|n| *n > 0).map(|n| self.app.proj.elements[rng.below(n)].id) else { return };
                self.edit(&format!("요소삭제 #{id}"), How::Step, |w| {
                    w.app.sel = [id].into_iter().collect();
                    w.app.delete_selected();
                    None
                });
            }
            Op::Drag => {
                let Some(id) = Some(self.walls()).filter(|v| !v.is_empty()).map(|v| rng.pick(&v)) else { return };
                self.edit(&format!("끌기 #{id}"), How::Step, |w| {
                    let (orig, next) = (w.app.proj.elements.clone(), w.app.proj.next_id);
                    if let Some(Kind::Wall { a, b, .. }) = w.app.proj.get_mut(id).map(|e| &mut e.kind) {
                        (a.x, b.x) = (a.x + 100.0, b.x + 100.0);
                    }
                    w.app.push_undo_state(orig, next);
                    w.app.changed();
                    None
                });
            }
            Op::Field => {
                let v = self.walls();
                if v.is_empty() {
                    return;
                }
                let on = vec![v[rng.below(v.len().min(2))]];
                let key = rng.pick(&["h", "t"]);
                let (now, val) = (self.clock, 1_000.0 + k as f32);
                self.edit_with(&format!("속성 #{on:?} {key}={val} t={now:.1}"), How::Step, Some((key.to_string(), on.clone())), None, |w| {
                    w.app.apply_prop(now, &on, key, &PVal::F(val));
                    None
                });
            }
            Op::AddStorey => self.edit(&format!("층추가 {n}"), How::Step, |w| {
                add_storey(w.app, &format!("추가 {k}"));
                let id = w.new_ids(1);
                Some([w.ids.clone(), id].concat())
            }),
            Op::DelStorey if n > 1 => {
                let i = rng.below(n);
                self.edit(&format!("층삭제 {i}"), How::Step, |w| {
                    w.app.remove_level(i);
                    let mut ids = w.ids.clone();
                    ids.remove(i);
                    Some(ids)
                });
            }
            Op::LevelField => {
                let (i, f) = if rng.below(2) == 0 && self.cell.0 < n { self.cell } else { (rng.below(n.min(2)), rng.below(3)) };
                self.cell = (i, f);
                let what = ["높이", "층고", "이름"][f];
                self.edit_with(&format!("층칸 {i} {what} {k}"), How::Step, Some((format!("층 {what}"), vec![i as u64])), None, |w| {
                    level_edit(w.app, |l| match f {
                        0 => l[i].elev += 10.0,
                        1 => l[i].height += 10.0,
                        _ => l[i].name = format!("이름 {k}"),
                    });
                    None
                });
            }
            Op::LevelCmd => self.edit(&format!("층명령 {n}"), How::Step, |w| {
                script(w.app, &format!("LEVEL \"C{k}\" h=3500"));
                let id = w.new_ids(1);
                Some([w.ids.clone(), id].concat())
            }),
            Op::Riser if n > 1 => self.edit(&format!("입상 {k}"), How::Step, |w| {
                let before = w.app.proj.clone();
                crate::mepeng::create_vertical_riser(&mut w.app.proj, crate::mepeng::RiserKind::Pipe(PipeSys::ColdWater), 700.0 * k as f32, 500.0, 0, 1);
                w.app.push_undo_from(&before);
                None
            }),
            Op::CadNothing => {
                if self.app.proj.underlays.is_empty() {
                    return;
                }
                self.edit("CAD만들기 0개", How::Nothing, |w| {
                    // a drawing nothing is found in
                    w.app.cadqty.which = 0;
                    w.app.cadqty.drawing = Some(Arc::new(Default::default()));
                    w.app.cadqty.scan = Default::default();
                    w.app.cadqty.found = Default::default();
                    w.app.cad_to_model();
                    None
                });
            }
            Op::Part => {
                self.aside(&format!("부품추가 {k}"), |w| w.app.part_new());
                let id = self.app.proj.parts.last().unwrap().id;
                self.edit(&format!("부품배치 {id}"), How::Step, |w| {
                    w.app.snapshot();
                    w.app.proj.add(0, Kind::Equip { p: p2(k as f32, 0.0), w: 100.0, d: 100.0, h: 100.0, rot: 0.0, et: crate::model::EquipType::Custom(id), name: String::new() });
                    w.app.changed();
                    None
                });
            }
            Op::DelPart => {
                let Some(part) = Some(self.app.proj.parts.clone()).filter(|v| !v.is_empty()).map(|v| v[rng.below(v.len())].clone()) else { return };
                self.edit(&format!("부품삭제 {}", part.id), How::Step, |w| {
                    w.app.open_part(part.id);
                    w.app.part_act(crate::parts::Act::DeletePart);
                    None
                });
                if let Some(s) = self.steps.last_mut() {
                    s.part = Some(json!(part));
                }
            }
            Op::RunWindow | Op::RunMcp => {
                // on an empty storey of 4 m, else a new one on top
                let free = (0..n).filter(|l| self.app.proj.levels[*l].height == 4_000.0 && !self.app.proj.elements.iter().any(|e| e.level == *l)).collect::<Vec<_>>();
                let level = if free.is_empty() || rng.below(2) == 0 { n } else { rng.pick(&free) };
                let what = if op == Op::RunWindow { "자동설계" } else { "MCP자동설계" };
                self.edit_with(&format!("{what} {level}층"), How::Step, None, Some(level), |w| {
                    let dxf = w.dxf.clone();
                    if op == Op::RunWindow {
                        window_run(w.app, &run_args(level, &dxf), true);
                    } else {
                        bridge(w.app, "run_autonomous_bim", json!({ "brief": run_args(level, &dxf), "base": "current" }));
                    }
                    let id = w.new_ids(1);
                    (level == n).then(|| [w.ids.clone(), id].concat())
                });
            }
            Op::RunNew => self.edit(&format!("새모델설계 {k}"), How::Whole, |w| {
                // (another name: the same model again would be no step)
                let brief = json!({ "preset": "office", "include_tray": false, "project_name": format!("새 {k}") });
                if k % 2 == 0 {
                    window_run(w.app, &brief, false);
                } else {
                    bridge(w.app, "run_autonomous_bim", json!({ "brief": brief, "base": "new" }));
                }
                Some(w.new_ids(w.app.proj.levels.len()))
            }),
            Op::Ifc => self.edit(&format!("IFC {k}"), How::Whole, |w| {
                let mut p = Project::blank();
                p.add(0, wall(k as f32, 4_000.0));
                w.app.apply_whole_project(crate::openbim::import_ifc(&crate::openbim::export_ifc4(&p,"x")).unwrap(),false,None);
                Some(w.new_ids(w.app.proj.levels.len()))
            }),
            Op::OpenMcp => self.edit(&format!("MCP로열기 {k}"), How::Whole, |w| {
                let mut p = Project::blank();
                p.name = format!("파일 {k}");
                let f = w.dir.file("b.pbom", serde_json::to_string(&p).unwrap().as_bytes());
                w.app.dirty = false;
                bridge(w.app, "load_project", json!({ "path": f.to_string_lossy() }));
                Some(w.new_ids(w.app.proj.levels.len()))
            }),
            Op::SameFile => {
                let f = self.dir.file("a.pbom", serde_json::to_string_pretty(&self.app.proj).unwrap().as_bytes());
                self.app.file = Some(f.clone());
                self.app.dirty = false;
                self.edit("같은파일 열기", How::Nothing, |w| {
                    if k % 2 == 0 {
                        bridge(w.app, "load_project", json!({ "path": f.to_string_lossy() }));
                    } else {
                        w.app.load_from(&f);
                    }
                    None
                });
            }
            Op::OpenFile => {
                // the App's own open starts a new history
                self.log = vec![format!("파일열기 {k}")];
                let mut p = Project::blank();
                p.name = format!("파일 {k}");
                let f = self.dir.file("c.pbom", serde_json::to_string(&p).unwrap().as_bytes());
                self.app.load_from(&f);
                (self.pos, self.last) = (0, None);
                self.steps.clear();
                self.ids = self.new_ids(self.app.proj.levels.len());
                self.lens("파일열기");
            }
            Op::Price => self.aside(&format!("단가 {k}"), |w| {
                w.app.proj.prices.insert("WALL".into(), k as f64);
            }),
            Op::Drawing => {
                let l = rng.below(n);
                self.aside(&format!("밑그림추가 {k}@{l}"), |w| w.app.proj.underlays.push(underlay(&format!("u{k}.dxf"), l)));
            }
            Op::DrawingSet if !self.app.proj.underlays.is_empty() => {
                let i = rng.below(self.app.proj.underlays.len());
                self.aside(&format!("밑그림배율 {i}"), |w| {
                    let run = w.dxf.display().to_string();
                    if let Some(u) = w.app.proj.underlays.get_mut(i) {
                        u.unit_mm = k as f64;
                        // (a run's drawing is known by its path: one picked again from
                        // another place is the user's and stays when the run is undone)
                        if u.path != run {
                            u.path = format!("moved{k}.dxf");
                        }
                    }
                });
            }
            Op::Qty => {
                let l = rng.below(n);
                self.aside(&format!("CAD물량 {k}@{l}"), |w| {
                    if k % 5 == 0 && !w.app.proj.cad_qty.is_empty() {
                        w.app.proj.cad_qty.remove(0);
                    } else {
                        w.app.proj.cad_qty.push(qty(&format!("q{k}"), l, k as f64));
                    }
                });
            }
            Op::ViewSet => {
                let i = rng.below(self.app.proj.views.len());
                self.aside(&format!("뷰설정 {i}"), |w| {
                    let v = &mut w.app.proj.views[i];
                    v.scale = 10 + k as u32;
                    v.name = format!("내 뷰 {k}");
                    v.hidden = vec![Cat::Wall];
                });
            }
            Op::ShowView => {
                let i = rng.below(self.app.proj.views.len());
                self.log.push(format!("뷰열기 {i}"));
                self.app.open_view(i);
            }
            Op::Name => self.aside(&format!("이름 {k}"), |w| w.app.proj.name = format!("이름 {k}")),
            Op::Link => self.aside(&format!("링크 {k}"), |w| w.app.proj.nwlinks.push(link(&format!("web:{k}.nwd")))),
            Op::SaveAs => {
                // (saving changes nothing in the project)
                self.log.push(format!("저장 {k}"));
                self.app.file = Some(PathBuf::from(format!("저장{k}.pbom")));
                self.app.dirty = false;
                if let Some(l) = self.last.as_mut() {
                    l.3 = true;
                }
            }
            _ => {}
        }
    }
}

/// undo-spec 0.1. Seeds 1..=`WALKS`; each walk uses 5 kinds of edits, a run in every 14th.
#[test]
fn undo_gives_back_every_step() {
    const WALKS: u64 = 600;
    let common = [
        Op::Wall, Op::McpWall, Op::Delete, Op::Drag, Op::Field, Op::AddStorey, Op::DelStorey, Op::LevelField, Op::LevelCmd, Op::Riser, Op::CadNothing, Op::Part, Op::DelPart, Op::Ifc, Op::OpenMcp, Op::SameFile, Op::OpenFile, Op::Price, Op::Drawing, Op::DrawingSet, Op::Qty, Op::ViewSet, Op::ShowView, Op::Name, Op::Link, Op::SaveAs,
    ];
    let dir = Dir::new("walk");
    let dxf = dir.file("two-rooms.dxf", &crate::examples::builtin("floorprint-two-rooms.dxf").unwrap());
    let mut app = headless();
    let mut found = Found::default();
    let mut ops = 0;
    for seed in (1..=WALKS).chain([2520]) {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut p = Project::blank();
        p.push_level("셋".into(), 4_000.0);
        let views = p.views.len();
        open(&mut app, p);
        app.cur_view = rng.below(views);
        let mut kinds: Vec<Op> = (0..5).map(|_| rng.pick(&common)).collect();
        kinds.push(Op::Wall);
        // a kind that needs something there first comes with what makes it
        for (needs, first) in [(Op::DelPart, Op::Part), (Op::DrawingSet, Op::Drawing)] {
            if kinds.contains(&needs) {
                kinds.push(first);
            }
        }
        if seed % 4 == 0 {
            kinds.extend([Op::Field, Op::LevelField]);
        }
        let run = (seed % 14 == 0).then(|| rng.pick(&[Op::RunWindow, Op::RunMcp, Op::RunNew]));
        let mut w = Walk { app: &mut app, dir: &dir, dxf: dxf.clone(), ids: vec![1, 2, 3], next_id: 3, steps: vec![], pos: 0, parked: ByStorey::new(), clock: 0.0, last: None, cell: (0, 0), n: 0, log: vec![], wrong: vec![] };
        if kinds.contains(&Op::CadNothing) {
            w.step(Op::Drawing, &mut rng);
        }
        let len = if run.is_some() { 12 } else { 30 };
        let first = (seed % 3 == 0).then(|| rng.below(len));
        for i in 0..len {
            if !w.wrong.is_empty() {
                break;
            }
            ops += 1;
            match (run, rng.below(10)) {
                (Some(r), _) if i % 6 == 2 => w.step(r, &mut rng),
                (_, 0 | 1) => {
                    let mcp = rng.below(3) == 0;
                    for _ in 0..=rng.below(3) {
                        if w.wrong.is_empty() {
                            w.turn(true, mcp);
                        }
                    }
                }
                (_, 2) => {
                    let mcp = rng.below(3) == 0;
                    w.turn(false, mcp);
                }
                // the same kind twice, in a row or with another edit in between: edits that
                // could be one step
                (_, 3 | 4) if kinds.contains(&Op::Field) || kinds.contains(&Op::LevelField) => {
                    let op = if kinds.contains(&Op::Field) { Op::Field } else { Op::LevelField };
                    let between = (rng.below(2) == 0).then(|| rng.pick(&kinds));
                    for op in [Some(op), between, Some(op)].into_iter().flatten() {
                        if w.wrong.is_empty() {
                            w.step(op, &mut rng);
                        }
                    }
                }
                _ => {
                    let op = rng.pick(&kinds);
                    w.step(op, &mut rng);
                }
            }
            // stop anywhere and go back a little
            if Some(i) == first && w.wrong.is_empty() {
                w.turn(true, false);
            }
        }
        // all undone, all redone: every step checked on the way
        while w.pos > 0 && w.wrong.is_empty() {
            w.turn(true, seed % 4 == 0);
        }
        while w.pos < w.steps.len() && w.wrong.is_empty() {
            w.turn(false, false);
        }
        let case = format!("씨앗 {seed}: {}", w.log.join(", "));
        for x in std::mem::take(&mut w.wrong) {
            found.add(x, case.clone());
        }
    }
    assert!(found.0.is_empty(), "{}", found.report(WALKS as usize + 1, ops));
}

// ---------------------------------------------------------------------------------
// Property 2

/// What names a storey by its number, with the storey it is about (written into the
/// thing itself when it is made): the one list of them. Every struct on the way is taken
/// apart without `..`, so a new field of any of them stops this file from building until
/// someone says here whether it holds a storey number.
#[derive(Default)]
struct Refs {
    /// (what, the storey it is about, the number it has)
    named: Vec<(String, String, Option<usize>)>,
    /// (what, the number it has): the storey it is about is known by the walk only
    held: Vec<(&'static str, Option<usize>)>,
    /// (what, key, the storeys): building values, the log and the record cover several
    lists: Vec<(&'static str, String, Vec<usize>)>,
}

impl Refs {
    fn name(&mut self, what: &str, storey: impl ToString, l: impl Into<Option<usize>>) {
        self.named.push((what.to_string(), storey.to_string(), l.into()));
    }

    fn app(&mut self, app: &App) {
        // the App's own: numbers held by its fields and windows
        let App {
            proj,
            cur_view,
            sched_level,
            run_record,
            mepeng,
            autobim,
            aibom,
            cad_import,
            // the entries keep the numbers of their own time: moved when they are put back
            undo_stack: _,
            redo_stack: _,
            // worked out again when the model's revision changes, or cleared
            rev: _,
            joins: _,
            joins_rev: _,
            check_list: _,
            clash: _,
            air: _,
            plan_index: _,
            faces3d: _,
            shown3d: _,
            shown3d_info: _,
            box_ui: _,
            heat: _,
            room_tags: _,

            // no storey numbers
            sel: _,
            hover: _,
            tool: _,
            pts: _,
            typed: _,
            tab: _,
            tab_before_ctx: _,
            plan_cam: _,
            plan_cam_init: _,
            cam3d: _,
            cam3d_init: _,
            style3d: _,
            all_levels_3d: _,
            section_box: _,
            heatmap_mode: _,
            view3d_name: _,
            active_pane: _,
            maximized: _,
            split: _,
            show_props: _,
            show_browser: _,
            schedule: _,
            undo_seq: _,
            vv_open: _,
            levels_open: _,
            help_open: _,
            check_open: _,
            array: _,
            kestimate: _,
            openbim: _,
            bcf: _,
            revdiff: _,
            defaults: _,
            status: _,
            measure: _,
            key_buf: _,
            file: _,
            file_requests: _,
            dirty: _,
            shot: _,
            korean_font: _,
            text_input: _,
            search: _,
            drag: _,
            last_edit: _,
            cursor_world: _,
            snap_info: _,
            tags_on: _,
            temp_hidden: _,
            frame_no: _,
            drew_less: _,
            drew_points: _,
            title_sent: _,
            hover3d: _,
            browser_open: _,
            pending: _,
            first_fit: _,
            plan_rect: _,
            demo: _,
            cad: _,
            cad_manage: _,
            parts_ui: _,
            start: _,
            settings: _,
            persist: _,
            marks: _,
            cadqty: _,
            cad_scale: _,
            examples: _,
            dxf: _,
            options: _,
            aicli: _,
            aiauto: _,
            cmdbar: _,
            copilot: _,
            mcp_bridge: _,
            nw: _,
            nwv: _,
            nwui: _,
            nwin: _,
        } = app;
        self.project("", proj);
        self.held.push(("보던 뷰", Some(*cur_view)));
        self.held.push(("집계표", *sched_level));
        self.held.push(("BOM 창", aibom.level));
        self.held.push(("가져오기 창 층", cad_import.as_ref().map(|d| d.level)));
        self.held.push(("BOM 초안", proj.bom_draft.as_ref().and_then(|d| d.level)));
        // (the automatic BIM, BOM and CAD import windows have private fields: only their
        // storeys are read)
        let crate::mepeng::MepEngUi {
            hydro_cfg,
            tray_cfg,
            last_bwo,
            riser_from,
            riser_to,
            // what the last check found, until it is run again
            hydro_report: _,
            tray_report: _,
            last_crossing: _,
            pending_before: _,
            open: _,
            tab: _,
            clearance_mm: _,
            bwo_margin_mm: _,
            riser_kind: _,
            riser_x: _,
            riser_y: _,
            status_msg: _,
        } = mepeng;
        let crate::mepeng::HydronicConfig { max_velocity_ms: _, max_friction_pa_m: _, material: _, override_flow_lpm: _, level } = hydro_cfg;
        self.held.push(("물 계산 창", *level));
        let crate::mepeng::TrayConfig { cable_area_mm2: _, cable_weight_kg_m: _, target_fill_pct: _, level } = tray_cfg;
        self.held.push(("트레이 계산 창", *level));
        self.held.push(("입상 창 아래", Some(*riser_from)));
        self.held.push(("입상 창 위", Some(*riser_to)));
        for o in last_bwo {
            let crate::mepeng::BwoOpening { wall_id: _, service_id: _, level, center: _, z_mm: _, is_round: _, width_mm: _, height_mm: _, label } = o;
            self.name("관통부 목록", label, *level);
        }
        // (made_levels and kept_levels are filled in by a run, in its own brief)
        let crate::brief::ResolvedBrief { brief, preset: _, base: _, explicit: _, notes: _, unparsed: _, underlays: _, sentence: _, ifc_boxes: _, ifc_owner: _, ifc_unreadable: _, kept_levels: _, made_levels: _ } = &autobim.rb;
        let crate::autobim::BimProgramBrief {
            level,
            tie_ins,
            external_obstacles,
            project_name: _,
            natural_text: _,
            width_mm: _,
            depth_mm: _,
            floor_height_mm: _,
            rooms_x: _,
            rooms_y: _,
            corridor_mm: _,
            terminal_spacing_mm: _,
            cmh_per_terminal: _,
            room_usage: _, engineering: _,
            include_duct: _,
            include_pipe: _,
            include_tray: _,
            include_sleeves: _,
            budget_krw: _,
            target_score: _,
            fire_supply_mpa: _,
            underlay_path: _,
            raster_png_path: _,
            ref_ifc_path: _,
            // how many storeys
            levels: _,
            // absolute heights
            ref_obstacles: _,
            ref_coverings: _,
            ref_slabs: _,
        } = brief;
        self.held.push(("자동 BIM 창", Some(*level)));
        for t in tie_ins {
            self.name("자동 BIM 창 연결점", &t.name, t.level);
        }
        for o in external_obstacles {
            self.name("자동 BIM 창 장애물", storey_of(o.cx), o.level);
        }
        if let Some(r) = run_record {
            // brief, raw, obstacles, notes, trace, summary: the run as it was asked for and
            // told, in words and heights; the scorecard is worked out again
            let RunRecord { brief: _, raw: _, obstacles: _, issues, notes: _, trace: _, scorecard: _, levels, model, built: _, summary: _, check_cfg: _ } = &**r;
            self.lists.push(("실행 기록", "기록".into(), levels.iter().collect()));
            self.issues("실행 기록의 문제", issues);
            self.project("기록의 모델 ", model);
        }
    }

    fn project(&mut self, of: &str, p: &Project) {
        let Project { name: _, web_file: _, levels: _, views, elements, next_id: _, underlays, prices: _, example_prices: _, parts: _, bom_draft, cad_qty, nwlinks: _, ifc_assumed_heights: _, run_table, guid: _, ifc_guids: _, cobie: _ } = p;
        for v in views {
            let crate::model::ViewDef { name, level, disc: _, ceiling: _, scale: _, detail: _, hidden: _, halftone: _, crop_visible: _, sub: _ } = v;
            self.name(&format!("{of}뷰"), name.split(" - ").next().unwrap(), *level);
        }
        for e in elements {
            let Element { id: _, level, kind: _, mark: _, note } = e;
            self.name(&format!("{of}요소"), note, *level);
        }
        for u in underlays.iter().map(|u| &u.drawing) {
            let Underlay { path: _, name, level, unit_mm: _, offset: _, rot_deg: _, visible: _, halftone: _, snap: _, hidden_layers: _ } = u;
            self.name(&format!("{of}밑그림"), name, *level);
        }
        for q in cad_qty {
            let CadQty { key: _, item, spec: _, unit: _, qty: _, from: _, level, qty_source_id: _ } = q;
            self.name(&format!("{of}CAD 물량"), item, *level);
        }
        if let Some(d) = bom_draft {
            // the number is looked at with the App's (one draft at a time)
            let crate::aibom::BomDraft { title: _, summary: _, by: _, scope: _, lines: _, notes: _, level: _, arch: _, prices: _, ai: _, edited: _ } = d;
        }
        let RunTable { rows, building, log } = run_table;
        for r in rows {
            let Row {
                level,
                run_no: _,
                made: _,
                preset,
                width_mm: _,
                depth_mm: _,
                rooms_x: _,
                rooms_y: _,
                corridor_mm: _,
                terminal_spacing_mm: _,
                spacing_given: _,
                floor_height_mm: _,
                cmh_per_terminal: _,
                room_usage: _, engineering: _,
                include_duct: _,
                include_pipe: _,
                include_tray: _,
                include_sleeves: _,
                tie_ins,
                external_obstacles,
                risers,
                empty_cells,
            } = r;
            for c in empty_cells {
                self.name(&format!("{of}빈 셀"), &c.room, *level);
            }
            self.name(&format!("{of}실행 표의 줄"), preset.as_deref().unwrap_or(""), *level);
            for t in tie_ins {
                let crate::autoroute::TieInPoint { name, kind: _, level, x_mm: _, y_mm: _, elev_mm: _, size_mm: _ } = t;
                self.name(&format!("{of}실행 표의 연결점"), name, *level);
            }
            for o in external_obstacles {
                let ExternalObstacle { level, cx, cy: _, hw: _, hd: _ } = o;
                self.name(&format!("{of}실행 표의 장애물"), storey_of(*cx), *level);
            }
            for x in risers {
                // by element id
                let crate::runtable::RiserMade { id: _, kind: _, note: _ } = x;
            }
        }
        let Building { budgets, targets, pressures, ref_boxes: _, ref_ifc_boxes: _, ref_ifc_owner: _, ref_coverings: _, ref_slabs: _, ref_run: _, unread: _ } = building;
        for (what, list) in [("실행 표의 예산", budgets), ("실행 표의 목표", targets), ("실행 표의 수압", pressures)] {
            for s in list {
                let Share { value, levels, given: _, run_no: _ } = s;
                self.lists.push((what, format!("{of}{}", value.unwrap_or(0.0)), levels.clone()));
            }
        }
        for e in log {
            let LogEntry { run_no, time: _, brief: _, issues, notes: _, extra, storeys, kept_levels } = e;
            self.lists.push(("실행 일지의 기존 층", format!("{of}{run_no}"), (0..*kept_levels).collect()));
            self.lists.push(("실행 일지", format!("{of}{run_no}"), storeys.clone()));
            self.lists.push(("실행 일지의 남는 층", format!("{of}{run_no}"), extra.clone().unwrap_or_default()));
            self.issues(&format!("{of}일지의 문제"), issues);
        }
    }

    fn issues(&mut self, what: &str, list: &[PipelineIssue]) {
        for i in list {
            let PipelineIssue { stage: _, level, message, critical: _, kind: _, ids: _, cell, .. } = i;
            if let Some(c) = cell {
                let crate::bimcheck::FixtureCell { room: _, kind: _, at: _, half: _, planned: _, hx: _, hy: _ } = c;
            }
            self.name(what, message, *level);
        }
    }
}

/// The storey an obstacle is about: written as its place.
fn storey_of(cx: f32) -> String {
    format!("S{cx:.0}")
}

/// A model with storeys S0.. and everything that can name one on each of them: two runs
/// (S0, S1 and S2 up) with building values, a log, a record, a draft, windows.
fn full_model(app: &mut App, n: usize) {
    let mut p = Project::blank();
    p.levels = (0..n).map(|i| Level { name: format!("S{i}"), elev: 4_000.0 * i as f32, height: 4_000.0 }).collect();
    p.make_default_views();
    let (one, two): (Vec<usize>, Vec<usize>) = ((0..2).collect(), (2..n).collect());
    let share = |v: f64, l: Vec<usize>, run_no: usize| Share { value: Some(v), levels: l, given: true, run_no };
    p.run_table = RunTable {
        rows: (0..n).map(|i| row(i, if i < 2 { 1 } else { 2 })).collect(),
        building: Building { budgets: vec![share(1.0, one.clone(), 1), share(2.0, two.clone(), 2)], targets: vec![share(3.0, (0..n).collect(), 1)], pressures: vec![share(4.0, two.clone(), 2)], ..Default::default() },
        log: vec![log_entry(1, one, Some(two.clone())), log_entry(2, two.clone(), None)],
    };
    open(app, p.clone());
    app.run_record = Some(Arc::new(record_of(p, two)));
}

fn issue(i: usize) -> PipelineIssue {
    PipelineIssue::new("시험", Some(i), format!("S{i}"), false)
}

fn log_entry(run_no: usize, l: Vec<usize>, extra: Option<Vec<usize>>) -> LogEntry {
    LogEntry { run_no, time: None, brief: String::new(), issues: l.iter().map(|i| issue(*i)).collect(), notes: vec![], extra, kept_levels: l.iter().min().copied().unwrap_or(0), storeys: l }
}

/// The table's line of storey `i`, made by run `run_no`.
fn row(i: usize, run_no: usize) -> Row {
    Row {
        level: i,
        run_no,
        made: true,
        preset: Some(format!("S{i}")),
        width_mm: 24_000.0,
        depth_mm: 16_000.0,
        rooms_x: 3,
        rooms_y: 2,
        corridor_mm: 2_000.0,
        terminal_spacing_mm: 3_000.0,
        spacing_given: false,
        floor_height_mm: 4_000.0,
        cmh_per_terminal: 450.0,
        room_usage: Default::default(), engineering: Default::default(),
        include_duct: true,
        include_pipe: true,
        include_tray: true,
        include_sleeves: true,
        tie_ins: vec![crate::autoroute::TieInPoint { name: format!("S{i}"), kind: crate::autoroute::TieInKind::Pipe, level: i, x_mm: 0.0, y_mm: 0.0, elev_mm: 2_800.0, size_mm: 100.0 }],
        external_obstacles: vec![ExternalObstacle { level: i, cx: i as f32, cy: 0.0, hw: 10.0, hd: 10.0 }],
        risers: vec![],
        empty_cells: vec![crate::bimcheck::FixtureCell { room: format!("S{i}"), kind: "디퓨저".into(), at: [1000.0, 2000.0], half: 800.0, planned: 2, hx: 800.0, hy: 1100.0 }],
    }
}

/// The record of a run over the storeys `l` of `p`, with a problem on each.
fn record_of(p: Project, l: Vec<usize>) -> RunRecord {
    RunRecord {
        brief: Default::default(),
        raw: None,
        obstacles: vec![],
        issues: l.iter().map(|i| issue(*i)).collect(),
        notes: vec![],
        trace: vec![],
        scorecard: crate::autobim::score_current(&p, None),
        levels: Storeys(l),
        model: p,
        built: true,
        summary: String::new(),
        check_cfg: Default::default(),
    }
}

/// What the walk of property 2 remembers of the storeys, by name.
#[derive(Default)]
struct Names {
    /// Everything put on a storey, that undo does not take away by itself: (kind, storey)
    put: Vec<(&'static str, String)>,
    /// What the App's fields and windows were set to; `None`: all levels, or not known
    held: BTreeMap<&'static str, Option<String>>,
    view: String,
    /// The storeys each building value, log entry and the record were made with
    lists: BTreeMap<(&'static str, String), Vec<String>>,
}

impl Names {
    fn check(&mut self, app: &App, when: &str, wrong: &mut Vec<String>) {
        let mut bad = |s: String| {
            let s = format!("{when} 뒤 {s}");
            if !wrong.contains(&s) {
                wrong.push(s);
            }
        };
        let now: Vec<String> = app.proj.levels.iter().map(|l| l.name.clone()).collect();
        let at = |l: usize| now.get(l).cloned().unwrap_or_else(|| format!("없는 {l}번"));
        let mut r = Refs::default();
        r.app(app);
        for (what, storey, l) in &r.named {
            // Every issue here started on a storey. Deleted issues cannot turn global.
            if l.is_none_or(|i| at(i) != *storey) {
                bad(what.clone());
            }
        }
        // The fixture has exactly one issue per original storey, in two runs.
        // Derive the expected lists from the initial names, not today's table.
        let remaining = |n: &str| self.lists[&("실행 일지", n.to_string())].iter()
            .filter(|s| now.contains(s)).cloned().collect::<Vec<_>>();
        let (earlier, later) = (remaining("1"), remaining("2"));
        let current = if later.is_empty() { &earlier } else { &later };
        let all = [earlier.as_slice(), later.as_slice()].concat();
        if app.run_record.is_some() != !all.is_empty() {
            bad("실행 기록 유무".into());
        }
        for (kind, expected) in [
            ("빈 셀", &all),
            ("기록의 모델 빈 셀", &all),
            ("일지의 문제", &all),
            ("기록의 모델 일지의 문제", &all),
            ("실행 기록의 문제", current),
        ] {
            let got = r.named.iter().filter(|x| x.0 == kind).map(|x| x.1.clone()).collect::<Vec<_>>();
            if &got != expected {
                bad(format!("{kind} 생존 목록"));
            }
        }
        // nothing on a storey that is there got lost, nothing is left of one that is not
        for kind in ["밑그림", "CAD 물량", "뷰"] {
            let mut want: Vec<&String> = self.put.iter().filter(|x| x.0 == kind && now.contains(&x.1)).map(|x| &x.1).collect();
            // (a storey made by `LEVEL` has no views; it gets them when it is the only one left)
            let mut got: Vec<&String> = r.named.iter().filter(|x| x.0 == kind && (kind != "뷰" || self.put.iter().any(|y| y.0 == "뷰" && y.1 == x.1))).map(|x| &x.1).collect();
            want.sort();
            got.sort();
            if want != got {
                bad(format!("{kind} 수"));
            }
        }
        for (what, key, list) in &r.lists {
            let Some(made) = self.lists.get(&(*what, key.trim_start_matches("기록의 모델 ").to_string())) else { continue };
            let got: Vec<String> = list.iter().map(|l| at(*l)).collect();
            let want: Vec<String> = made.iter().filter(|s| now.contains(s)).cloned().collect();
            // the record of a run whose storeys are all gone is the earlier run's
            if got != want && !(*what == "실행 기록" && want.is_empty() && got.iter().all(|s| now.contains(s))) {
                bad(what.to_string());
            }
        }
        // the view shown: the same view, or the first when it is gone
        let shown = app.proj.views.get(app.cur_view).map(|v| v.name.clone()).unwrap_or_default();
        let gone = !app.proj.views.iter().any(|v| v.name == self.view);
        if shown != self.view && !(gone && app.cur_view == 0) {
            bad("보던 뷰".into());
        }
        self.view = shown;
        for (what, l) in r.held.iter().filter(|x| x.0 != "보던 뷰") {
            let Some(want) = self.held.get(what).cloned() else { continue };
            match want.filter(|s| now.contains(s)) {
                Some(s) if l.map(at) != Some(s.clone()) => bad(what.to_string()),
                Some(_) => {}
                // gone: all levels (none); the windows with a number keep one that is there
                None if what.contains("창 ") || *what == "자동 BIM 창" => drop(self.held.remove(what)),
                None if l.is_some() => bad(format!("{what} (모든 층이어야 함)")),
                None => drop(self.held.insert(what, None)),
            }
        }
    }
}

/// undo-spec 0.2: seeds 1..=`WALKS`.
#[test]
fn every_storey_number_names_its_storey() {
    const WALKS: u64 = 500;
    let dxf = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let mut app = headless();
    let mut found = Found::default();
    let mut ops = 0;
    for seed in 1..=WALKS {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5151);
        let n = 3 + rng.below(3);
        full_model(&mut app, n);
        let mut w = Names { view: app.proj.views[0].name.clone(), ..Default::default() };
        w.put = app.proj.views.iter().map(|v| ("뷰", app.proj.levels[v.level].name.clone())).collect();
        let mut r = Refs::default();
        r.app(&app);
        for (what, key, l) in r.lists {
            w.lists.insert((what, key.trim_start_matches("기록의 모델 ").to_string()), l.iter().map(|l| format!("S{l}")).collect());
        }
        let mut next = n;
        let mut log: Vec<String> = vec![format!("{n}층")];
        let mut wrong: Vec<String> = Vec::new();
        for _ in 0..24 {
            ops += 1;
            let n = app.proj.levels.len();
            let (l, k) = (rng.below(n), rng.below(16));
            let name = app.proj.levels[l].name.clone();
            let when = match k {
                0 | 1 if n > 1 => {
                    log.push(format!("{name} 삭제"));
                    app.remove_level(l);
                    "층 삭제"
                }
                2 => {
                    let s = format!("S{next}");
                    next += 1;
                    log.push(format!("{s} 추가"));
                    add_storey(&mut app, &s);
                    w.put.extend((0..3).map(|_| ("뷰", s.clone())));
                    "층 추가"
                }
                3 => {
                    let s = format!("S{next}");
                    next += 1;
                    log.push(format!("LEVEL {s}"));
                    if rng.below(2) == 0 {
                        script(&mut app, &format!("LEVEL \"{s}\""));
                    } else {
                        bridge(&mut app, "run_planscript", json!({ "script": format!("LEVEL \"{s}\"") }));
                    }
                    w.view=format!("{s} - HVAC");
                    "층 추가"
                }
                4..=6 => {
                    let mcp = rng.below(3) == 0;
                    log.push(if mcp { "취소(MCP)" } else { "취소" }.into());
                    if mcp { drop(bridge(&mut app, "undo", json!({}))) } else { app.undo() }
                    "취소"
                }
                7 => {
                    log.push("다시".into());
                    if rng.below(3) == 0 { drop(bridge(&mut app, "redo", json!({}))) } else { app.redo() }
                    "다시 실행"
                }
                8 => {
                    log.push(format!("벽@{name}"));
                    app.snapshot();
                    let id = app.proj.add(l, wall(0.0, 4_000.0));
                    app.proj.get_mut(id).unwrap().note = name;
                    app.changed();
                    continue;
                }
                9 => {
                    log.push(format!("{name} 층고"));
                    level_edit(&mut app, |v| v[l].height += 100.0);
                    "층고"
                }
                10 | 11 => {
                    log.push(format!("밑그림@{name}"));
                    app.proj.underlays.push(underlay(&name, l));
                    w.put.push(("밑그림", name));
                    continue;
                }
                12 => {
                    log.push(format!("물량@{name}"));
                    app.proj.cad_qty.push(qty(&name, l, 1.0));
                    w.put.push(("CAD 물량", name));
                    continue;
                }
                13 | 14 => {
                    let v = rng.below(app.proj.views.len());
                    app.open_view(v);
                    w.view = app.proj.views[v].name.clone();
                    log.push(format!("뷰 '{}'", w.view));
                    continue;
                }
                _ => {
                    log.push(format!("창들@{name}"));
                    app.sched_level = Some(l);
                    app.aibom.level = Some(l);
                    app.proj.bom_draft = Some(crate::aibom::BomDraft { level: Some(l), edited: true, ..Default::default() });
                    (app.mepeng.riser_from, app.mepeng.riser_to) = (l, l);
                    (app.mepeng.hydro_cfg.level, app.mepeng.tray_cfg.level) = (Some(l), Some(l));
                    app.mepeng.last_bwo = vec![crate::mepeng::BwoOpening { wall_id: 1, service_id: 2, level: l, center: p2(0.0, 0.0), z_mm: 0.0, is_round: true, width_mm: 100.0, height_mm: 100.0, label: name.clone() }];
                    app.import_cad_bytes("a.dxf", None, &dxf);
                    app.cad_import.as_mut().unwrap().level = l;
                    let rb = &mut app.autobim.rb;
                    rb.base = Some(crate::brief::BriefBase::Current);
                    rb.brief.level = l;
                    let at = &app.proj.run_table.rows.iter().find(|r| r.level == l).map(|r| (r.tie_ins.clone(), r.external_obstacles.clone()));
                    (rb.brief.tie_ins, rb.brief.external_obstacles) = at.clone().unwrap_or_default();
                    for what in ["집계표", "BOM 창", "BOM 초안", "입상 창 아래", "입상 창 위", "물 계산 창", "트레이 계산 창", "가져오기 창 층", "자동 BIM 창"] {
                        w.held.insert(what, Some(name.clone()));
                    }
                    continue;
                }
            };
            // the window's points of a storey that is gone are for the next one it makes
            if w.held.get("자동 BIM 창").is_none_or(|s| s.as_ref().is_none_or(|s| !app.proj.levels.iter().any(|l| l.name == *s))) {
                app.autobim.rb.brief.tie_ins.clear();
                app.autobim.rb.brief.external_obstacles.clear();
            }
            w.check(&app, when, &mut wrong);
            if !wrong.is_empty() {
                break;
            }
        }
        for x in wrong {
            found.add(x, format!("씨앗 {seed}: {}", log.join(", ")));
        }
    }
    assert!(found.0.is_empty(), "{}", found.report(WALKS as usize, ops));
}

// ---------------------------------------------------------------------------------
// The review's inputs: undo-spec 1

/// An App on a saved project of `n` storeys of 4 m with the usual views.
fn with_storeys(n: usize) -> App {
    let mut p = Project::blank();
    p.levels = (0..n).map(|i| Level { name: format!("{}층", i + 1), elev: 4_000.0 * i as f32, height: 4_000.0 }).collect();
    p.make_default_views();
    let mut app = headless();
    open(&mut app, p);
    app
}

/// The steps to undo and to redo.
fn steps(app: &App) -> (usize, usize) {
    (app.undo_stack.len(), app.redo_stack.len())
}

/// A storey's height typed in the Levels window.
fn height(app: &mut App, i: usize, h: f32) {
    level_edit(app, |l| l[i].height = h);
}

/// The height of a wall typed in the Properties palette at `now` (s).
fn wall_h(app: &mut App, now: f64, id: u64, h: f32) {
    app.apply_prop(now, &[id], "h", &PVal::F(h));
}

fn h_of(app: &App, id: u64) -> f32 {
    match app.proj.get(id).map(|e| &e.kind) {
        Some(Kind::Wall { h, .. }) => *h,
        k => panic!("{id}: {k:?}"),
    }
}

/// The drawings and the CAD quantities with their storeys, in the order of the lists.
fn on(app: &App) -> (Vec<(String, usize)>, Vec<(String, usize, f64)>) {
    (app.proj.underlays.iter().map(|u| (u.name.clone(), u.level)).collect(), app.proj.cad_qty.iter().map(|q| (q.item.clone(), q.level, q.qty)).collect())
}

/// A drawing `dwg-N층` and a quantity `q-N층` of 10 N on every storey.
fn fill(app: &mut App) {
    for i in 0..app.proj.levels.len() {
        app.proj.underlays.push(underlay(&format!("dwg-{}층", i + 1), i));
        app.proj.cad_qty.push(qty(&format!("q-{}층", i + 1), i, 10.0 * (i + 1) as f64));
    }
}

fn open_named(app: &mut App, view: &str) {
    let i = app.proj.views.iter().position(|v| v.name == view).unwrap_or_else(|| panic!("no view {view}"));
    app.open_view(i);
}

/// The one table of storey numbers: removed, added in the middle, added on top.
#[test]
fn the_storey_map_gives_new_numbers() {
    use crate::undo::LevelMap;
    let nums = |m: LevelMap| (0..5).map(|l| m.get(l)).collect::<Vec<_>>();
    assert_eq!(nums(LevelMap::removed(4, 1)), [Some(0), None, Some(1), Some(2), Some(3)]);
    assert_eq!(nums(LevelMap { from: 3, to: 4, at: 1 }), [Some(0), Some(2), Some(3), Some(4), Some(5)]);
    assert_eq!(nums(LevelMap { from: 3, to: 5, at: 3 }), [Some(0), Some(1), Some(2), Some(3), Some(4)]);
    assert_eq!(nums(LevelMap { from: 5, to: 3, at: 3 }), [Some(0), Some(1), Some(2), None, None]);
}

/// [undo-0, tests-0] Drawings and CAD quantities of a removed storey come back with it,
/// at their places; those put on a storey after a removal, or on a new storey, stay with
/// that storey. The window says what goes with a storey.
#[test]
fn a_storey_comes_back_with_what_was_on_it() {
    let mut app = with_storeys(4);
    fill(&mut app);
    let all = on(&app);
    let list = |app: &App| app.proj.underlays.iter().map(|u| (u.name.clone(), u.level)).collect::<Vec<_>>();
    let named = |l: &[(&str, usize)]| l.iter().map(|x| (x.0.to_string(), x.1)).collect::<Vec<_>>();
    app.remove_level(0);
    assert_eq!(list(&app), named(&[("dwg-2층", 0), ("dwg-3층", 1), ("dwg-4층", 2)]));
    assert_eq!(app.status, "'1층' 층과 함께 빠졌습니다 (Ctrl+Z로 되돌리기): 밑그림 1개, CAD 물량 1개");
    let gone = on(&app);
    for _ in 0..2 {
        app.undo();
        assert_eq!(on(&app), all, "(가)");
        app.redo();
        assert_eq!(on(&app), gone, "(가)");
    }
    // (나) put on 3층 (number 1 now) after 1층 went
    let mut app = with_storeys(3);
    app.remove_level(0);
    app.proj.underlays.push(underlay("dwg-3층", 1));
    app.proj.cad_qty.push(qty("q-3층", 1, 30.0));
    app.undo();
    assert_eq!(on(&app), (named(&[("dwg-3층", 2)]), vec![("q-3층".to_string(), 2, 30.0)]), "(나)");
    // (다) put on a new 3층, whose adding is undone: gone with it, and back with it
    let mut app = with_storeys(2);
    add_storey(&mut app, "3층");
    app.proj.underlays.push(underlay("dwg-3층", 2));
    app.proj.cad_qty.push(qty("q-3층", 2, 7.0));
    let all = on(&app);
    app.undo();
    assert_eq!((app.proj.levels.len(), on(&app)), (2, (vec![], vec![])), "(다)");
    app.redo();
    assert_eq!((app.proj.levels.len(), on(&app)), (3, all), "(다)");
}

/// [undo-1, tests-6] A run on the open model with a drawing, on a new storey and on an
/// empty one: the drawing is there, goes with undo and comes back with redo; through MCP
/// and the window.
#[test]
fn a_run_on_the_open_model_brings_its_drawing() {
    let dir = Dir::new("run");
    let dxf = dir.file("two-rooms.dxf", &crate::examples::builtin("floorprint-two-rooms.dxf").unwrap());
    for (mcp, l) in [(true, 2), (false, 2), (true, 1), (false, 1)] {
        let mut app = with_storeys(2);
        app.proj.underlays.push(underlay("mine.dxf", 0));
        let brief = run_args(l, &dxf);
        if mcp {
            let r = bridge(&mut app, "run_autonomous_bim", json!({ "brief": brief, "base": "current" }));
            assert!(r.contains("연결만 함"), "{r}");
        } else {
            window_run(&mut app, &brief, true);
            // [140, 141] the plan of the storey made, not its ceiling plan
            assert_eq!((app.view().level, app.view().ceiling), (l, false));
        }
        let mine = ("mine.dxf".to_string(), 0);
        let linked = |app: &App| app.proj.underlays.iter().map(|u| (u.path.clone(), u.level)).collect::<Vec<_>>();
        let both = vec![mine.clone(), (dxf.display().to_string(), l)];
        assert_eq!((linked(&app), steps(&app)), (both.clone(), (1, 0)), "MCP {mcp}, {l}");
        app.undo();
        assert_eq!((linked(&app), app.proj.levels.len(), steps(&app)), (vec![mine], 2, (0, 1)), "MCP {mcp}, {l}");
        app.redo();
        assert_eq!((linked(&app), app.proj.levels.len()), (both, 2.max(l + 1)), "MCP {mcp}, {l}");
    }
}

/// [undo-2, undo-7, tests-5; 131, 133, 146] Edits are one step only when they are of the
/// same cell with nothing in between: not a drag, a wall, a price, a drawing, an undo,
/// another field or another wall.
#[test]
fn only_edits_of_one_cell_in_a_row_are_one_step() {
    let drag = |app: &mut App, id: u64| {
        let (orig, next) = (app.proj.elements.clone(), app.proj.next_id);
        if let Some(Kind::Wall { a, b, .. }) = app.proj.get_mut(id).map(|e| &mut e.kind) {
            (a.x, b.x) = (a.x + 1_000.0, b.x + 1_000.0);
        }
        app.push_undo_state(orig, next);
        app.changed();
    };
    let h0 = |app: &App| app.proj.levels[0].height;
    // undo-2 (가): wall, 3000, drag, 3500
    let mut app = with_storeys(2);
    script(&mut app, "WALL p1=(0,0) p2=(5000,0)");
    height(&mut app, 0, 3_000.0);
    drag(&mut app, 1);
    height(&mut app, 0, 3_500.0);
    assert_eq!(steps(&app), (4, 0), "undo-2 (가)");
    app.undo();
    assert_eq!(h0(&app), 3_000.0, "undo-2 (가)");
    // undo-2 (나): 3500, price and drawing, a name; one of each of what is no step
    for beside in [
        (|p| p.prices.extend([("WALL".to_string(), 1.0)])) as fn(&mut Project),
        |p| p.underlays.push(underlay("a.dxf", 0)),
        |p| p.nwlinks.push(link("web:a.nwd")),
        |p| p.name.push('x'),
    ] {
        let mut app = with_storeys(2);
        height(&mut app, 0, 3_400.0);
        beside(&mut app.proj);
        height(&mut app, 0, 3_500.0);
        beside(&mut app.proj);
        level_edit(&mut app, |l| l[1].name = "이층".into());
        assert_eq!(steps(&app), (3, 0), "undo-2 (나)");
        app.undo();
        assert_eq!((h0(&app), app.proj.levels[1].name.as_str()), (3_500.0, "2층"), "undo-2 (나)");
        app.undo();
        assert_eq!(h0(&app), 3_400.0, "undo-2 (나)");
    }
    // a wall in between, from the screen and through MCP; the same cell in a row is one
    for mcp in [false, true] {
        let mut app = with_storeys(2);
        height(&mut app, 0, 3_000.0);
        if mcp {
            bridge(&mut app, "run_planscript", json!({ "script": "WALL p1=(0,0) p2=(5000,0)" }));
        } else {
            script(&mut app, "WALL p1=(0,0) p2=(5000,0)");
        }
        height(&mut app, 0, 3_050.0);
        height(&mut app, 0, 3_100.0);
        assert_eq!(steps(&app), (3, 0), "131, 133, 146 (MCP {mcp})");
    }
    let mut app = with_storeys(2);
    height(&mut app, 0, 3_000.0);
    app.undo();
    height(&mut app, 0, 3_500.0);
    assert_eq!(steps(&app), (1, 0), "131");
    app.undo();
    assert_eq!(h0(&app), 4_000.0, "131");

    // undo-7 (가): 3000, 2 s later 2700, undo, 1 s later 2500
    let two = |app: &mut App| {
        script(app, "WALL p1=(0,0) p2=(5000,0)");
        script(app, "WALL p1=(0,9000) p2=(5000,9000)");
    };
    let mut app = with_storeys(2);
    two(&mut app);
    wall_h(&mut app, 0.0, 1, 3_000.0);
    wall_h(&mut app, 2.0, 1, 2_700.0);
    app.undo();
    wall_h(&mut app, 3.0, 1, 2_500.0);
    assert_eq!(steps(&app), (4, 0), "undo-7 (가)");
    app.undo();
    assert_eq!(h_of(&app, 1), 3_000.0, "undo-7 (가)");
    // (나): wall 2700, storey 3300, wall 2500 within 1.5 s
    let mut app = with_storeys(2);
    script(&mut app, "WALL p1=(0,0) p2=(5000,0)");
    wall_h(&mut app, 0.0, 1, 2_700.0);
    height(&mut app, 0, 3_300.0);
    wall_h(&mut app, 1.0, 1, 2_500.0);
    assert_eq!(steps(&app), (4, 0), "undo-7 (나)");
    app.undo();
    assert_eq!((h_of(&app, 1), h0(&app)), (2_700.0, 3_300.0), "undo-7 (나)");
    // (다): the same field of two walls; then the same wall again and again
    let mut app = with_storeys(2);
    two(&mut app);
    wall_h(&mut app, 0.0, 1, 2_700.0);
    wall_h(&mut app, 0.5, 2, 2_700.0);
    assert_eq!(steps(&app), (4, 0), "undo-7 (다)");
    wall_h(&mut app, 1.0, 2, 2_800.0);
    wall_h(&mut app, 1.5, 2, 2_900.0);
    assert_eq!(steps(&app), (4, 0), "one wall in a row");
    app.undo();
    assert_eq!((h_of(&app, 1), h_of(&app, 2)), (2_700.0, 4_000.0));
}

/// [undo-3, tests-7; 139, 149] The view shown and the storeys chosen in the windows stay
/// on their storey when one below is removed and when that is undone; a choice of the
/// removed storey becomes all levels (none), the view the first one.
#[test]
fn views_and_windows_stay_on_their_storey() {
    for view in ["2층", "2층 - 전력", "2층 - 조정", "3층"] {
        let mut app = with_storeys(4);
        open_named(&mut app, view);
        app.remove_level(0);
        assert_eq!(app.view().name, view);
        app.undo();
        assert_eq!(app.view().name, view, "undone");
        app.redo();
        assert_eq!(app.view().name, view, "redone");
    }
    let mut app = with_storeys(4);
    let draft = |l: usize| crate::aibom::BomDraft { level: Some(l), edited: true, ..Default::default() };
    let set = |app: &mut App, l: usize| {
        app.sched_level = Some(l);
        app.proj.bom_draft = Some(draft(l));
        app.autobim.rb.base = Some(crate::brief::BriefBase::Current);
        app.autobim.rb.brief.level = l;
    };
    let held = |app: &App| (app.sched_level, app.proj.bom_draft.as_ref().unwrap().level, app.autobim.rb.brief.level);
    set(&mut app, 1);
    open_named(&mut app, "2층");
    app.import_cad_bytes("office-plan.dxf", None, &crate::examples::builtin("office-plan.dxf").unwrap());
    let importing = |app: &App| app.cad_import.as_ref().unwrap().level;
    app.remove_level(0);
    assert_eq!((held(&app), importing(&app)), ((Some(0), Some(0), 0), 0));
    app.undo();
    assert_eq!((held(&app), importing(&app)), ((Some(1), Some(1), 1), 1));
    // the storey they are on is removed: all levels, none, a new storey on top
    open_named(&mut app, "2층 - 전력");
    app.remove_level(1);
    assert_eq!((held(&app), app.cur_view), ((None, None, 3), 0));
    // 139, 149: the schedule on a storey a script added, undone
    let mut app = with_storeys(2);
    script(&mut app, "SHAFT pos=(1000,1000) levels=5");
    app.sched_level = Some(4);
    app.undo();
    assert_eq!((app.proj.levels.len(), app.sched_level), (2, None));
}

/// [undo-5, tests-21; 110, 115, 116, 144, 147, 148 by rule 1.2] Undo of a storey edit
/// leaves the names, scales and shown categories of the views, and the view shown.
#[test]
fn undo_leaves_the_views_as_they_are() {
    for by in ["window", "script", "mcp"] {
        let mut app = with_storeys(2);
        let i = app.proj.views.iter().position(|v| v.name == "2층 - 천장").unwrap();
        app.open_view(i);
        match by {
            "window" => height(&mut app, 0, 3_300.0),
            "script" => script(&mut app, "LEVEL \"1층\" h=3300"),
            _ => drop(bridge(&mut app, "run_planscript", json!({ "script": "LEVEL \"1층\" h=3300" }))),
        }
        let v = &mut app.proj.views[i];
        (v.name, v.scale, v.hidden) = ("내 평면".into(), 20, vec![]);
        app.open_view(5);
        let views = serde_json::to_string(&app.proj.views).unwrap();
        for (undo, h) in [(true, 4_000.0), (false, 3_300.0)] {
            if undo { app.undo() } else { app.redo() }
            assert_eq!((app.proj.levels[0].height, app.cur_view), (h, 5), "{by}");
            assert_eq!(serde_json::to_string(&app.proj.views).unwrap(), views, "{by}");
        }
        assert_eq!((app.proj.views[i].name.as_str(), app.proj.views[i].scale), ("내 평면", 20));
    }
}

/// [undo-8] A new project lets go of the files of the links of the one it replaces.
#[test]
fn a_new_project_lets_link_files_go() {
    let mut app = with_storeys(2);
    app.proj.nwlinks.push(link("web:x.nwd"));
    let f = Arc::new(crate::nwlink::Loaded::read(&crate::examples::builtin("coordination.nwd").unwrap()).unwrap());
    app.nw.put("web:x.nwd", f.clone());
    app.nw.sync(&app.proj, app.rev);
    assert!(Arc::strong_count(&f) > 1);
    app.new_project();
    assert_eq!(Arc::strong_count(&f), 1);
}

/// [undo-9] Building a model from a CAD drawing or an NWD twice: the second time makes
/// nothing, adds no step and keeps what can be redone.
#[test]
fn building_nothing_keeps_the_lists() {
    let dir = Dir::new("cad");
    let dxf = dir.file("office-plan.dxf", &crate::examples::builtin("office-plan.dxf").unwrap());
    for cad in [true, false] {
        let mut app = with_storeys(2);
        if cad {
            app.proj.underlays.push(underlay(&dxf.display().to_string(), 0));
            app.cad_qty_refresh();
        } else {
            app.proj.nwlinks.push(link("builtin:coordination.nwd"));
        }
        let build = |app: &mut App| {
            if cad {
                app.cad_to_model();
            } else {
                app.nw.sync(&app.proj, app.rev);
                app.nwd_build(0);
            }
        };
        build(&mut app);
        let n = app.proj.elements.len();
        assert!(if cad { n == 98 } else { n > 0 }, "{n}");
        assert_eq!(steps(&app), (1, 0));
        script(&mut app, "WALL p1=(0,-9000) p2=(5000,-9000)");
        app.undo();
        assert_eq!(steps(&app), (1, 1));
        let next = app.proj.next_id;
        build(&mut app);
        assert_eq!((app.proj.elements.len(), app.proj.next_id, steps(&app)), (n, next, (1, 1)), "CAD {cad}: {}", app.status);
    }
}

/// [undo-10] A placed part deleted: one step, and undo brings the definition back with
/// the placed ones; the number of a deleted part is not given to a new one.
#[test]
fn a_deleted_part_comes_back_with_undo() {
    let mut app = with_storeys(2);
    let mut parts = crate::parts::sample_library(&mut app.proj.next_id);
    parts.truncate(1);
    let id = parts[0].id;
    app.proj.parts = parts;
    app.snapshot();
    for x in [0.0, 2_000.0] {
        app.proj.add(0, Kind::Equip { p: p2(x, 0.0), w: 285.0, d: 285.0, h: 100.0, rot: 0.0, et: crate::model::EquipType::Custom(id), name: String::new() });
    }
    app.changed();
    let has = |app: &App| (app.proj.elements.len(), app.proj.parts.iter().map(|p| p.name.clone()).collect::<Vec<_>>());
    let placed = (2, vec!["배관 플랜지 150A".to_string()]);
    assert_eq!(has(&app), placed);
    app.open_part(id);
    app.part_act(crate::parts::Act::DeletePart);
    assert_eq!((has(&app), steps(&app)), ((0, vec![]), (2, 0)));
    // the counter as an undo of something older would leave it
    let next = std::mem::replace(&mut app.proj.next_id, id);
    app.part_new();
    let new = app.proj.parts.pop().unwrap();
    assert_ne!(new.id, id);
    app.proj.next_id = next;
    app.undo();
    assert_eq!((has(&app), app.proj.parts[0].id), (placed.clone(), id));
    app.redo();
    assert_eq!(has(&app), (0, vec![]));
    bridge(&mut app, "undo", json!({}));
    assert_eq!(has(&app), placed, "MCP");
}

/// [tests-20] The open file opened again as it is: no step, nothing to redo is lost,
/// nothing unsaved; a file that changed is a step (MCP). Refused over unsaved work with
/// the call's id (151).
#[test]
fn opening_the_open_file_again_is_no_step() {
    let dir = Dir::new("same");
    let mut app = with_storeys(2);
    for y in [0, 1_000, 2_000] {
        script(&mut app, &format!("WALL p1=(0,{y}) p2=(5000,{y})"));
    }
    app.undo();
    let f = dir.file("a.pbom", serde_json::to_string_pretty(&app.proj).unwrap().as_bytes());
    app.file = Some(f.clone());
    app.dirty = false;
    let open = json!({ "path": f.to_string_lossy() });
    app.dirty = true;
    let e = ask(&mut app, "load_project", open.clone());
    assert!(e["result"]["isError"]==false && app.dirty && e["id"] == json!(7), "151: {e}");
    app.dirty = false;
    bridge(&mut app, "load_project", open.clone());
    assert_eq!((steps(&app), app.dirty), ((2, 1), false), "MCP");
    app.load_from(&f);
    assert_eq!((steps(&app), app.dirty), ((2, 1), false), "the App");
    let mut p = app.proj.clone();
    p.prices.insert("WALL".into(), 1.0);
    dir.file("a.pbom", serde_json::to_string_pretty(&p).unwrap().as_bytes());
    bridge(&mut app, "load_project", open);
    assert_eq!((steps(&app), app.proj.prices.len()), ((3, 0), 1));
}

/// [reach-7; 142, 151, 167 to 169] What a new model leaves out is said: the BOM draft and
/// the views the user made too; without a base it is refused, with the call's id. A new
/// project nobody touched is one in both languages.
#[test]
fn a_new_model_says_what_it_leaves_out() {
    let run = |base: Option<&str>| match base {
        Some(b) => json!({ "brief": { "preset": "office" }, "base": b }),
        None => json!({ "brief": { "preset": "office" } }),
    };
    // a draft edited by hand only
    let mut app = with_storeys(2);
    app.proj.bom_draft = Some(crate::aibom::BomDraft { edited: true, ..Default::default() });
    let e = ask(&mut app, "run_autonomous_bim", run(None));
    assert!(e["result"]["isError"]==true&&e["result"]["content"][0]["text"].as_str().is_some_and(|m| m.contains("다른 것(BOM 초안)") && m.contains("base가 필요합니다")), "{e}");
    assert_eq!(e["id"], json!(7), "151");
    assert_eq!(steps(&app), (0, 0));
    // with a price, a part, a quantity, a named view and one of the user's own
    app.proj.prices.insert("WALL".into(), 77_000.0);
    app.proj.parts = crate::parts::sample_library(&mut app.proj.next_id);
    app.proj.parts.truncate(1);
    app.proj.cad_qty.push(qty("q", 0, 1.0));
    app.proj.views[0].name = "내 평면".into();
    let mut own = app.proj.views[1].clone();
    own.name = "검토용".into();
    app.proj.views.push(own);
    let r = bridge(&mut app, "run_autonomous_bim", run(Some("new")));
    assert!(r.contains("단가 1개, 부품 1개, CAD 물량 1개, BOM 초안, 직접 만든 뷰 2개는 이 결과에 없음. UNDO로 돌아갑니다"), "{r}");
    app.undo();
    assert!(app.proj.bom_draft.is_some() && app.proj.views.iter().any(|v| v.name == "검토용"));
    // a new project as the program makes it in English, taken as untouched
    let mut p = Project::blank();
    p.name = "New Project".into();
    for (l, name) in p.levels.iter_mut().zip(["Level 1", "Level 2"]) {
        l.name = name.into();
    }
    for v in &mut p.views {
        for (ko, en) in [("1층", "Level 1"), ("2층", "Level 2"), ("천장", "Ceiling"), ("배관", "Plumbing"), ("전력", "Power"), ("조정", "Coordination")] {
            v.name = v.name.replace(ko, en);
        }
    }
    open(&mut app, p);
    bridge(&mut app, "run_autonomous_bim", run(None));
    assert!(app.run_record.is_some());
    // 142: a new model is applied whatever changed since its run started
    let res = app.proj.clone();
    let (start, rec) = (Project::blank(), app.run_record.clone().unwrap());
    let mut app = with_storeys(2);
    script(&mut app, "WALL p1=(0,0) p2=(5000,0)");
    app.apply_run_result(res, false, Some(&start), rec).expect("142");
    assert_eq!(steps(&app), (2, 0), "142");
}

/// Undo-spec 1.9 (2f 2.2): a run on 2F makes the three risers of the 1F run larger; undo
/// brings the sizes and the record back, redo the larger ones; both ways of running.
#[test]
fn undo_of_a_run_brings_the_riser_sizes_back() {
    let brief = json!({ "preset": "office", "level": 1, "floor_height_mm": 3900 });
    // DN of every riser of 1F, by id
    let sizes = |app: &App| crate::mepnet::riser_groups(&app.proj).iter().flat_map(|g| &g.stubs).filter(|s| s.level == 0).map(|s| (s.id, s.size)).collect::<BTreeMap<_, _>>();
    for mcp in [false, true] {
        let mut p = Project::blank();
        p.levels = [("B1", -3_900.0), ("1F", 0.0), ("2F", 3_900.0)].map(|(n, elev)| Level { name: n.into(), elev, height: 3_900.0 }).into();
        p.make_default_views();
        let mut app = headless();
        open(&mut app, p);
        let run = |app: &mut App| {
            if mcp {
                bridge(app, "run_autonomous_bim", json!({ "brief": brief, "base": "current" }));
            } else {
                window_run(app, &brief, true);
            }
        };
        run(&mut app);
        app.remove_level(0);
        let (small, rec, table) = (sizes(&app), app.run_record.clone().unwrap(), json!(app.proj.run_table));
        run(&mut app);
        let (large, rec2) = (sizes(&app), app.run_record.clone().unwrap());
        let mut grown: Vec<(f32, f32)> = small.iter().filter_map(|(id, d)| large.get(id).filter(|l| *l != d).map(|l| (*d, *l))).collect();
        grown.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(grown, [(50.0, 65.0), (50.0, 65.0), (100.0, 125.0)], "MCP {mcp}");
        app.undo();
        assert_eq!(sizes(&app), small, "MCP {mcp}");
        assert!(Arc::ptr_eq(app.run_record.as_ref().unwrap(), &rec) && json!(app.proj.run_table) == table, "MCP {mcp}");
        app.redo();
        assert_eq!(sizes(&app), large, "MCP {mcp}");
        assert!(Arc::ptr_eq(app.run_record.as_ref().unwrap(), &rec2), "MCP {mcp}");
    }
}

// ---------------------------------------------------------------------------------
// Undo-spec 2: the values of tests-11 and tests-12, by their numbers

/// Removing 2층 of three (119 to 126, 138) and the only storey (137).
#[test]
fn removing_a_storey_moves_every_number() {
    let mut app = with_storeys(3);
    for l in 0..3 {
        app.proj.add(l, Kind::Column { p: p2(0.0, 0.0), w: 400.0, d: 400.0, h: 4_000.0 });
    }
    for (l, n) in ["a", "b", "c"].iter().enumerate() {
        app.proj.underlays.push(underlay(n, l));
        app.proj.cad_qty.push(qty(n, l, 1.0));
    }
    app.remove_level(1);
    assert_eq!(app.proj.elements.iter().map(|e| (e.level, e.id)).collect::<Vec<_>>(), [(0, 1), (1, 3)], "119, 120");
    let ac = |v: Vec<(String, usize)>| assert_eq!(v, [("a".to_string(), 0), ("c".to_string(), 1)], "122 to 125");
    ac(on(&app).0);
    ac(on(&app).1.into_iter().map(|x| (x.0, x.1)).collect());
    let names: Vec<(&str, usize)> = app.proj.views.iter().map(|v| (v.name.split(" - ").next().unwrap(), v.level)).collect();
    assert_eq!(names, [("1층", 0), ("3층", 1)].repeat(6), "121");
    assert!(app.dirty, "138");
    // 126: only a storey with no views of its own is left: it gets the usual six
    let mut app = with_storeys(1);
    script(&mut app, "LEVEL \"옥상\" h=3000");
    // LEVEL now creates three views. Use the original no-view fixture explicitly.
    app.proj.views.retain(|v|v.level==0);app.cur_view=0;
    app.remove_level(0);
    assert_eq!(app.proj.views.iter().map(|v| (v.name.clone(), v.level)).collect::<Vec<_>>(), ["옥상 - HVAC", "옥상 - 천장", "옥상 - 배관", "옥상 - 전력", "옥상", "옥상 - 조정"].map(|n| (n.to_string(), 0)), "126");
    // 137: the only storey stays
    let mut app = with_storeys(1);
    app.remove_level(0);
    assert_eq!((app.proj.levels.len(), steps(&app)), (1, (0, 0)), "137");
}

/// The run record without a storey (221 to 226). The brief is as it was given: its
/// storeys are read from `levels`, the earlier runs from the table (2f 1).
#[test]
fn the_run_record_follows_a_removed_storey() {
    // storey i made by run `runs[i]`, the last run over `last`
    let rec = |runs: &[usize], last: Vec<usize>| {
        let mut p = Project::blank();
        p.levels = (0..runs.len()).map(|i| Level { name: format!("S{i}"), elev: 4_000.0 * i as f32, height: 4_000.0 }).collect();
        p.make_default_views();
        let nos: std::collections::BTreeSet<usize> = runs.iter().copied().collect();
        let of = |no: usize| (0..runs.len()).filter(|i| runs[*i] == no).collect::<Vec<_>>();
        p.run_table = RunTable { rows: runs.iter().enumerate().map(|(i, no)| row(i, *no)).collect(), log: nos.into_iter().map(|no| log_entry(no, of(no), None)).collect(), ..Default::default() };
        record_of(p, last)
    };
    let rows = |r: &RunRecord| r.model.run_table.rows.iter().map(|x| (x.level, x.run_no)).collect::<Vec<_>>();
    let issues = |r: &RunRecord| r.issues.iter().map(|i| (i.message.clone(), i.level)).collect::<Vec<_>>();
    let s = |i: usize| format!("S{i}");
    // 221, 222: a run over three storeys: 0..2, from storey 0, two of them; without the
    // storey below a run over 1..3: 1..2, storey 1, one
    let r = rec(&[0, 0, 0], vec![0, 1, 2]).without_level(0).unwrap();
    assert_eq!((r.levels.clone(), r.levels.lowest(), r.levels.iter().count()), (Storeys::from(0..2), Some(0), 2), "221, 222");
    let r = rec(&[0, 1, 1], vec![1, 2]).without_level(1).unwrap();
    assert_eq!((r.levels.clone(), r.levels.lowest(), r.levels.iter().count()), (Storeys::from(1..2), Some(1), 1), "221, 222");
    // 223 to 225: runs on 0, 1 and 2, storey 1 removed: 1..2, one storey, the run on 0 stays
    let r = rec(&[0, 1, 2], vec![2]).without_level(1).unwrap();
    assert_eq!((r.levels.clone(), rows(&r)), (Storeys::from(1..2), vec![(0, 0), (1, 2)]), "223 to 225");
    // 226: the problems move with their storeys; a removed storey leaves no problem behind
    let mut before = rec(&[0, 0, 0], vec![0, 1, 2]);
    let global = PipelineIssue::new("시험", None, "global".into(), false);
    before.issues.push(global.clone());
    before.model.run_table.log[0].issues.push(global);
    let r = before.without_level(1).unwrap();
    let expected = [(s(0), Some(0)), (s(2), Some(1)), ("global".into(), None)];
    assert_eq!(issues(&r), expected, "226");
    let log = &r.model.run_table.log[0].issues;
    assert_eq!(log.iter().map(|i| (i.message.clone(), i.level)).collect::<Vec<_>>(), expected, "226 log");
    assert_eq!(r.model.run_table.live_issues().iter().map(|i| (i.message.clone(), i.level)).collect::<Vec<_>>(), expected, "226 live");
    // the last run's storey removed under the storeys of the run before: that run's
    // problems are moved once
    let r = rec(&[1, 0, 0], vec![0]).without_level(0).unwrap();
    assert_eq!((r.levels.clone(), issues(&r)), (Storeys::from(0..2), vec![(s(1), Some(0)), (s(2), Some(1))]), "226");
}

/// 111, 130, 145, 153, 166, 109: the lists, the next number, the record, prices and path.
#[test]
fn undo_keeps_what_is_not_its_own() {
    // 111: two walls, a storey removed, undone, a new wall
    let mut app = with_storeys(2);
    for y in [0, 1_000] {
        script(&mut app, &format!("WALL p1=(0,{y}) p2=(5000,{y})"));
    }
    app.remove_level(1);
    app.undo();
    script(&mut app, "WALL p1=(0,2000) p2=(5000,2000)");
    assert_eq!(app.proj.elements.iter().map(|e| e.id).collect::<Vec<_>>(), [1, 2, 3], "111");
    // 130: something new after an undo: nothing to redo
    let mut app = with_storeys(2);
    script(&mut app, "WALL p1=(0,0) p2=(5000,0)\nWALL p1=(0,1000) p2=(5000,1000)");
    app.undo();
    script(&mut app, "WALL p1=(0,0) p2=(5000,0)");
    assert_eq!(steps(&app), (1, 0), "130");
    // 153: a run on 2층 after one on 1층 keeps the first; 145: an edit undone keeps both
    let mut app = with_storeys(2);
    for l in 0..2 {
        bridge(&mut app, "run_autonomous_bim", json!({ "brief": { "preset": "office", "level": l, "floor_height_mm": 4000 }, "base": "current" }));
    }
    let rec = app.run_record.clone().expect("record");
    assert_eq!((rec.levels.clone(), rec.model.run_table.rows.iter().map(|r| (r.level, r.run_no)).collect::<Vec<_>>()), (Storeys::from(1..2), vec![(0, 0), (1, 1)]), "153");
    assert_eq!(json!(rec.model.run_table), json!(app.proj.run_table), "153");
    height(&mut app, 0, 4_100.0);
    app.undo();
    assert!(app.run_record.as_ref().is_some_and(|r| Arc::ptr_eq(r, &rec)), "145");
    // 166: undo through MCP leaves a price and the path
    let mut app = with_storeys(2);
    script(&mut app, "LEVEL \"1층\" h=3300");
    app.proj.prices.insert("WALL".into(), 77_000.0);
    app.file = Some(PathBuf::from("B.pbom"));
    bridge(&mut app, "undo", json!({}));
    assert_eq!((app.proj.levels[0].height, app.proj.prices.get("WALL"), app.file.clone()), (4_000.0, Some(&77_000.0), Some(PathBuf::from("B.pbom"))), "166");
    // 109: only the number of views differs
    let (a, mut b) = (Project::blank(), Project::blank());
    b.views.pop();
    assert!(matches!(UndoEntry::for_change(&a, &b, false, 0, None), Some(UndoEntry::Model(_))), "109");
}

/// 136, 152, 160, 165: what is selected or hidden for now goes with its element.
#[test]
fn selected_and_hidden_things_go_with_their_elements() {
    for by in ["undo", "mcp", "remove"] {
        let mut app = with_storeys(2);
        script(&mut app, "WALL p1=(0,0) p2=(5000,0)");
        app.snapshot();
        app.proj.add(1, wall(0.0, 4_000.0));
        app.changed();
        app.sel = [1, 2].into_iter().collect();
        app.temp_hidden = [1, 2].into_iter().collect();
        match by {
            "undo" => app.undo(),
            "mcp" => drop(bridge(&mut app, "undo", json!({}))),
            _ => app.remove_level(1),
        }
        assert_eq!((app.sel.iter().copied().collect::<Vec<_>>(), app.temp_hidden.iter().copied().collect::<Vec<_>>()), (vec![1], vec![1]), "{by}");
    }
    // the MCP server on its own
    let mut srv = crate::mcp::McpServer::new(Project::blank());
    let mut call = |tool: &str, args: Value| {
        srv.handle_json_str(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }).to_string());
        srv.selected.clone()
    };
    call("run_planscript", json!({ "script": "WALL p1=(0,0) p2=(5000,0)" }));
    call("run_planscript", json!({ "script": "WALL p1=(0,1000) p2=(5000,1000)" }));
    assert_eq!(call("select_elements", json!({ "ids": [1, 2] })), [1, 2]);
    assert_eq!(call("undo", json!({})), [1], "165");
}

/// A drawing in use by the CAD quantity and scale windows follows its own storey.
#[test]
fn cad_windows_stay_with_their_drawing() {
    let mut app = with_storeys(3);
    fill(&mut app);
    app.cadqty.open = true;
    app.cad_scale.open = true;
    app.cadqty.which = 2;
    app.cad_scale.which = 2;
    let check = |app: &App, n| {
        assert_eq!((app.cadqty.which, app.cad_scale.which), (n, n));
        assert_eq!(app.proj.underlays[n].name, "dwg-3층");
    };
    app.remove_level(0);
    check(&app, 1);
    bridge(&mut app, "undo", json!({}));
    check(&app, 2);
    app.redo();
    check(&app, 1);
    app.remove_level(1);
    assert!(!app.cadqty.open && !app.cad_scale.open);
}

/// A drawing re-used in a run and then unlinked by hand must not cost the original.
#[test]
fn undo_a_run_keeps_an_older_link_to_the_same_drawing() {
    let dir = Dir::new("reused");
    let dxf = dir.file("two-rooms.dxf", &crate::examples::builtin("floorprint-two-rooms.dxf").unwrap());
    for level in [0, 1] {
        let mut app = with_storeys(2);
        let mut mine = underlay(&dxf.to_string_lossy(), level);
        mine.unit_mm = 10.0;
        app.proj.underlays.push(mine.clone());
        window_run(&mut app, &run_args(1, &dxf), true);
        assert_eq!(app.proj.underlays.len(), 2);
        app.proj.underlays.pop();
        app.undo();
        assert_eq!(json!(app.proj.underlays), json!([mine]), "undo, storey {level}");
        app.redo();
        assert_eq!(json!(app.proj.underlays), json!([mine]), "redo, storey {level}");
    }
}

/// 2f 0.1, rest-6. The real App and its MCP bridge take turns. At every stop compare
/// the immediate verdict, unrounded score and critical list to a grid edit and a file
/// reopened without the in-memory record. Check exact model restoration separately.
#[test]
fn storey_history_restores_the_scored_model() {
    use crate::autobim::score_current;
    use crate::bimcheck::{BimScorecard, DefectSeverity};
    fn signature(card: &BimScorecard) -> Value {
        let mut critical = card.defects.iter().filter(|d| d.severity == DefectSeverity::Critical)
            .map(|d| (d.level, &d.code, &d.message)).collect::<Vec<_>>();
        critical.sort();
        json!([card.verdict, card.total_score, card.critical_defects(), card.critical_hidden, critical])
    }
    let dir = Dir::new("score");
    let dxf = dir.file("plan.dxf", &crate::examples::builtin("floorprint-two-rooms.dxf").unwrap());
    let mut reader = headless();
    let mut checked = 0;
    let mut check = |app: &App, label: &str| {
        let p = &app.proj;
        let rec = app.run_record.as_deref().unwrap();
        let card = score_current(p, Some(rec));
        let score = signature(&card);
        let mut grid = p.clone();
        grid.add(0, Kind::Grid { a: p2(-9000.0, -9000.0), b: p2(-9000.0, 30000.0), label: "Z".into() });
        let file = dir.file(&format!("s{checked}.pbom"), &serde_json::to_vec_pretty(p).unwrap());
        reader.load_from(&file);
        assert_eq!(reader.file.as_ref(), Some(&file));
        assert!(reader.run_record.is_none());
        let after_grid = signature(&score_current(&grid, Some(rec)));
        let reopened = signature(&score_current(&reader.proj, None));
        let rows: Vec<_> = p.run_table.rows.iter().map(|x| (x.level, x.run_no)).collect();
        let log: Vec<_> = p.run_table.log.iter().map(|x| &x.storeys).collect();
        let levels = rec.levels.iter().collect::<Vec<_>>();
        let links: Vec<_> = p.underlays.iter().map(|u| (u.name.as_str(), u.level)).collect();
        let qty: Vec<_> = p.cad_qty.iter().map(|q| (q.level, q.qty)).collect();
        eprintln!("history {} {}", label, json!({"levels":p.levels.len(), "elements":p.elements.len(), "rows":rows, "log":log, "record":levels, "drawings":links, "qty":qty, "view":app.view().level, "schedule":app.sched_level, "score":card.total_score, "verdict":card.verdict, "critical":card.critical_defects(), "grid_ok":after_grid==score, "reopen_ok":reopened==score}));
        assert_eq!(score, after_grid, "{label} grid");
        assert_eq!(score, reopened, "{label} file");
        assert_eq!(rec.model.run_table, p.run_table, "{label} record");
        assert_eq!(reader.proj.run_table.rows.iter().map(|x| (x.level, x.run_no)).collect::<Vec<_>>(), rows);
        assert!(p.underlays.iter().all(|u| u.level < p.levels.len()) && p.cad_qty.iter().all(|q| q.level < p.levels.len()), "{label}");
        checked += 1;
        (serde_json::to_vec(p).unwrap(), score)
    };
    let mut app = with_storeys(2);
    fill(&mut app);
    window_run(&mut app, &json!({"preset":"office","level":0,"floor_height_mm":4000,
        "budget_krw":90000000,"target_score":93,"fire_supply_mpa":0.1,
        "ref_obstacles":[[[0,2000,2500],[24000,6000,7700]]]}), true);
    let b = &app.proj.run_table.building;
    assert_eq!(b.ref_boxes.len(), 1);
    assert_eq!((b.budgets[0].value, b.targets[0].value), (Some(90000000.0), Some(93.0)));
    assert!((b.pressures[0].value.unwrap() - 0.1).abs() < 1e-6);
    let before = check(&app, "before");
    bridge(&mut app, "run_autonomous_bim", json!({"brief":run_args(2,&dxf),"base":"current"}));
    app.proj.cad_qty.push(qty("new", 2, 37.0));
    let at = app.proj.views.iter().position(|v| v.level == 2).unwrap();
    app.open_view(at);
    app.sched_level = Some(2);
    let added = check(&app, "added");
    assert_eq!(app.proj.run_table.rows.iter().map(|r| (r.level, r.run_no)).collect::<Vec<_>>(), [(0,0), (2,1)]);
    assert_eq!(app.proj.underlays.len(), 3);
    assert!(app.proj.elements.iter().all(|e| e.level != 1));
    app.remove_level(1);
    let deleted = check(&app, "deleted");
    assert_eq!((app.view().level, app.sched_level), (1, Some(1)));
    assert_eq!(app.proj.run_table.rows.iter().map(|r| (r.level, r.run_no)).collect::<Vec<_>>(), [(0,0), (1,1)]);
    assert_eq!(app.proj.run_table.log[1].storeys, [1]);
    assert_eq!(app.proj.underlays.iter().map(|u| u.level).collect::<Vec<_>>(), [0,1]);
    assert_eq!(app.proj.cad_qty.iter().map(|q| (q.level, q.qty)).collect::<Vec<_>>(), [(0,10.0),(1,37.0)]);
    bridge(&mut app, "undo", json!({}));
    assert!(check(&app, "undo-delete") == added);
    assert_eq!((app.view().level, app.sched_level), (2, Some(2)));
    app.redo();
    assert!(check(&app, "redo-delete") == deleted);
    app.undo();
    assert!(check(&app, "undo-delete-again") == added);
    app.undo();
    assert!(check(&app, "undo-add") == before);
    assert_eq!(app.sched_level, None);
    bridge(&mut app, "redo", json!({}));
    assert!(check(&app, "redo-add") == added);
    bridge(&mut app, "redo", json!({}));
    assert!(check(&app, "redo-both") == deleted);
    assert_eq!(checked, 9);
}

/// Three links with exactly the same saved fields. The order of the links is
/// changed after the run. Looking up a link by path, value or ordinal fails here.
#[test]
fn duplicate_cad_links_follow_their_own_history() {
    let dir = Dir::new("twins");
    let path = dir.file("identical.dxf", &crate::examples::builtin("floorprint-two-rooms.dxf").unwrap());
    let mut app = with_storeys(3);
    app.proj.cad_qty.push(qty("L2", 1, 20.0));
    window_run(&mut app, &run_args(1, &path), true);
    assert_eq!(app.proj.underlays.len(), 1);
    let run = app.proj.underlays[0].clone();
    for _ in 0..2 {
        app.proj.underlays.push(run.drawing.clone());
    }
    let a = app.proj.underlays[1].clone();
    let b = app.proj.underlays[2].clone();
    assert_eq!(app.proj.underlays, [a.clone(), a.clone(), a.clone()]);
    assert!(!a.same_link(&run) && !a.same_link(&b) && !b.same_link(&run));
    app.proj.underlays.swap(0, 1);
    app.cadqty.open = true;
    app.cadqty.which = 2;
    app.cad_scale.open = true;
    app.cad_scale.which = 0;
    let check = |app: &App, restored: bool, l: usize| {
        let links = &app.proj.underlays;
        let last = 1 + usize::from(restored);
        assert_eq!(links.len(), last + 1);
        assert!(links[0].same_link(&a) && links[last].same_link(&b));
        if restored {
            assert!(links[1].same_link(&run));
        }
        assert!(links.iter().all(|u| u.level == l && u.unit_mm == run.unit_mm));
        assert_eq!((app.cadqty.open, app.cadqty.which, app.cad_scale.open, app.cad_scale.which), (true, last, true, 0));
        assert_eq!(app.proj.cad_qty.iter().map(|q| (&*q.item, q.level, q.qty)).collect::<Vec<_>>(), [("L2", l, 20.0)]);
    };
    for _ in 0..3 {
        bridge(&mut app, "undo", json!({}));
        check(&app, false, 1);
        app.redo();
        check(&app, true, 1);
    }
    app.remove_level(0);
    check(&app, true, 0);
    app.undo();
    check(&app, true, 1);
    app.undo();
    check(&app, false, 1);
    bridge(&mut app, "redo", json!({}));
    check(&app, true, 1);
    app.redo();
    check(&app, true, 0);
    let file = dir.0.join("twins.pbom");
    app.file = Some(file.clone());
    app.save_project(false);
    let saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let mut expected = run.drawing.clone();
    expected.level = 0;
    assert_eq!(saved["underlays"], json!([expected, expected, expected]));
    let mut fresh = headless();
    fresh.load_from(&file);
    assert!(same_as_file(&app.proj, &fresh.proj));
    assert_eq!(app.proj.underlays, fresh.proj.underlays);
    assert!(!fresh.proj.underlays[1].same_link(&run));
    assert!(!fresh.proj.underlays[0].same_link(&fresh.proj.underlays[2]));
    assert_eq!((fresh.proj.cad_qty[0].level, fresh.proj.cad_qty[0].qty), (0, 20.0));
}

/// Use the link manager's remove and pick-again paths. Scale rollback belongs
/// only to its own link, even when the two windows are showing other links.
#[test]
fn duplicate_cad_links_unlink_and_repick() {
    let dir = Dir::new("repick");
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let path = dir.file("plan.dxf", &data);
    let mut app = with_storeys(2);
    window_run(&mut app, &run_args(1, &path), true);
    let run = app.proj.underlays[0].clone();
    app.proj.cad_qty.push(qty("L2", 1, 20.0));
    for _ in 0..2 {
        app.import_cad_bytes("plan.dxf", Some(&path), &data);
        app.confirm_cad_import();
    }
    let scale = |app: &mut App, i, k| {
        app.measure = Some((p2(0.0, 0.0), p2(100.0, 0.0)));
        app.cad_scale.which = i;
        app.cad_scale.open = true;
        app.scale_cad_by(k);
    };
    scale(&mut app, 2, 10.0);
    app.open_cad_qty(0);
    app.cad_scale.which = 1;
    app.unlink_cad(1);
    assert!(app.cadqty.open && !app.cad_scale.open);
    assert_eq!(app.proj.underlays[1].unit_mm, 10_000.0);
    app.undo_cad_scale();
    assert_eq!(app.proj.underlays[1].unit_mm, 1_000.0);
    scale(&mut app, 1, 10.0);
    scale(&mut app, 0, 2.0);
    app.cad_scale.which = 1;
    app.relink_cad(0, "plan.dxf", Some(&path), &data);
    assert!(!app.proj.underlays[0].same_link(&run));
    assert!(!app.cadqty.open && app.cad_scale.open);
    app.undo_cad_scale();
    assert_eq!(app.proj.underlays[0].unit_mm, 2_000.0);
    app.unlink_cad(0);
    assert_eq!((app.cad_scale.open, app.cad_scale.which), (true, 0));
    app.undo_cad_scale();
    let manual = app.proj.underlays[0].clone();
    for _ in 0..3 {
        app.undo();
        assert_eq!(app.proj.underlays, [manual.clone()]);
        assert!(app.proj.underlays[0].same_link(&manual));
        assert_eq!(app.proj.underlays[0].unit_mm, 10_000.0);
        bridge(&mut app, "redo", json!({}));
        assert_eq!(app.proj.underlays, [manual.clone()]);
        assert_eq!((app.proj.cad_qty[0].level, app.proj.cad_qty[0].qty), (1, 20.0));
    }
}

/// A legacy project has plain underlays and no link IDs. An identical re-open
/// must preserve both live tokens and history. A view-only edit swaps both.
#[test]
fn duplicate_cad_links_in_legacy_files() {
    let dir = Dir::new("legacy");
    let mut app = with_storeys(2);
    let mut old = json!(app.proj);
    let link = json!({"path":"old.dxf","name":"same","level":1,"unit_mm":10000.0,"offset":[0.0,0.0]});
    old["underlays"] = json!([link, link]);
    let file = dir.file("old.pbom", &serde_json::to_vec(&old).unwrap());
    app.load_from(&file);
    let one = app.proj.underlays[0].clone();
    let two = app.proj.underlays[1].clone();
    assert_eq!(one, two);
    assert!(!one.same_link(&two));
    assert!(one.snap && one.visible && one.halftone && one.hidden_layers.is_empty());
    let args = json!({"path":file});
    bridge(&mut app, "load_project", args.clone());
    assert_eq!(steps(&app), (0, 0));
    assert!(app.proj.underlays[0].same_link(&one));
    let name = app.proj.views[0].name.clone();
    old["views"][0]["name"] = json!("external");
    dir.file("old.pbom", &serde_json::to_vec(&old).unwrap());
    bridge(&mut app, "load_project", args);
    assert_eq!(steps(&app), (1, 0));
    assert_eq!(app.proj.views[0].name, "external");
    let swapped = app.proj.underlays[0].clone();
    assert!(!swapped.same_link(&one));
    bridge(&mut app, "undo", json!({}));
    assert_eq!(app.proj.views[0].name, name);
    assert!(app.proj.underlays[0].same_link(&one) && app.proj.underlays[1].same_link(&two));
    bridge(&mut app, "redo", json!({}));
    assert_eq!(app.proj.views[0].name, "external");
    assert!(app.proj.underlays[0].same_link(&swapped));
}

/// Preserve the surviving rows' actual empty cells and the count of storeys
/// each run started with, both in the project and in its record (2g / 2h).
#[test]
fn history_keeps_empty_cells_and_existing_storeys() {
    let mut app = headless();
    full_model(&mut app, 4);
    let check = |app: &App, source: &[usize], kept| {
        let rec = app.run_record.as_ref().unwrap();
        for t in [&app.proj.run_table, &rec.model.run_table] {
            assert_eq!(t.rows.len(), source.len());
            assert_eq!(t.log.iter().map(|e| e.kept_levels).collect::<Vec<_>>(), [0, kept]);
            for (l, &i) in source.iter().enumerate() {
                let r = &t.rows[l];
                assert_eq!(r.level, l);
                assert_eq!(r.empty_cells, row(i, r.run_no).empty_cells);
                assert_eq!(r.empty_cells.len(), 1);
                assert_eq!(r.empty_cells[0].room, format!("S{i}"));
            }
            let expected = source.iter().enumerate().map(|(l, i)| (Some(l), format!("S{i}"))).collect::<Vec<_>>();
            assert_eq!(t.log.iter().flat_map(|e| &e.issues).map(|i| (i.level, i.message.clone())).collect::<Vec<_>>(), expected);
            assert_eq!(t.report_brief().unwrap().kept_levels, kept);
        }
    };
    check(&app, &[0, 1, 2, 3], 2);
    app.remove_level(1);
    check(&app, &[0, 2, 3], 1);
    app.remove_level(1);
    check(&app, &[0, 3], 1);
    bridge(&mut app, "undo", json!({}));
    check(&app, &[0, 2, 3], 1);
    app.undo();
    check(&app, &[0, 1, 2, 3], 2);
    app.redo();
    check(&app, &[0, 2, 3], 1);
    bridge(&mut app, "redo", json!({}));
    check(&app, &[0, 3], 1);
}

#[test]
fn history_caps_at_two_hundred() {
    let mut app = with_storeys(1);
    for n in 1..=201 {
        script(&mut app, &format!("LEVEL \"1층\" h={}", 4000 + n));
        assert_eq!(steps(&app), (n.min(200), 0));
    }
    for n in 1..=200 {
        app.undo();
        assert_eq!(steps(&app), (200 - n, n));
        assert_eq!(app.proj.levels[0].height, (4201 - n) as f32);
    }
    app.undo();
    assert_eq!(app.proj.levels[0].height, 4001.0);
    for _ in 0..200 { app.redo(); }
    assert_eq!(steps(&app), (200, 0));
    assert_eq!(app.proj.levels[0].height, 4201.0);
}

/// Deliver an actual DXF via the same dispatch as the browser file inbox.
fn picked_dxf(app: &mut App, request: usize, name: &str) {
    app.file_opened(Ok(crate::platform::Picked {
        purpose: crate::platform::Purpose::CadRelink(request),
        name: name.into(),
        path: None,
        bytes: crate::examples::builtin("floorprint-two-rooms.dxf").unwrap().to_vec(),
    }));
}

#[test]
fn pending_cad_relink_tracks_a_restored_floor() {
    let mut app = with_storeys(3);
    fill(&mut app);
    app.proj.underlays[1].unit_mm = 10_000.0;
    let keep = app.proj.underlays[0].clone();
    app.remove_level(0);
    let request = app.start_cad_relink(0).unwrap();
    bridge(&mut app, "undo", json!({}));
    picked_dxf(&mut app, request, "chosen.dxf");
    assert!(app.proj.underlays[0].same_link(&keep));
    assert_eq!(app.proj.underlays[0], keep);
    assert_eq!(steps(&app), (0, 1));
    let check = |a: &App, l: usize| {
        let u = &a.proj.underlays[l];
        assert_eq!((&*u.name, u.level, u.unit_mm), ("chosen.dxf", l, 10_000.0));
        assert_eq!((a.proj.cad_qty[l].level, a.proj.cad_qty[l].qty), (l, 20.0));
    };
    check(&app, 1);
    app.redo();
    check(&app, 0);
    app.undo();
    check(&app, 1);
    app.remove_level(2);
    assert_eq!(steps(&app), (1, 0));
    app.redo();
    check(&app, 1);
    assert_eq!(app.proj.levels.len(), 2);
}

#[test]
fn pending_cad_relink_rejects_expired_replies() {
    for case in 0..7 {
        let mut app = with_storeys(3);
        fill(&mut app);
        let ticket = app.start_cad_relink(1).unwrap();
        match case {
            0 => app.unlink_cad(1),
            1 => { app.remove_level(1); app.undo(); }
            2 => {
                let later = app.start_cad_relink(1).unwrap();
                picked_dxf(&mut app, later, "recent.dxf");
                assert_eq!(app.proj.underlays[1].name, "recent.dxf");
            }
            3 => { let _cancelled = app.start_cad_relink(1).unwrap(); }
            4 => {
                // Even the exact same link tokens cannot carry requests into another document.
                let mut other = app.proj.clone();
                other.name = "other".into();
                app.replace_project(other, None);
            }
            5 => {
                let other = app.proj.clone();
                app.swap_project(other, None);
                let pending = app.start_cad_relink(1).unwrap();
                assert_ne!(pending, ticket);
            }
            _ => picked_dxf(&mut app, ticket, "once.dxf"),
        }
        app.dirty = false;
        let before = (json!(app.proj), steps(&app), app.status.clone(), app.cad.files.len());
        picked_dxf(&mut app, ticket, "late.dxf");
        assert_eq!((json!(app.proj), steps(&app), app.status.clone(), app.cad.files.len()), before, "case {case}");
        assert!(!app.dirty);
    }
}

#[test]
fn pending_cad_relink_keeps_independent_choosers() {
    let mut app = with_storeys(2);
    fill(&mut app);
    let one = app.start_cad_relink(0).unwrap();
    let two = app.start_cad_relink(1).unwrap();
    picked_dxf(&mut app, two, "B.dxf");
    picked_dxf(&mut app, one, "A.dxf");
    assert_eq!(on(&app).0, [("A.dxf".to_string(), 0), ("B.dxf".to_string(), 1)]);
    assert_eq!(steps(&app), (0, 0));
}

#[test]
fn browser_reopen_requires_name_and_full_content() {
    let mut app = with_storeys(2);
    fill(&mut app);
    let bytes = serde_json::to_vec(&app.proj).unwrap();
    app.load_bytes("first.pbom", None, &bytes);
    height(&mut app, 0, 4100.0);
    height(&mut app, 1, 4200.0);
    app.undo();
    let first = app.proj.underlays[0].clone();
    let data = serde_json::to_vec(&app.proj).unwrap();
    app.load_bytes("first.pbom", None, &data);
    assert_eq!(steps(&app), (1, 1));
    assert!(app.proj.underlays[0].same_link(&first));
    app.redo();
    assert_eq!(app.proj.levels[1].height, 4200.0);
    app.undo();
    app.load_bytes("second.pbom", None, &data);
    assert_eq!(steps(&app), (0, 0));
    assert!(!app.proj.underlays[0].same_link(&first));
    height(&mut app, 0, 4500.0);
    let mut other = app.proj.clone();
    other.views[0].name = "other plan".into();
    app.load_bytes("second.pbom", None, &serde_json::to_vec(&other).unwrap());
    assert_eq!(steps(&app), (0, 0));
    assert_eq!(app.proj.views[0].name, "other plan");
    assert!(!json!(app.proj).as_object().unwrap().contains_key("web_file"));
}

#[test]
fn browser_same_name_drawings_and_edit_boundary() {
    let mut app = with_storeys(2);
    let small = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let large = crate::examples::builtin("office-plan.dxf").unwrap();
    for data in [&small, &large, &small] {
        app.import_cad_bytes("same.dxf", None, data);
        app.confirm_cad_import();
    }
    let a = app.proj.underlays[0].clone();
    let b = app.proj.underlays[1].clone();
    assert_ne!(a.path, b.path);
    assert_ne!(a.label(), b.label());
    assert_eq!(a.name, b.name);
    assert_eq!(app.cad.drawing(&a.path).unwrap().segment_count(), 8);
    assert_eq!(app.cad.drawing(&b.path).unwrap().segment_count(), 1551);
    app.cad_prepare();
    assert_eq!(app.cad.placed.len(), 2);
    height(&mut app, 0, 4100.0);
    let before = json!(app.proj);
    app.relink_cad(0, "same.dxf", None, &small);
    assert_eq!(json!(app.proj), before);
    assert!(!app.proj.underlays[0].same_link(&a));
    height(&mut app, 0, 4200.0);
    assert_eq!(steps(&app), (2, 0));
    app.undo();
    assert_eq!(app.proj.levels[0].height, 4100.0);
    app.relink_cad(0, "new.dxf", None, &large);
    assert_eq!(app.cad.drawing(&a.path).unwrap().segment_count(), 8);
    assert_eq!(app.cad.drawing(&b.path).unwrap().segment_count(), 1551);
}


/// The only copy of each upload is in this session. Check the drawing itself,
/// not just the serialized file name and placement.
fn uploaded_plan(app: &mut App, large: bool, level: usize) -> String {
    let file = if large { "office-plan.dxf" } else { "floorprint-two-rooms.dxf" };
    app.import_cad_bytes("same.dxf", None, &crate::examples::builtin(file).unwrap());
    app.confirm_cad_import();
    let u = app.proj.underlays.last_mut().unwrap();
    u.level = level;
    u.unit_mm = if large { 700.0 } else { 10_000.0 };
    u.path.clone()
}

#[test]
fn uploads_follow_both_whole_stacks() {
    for rpc in [false, true] {
        let mut a = with_storeys(2);
        let small = uploaded_plan(&mut a, false, 1);
        a.proj.cad_qty.push(qty("wire", 1, 20.0));
        let request = a.start_cad_relink(0).unwrap();
        let before = json!(a.proj);
        a.apply_whole_project(Project::blank(), false, None);
        let large = uploaded_plan(&mut a, true, 0);
        let after = json!(a.proj);
        assert_ne!(small, large);
        for i in 0..8 {
            if rpc {
                bridge(&mut a, if i % 2 == 0 { "undo" } else { "redo" }, json!({}));
            } else if i % 2 == 0 {
                a.undo();
            } else {
                a.redo();
            }
            if i == 0 {
                picked_dxf(&mut a, request, "expired.dxf");
            }
            assert_eq!(&json!(a.proj), if i % 2 == 0 { &before } else { &after });
            assert_eq!(a.cad.drawing(&small).unwrap().segment_count(), 8);
            assert_eq!(a.cad.drawing(&large).unwrap().segment_count(), 1551);
        }
        a.undo();
        if rpc {
            bridge(&mut a, "run_planscript", json!({"script":"WALL p1=(0,0) p2=(4000,0)"}));
        } else {
            a.snapshot();
        }
        assert_eq!(steps(&a).1, 0);
        assert!(!a.cad.files.contains_key(&large));
        assert_eq!(a.cad.drawing(&small).unwrap().segment_count(), 8);
        a.replace_project(Project::blank(), None);
        assert!(!a.cad.files.contains_key(&small));
    }
}

#[test]
fn uploads_dropped_by_branch_and_cap() {
    for branch in [false, true] {
        let mut a = with_storeys(2);
        let small = uploaded_plan(&mut a, false, 1);
        a.apply_whole_project(Project::blank(), false, None);
        let large = uploaded_plan(&mut a, true, 0);
        if branch {
            a.undo();
            assert!(a.cad.files.contains_key(&large));
            height(&mut a, 0, 4200.0);
            assert_eq!(steps(&a), (1, 0));
            assert!(!a.cad.files.contains_key(&large));
            assert!(a.cad.files.contains_key(&small));
        } else {
            for _ in 0..199 {
                a.snapshot();
            }
            assert_eq!(steps(&a), (200, 0));
            assert!(a.cad.files.contains_key(&small));
            a.snapshot();
            assert_eq!(steps(&a), (200, 0));
            assert!(!a.cad.files.contains_key(&small));
            assert!(a.cad.files.contains_key(&large));
        }
    }
}

#[test]
fn uploads_referenced_by_storey_or_dialog() {
    let mut a = with_storeys(2);
    let key = uploaded_plan(&mut a, false, 1);
    a.remove_level(1);
    a.prune_uploads();
    assert!(a.proj.underlays.is_empty());
    assert_eq!(a.cad.drawing(&key).unwrap().segment_count(), 8);
    a.undo();
    assert_eq!(a.proj.underlays[0].path, key);
    a.redo();
    a.import_cad_bytes("same.dxf", None, &crate::examples::builtin("floorprint-two-rooms.dxf").unwrap());
    for _ in 0..200 {
        a.snapshot();
    }
    assert_eq!(a.cad.drawing(&key).unwrap().segment_count(), 8);
    a.apply_whole_project(Project::blank(), false, None);
    assert!(!a.cad.files.contains_key(&key));
}

// Explicit CLEAR changes assignments, even on a floor with no elements.
// A normal deletion of the last element is not an instruction to drop a brief.
#[test]
fn clear_rows_without_renumbering_or_reusing_the_old_brief() {
    for rpc in [false, true] {
        let mut a = headless();
        full_model(&mut a, 4);
        let apply = |a: &mut App, s: &str| {
            if rpc {
                let reply = bridge(a, "run_planscript", json!({"script":s}));
                let v: Value = serde_json::from_str(&reply).unwrap();
                assert_eq!(v["err_count"], 0, "{v}");
            } else {
                script(a, s);
            }
        };
        let bytes = |a: &App| serde_json::to_vec(&a.proj).unwrap();
        let before = bytes(&a);
        let _ = bridge(&mut a, "run_planscript", json!({"script":"CLEAR all", "dry_run":true}));
        assert_eq!(bytes(&a), before);
        apply(&mut a, "LEVEL S2\nCLEAR level\nBIMCHECK");
        let t = &a.proj.run_table;
        assert_eq!(a.proj.levels.len(), 4);
        assert_eq!(t.rows.iter().map(|r| r.level).collect::<Vec<_>>(), [0,1,3]);
        assert_eq!(t.building.budgets[1].levels, [3]);
        assert_eq!(t.building.pressures[0].levels, [3]);
        assert_eq!(t.building.targets[0].levels, [0,1,3]);
        assert_eq!(t.log[0].extra.as_deref(), Some(&[3][..]));
        assert_eq!(t.log[1].kept_levels, 2);
        assert_eq!(t.log[1].storeys, [3]);
        assert_eq!(t.log[1].issues.len(), 1);
        assert_eq!(t.log[1].issues[0].level, Some(3));
        let r = a.run_record.as_ref().unwrap();
        assert_eq!(r.levels.0, [3]);
        assert_eq!(r.model.run_table, *t);
        let partial = bytes(&a);
        a.undo();
        assert_eq!(bytes(&a), before);
        a.redo();
        assert_eq!(bytes(&a), partial);
        apply(&mut a, "LEVEL S3\nCLEAR");
        let r = a.run_record.as_ref().unwrap();
        assert_eq!(r.levels.0, [0,1]);
        assert_eq!(r.issues.len(), 2);
        assert!(a.proj.run_table.building.pressures.is_empty());
        assert_eq!(r.brief.brief.budget_krw, Some(1.0));
        assert_eq!(r.scorecard.headline(), crate::autobim::score_current(&a.proj, None).headline());
        a.undo();
        apply(&mut a, "LEVEL S2\nWALL p1=(0,0) p2=(1000,0)");
        assert_eq!(steps(&a).1, 0);
        assert!(a.proj.run_table.row(2).is_none());
        assert!(a.proj.run_table.row(3).is_some());
        let branched = bytes(&a);
        open(&mut a, serde_json::from_slice(&branched).unwrap());
        apply(&mut a, "LEVEL S3\nCLEAR");
        assert!(a.run_record.is_none());
        assert_eq!(a.proj.run_table.rows.len(), 2);
        a.undo();
        assert_eq!(bytes(&a), branched);
    }
}

#[test]
fn clear_all_rebuilt_room_has_no_budget_after_redo_or_reopening() {
    let mut a = headless();
    window_run(&mut a, &json!({"preset":"office"}), false);
    let before = json!(a.proj);
    assert_eq!(a.proj.run_table.building.budgets[0].value, Some(250_000_000.0));
    script(&mut a, "CLEAR all");
    assert!(a.proj.run_table.rows.is_empty());
    assert_eq!(a.proj.run_table.building, Building::default());
    assert_eq!(a.proj.run_table.log.len(), 1);
    assert!(a.proj.run_table.log[0].storeys.is_empty());
    assert!(a.proj.run_table.live_issues().is_empty());
    assert!(a.run_record.is_none());
    script(&mut a, "WALL p1=(0,0) p2=(12000,0)\nWALL p1=(12000,0) p2=(12000,8000)\nWALL p1=(12000,8000) p2=(0,8000)\nWALL p1=(0,8000) p2=(0,0)\nROOM a=(0,0) b=(12000,8000)");
    let after = json!(a.proj);
    a.undo();
    a.undo();
    assert_eq!(json!(a.proj), before);
    assert!(a.run_record.is_some());
    a.redo();
    a.redo();
    assert_eq!(json!(a.proj), after);
    assert!(a.run_record.is_none());
    let q: Project = serde_json::from_value(after).unwrap();
    let card = crate::autobim::score_current(&q, None);
    // All four walls and the room now survive IFC. Only the architectural faults remain.
    assert_eq!(card.check("IFC_RT").unwrap().score, 5.);
    assert!((card.total_score - 9.88764).abs() < 0.001);
    assert_eq!(card.defects.len(), 5);
    assert_eq!(card.defects.iter().filter(|d| d.code == "ARCH_WALL_HEIGHT").count(), 4);
    assert_eq!(card.defects.iter().filter(|d| d.code == "ARCH_ROOM_NO_DOOR").count(), 1);
    let report = crate::autobim::package_current(&q, None, None, "");
    let md = &report.files.iter().find(|f| f.0 == "bim-verification-report.md").unwrap().1;
    let text = String::from_utf8_lossy(md);
    assert!(!text.contains("250000000") && !text.contains("층마다 쓴 실행의 값"));
    script(&mut a, "CLEAR all");
    window_run(&mut a, &json!({"preset":"office","budget_krw":77777777}), true);
    assert_eq!(a.proj.run_table.building.budgets.len(), 1);
    assert_eq!(a.proj.run_table.building.budgets[0].value, Some(77_777_777.0));
    assert_eq!(a.proj.run_table.rows[0].run_no, 1);
}

#[test]
fn same_name_distinct_selections_one_priced_bom_row() {
    let dir = Dir::new("cad-sources");
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let file = dir.file("drawing.dxf", &data);
    let mut a = with_storeys(3);
    for _ in 0..2 {
        a.import_cad_bytes("drawing.dxf", Some(&file), &data);
        a.confirm_cad_import();
    }
    let select = |a: &mut App, which, on| {
        a.cadqty.which = which;
        a.cad_qty_refresh();
        let i = a.cadqty.scan.items.iter().position(|it| it.key == "line|WALLS").unwrap();
        a.cad_qty_toggle(i, on);
    };
    let bom = |a: &App, level| {
        let tb = crate::schedule::build(crate::schedule::Sched::Bom, &a.proj, &a.joins, level);
        tb.rows.into_iter().filter_map(|r| r.price).filter(|(k,_)| k == "cad:WALLS||m").map(|(_,qty)| qty).collect::<Vec<_>>()
    };
    a.open_cad_qty(1);
    select(&mut a, 0, true);
    select(&mut a, 0, true);
    assert_eq!(bom(&a, None), [26.0]);
    a.proj.underlays[1].unit_mm = 10000.0;
    select(&mut a, 1, true);
    assert_eq!(a.proj.cad_qty.len(), 2);
    assert_ne!(a.proj.cad_qty[0].qty_source_id, a.proj.cad_qty[1].qty_source_id);
    assert_eq!(bom(&a, None), [286.0]);
    let p: Project = serde_json::from_value(json!(a.proj)).unwrap();
    open(&mut a, p);
    a.proj.underlays.swap(0, 1);
    a.open_cad_qty(1);
    select(&mut a, 0, false);
    assert_eq!(bom(&a, None), [26.0]);
    select(&mut a, 0, true);
    a.relink_cad(0, "other.dxf", None, &data);
    assert_eq!(a.proj.cad_qty[1].from, "other.dxf");
    a.proj.change_drawing_source(0, "other.dxf".into(), 2);
    assert_eq!(bom(&a, Some(0)), [26.0]);
    assert_eq!(bom(&a, Some(2)), [260.0]);
    a.remove_level(1);
    assert_eq!(bom(&a, Some(1)), [260.0]);
    a.undo();
    assert_eq!(bom(&a, Some(2)), [260.0]);
    a.redo();
    select(&mut a, 0, false);
    assert_eq!(bom(&a, None), [26.0]);
    a.undo();
    assert_eq!(bom(&a, None), [26.0]);
}

#[test]
fn old_quantities_do_not_change_owners_when_names_collide() {
    let dir = Dir::new("cad-legacy");
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let file = dir.file("drawing.dxf", &data);
    for ambiguous in [false, true] {
        let mut a = with_storeys(2);
        let add = |a: &mut App| {
            a.import_cad_bytes("drawing.dxf", Some(&file), &data);
            a.confirm_cad_import();
        };
        add(&mut a);
        if ambiguous { add(&mut a); }
        let old = json!({"key":"line|WALLS","item":"custom","unit":"m","qty":17.5,"from":"drawing.dxf","level":0});
        a.proj.cad_qty.push(serde_json::from_value(old).unwrap());
        if !ambiguous { add(&mut a); }
        a.open_cad_qty(1);
        a.cadqty.which = 1;
        a.cad_qty_refresh();
        a.cad_qty_toggle(0, false);
        assert_eq!(a.proj.cad_qty[0].item, "custom");
        a.unlink_cad(1);
        let p: Project = serde_json::from_value(json!(a.proj)).unwrap();
        open(&mut a, p);
        a.open_cad_qty(1);
        a.cad_qty_toggle(0, false);
        assert_eq!(a.proj.cad_qty.len(), usize::from(ambiguous));
        if ambiguous { assert_eq!(a.proj.cad_qty[0].qty, 17.5); }
    }
}

#[test]
fn removed_drawing_id_is_not_reused_on_a_surviving_floor() {
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let mut a = with_storeys(2);
    let add = |a: &mut App| {
        a.import_cad_bytes("drawing.dxf", None, &data);
        a.confirm_cad_import();
        a.open_cad_qty(1);
        a.cadqty.which = a.proj.underlays.len()-1;
        a.cad_qty_refresh();
        a.cad_qty_toggle(0, true);
    };
    add(&mut a);
    a.proj.change_drawing_source(0, "drawing.dxf".into(), 1);
    let mut disk = json!(a.proj);
    disk["underlays"][0]["qty_source_id"] = json!(1024);
    disk["cad_qty"][0]["qty_source_id"] = json!(1024);
    open(&mut a, serde_json::from_value(disk).unwrap());
    a.remove_level(1);
    add(&mut a);
    a.undo();
    assert_eq!(a.proj.cad_qty.len(), 2);
    assert_eq!(a.proj.cad_qty[0].qty_source_id, Some(1024));
    assert_ne!(a.proj.cad_qty[1].qty_source_id, Some(1024));
    a.open_cad_qty(1);
    a.cadqty.which = 1;
    a.cad_qty_refresh();
    a.cad_qty_toggle(0, false);
    assert_eq!(a.proj.cad_qty.len(), 1);
    assert_eq!(a.proj.cad_qty[0].qty_source_id, Some(1024));
}

#[test]
fn report_names_only_the_actual_floors_after_middle_clear() {
    let mut a = headless();
    window_run(&mut a, &json!({"preset":"office", "levels":3, "budget_krw":300000000,
        "target_score":84, "fire_supply_mpa":0.4}), false);
    let name = a.proj.level_name(1);
    bridge(&mut a, "run_planscript", json!({"script":format!("LEVEL \"{name}\"\nCLEAR level\nBIMCHECK")}));
    let q: Project = serde_json::from_value(json!(a.proj)).unwrap();
    for rec in [a.run_record.as_deref(), None] {
        let pack = crate::autobim::package_current(&q, None, rec, "");
        let (_, file) = pack.files.iter().find(|(f,_)| f == "bim-verification-report.md").unwrap();
        let text = String::from_utf8_lossy(file);
        assert!(text.contains("| 1F, 3F | 1F, 3F 실행"));
        assert!(text.contains("목표 점수 84.0 (1F, 3F 실행)"));
        assert!(text.contains("급수압 0.40 MPa (1F, 3F 실행)"));
        assert!(text.contains("예산 300000000원 (1F, 3F, 1F, 3F 실행)"));
        assert!(!text.contains("1F~3F"));
    }
    let label = |v| crate::bimcheck::storeys_label(&q, &crate::model::Storeys(v));
    assert_eq!(label(vec![0,1,2]), "1F~3F");
    assert_eq!(label(vec![2]), "3F");
}

#[test]
fn clear_part_of_a_run_preserves_other_floors_and_their_report() {
    let mut a = headless();
    window_run(&mut a, &json!({"preset":"office", "levels":3, "budget_krw": 300000000,
        "target_score": 84, "fire_supply_mpa": 0.4}), false);
    let name = a.proj.level_name(1);
    let others = |p: &Project| serde_json::to_vec(&p.elements.iter().filter(|e| e.level != 1).collect::<Vec<_>>()).unwrap();
    let expected = others(&a.proj);
    let reply = bridge(&mut a, "run_planscript", json!({"script":format!("LEVEL \"{name}\"\nCLEAR level\nBIMCHECK")}));
    assert_eq!(others(&a.proj), expected);
    assert!(a.proj.elements.iter().all(|e| e.level != 1));
    let live = a.run_record.as_deref().unwrap();
    assert_eq!(live.levels.0, [0,2]);
    assert_eq!(live.brief.brief.levels, 2);
    let b = &a.proj.run_table.building;
    for share in [&b.budgets, &b.targets, &b.pressures] {
        assert_eq!(share[0].levels, [0,2]);
    }
    let q: Project = serde_json::from_value(json!(a.proj)).unwrap();
    let disk = crate::autobim::score_current(&q, None);
    assert_eq!(json!(disk), json!(live.scorecard));
    assert!(reply.contains(&format!("quality_score={:.1}", disk.total_score)));
    let sources = crate::autobim::storey_sources(&q);
    for rec in [Some(live), None] {
        let pack = crate::autobim::package_current(&q, None, rec, "");
        let file = |name| &pack.files.iter().find(|(f,_)| f == name).unwrap().1;
        assert!(String::from_utf8_lossy(file("bim-verification-report.md")).contains(&sources));
    }
    let prior = a.proj.run_table.clone();
    let id = a.proj.elements[0].id;
    script(&mut a, &format!("DELETE id={id}"));
    assert_eq!(a.proj.run_table, prior);
}

#[test]
fn browser_placements_share_bytes_but_not_selected_quantities() {
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let mut a = with_storeys(2);
    for _ in 0..2 {
        a.import_cad_bytes("drawing.dxf", None, &data);
        a.confirm_cad_import();
    }
    let mut disk = json!(a.proj);
    for u in disk["underlays"].as_array_mut().unwrap() {
        // Older tools sometimes left arbitrary session IDs on these rows.
        u["link_id"] = json!(8);
        u["token"] = json!(11);
    }
    let loaded: Project = serde_json::from_value(disk).unwrap();
    assert!(loaded.underlays.iter().all(|u| u.qty_source_id.is_none()));
    a.proj.underlays[1].unit_mm = 10000.0;
    a.open_cad_qty(1);
    for i in 0..2 {
        a.cadqty.which = i;
        a.cad_qty_refresh();
        a.cad_qty_toggle(0, true);
    }
    let model = serde_json::to_vec(&a.proj).unwrap();
    let p: Project = serde_json::from_slice(&model).unwrap();
    assert_eq!(p.underlays[0].path, p.underlays[1].path);
    assert_ne!(p.underlays[0].qty_source_id, p.underlays[1].qty_source_id);
    assert_eq!(p.cad_qty.iter().map(|q| q.qty).collect::<Vec<_>>(), [26.0,260.0]);
    a.cad_qty_toggle(0, false);
    assert_eq!(a.proj.cad_qty.len(), 1);
    assert_eq!(a.proj.cad_qty[0], p.cad_qty[0]);
    assert_eq!(a.proj.cad_qty[0].qty_source_id, p.underlays[0].qty_source_id);
}

fn legacy_placements(id: Option<u64>) -> App {
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let mut a = with_storeys(2);
    for _ in 0..2 {
        a.import_cad_bytes("drawing.dxf", None, &data);
        a.confirm_cad_import();
    }
    a.proj.underlays[1].unit_mm = 10000.0;
    let old = json!({"key":"line|WALLS","item":"WALLS","unit":"m","qty":26.0,"from":"drawing.dxf","level":0,"qty_source_id":id});
    a.proj.cad_qty.push(serde_json::from_value(old).unwrap());
    a.open_cad_qty(1);
    a.cadqty.which = 0;
    a.cad_qty_refresh();
    a
}

fn expect_walls(a: &App, qty: Option<f64>) {
    let tb = crate::schedule::build(crate::schedule::Sched::Bom, &a.proj, &a.joins, None);
    let csv = tb.to_csv();
    let values = tb.rows.into_iter().filter_map(|r| r.price).filter(|(k,_)| k == "cad:WALLS||m").map(|(_,q)| q).collect::<Vec<_>>();
    assert_eq!(values, qty.into_iter().collect::<Vec<_>>());
    let lines: Vec<_> = csv.lines().filter(|line| line.contains("WALLS")).collect();
    assert_eq!(lines.len(), usize::from(qty.is_some()));
    if let Some(q) = qty {
        assert!(lines[0].split(',').any(|v| v.parse::<f64>() == Ok(q)), "{csv}");
    }
}

#[test]
fn unresolved_checks_do_not_duplicate_bom_or_csv() {
    for id in [None, Some(0)] {
        let mut a = legacy_placements(id);
        let old = json!(a.proj);
        for which in [0, 1, 0] {
            a.cadqty.which = which;
            a.cad_qty_refresh();
            for on in [true, false] {
                a.cad_qty_toggle(0, on);
                assert_eq!(json!(a.proj), old);
                expect_walls(&a, Some(26.0));
            }
        }
        a.resolve_quantity(0, true);
        let linked = json!(a.proj);
        assert!(a.proj.cad_qty[0].qty_source_id.unwrap() > 0);
        assert_eq!(a.proj.cad_qty[0].qty_source_id, a.proj.underlays[0].qty_source_id);
        assert!(a.proj.underlays[1].qty_source_id.is_none());
        for _ in 0..3 {
            a.undo();
            assert_eq!(json!(a.proj), old);
            a.redo();
            assert_eq!(json!(a.proj), linked);
            expect_walls(&a, Some(26.0));
        }
        a.cadqty.which = 1;
        a.cad_qty_refresh();
        a.cad_qty_toggle(0, true);
        expect_walls(&a, Some(286.0));
        a.cad_qty_toggle(0, false);
        expect_walls(&a, Some(26.0));
        a.undo();
        expect_walls(&a, Some(286.0));
        a.undo();
        assert_eq!(json!(a.proj), linked);
        a.undo();
        assert_eq!(json!(a.proj), old);
        a.resolve_quantity(0, false);
        assert!(a.redo_stack.is_empty());
        expect_walls(&a, None);
        a.undo();
        assert_eq!(json!(a.proj), old);
        a.redo();
        expect_walls(&a, None);
        a.cad_qty_toggle(0, true);
        expect_walls(&a, Some(260.0));
        a.undo();
        expect_walls(&a, None);
        a.undo();
        assert_eq!(json!(a.proj), old);
    }
}

#[test]
fn explicit_choice_preserves_saved_value_edits_and_unrelated_rows() {
    let mut a = legacy_placements(None);
    a.proj.cad_qty[0].item = "custom".into();
    a.proj.cad_qty[0].spec = "as-built".into();
    a.proj.cad_qty[0].qty = 17.5;
    let mut other = a.proj.cad_qty[0].clone();
    other.from = "other.dxf".into();
    a.proj.cad_qty.push(other);
    let mut upstairs = a.proj.cad_qty[0].clone();
    upstairs.level = 1;
    a.proj.cad_qty.push(upstairs);
    let old = a.proj.cad_qty.clone();
    a.cadqty.which = 1;
    a.cad_qty_refresh();
    for i in [1, 2] {
        a.resolve_quantity(i, true);
        assert_eq!(a.proj.cad_qty, old);
    }
    a.resolve_quantity(0, true);
    let id = a.proj.underlays[1].qty_source_id.unwrap();
    let mut linked = old.clone();
    linked[0].qty_source_id = Some(id);
    assert_eq!(a.proj.cad_qty, linked);
    a.proj.underlays.swap(0, 1);
    a.undo();
    assert_eq!(a.proj.cad_qty, old);
    a.redo();
    assert_eq!(a.proj.underlays[0].qty_source_id, Some(id));
    assert_eq!(a.proj.cad_qty, linked);
    for _ in 0..3 {
        let disk: Project = serde_json::from_value(json!(a.proj)).unwrap();
        assert_eq!(disk.cad_qty, linked);
        let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
        open(&mut a, disk);
        a.relink_cad(0, "drawing.dxf", None, &data);
        a.open_cad_qty(1);
        a.cadqty.which = 0;
        a.cad_qty_refresh();
        a.cad_qty_toggle(0, true);
        assert_eq!(a.proj.cad_qty, linked);
    }
    a.cad_qty_toggle(0, false);
    assert_eq!(a.proj.cad_qty, old[1..]);
}

#[test]
fn unlinked_candidate_does_not_make_old_row_an_implicit_choice() {
    let mut a = legacy_placements(None);
    a.unlink_cad(1);
    assert_eq!(a.proj.cad_qty[0].qty_source_id, Some(0));
    a.cadqty.which = 0;
    a.cad_qty_refresh();
    a.cad_qty_toggle(0, true);
    assert_eq!(a.proj.cad_qty[0].qty_source_id, Some(0));
    expect_walls(&a, Some(26.0));
    a.resolve_quantity(0, true);
    assert_eq!(a.proj.cad_qty[0].qty_source_id, a.proj.underlays[0].qty_source_id);
    a.undo();
    assert_eq!(a.proj.cad_qty[0].qty_source_id, Some(0));
    a.resolve_quantity(0, false);
    expect_walls(&a, None);
}

#[test]
fn already_saved_overlap_is_held_without_deleting_either_record() {
    let mut a = legacy_placements(Some(0));
    let mut checked = a.proj.cad_qty[0].clone();
    checked.qty_source_id = Some(73);
    a.proj.underlays[0].qty_source_id = Some(73);
    a.proj.cad_qty.push(checked);
    let old = json!(a.proj);
    expect_walls(&a, Some(26.0));
    a.resolve_quantity(0, true);
    assert_eq!(json!(a.proj), old);
    a.cadqty.which = 1;
    a.cad_qty_refresh();
    a.cad_qty_toggle(0, true);
    assert_eq!(json!(a.proj), old);
    a.resolve_quantity(0, false);
    assert_eq!(a.proj.cad_qty.len(), 1);
    assert_eq!(a.proj.cad_qty[0].qty_source_id, Some(73));
    a.undo();
    assert_eq!(json!(a.proj), old);
    expect_walls(&a, Some(26.0));
    a.resolve_quantity(0, true);
    assert_eq!(a.proj.cad_qty[0].qty_source_id, a.proj.underlays[1].qty_source_id);
    expect_walls(&a, Some(52.0)); // two distinct placements, explicitly chosen
    a.undo();
    expect_walls(&a, Some(26.0));
    assert_eq!(json!(a.proj), old);
}

#[test]
fn reselect_same_file_does_not_disconnect_the_quantity_edit() {
    let mut a = legacy_placements(None);
    a.resolve_quantity(0, true);
    let linked = a.proj.cad_qty.clone();
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    a.relink_cad(0, "drawing.dxf", None, &data);
    a.undo();
    assert_eq!(a.proj.cad_qty[0].qty_source_id, None);
    assert_eq!(a.proj.underlays[0].qty_source_id, None);
    a.redo();
    assert_eq!(a.proj.cad_qty, linked);
    assert_eq!(a.proj.underlays[0].qty_source_id, linked[0].qty_source_id);
}

fn cad_repair_input(collision: bool) -> App {
    let mut a = legacy_placements(Some(0));
    let mut positive = a.proj.cad_qty[0].clone();
    positive.qty_source_id = Some(11);
    a.proj.cad_qty.push(positive);
    a.proj.underlays[0].qty_source_id = Some(11);
    if collision { a.proj.underlays[1].qty_source_id = Some(11); }
    a
}

fn cad_repair_check(a: &mut App, checked: &[bool], held: &[bool], value: Option<f64>) {
    let prev = a.cadqty.which;
    assert_eq!(a.proj.underlays.len(), checked.len());
    for (i, &selected) in checked.iter().enumerate() {
        a.cadqty.which = i;
        a.cad_qty_refresh();
        let it = a.cadqty.scan.items.iter().find(|it| it.key == "line|WALLS").unwrap();
        assert_eq!(a.cad_qty_saved(it).is_some(), selected);
    }
    a.cadqty.which = prev;
    a.cad_qty_refresh();
    assert_eq!(a.proj.cad_qty.iter().map(|q| a.proj.quantity_on_hold(q)).collect::<Vec<_>>(), held);
    expect_walls(a, value);
    let bytes = serde_json::to_vec(&a.proj).unwrap();
    let disk: Project = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(serde_json::to_vec(&disk).unwrap(), bytes);
    assert_eq!(disk.cad_qty.iter().map(|q| disk.quantity_on_hold(q)).collect::<Vec<_>>(), held);
    let table = crate::schedule::build(crate::schedule::Sched::Bom, &disk, &a.joins, None);
    assert_eq!(table.rows.into_iter().filter_map(|r| r.price).filter(|(key,_)| key == "cad:WALLS||m").map(|(_,n)| n).collect::<Vec<_>>(), value.into_iter().collect::<Vec<_>>());
}

#[test]
fn cad_repair_unlink_keeps_the_hold_and_exposes_the_detached_receipt() {
    for removed in [0,1] {
        let mut a = cad_repair_input(false);
        cad_repair_check(&mut a, &[true,false], &[true,false], Some(26.0));
        let original = a.proj.cad_qty.clone();
        a.unlink_cad(removed);
        a.cadqty.which = 0;
        a.cad_qty_refresh();
        assert_eq!(a.proj.cad_qty, original);
        cad_repair_check(&mut a, &[removed == 1], &[true,false], Some(26.0));
        let before = json!(a.proj);
        a.cad_qty_toggle(0, true);
        a.cad_qty_toggle(0, false);
        a.resolve_quantity(1, false);
        assert_eq!(json!(a.proj), before);
        a.resolve_quantity(0, false);
        let one = json!(a.proj);
        cad_repair_check(&mut a, &[removed == 1], &[false], Some(26.0));
        if removed == 0 { a.resolve_quantity(0, false); } else { a.cad_qty_toggle(0, false); }
        let empty = json!(a.proj);
        cad_repair_check(&mut a, &[false], &[], None);
        for _ in 0..3 {
            a.undo(); assert_eq!(json!(a.proj), one);
            a.undo(); assert_eq!(json!(a.proj), before);
            a.redo(); assert_eq!(json!(a.proj), one);
            a.redo(); assert_eq!(json!(a.proj), empty);
        }
    }
}

#[test]
fn cad_repair_collision_atomic_even_if_links_and_rows_are_reordered() {
    for (rows, links) in [(false,false),(true,false),(false,true),(true,true)] {
        let mut a = cad_repair_input(true);
        if rows { a.proj.cad_qty.swap(0,1); }
        if links { a.proj.underlays.swap(0,1); }
        let idx = usize::from(rows);
        let which = usize::from(links);
        a.cadqty.which = which;
        let old = serde_json::to_vec(&a.proj).unwrap();
        let history = a.undo_stack.len();
        cad_repair_check(&mut a, &[false,false], &[!rows,rows], Some(26.0));
        a.resolve_quantity(idx, true);
        let new = serde_json::to_vec(&a.proj).unwrap();
        assert_ne!(old,new);
        assert_eq!(a.undo_stack.len(), history+1);
        let ids: Vec<_> = a.proj.underlays.iter().map(|u| u.qty_source_id.unwrap()).collect();
        assert!(ids.iter().all(|&id| id != 11 && id > 0));
        assert_ne!(ids[0],ids[1]);
        assert_eq!(a.proj.cad_qty[idx].qty_source_id,Some(ids[which]));
        assert_eq!(a.proj.cad_qty[1-idx].qty_source_id,Some(0));
        for _ in 0..3 {
            cad_repair_check(&mut a, &[!links,links], &[rows,!rows], Some(26.0));
            a.undo();
            assert_eq!(serde_json::to_vec(&a.proj).unwrap(), old);
            cad_repair_check(&mut a, &[false,false], &[!rows,rows], Some(26.0));
            a.redo();
            assert_eq!(serde_json::to_vec(&a.proj).unwrap(), new);
        }
        a.proj.underlays.swap(0,1);
        a.proj.cad_qty.swap(0,1);
        let reordered = json!(a.proj);
        a.undo();
        assert_eq!(a.proj.cad_qty[idx].qty_source_id, Some(11));
        assert_eq!(a.proj.cad_qty[1-idx].qty_source_id, Some(0));
        assert!(a.proj.underlays.iter().all(|u| u.qty_source_id == Some(11)));
        a.redo();
        assert_eq!(json!(a.proj),reordered);
        a.undo();
        a.resolve_quantity(1-idx,false);
        assert!(a.redo_stack.is_empty());
        expect_walls(&a,Some(26.0));
        a.resolve_quantity(0,false);
        expect_walls(&a,None);
    }
}

#[test]
fn cad_repair_other_receipts_and_a_second_floor_survive_relink_and_branch() {
    let mut a = cad_repair_input(true);
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    for (name,level,id) in [("another.dxf",0,88),("drawing.dxf",1,89)] {
        a.import_cad_bytes(name,None,&data);
        a.confirm_cad_import();
        let u = a.proj.underlays.last_mut().unwrap();
        u.level = level;
        u.qty_source_id = Some(id);
        let mut q = a.proj.cad_qty[1].clone();
        q.from = name.into();
        q.level = level;
        q.item = format!("elsewhere-{level}");
        q.qty_source_id = Some(id);
        a.proj.cad_qty.push(q);
    }
    let extra = a.proj.cad_qty[2..].to_vec();
    a.cadqty.which = 1;
    a.cad_qty_refresh();
    let old = json!(a.proj);
    a.resolve_quantity(0,true);
    let linked = json!(a.proj);
    a.relink_cad(1,"drawing.dxf",None,&data);
    a.undo(); assert_eq!(json!(a.proj),old);
    a.redo(); assert_eq!(json!(a.proj),linked);
    cad_repair_check(&mut a,&[false,true,true,true],&[false,true,false,false],Some(26.0));
    // Reselect closes the window. Reopen it on the linked second placement.
    a.open_cad_qty(1);
    a.cadqty.which = 1;
    a.cad_qty_refresh();
    a.resolve_quantity(1,false);
    a.cad_qty_toggle(0,false);
    assert_eq!(a.proj.cad_qty,extra);
    a.undo(); a.undo(); a.undo();
    assert_eq!(json!(a.proj),old);
    a.resolve_quantity(1,true);
    assert!(a.redo_stack.is_empty());
    assert_eq!(&a.proj.cad_qty[2..],extra.as_slice());
    cad_repair_check(&mut a,&[false,true,true,true],&[true,false,false,false],Some(26.0));
}

#[test]
fn cad_repair_collision_or_detachment_never_selects_the_last_candidate() {
    for removed in [0,1] {
        let mut a = cad_repair_input(true);
        a.unlink_cad(removed);
        a.cadqty.which = 0;
        cad_repair_check(&mut a, &[false], &[true,false], Some(26.0));
        let old = json!(a.proj);
        a.resolve_quantity(1,true);
        cad_repair_check(&mut a, &[true], &[true,false], Some(26.0));
        a.undo();
        assert_eq!(json!(a.proj),old);
        a.redo();
        a.proj.change_drawing_source(0,"elsewhere.dxf".into(),1);
        assert_eq!(a.proj.cad_qty[1].from, "drawing.dxf");
        assert_eq!(a.proj.cad_qty[1].level, 0);
        assert!(a.proj.quantity_on_hold(&a.proj.cad_qty[0]));
        expect_walls(&a,Some(26.0));
    }
}

// RC2 review. A moved receipt must come home before a held row is restored.
fn cad_source_state(a: &App, floor: usize) -> Vec<u8> {
    expect_walls(a, Some(26.0));
    let bytes = serde_json::to_vec(&a.proj).unwrap();
    let disk: Project = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(serde_json::to_vec(&disk).unwrap(), bytes);
    for level in 0..2 {
        let tb = crate::schedule::build(crate::schedule::Sched::Bom, &disk, &a.joins, Some(level));
        let values: Vec<_> = tb.rows.into_iter().filter_map(|r| r.price)
            .filter(|(key,_)| key == "cad:WALLS||m").map(|(_,n)| n).collect();
        assert_eq!(values, if level == floor { vec![26.0] } else { vec![] });
    }
    bytes
}

fn cad_source_step(a: &mut App, undo: bool, rpc: bool) {
    if rpc {
        let answer = bridge(a, if undo { "undo" } else { "redo" }, json!({}));
        let value: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(value["ok"], true);
    } else if undo {
        a.undo();
    } else {
        a.redo();
    }
}

#[test]
fn cad_source_move_is_one_step_before_release_and_transfer() {
    for rpc in [false, true] {
        let mut a = cad_repair_input(true);
        let before = cad_source_state(&a, 0);
        a.resolve_quantity(0, true);
        let linked = cad_source_state(&a, 0);
        a.resolve_quantity(1, false);
        let single = cad_source_state(&a, 0);
        a.move_cad_level(0, 1);
        assert_eq!(a.proj.underlays[0].level, 1);
        assert_eq!(a.proj.underlays[1].level, 0);
        assert_eq!(a.proj.cad_qty[0].level, 1);
        let moved = cad_source_state(&a, 1);
        a.move_cad_level(0, 1);
        assert_eq!(steps(&a), (3,0));
        for _ in 0..3 {
            cad_source_step(&mut a, true, rpc);
            assert_eq!(steps(&a), (2,1));
            assert_eq!(cad_source_state(&a, 0), single);
            cad_source_step(&mut a, true, rpc);
            assert_eq!(steps(&a), (1,2));
            assert_eq!(cad_source_state(&a, 0), linked);
            cad_repair_check(&mut a, &[true,false], &[false,true], Some(26.0));
            cad_source_step(&mut a, true, rpc);
            assert_eq!(steps(&a), (0,3));
            assert_eq!(cad_source_state(&a, 0), before);
            cad_repair_check(&mut a, &[false,false], &[true,false], Some(26.0));
            cad_source_step(&mut a, false, rpc);
            assert_eq!(cad_source_state(&a, 0), linked);
            cad_source_step(&mut a, false, rpc);
            assert_eq!(cad_source_state(&a, 0), single);
            cad_source_step(&mut a, false, rpc);
            assert_eq!(cad_source_state(&a, 1), moved);
            assert_eq!(steps(&a), (3,0));
        }
        a.undo();
        a.move_cad_level(1, 1);
        assert_eq!(steps(&a), (3,0));
        a.redo();
        assert_eq!(a.proj.underlays[0].level, 0);
        assert_eq!(a.proj.underlays[1].level, 1);
        assert_eq!(a.proj.cad_qty[0].level, 0);
        a.undo();
        assert_eq!(cad_source_state(&a, 0), single);
    }
}

#[test]
fn cad_source_distinct_ids_release_only_and_transfer_only() {
    for release in [false,true] {
        let mut a = if release { cad_repair_input(false) } else { legacy_placements(None) };
        a.proj.underlays[0].qty_source_id = Some(70);
        a.proj.underlays[1].qty_source_id = Some(71);
        if release { a.proj.cad_qty[1].qty_source_id = Some(70); }
        let before = cad_source_state(&a, 0);
        a.resolve_quantity(0, !release);
        let single = cad_source_state(&a, 0);
        assert_eq!(a.proj.cad_qty.len(), 1);
        assert_eq!(a.proj.cad_qty[0].qty_source_id, Some(70));
        a.move_cad_level(0, 1);
        let moved = cad_source_state(&a, 1);
        assert_eq!(steps(&a), (2,0));
        a.undo(); assert_eq!(cad_source_state(&a, 0), single);
        a.undo(); assert_eq!(cad_source_state(&a, 0), before);
        a.redo(); assert_eq!(cad_source_state(&a, 0), single);
        a.redo(); assert_eq!(cad_source_state(&a, 1), moved);
    }
}

#[test]
fn cad_source_relink_tracks_name_and_upload_through_branch() {
    let mut a = cad_repair_input(true);
    let before = cad_source_state(&a, 0);
    a.resolve_quantity(0, true);
    let linked = cad_source_state(&a, 0);
    a.resolve_quantity(1, false);
    let single = cad_source_state(&a, 0);
    let small = a.proj.underlays[0].path.clone();
    let data = crate::examples::builtin("office-plan.dxf").unwrap();
    a.relink_cad(0, "renamed.dxf", None, &data);
    let large = a.proj.underlays[0].path.clone();
    assert_ne!(small, large);
    assert_eq!(a.proj.cad_qty[0].from, "renamed.dxf");
    let renamed = cad_source_state(&a, 0);
    a.relink_cad(0, "renamed.dxf", None, &data);
    assert_eq!(steps(&a), (3,0));
    let late = a.start_cad_relink(0).unwrap();
    a.undo();
    picked_dxf(&mut a, late, "stale.dxf");
    assert_eq!(cad_source_state(&a, 0), single);
    assert_eq!(a.cad.drawing(&large).unwrap().segment_count(), 1551);
    a.undo(); assert_eq!(cad_source_state(&a, 0), linked);
    a.undo(); assert_eq!(cad_source_state(&a, 0), before);
    a.redo(); a.redo(); a.redo();
    assert_eq!(cad_source_state(&a, 0), renamed);
    a.undo();
    a.move_cad_level(0, 1);
    assert!(a.redo_stack.is_empty());
    assert!(!a.cad.files.contains_key(&large));
    assert_eq!(a.cad.drawing(&small).unwrap().segment_count(), 8);
}

#[test]
fn cad_source_move_restores_destination_collision_legacy_rows_and_reordered_links() {
    let mut a = legacy_placements(None);
    a.proj.underlays[1].level = 1;
    a.proj.underlays[1].qty_source_id = Some(93);
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    a.import_cad_bytes("different.dxf", None, &data);
    a.confirm_cad_import();
    a.proj.underlays[2].qty_source_id = Some(93);
    let mut q = a.proj.cad_qty[0].clone();
    q.item = "other floor".into();
    q.level = 1;
    q.qty = 39.0;
    a.proj.cad_qty.push(q.clone());
    q.item = "different".into();
    q.from = "different.dxf".into();
    q.qty_source_id = Some(93);
    q.level = 0;
    a.proj.cad_qty.push(q.clone());
    let mut old = a.proj.clone();
    a.move_cad_level(0, 1);
    assert_eq!(a.proj.cad_qty[0].level, 1);
    for i in 0..2 {
        let id = a.proj.underlays[i].qty_source_id.unwrap();
        assert_ne!(id, 93);
        assert_eq!(a.proj.cad_qty[i].qty_source_id, Some(id));
    }
    assert_ne!(a.proj.underlays[2].qty_source_id, Some(93));
    assert_eq!(a.proj.cad_qty[2], q);
    for p in [&mut old, &mut a.proj] {
        p.underlays.swap(0,2);
        p.cad_qty.swap(1,2);
        p.underlays[2].unit_mm = 2000.0;
        p.underlays[2].visible = false;
    }
    let moved = json!(a.proj);
    a.undo(); assert_eq!(json!(a.proj), json!(old));
    a.redo(); assert_eq!(json!(a.proj), moved);
}

fn cad_source_reject(a: &mut App, undo: bool) {
    a.dirty = false;
    let state = |a: &App| (json!(a.proj), steps(a), a.undo_seq, a.rev, a.dirty);
    let before = state(a);
    for _ in 0..2 {
        if undo { a.undo(); } else { a.redo(); }
        assert!(a.status.contains("이력은 유지") || a.status.contains("History was kept"));
        assert_eq!(state(a), before);
        let reply = ask(a, if undo { "undo" } else { "redo" }, json!({}));
        assert_eq!(reply["result"]["isError"],true);
        assert_eq!(state(a), before);
    }
}

#[test]
fn cad_source_stale_held_row_missing_receipt_and_replay_do_not_consume_history() {
    let mut a = cad_repair_input(true);
    let before = json!(a.proj);
    a.resolve_quantity(0, true);
    let linked = json!(a.proj);
    a.resolve_quantity(1, false);
    let single = json!(a.proj);
    // Simulate the old unrecorded level edit to exercise the safety check
    // independently of the new UI history boundary.
    a.proj.change_drawing_source(0, "drawing.dxf".into(), 1);
    cad_source_reject(&mut a, true);
    expect_walls(&a, Some(26.0));
    a.proj.change_drawing_source(0, "drawing.dxf".into(), 0);
    a.undo(); assert_eq!(json!(a.proj), linked);
    a.proj.cad_qty[0].level = 1;
    cad_source_reject(&mut a, true);
    a.proj.cad_qty[0].level = 0;
    let peer = a.proj.underlays.remove(1);
    cad_source_reject(&mut a, true);
    a.proj.underlays.insert(1, peer);
    a.undo(); assert_eq!(json!(a.proj), before);
    a.proj.underlays[1].qty_source_id = Some(81);
    cad_source_reject(&mut a, false);
    a.proj.underlays[1].qty_source_id = Some(11);
    a.redo(); assert_eq!(json!(a.proj), linked);
    a.redo(); assert_eq!(json!(a.proj), single);
    a.move_cad_level(0, 1);
    let moved = json!(a.proj);
    a.proj.underlays[0].level = 0;
    cad_source_reject(&mut a, true);
    a.proj.underlays[0].level = 1;
    a.undo(); assert_eq!(json!(a.proj), single);
    a.proj.cad_qty[0].qty = 999.0;
    cad_source_reject(&mut a, false);
    a.proj.cad_qty[0].qty = 26.0;
    a.redo(); assert_eq!(json!(a.proj), moved);
}

// RC4 supplements. The preceding five RC3 tests are unchanged.
fn cad_owner_control(a: &App, expected: &Project, depth: (usize, usize)) {
    assert_eq!(steps(a), depth);
    assert_eq!(json!(a.proj), json!(expected));
    assert_eq!(a.run_record.is_some(), depth.0 != 0);
    assert_eq!(a.proj.cad_qty, [qty("L2", 1, 20.0)]);
    assert!(!a.proj.quantity_on_hold(&a.proj.cad_qty[0]));
    for level in [None, Some(0), Some(1)] {
        let table = crate::schedule::build(crate::schedule::Sched::Bom, &a.proj, &a.joins, level);
        let values: Vec<_> = table.rows.into_iter().filter_map(|r| r.price)
            .filter(|(k,_)| k == "cad:L2||EA").map(|(_,v)| v).collect();
        assert_eq!(values, if level == Some(0) { vec![] } else { vec![20.0] });
    }
}

#[test]
fn cad_owner_run_move_replace_undo_redo_both_directions() {
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let one = Dir::new("owner-input");
    let two = Dir::new("owner-replacement");
    let path = one.file("plan.dxf", &data);
    for rpc in [false, true] {
        for (from, twin, name) in [(0, false, "new.dxf"), (1, true, "new.dxf"), (0, true, "plan.dxf"), (1, false, "plan.dxf")] {
            let to = 1 - from;
            let next = two.file(name, &data);
            let mut a = with_storeys(3);
            a.proj.cad_qty.push(qty("L2", 1, 20.0));
            let drawing = Underlay {
                name: "plan.dxf".into(), path: path.to_string_lossy().into_owned(), level: from,
                unit_mm: 1000.0, offset: [0., 0.], rot_deg: 0., visible: true,
                halftone: true, snap: true, hidden_layers: vec![],
            };
            if twin { a.proj.underlays.push(Underlay { unit_mm: 10000., ..drawing.clone() }); }
            let i = usize::from(twin);
            let before = a.proj.clone();
            window_run(&mut a, &run_args(from, &path), true);
            // Only the generated model and log come from the run. Every CAD
            // field, both persistent storeys and all quantities come from input.
            let mut ran = before.clone();
            assert!(!a.proj.elements.is_empty());
            ran.elements = a.proj.elements.clone();
            ran.next_id = a.proj.next_id;
            ran.run_table = a.proj.run_table.clone();
            ran.underlays.push(drawing);
            cad_owner_control(&a, &ran, (1,0));
            let original = a.proj.underlays[i].clone();
            let mut moved = ran.clone();
            moved.underlays[i].level = to;
            a.move_cad_level(i, to);
            cad_owner_control(&a, &moved, (2,0));
            let mut replaced = moved.clone();
            replaced.underlays[i].name = name.into();
            replaced.underlays[i].path = next.to_string_lossy().into_owned();
            a.relink_cad(i, name, Some(&next), &data);
            cad_owner_control(&a, &replaced, (3,0));
            let states = [before, ran, moved, replaced];
            for _ in 0..2 {
                let selected = a.proj.underlays[i].clone();
                for k in [2,1,0] {
                    cad_source_step(&mut a, true, rpc);
                    cad_owner_control(&a, &states[k], (k,3-k));
                    if k != 0 {
                        assert!(!a.proj.underlays[i].same_link(&selected));
                        assert!(!a.proj.underlays[i].same_link(&original));
                    }
                    if twin { assert!(a.proj.underlays[0].same_link(&states[0].underlays[0])); }
                }
                let seq = a.undo_seq;
                a.undo();
                assert_eq!(a.undo_seq,seq);
                cad_owner_control(&a, &states[0], (0,3));
                for k in 1..=3 {
                    cad_source_step(&mut a, false, rpc);
                    cad_owner_control(&a, &states[k], (k,3-k));
                }
                let seq = a.undo_seq;
                a.redo();
                assert_eq!(a.undo_seq,seq);
                cad_owner_control(&a, &states[3], (3,0));
            }
        }
    }
}

#[test]
fn cad_owner_untracked_replacement_and_reimport_are_not_taken_by_run() {
    let d = Dir::new("owner-manual");
    let other = Dir::new("owner-manual-twin");
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let path = d.file("plan.dxf", &data);
    let twin = other.file("plan.dxf", &data);
    let next = other.file("different.dxf", &data);
    for case in 0..6 {
        let mut a = with_storeys(3);
        a.proj.cad_qty.push(qty("L2", 1, 20.0));
        let mut initial = a.proj.clone();
        window_run(&mut a, &run_args(1, &path), true);
        let run = a.proj.underlays[0].clone();
        match case {
            0 => a.relink_cad(0, "plan.dxf", Some(&path), &data), // refresh only
            1 => a.relink_cad(0, "plan.dxf", Some(&twin), &data),
            2 => a.relink_cad(0, "different.dxf", Some(&next), &data),
            3 => {
                a.relink_cad(0, "different.dxf", Some(&next), &data);
                a.relink_cad(0, "plan.dxf", Some(&path), &data);
            }
            4 => a.unlink_cad(0),
            _ => {
                a.unlink_cad(0);
                a.import_cad_bytes("plan.dxf", Some(&path), &data);
                a.confirm_cad_import();
                a.proj.underlays[0].unit_mm = 10000.0;
            }
        }
        assert_eq!(steps(&a), (1,0));
        if case != 4 { assert!(!a.proj.underlays[0].same_link(&run)); }
        if case != 0 && case != 4 {
            initial.underlays = a.proj.underlays.clone();
            assert_eq!(initial.underlays.len(), 1);
            assert_eq!(initial.underlays[0].unit_mm, if case == 5 { 10000.0 } else { 1000.0 });
            let expected = match case { 1 => &twin, 2 => &next, _ => &path };
            assert_eq!(initial.underlays[0].path, expected.to_string_lossy().into_owned());
        }
        let active = a.proj.clone();
        for rpc in [false, true] {
            cad_source_step(&mut a, true, rpc);
            cad_owner_control(&a, &initial, (0,1));
            cad_source_step(&mut a, false, rpc);
            cad_owner_control(&a, &active, (1,0));
        }
    }
}

#[test]
fn cad_owner_collision_each_replay_and_only_cached_copy() {
    let large = crate::examples::builtin("office-plan.dxf").unwrap();
    for rpc in [false,true] {
        let mut a = cad_repair_input(true);
        // The other placement has the same name but a different payload.
        a.relink_cad(1, "drawing.dxf", None, &large);
        let old = a.proj.clone();
        let small = old.underlays[0].path.clone();
        assert_ne!(small,old.underlays[1].path);
        a.resolve_quantity(0,true);
        let ids = [a.proj.underlays[0].qty_source_id.unwrap(), a.proj.underlays[1].qty_source_id.unwrap()];
        assert_ne!(ids[0],ids[1]);
        assert!(ids.iter().all(|v| *v != 11 && *v > 0));
        let mut linked = old.clone();
        for (link, id) in linked.underlays.iter_mut().zip(ids) { link.qty_source_id = Some(id); }
        linked.cad_qty[0].qty_source_id = Some(ids[0]);
        linked.cad_qty[1].qty_source_id = Some(0);
        assert_eq!(json!(a.proj), json!(linked));
        a.resolve_quantity(1,false);
        let mut single = linked.clone();
        single.cad_qty.pop();
        assert_eq!(json!(a.proj), json!(single));
        a.relink_cad(0,"new.dxf",None,&large);
        let mut renamed = single.clone();
        renamed.underlays[0].name = "new.dxf".into();
        renamed.underlays[0].path = old.underlays[1].path.strip_suffix("drawing.dxf").unwrap().to_string() + "new.dxf";
        renamed.cad_qty[0].from = "new.dxf".into();
        assert_eq!(json!(a.proj),json!(renamed));
        let path = renamed.underlays[0].path.clone();
        let states = [old,linked,single,renamed];
        assert_eq!(steps(&a), (3,0));
        a.prune_uploads();
        assert!(a.cad.files.contains_key(&small));
        let old_request = a.start_cad_relink(0).unwrap();
        let selected = a.proj.underlays[0].clone();
        for k in [2,1,0,1,2,3] {
            let undo = k < steps(&a).0;
            cad_source_step(&mut a,undo,rpc);
            if k == 2 && undo {
                assert!(!a.proj.underlays[0].same_link(&selected));
                let seq = a.undo_seq;
                picked_dxf(&mut a,old_request,"stale.dxf");
                assert_eq!(a.undo_seq,seq);
            }
            assert_eq!(steps(&a),(k,3-k));
            assert_eq!(json!(a.proj),json!(states[k]));
            a.prune_uploads();
            assert_eq!(a.cad.drawing(&small).unwrap().segment_count(),8);
            assert_eq!(a.cad.drawing(&path).unwrap().segment_count(),1551);
            let held: &[bool] = match k { 0 => &[true,false], 1 => &[false,true], _ => &[false] };
            assert_eq!(a.proj.cad_qty.iter().map(|q| a.proj.quantity_on_hold(q)).collect::<Vec<_>>().as_slice(), held);
            cad_source_state(&a,0);
        }
        a.undo();
        a.move_cad_level(0,1);
        assert!(a.redo_stack.is_empty());
        assert!(!a.cad.files.contains_key(&path));
        assert!(a.cad.files.contains_key(&small));
    }
}

fn cad_owner_totals(a: &App, moved: bool) {
    let bytes = serde_json::to_vec(&a.proj).unwrap();
    let p: Project = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(serde_json::to_vec(&p).unwrap(),bytes);
    assert!(p.cad_qty.iter().all(|q| !p.quantity_on_hold(q)));
    for level in [None,Some(0),Some(1)] {
        let table = crate::schedule::build(crate::schedule::Sched::Bom,&p,&a.joins,level);
        let csv = table.to_csv();
        let mut seen = BTreeMap::new();
        for (key, amount) in table.rows.into_iter().filter_map(|r| r.price).filter(|(k,_)| k.starts_with("cad:")) {
            assert!(seen.insert(key,amount).is_none());
        }
        let mut expected = BTreeMap::new();
        for (l,name,n) in [(usize::from(moved),"WALLS",26.0),(1,"other floor",39.0),(0,"different",39.0)] {
            if level.is_none() || level == Some(l) {
                expected.insert(format!("cad:{name}||m"),n);
                let mut cells = csv.lines().map(|line| line.split(',').collect::<Vec<_>>())
                    .filter(|row| row.get(2).copied()==Some(name));
                assert_eq!(cells.next().unwrap()[5].parse::<f64>().unwrap(),n);
                assert!(cells.next().is_none());
            }
        }
        assert_eq!(seen,expected);
        let total = match level { None => 104.0, Some(l) if l == usize::from(moved) => 65.0, _ => 39.0 };
        assert_eq!(seen.values().sum::<f64>(),total);
    }
}

#[test]
fn cad_owner_other_floor_and_destination_repair_csv_values() {
    let mut a = legacy_placements(None);
    a.proj.underlays[1].level = 1;
    a.proj.underlays[1].qty_source_id = Some(93);
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    a.import_cad_bytes("different.dxf",None,&data);
    a.confirm_cad_import();
    a.proj.underlays[2].qty_source_id = Some(93);
    let mut q = a.proj.cad_qty[0].clone();
    q.level=1;
    q.qty=39.0;
    q.item="other floor".into();
    a.proj.cad_qty.push(q.clone());
    q.level=0;
    q.item="different".into();
    q.from="different.dxf".into();
    q.qty_source_id=Some(93);
    a.proj.cad_qty.push(q);
    let before = json!(a.proj);
    cad_owner_totals(&a,false);
    a.move_cad_level(0,1);
    cad_owner_totals(&a,true);
    let after = json!(a.proj);
    for rpc in [false,true] {
        cad_source_step(&mut a,true,rpc);
        assert_eq!(json!(a.proj),before);
        cad_owner_totals(&a,false);
        cad_source_step(&mut a,false,rpc);
        assert_eq!(json!(a.proj),after);
        cad_owner_totals(&a,true);
    }
}

#[test]
fn cad_owner_reject_sandwiched_step_then_replay_both_stacks() {
    let data = crate::examples::builtin("office-plan.dxf").unwrap();
    for undo in [false,true] {
        let mut a = cad_repair_input(true);
        let mut states=vec![json!(a.proj)];
        a.resolve_quantity(0,true); states.push(json!(a.proj));
        a.resolve_quantity(1,false); states.push(json!(a.proj));
        a.relink_cad(0,"new.dxf",None,&data); states.push(json!(a.proj));
        a.move_cad_level(0,1); states.push(json!(a.proj));
        a.undo();
        if !undo { a.undo(); }
        let depth = if undo {3} else {2};
        assert_eq!(steps(&a),(depth,4-depth));
        a.cadqty.which = 1;
        a.cadqty.open = true;
        a.cadqty.pick = Some(0);
        a.cad_scale.which = 1;
        a.cad_scale.open = true;
        let request = a.start_cad_relink(1).unwrap();
        let peer = a.proj.underlays[1].clone();
        let real = a.proj.underlays[0].clone();
        for corruption in 0..3 {
            match corruption {
                0 => a.proj.underlays[0].path.push_str(".wrong"),
                1 => {
                    a.proj.underlays.push(real.drawing.clone());
                    let mut replacement = a.proj.underlays.pop().unwrap();
                    replacement.qty_source_id = real.qty_source_id;
                    a.proj.underlays[0]=replacement;
                }
                _ => a.proj.underlays[0].origin=Arc::new(()),
            }
            let guard = |a: &App| (
                format!("{:?}|{:?}",a.undo_stack,a.redo_stack),a.sel.clone(),
                a.cadqty.open,a.cadqty.which,a.cadqty.pick,a.cad_scale.open,a.cad_scale.which,
            );
            let before = guard(&a);
            let check = a.proj.underlays[0].clone();
            cad_source_reject(&mut a,undo);
            assert_eq!(guard(&a),before);
            assert!(a.proj.underlays[0].same_link(&check));
            assert!(a.proj.underlays[1].same_link(&peer));
            a.proj.underlays[0]=real.clone();
        }
        // A refused step must not consume a valid independent pending response.
        picked_dxf(&mut a,request,"drawing.dxf");
        assert!(!a.proj.underlays[1].same_link(&peer));
        assert_eq!(json!(a.proj),states[depth]);
        assert_eq!(steps(&a),(depth,4-depth));
        for i in (0..depth).rev() {
            cad_source_step(&mut a,true,i%2==0);
            assert_eq!(json!(a.proj),states[i]);
            assert_eq!(steps(&a),(i,4-i));
        }
        for i in 1..=4 {
            cad_source_step(&mut a,false,i%2==1);
            assert_eq!(json!(a.proj),states[i]);
            assert_eq!(steps(&a),(i,4-i));
        }
    }
}

#[test]
fn cad_owner_release_only_then_reselect_normal_and_duplicate_ids() {
    let small = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let large = crate::examples::builtin("office-plan.dxf").unwrap();
    for conflict in [false,true] {
        for case in 0..3 {
            let mut a = cad_repair_input(conflict);
            if !conflict { a.proj.underlays[1].qty_source_id=Some(71); }
            let original = a.proj.clone();
            assert!(a.proj.quantity_on_hold(&a.proj.cad_qty[0]));
            a.resolve_quantity(0,false);
            let mut released = original.clone();
            released.cad_qty.remove(0);
            assert_eq!(json!(a.proj),json!(released));
            assert_eq!(steps(&a),(1,0));
            let name = if case==2 { "renamed.dxf" } else { "drawing.dxf" };
            let bytes: &[u8] = if case==0 { &small } else { &large };
            a.relink_cad(0,name,None,bytes);
            let mut changed = released.clone();
            if case!=0 {
                use std::hash::Hasher;
                let mut h = std::collections::hash_map::DefaultHasher::new();
                h.write(bytes);
                changed.underlays[0].path=format!("web:cad/{:016x}/{name}",h.finish());
                changed.underlays[0].name=name.into();
                if conflict && case==2 {
                    let ids = [a.proj.underlays[0].qty_source_id.unwrap(),a.proj.underlays[1].qty_source_id.unwrap()];
                    assert_ne!(ids[0],ids[1]);
                    assert!(ids.iter().all(|n| *n>0 && *n!=11));
                    for (u,id) in changed.underlays.iter_mut().zip(ids) { u.qty_source_id=Some(id); }
                    // The old #11 receipt is still disconnected.
                } else if !conflict {
                    changed.cad_qty[0].from=name.into();
                }
            }
            let count = if case==0 {1} else {2};
            assert_eq!(steps(&a),(count,0));
            assert_eq!(json!(a.proj),json!(changed));
            if case!=0 {
                a.undo();
                assert_eq!(json!(a.proj),json!(released));
                cad_source_state(&a,0);
            }
            a.undo();
            assert_eq!(json!(a.proj),json!(original));
            assert!(a.proj.quantity_on_hold(&a.proj.cad_qty[0]));
            assert_eq!(steps(&a),(0,count));
            cad_source_state(&a,0);
            cad_source_step(&mut a,false,true);
            assert_eq!(json!(a.proj),json!(released));
            if case!=0 { cad_source_step(&mut a,false,true); }
            assert_eq!(steps(&a),(count,0));
            assert_eq!(json!(a.proj),json!(changed));
            cad_source_state(&a,0);
        }
    }
}

#[test]
fn cad_start_file_reopen_preserves_only_an_unchanged_document() {
    use crate::mcp::McpServer;
    fn tool(s: &mut McpServer, name: &str, args: Value) -> Value {
        let raw = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}});
        let reply = s.handle_json_str(&raw.to_string()).unwrap();
        assert!(reply.get("error").is_none(), "{name}: {reply}");
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    let dir = Dir::new("cad-start-file");
    let p = legacy_placements(Some(0)).proj;
    let bytes = serde_json::to_vec(&p).unwrap();
    let original = dir.file("start.pbom", &bytes);
    let other = dir.file("other.pbom", &bytes);
    let invalid = dir.file("broken.pbom", b"{");
    for path in [invalid, original.with_extension("absent")] {
        assert!(crate::open_server(Some(path)).is_err());
    }
    assert!(crate::standalone_mcp(None).file.is_none());
    for mode in 0..3 {
        let flags = vec!["--mcp".into(), "--mcp-standalone".into(), original.to_string_lossy().into_owned()];
        let mut s = crate::standalone_mcp(crate::parse_args(flags).open_file);
        let cmd = json!({"script":"WALL p1=(0,0) p2=(5000,0)"});
        assert_eq!(tool(&mut s, "run_planscript", cmd)["err_count"], 0);
        assert_eq!(s.proj.elements.len(), 1);
        assert_eq!(tool(&mut s, "undo", json!({}))["ok"], true);
        assert_eq!(json!(s.proj), json!(p));
        let mut incoming = p.clone();
        if mode == 2 {
            incoming.cad_qty[0].qty = 27.0;
            dir.file("start.pbom", &serde_json::to_vec(&incoming).unwrap());
        }
        let path = if mode == 1 { &other } else { &original };
        assert_eq!(tool(&mut s, "load_project", json!({"path":path}))["ok"], true);
        assert_eq!(s.file.as_ref(), Some(path));
        assert_eq!(json!(s.proj), json!(incoming));
        assert_eq!(tool(&mut s, "redo", json!({}))["ok"], mode == 0);
        if mode == 0 {
            assert_eq!(s.proj.elements.len(), 1);
            assert_eq!(tool(&mut s, "undo", json!({}))["ok"], true);
            assert_eq!(tool(&mut s, "undo", json!({}))["ok"], false);
        } else {
            assert_eq!(tool(&mut s, "undo", json!({}))["ok"], true);
            assert_eq!(s.file.as_ref(), Some(&original));
            assert_eq!(json!(s.proj), json!(p));
            assert_eq!(tool(&mut s, "redo", json!({}))["ok"], true);
            assert_eq!(s.file.as_ref(), Some(path));
            assert_eq!(json!(s.proj), json!(incoming));
        }
    }
}

// Reopening the unmodified file must not turn a reverted run into a new Whole step.
#[test]
fn cad_legacy_append_original_file_preserves_mcp_redo() {
    use crate::mcp::McpServer;
    fn call(s: &mut McpServer, tool: &str, args: Value) -> Value {
        let raw = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":tool,"arguments":args}});
        let reply = s.handle_json_str(&raw.to_string()).unwrap();
        assert!(reply.get("error").is_none(), "{tool}: {reply}");
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    let dir = Dir::new("cad-legacy-append");
    let path = dir.file("drawing.dxf", &crate::examples::builtin("floorprint-two-rooms.dxf").unwrap());
    let mut input = legacy_placements(None).proj;
    input.underlays[0].qty_source_id = Some(70);
    input.underlays[1].qty_source_id = Some(71);
    let bytes = serde_json::to_vec(&input).unwrap();
    assert!(json!(input)["cad_qty"][0].get("qty_source_id").is_none());
    let file = dir.file("original.pbom", &bytes);
    let mut s = McpServer::new(Project::blank());
    let open = json!({"path":file});
    assert_eq!(call(&mut s, "load_project", open.clone())["ok"], true);
    let run = json!({"base":"current","offline_mode":true,"brief":run_args(0, &path)});
    assert_eq!(call(&mut s, "run_autonomous_bim", run)["changed"], true);
    assert_eq!(s.proj.underlays.len(), 3);
    assert_eq!(call(&mut s, "undo", json!({}))["ok"], true);
    let undone = serde_json::to_vec(&s.proj).unwrap();
    assert_eq!(call(&mut s, "load_project", open)["ok"], true);
    assert_eq!(call(&mut s, "redo", json!({}))["ok"], true);
    assert_eq!(undone, bytes);
    assert_eq!(s.proj.underlays.len(), 3);
    assert_eq!(&s.proj.underlays[..2], &input.underlays[..]);
    assert_eq!(s.proj.underlays[2].name, "drawing.dxf");
    assert_eq!(s.proj.underlays[2].level, 0);
    assert_eq!(s.proj.cad_qty, input.cad_qty);
    assert!(!s.proj.quantity_on_hold(&s.proj.cad_qty[0]));
}

#[test]
fn cad_start_design_undo_restores_zero_one_and_two_candidates() {
    let dir = Dir::new("cad-start-bind");
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let path = dir.file("drawing.dxf", &data);
    let other = dir.file("renamed.dxf", &data);
    for case in 0..6 {
        let mut a = legacy_placements(None);
        a.proj.underlays[0].qty_source_id = Some(70);
        a.proj.underlays[1].qty_source_id = Some(71);
        match case {
            0 => a.proj.underlays.clear(),
            1 => a.proj.underlays.truncate(1),
            2 => a.proj.underlays[1].level = 1,
            3 => a.proj.underlays[1].name = "other.dxf".into(),
            4 => { a.proj.underlays.truncate(1); a.proj.underlays[0].qty_source_id = None; }
            _ => {}
        }
        let i = a.proj.underlays.len();
        let before = a.proj.clone();
        let raw = serde_json::to_vec(&before).unwrap();
        let file = dir.file("same.pbom", &raw);
        a.file = Some(file.clone());
        window_run(&mut a, &run_args(0, &path), true);
        let bound = match case {
            0 => Some(0),
            4 => {
                let id = a.proj.underlays[0].qty_source_id.unwrap();
                assert!(id > 0);
                Some(id)
            }
            5 => None,
            _ => Some(70),
        };
        assert_eq!(a.proj.cad_qty[0].qty_source_id, bound);
        assert_eq!(a.proj.underlays.len(), i+1);
        assert_eq!(a.proj.underlays[i].name, "drawing.dxf");
        assert_eq!(a.proj.underlays[i].qty_source_id, None);
        let ran = json!(a.proj);
        a.move_cad_level(i, 1);
        a.relink_cad(i, "renamed.dxf", Some(&other), &data);
        assert_eq!(steps(&a), (3,0));
        for rpc in [false, true] {
            for k in [2,1,0] {
                cad_source_step(&mut a, true, rpc);
                assert_eq!(steps(&a), (k,3-k));
                cad_source_state(&a, 0);
                if k == 1 { assert_eq!(json!(a.proj), ran); }
            }
            assert_eq!(serde_json::to_vec(&a.proj).unwrap(), raw);
            assert!(same_as_file(&a.proj, &before));
            a.load_from(&file);
            assert_eq!(steps(&a), (0,3));
            for k in 1..=3 {
                cad_source_step(&mut a, false, rpc);
                assert_eq!(steps(&a), (k,3-k));
                cad_source_state(&a, 0);
                if k == 1 { assert_eq!(json!(a.proj), ran); }
            }
        }
    }
}

// A subsequent import is independent. Removing the run must not silently
// transfer the unresolved row or erase the original owner's selection.
#[test]
fn cad_start_manual_import_survives_run_undo_and_redo() {
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    for count in 0..=1 {
        for name in ["drawing.dxf", "other.dxf"] {
            let mut a = legacy_placements(None);
            a.proj.underlays.truncate(count);
            if count == 1 { a.proj.underlays[0].qty_source_id = Some(70); }
            let mut from = a.proj.clone();
            from.underlays.push(underlay("drawing.dxf", 0));
            let step = a.proj.take_model(from, count, None);
            a.push_entry(step);
            a.import_cad_bytes(name, None, &data);
            a.confirm_cad_import();
            let manual = a.proj.underlays[count+1].clone();
            let bound = if count == 0 { Some(0) } else { Some(70) };
            for _ in 0..2 {
                a.undo();
                assert_eq!(a.proj.underlays.len(), count+1);
                assert!(a.proj.underlays[count].same_link(&manual));
                assert_eq!(a.proj.cad_qty[0].qty_source_id, if name == "drawing.dxf" { bound } else { None });
                cad_source_state(&a, 0);
                a.redo();
                assert!(a.proj.underlays[count+1].same_link(&manual));
                assert_eq!(a.proj.cad_qty[0].qty_source_id, bound);
                cad_source_state(&a, 0);
            }
        }
    }
}

#[test]
fn cad_legacy_append_move_replace_restores_input_rows() {
    let dir = Dir::new("cad-legacy-return");
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let path = dir.file("drawing.dxf", &data);
    let next = dir.file("other.dxf", &data);
    for (left, right, first, second) in [
        (70, 71, None, None), (70, 71, Some(0), None),
        (12, 13, Some(12), Some(0)), (11, 11, Some(0), Some(11)),
    ] {
        let mut a = legacy_placements(first);
        a.proj.underlays[0].qty_source_id = Some(left);
        a.proj.underlays[1].qty_source_id = Some(right);
        if let Some(id) = second {
            let mut q = a.proj.cad_qty[0].clone();
            q.qty_source_id = Some(id);
            a.proj.cad_qty.push(q);
        }
        let original = a.proj.clone();
        window_run(&mut a, &run_args(0, &path), true);
        a.move_cad_level(2, 1);
        a.relink_cad(2, "other.dxf", Some(&next), &data);
        assert_eq!(steps(&a), (3,0));
        for _ in 0..2 {
            for undo in [true, false] {
                for i in 1..=3 {
                    cad_source_step(&mut a, undo, false);
                    let k = if undo { 3-i } else { i };
                    assert_eq!(steps(&a), (k,3-k));
                    assert_eq!(a.proj.underlays.len(), if k == 0 { 2 } else { 3 });
                    assert_eq!(&a.proj.underlays[..2], &original.underlays[..]);
                    let mut expected = original.cad_qty.clone();
                    if k >= 2 && first.is_none() { expected[0].qty_source_id = Some(0); }
                    assert_eq!(a.proj.cad_qty, expected);
                    for q in &a.proj.cad_qty {
                        assert_eq!(a.proj.quantity_on_hold(q), second.is_some() && q.qty_source_id == Some(0));
                    }
                    cad_source_state(&a, 0);
                    if k == 0 { assert_eq!(json!(a.proj), json!(original)); }
                }
            }
        }
    }
}

// The project persists a path, not file contents. These assertions observe
// ownership through real history steps, without looking at request tokens.
#[test]
fn cad_content_replacement_keeps_the_checked_link_on_undo() {
    let dir = Dir::new("content-rows");
    let old = crate::examples::builtin("floorprint-three-rooms.dxf").unwrap();
    let new = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    assert_eq!(crate::cad::load_bytes(&old).unwrap().prims.len(), 29);
    assert_eq!(crate::cad::load_bytes(&new).unwrap().prims.len(), 8);
    for roundtrip in [false, true] {
        let path = dir.file("drawing.dxf", &old);
        let mut a = with_storeys(3);
        a.proj.cad_qty.push(qty("L2", 1, 20.0));
        let mut expected = a.proj.clone();
        window_run(&mut a, &run_args(1, &path), true);
        let drawing = a.proj.underlays[0].clone();
        dir.file("drawing.dxf", &new);
        a.relink_cad(0, "drawing.dxf", Some(&path), &new);
        if roundtrip {
            a.undo();
            assert_eq!(a.proj.underlays.len(), 1);
            a.redo();
        }
        a.open_cad_qty(1);
        a.cad_qty_toggle(0, true);
        assert_eq!(steps(&a), (1, 0));
        let id = a.proj.underlays[0].qty_source_id.unwrap();
        assert!(id > 0);
        expected.underlays.push(drawing.drawing.clone());
        expected.underlays[0].qty_source_id = Some(id);
        expected.cad_qty.push(CadQty {
            key: "line|WALLS".into(), item: "WALLS".into(), spec: String::new(),
            unit: "m".into(), qty: 26.0, from: "drawing.dxf".into(), level: 1,
            qty_source_id: Some(id),
        });
        let selected = cad_source_state(&a, 1);
        for rpc in [true, false] {
            cad_source_step(&mut a, true, rpc);
            assert_eq!(steps(&a), (0, 1));
            assert_eq!(a.proj.underlays.len(), 1);
            assert_eq!(json!(a.proj), json!(expected));
            let bytes = cad_source_state(&a, 1);
            let mut opened = with_storeys(1);
            opened.load_from(&dir.file("checked.pbom", &bytes));
            assert_eq!(cad_source_state(&opened, 1), bytes);
            opened.open_cad_qty(1);
            opened.cad_qty_toggle(0, false);
            expect_walls(&opened, None);
            assert_eq!(opened.proj.cad_qty, [qty("L2", 1, 20.0)]);
            cad_source_step(&mut a, false, rpc);
            assert_eq!(cad_source_state(&a, 1), selected);
        }
        a.undo();
        a.move_cad_level(0, 0);
        assert_eq!(steps(&a), (1, 0));
        a.redo();
        cad_source_state(&a, 0);
        a.undo();
        assert_eq!(json!(a.proj), json!(expected));
    }
}

#[test]
fn cad_content_equal_size_time_and_line_count_and_shared_cache() {
    let dir = Dir::new("content-peer");
    let data = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let mut changed = data.to_vec();
    let at = changed.windows(6).position(|w| w == b"Office").unwrap();
    changed[at..at+6].copy_from_slice(b"Studio");
    let path = dir.file("drawing.dxf", &data);
    let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
    let mut a = with_storeys(3);
    window_run(&mut a, &run_args(1, &path), true);
    for _ in 0..2 {
        a.import_cad_bytes("drawing.dxf", Some(&path), &data);
        a.confirm_cad_import();
    }
    a.proj.underlays[0].unit_mm = 10000.;
    a.proj.underlays[0].offset = [-18000., 29700.];
    let peers = a.proj.underlays[1..].to_vec();
    let initial = json!(a.proj);
    a.relink_cad(0, "drawing.dxf", Some(&path), b"bad");
    a.relink_cad(0, "drawing.dxf", Some(&path), &data);
    for _ in 0..12 {
        a.undo();
        assert_eq!(&a.proj.underlays[..], &peers[..]);
        a.redo();
        assert_eq!(json!(a.proj), initial);
    }
    dir.file("drawing.dxf", &changed);
    std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(mtime).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), mtime);
    assert_eq!(std::fs::metadata(&path).unwrap().len(), data.len() as u64);
    assert_eq!(crate::cad::load_bytes(&changed).unwrap().prims.len(), 8);
    // Repicking a peer changes the path cache. It does not claim this link.
    a.relink_cad(1, "drawing.dxf", Some(&path), &changed);
    a.undo();
    assert_eq!(&a.proj.underlays[..], &peers[..]);
    a.redo();
    let late = a.start_cad_relink(0).unwrap();
    let pick = a.start_cad_relink(0).unwrap();
    a.finish_cad_relink(pick, "drawing.dxf", Some(&path), &changed);
    a.finish_cad_relink(late, "stale.dxf", Some(&path), &data);
    a.undo();
    assert_eq!(a.proj.underlays.len(), 3);
    assert_eq!(json!(a.proj.underlays), initial["underlays"]);
    a.redo();
    assert_eq!(json!(a.proj), initial);
}

#[test]
fn cad_content_refresh_is_not_a_pick_and_a_new_pick_branches() {
    let dir = Dir::new("content-history");
    let old = crate::examples::builtin("floorprint-three-rooms.dxf").unwrap();
    let new = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    let path = dir.file("drawing.dxf", &old);
    let other = dir.file("renamed.dxf", &new);
    let mut a = with_storeys(2);
    window_run(&mut a, &run_args(0, &path), true);
    dir.file("drawing.dxf", &new);
    // Same path re-read on a cold cache, without an explicit re-selection.
    a.cad = Default::default();
    assert_eq!(a.cad.drawing(path.to_str().unwrap()).unwrap().prims.len(), 8);
    a.undo();
    assert!(a.proj.underlays.is_empty());
    a.redo();
    a.move_cad_level(0, 1);
    a.relink_cad(0, "renamed.dxf", Some(&other), &new);
    a.undo();
    assert_eq!(steps(&a), (2, 1));
    assert_eq!(a.proj.underlays[0].name, "drawing.dxf");
    a.relink_cad(0, "drawing.dxf", Some(&path), &new);
    assert_eq!(steps(&a), (2, 0));
    a.redo();
    assert_eq!(a.proj.underlays[0].name, "drawing.dxf");
    a.undo();
    a.undo();
    assert_eq!(a.proj.underlays.len(), 1);
    assert_eq!(a.proj.underlays[0].level, 0);
    a.redo();
    a.redo();
    assert_eq!(a.proj.underlays.len(), 1);
    assert_eq!(a.proj.underlays[0].level, 1);
}

#[test]
fn cad_content_legacy_hold_and_separate_placements() {
    for id in [None, Some(0)] {
        let mut a = legacy_placements(id);
        a.cad_qty_toggle(0, true);
        expect_walls(&a, Some(26.));
        assert_eq!(a.proj.cad_qty.len(), 1);
        a.resolve_quantity(0, true);
        a.cadqty.which = 1;
        a.cad_qty_refresh();
        a.cad_qty_toggle(0, true);
        expect_walls(&a, Some(286.));
        a.cad_qty_toggle(0, false);
        expect_walls(&a, Some(26.));
        a.cadqty.which = 0;
        a.cad_qty_refresh();
        a.cad_qty_toggle(0, false);
        expect_walls(&a, None);
        assert!(a.proj.cad_qty.is_empty());
    }
}

// A release still matters after an intervening design and a successful repick.
// Saving every step must neither merge it with the next one nor consume redo.
#[test]
fn cad_content_release_design_check_replays_three_steps_across_saves() {
    let dir = Dir::new("release-design-check");
    let old = crate::examples::builtin("floorprint-three-rooms.dxf").unwrap();
    let new = crate::examples::builtin("floorprint-two-rooms.dxf").unwrap();
    for changed in [false, true] {
        let path = dir.file("drawing.dxf", if changed { &old } else { &new });
        let mut a = with_storeys(3);
        a.proj.cad_qty.push(qty("L2", 1, 20.0));
        let mut released = a.proj.clone();
        let mut row = CadQty {
            key: "line|WALLS".into(), item: "WALLS".into(), spec: String::new(),
            unit: "m".into(), qty: 260.0, from: "drawing.dxf".into(), level: 1,
            qty_source_id: Some(if changed { 2 } else { 0 }),
        };
        a.proj.cad_qty.push(row.clone());
        expect_walls(&a, Some(260.0));
        a.resolve_quantity(1, false);
        assert_eq!(json!(a.proj), json!(released));
        assert_eq!(steps(&a), (1, 0));
        expect_walls(&a, None);

        window_run(&mut a, &run_args(1, &path), true);
        let mut ran = released.clone();
        ran.elements = a.proj.elements.clone();
        ran.next_id = a.proj.next_id;
        ran.run_table = a.proj.run_table.clone();
        assert!(!ran.elements.is_empty());
        let drawing = Underlay {
            path: path.to_string_lossy().into_owned(), unit_mm: 1000.0,
            ..underlay("drawing.dxf", 1)
        };
        ran.underlays.push(drawing.clone());
        let original = a.proj.underlays[0].clone();
        dir.file("drawing.dxf", &new);
        a.relink_cad(0, "drawing.dxf", Some(&path), &new);
        assert!(!a.proj.underlays[0].same_link(&original));
        assert_eq!(a.proj.underlays[0].same_run_link(&original), !changed);
        assert_eq!(json!(a.proj), json!(ran));
        assert_eq!(steps(&a), (2, 0));

        // A manually replaced drawing survives even the undo of its design.
        if changed { released.underlays.push(drawing); }
        let mut restored = released.clone();
        restored.cad_qty.push(row.clone());
        a.open_cad_qty(1);
        let i = a.cadqty.scan.items.iter().position(|it| it.key == row.key).unwrap();
        a.cad_qty_toggle(i, true);
        let id = a.proj.underlays[0].qty_source_id.unwrap();
        assert!(id > 0);
        let mut checked = ran.clone();
        checked.underlays[0].qty_source_id = Some(id);
        row.qty_source_id = Some(id);
        row.qty = 26.0;
        checked.cad_qty.push(row);

        let states = [restored, released, ran, checked];
        for (i, k) in [3, 2, 1, 0, 1, 2, 3].into_iter().enumerate() {
            if i > 0 { cad_source_step(&mut a, i <= 3, i % 2 == 1); }
            let file = dir.0.join(format!("saved-{changed}-{i}.pbom"));
            bridge(&mut a, "save_project", json!({ "path": file }));
            let saved: Project = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            assert_eq!(json!(saved), json!(states[k]));
            assert_eq!(json!(a.proj), json!(states[k]));
            assert_eq!(steps(&a), (k, 3 - k));
            expect_walls(&a, [Some(260.0), None, None, Some(26.0)][k]);
        }
    }
}

// Files opened in a window must have a usable view before the next frame.
#[test]
fn editor_open_initializes_storeys_before_views_and_replays_the_open() {
    let dir = Dir::new("view-init");
    let mut incoming = with_storeys(1).proj;
    incoming.add(0, wall(10.0, 3000.0));
    incoming.views.clear();
    for missing_levels in [false, true] {
        if missing_levels { incoming.levels.clear(); }
        let path = dir.file("target.pbom", &serde_json::to_vec(&incoming).unwrap());
        let mut local = with_storeys(2);
        local.load_from(&path);
        assert_eq!(local.proj.levels.len(), 1);
        assert_eq!(local.proj.views.len(), 6);
        assert_eq!(local.level(), 0);
        assert_eq!(local.proj.elements.len(), 1);

        let mut live = with_storeys(2);
        live.cur_view = live.proj.views.len() - 1;
        let old = json!(live.proj);
        bridge(&mut live, "load_project", json!({"path": path}));
        assert_eq!(live.level(), 0);
        assert_eq!(live.cur_view, 0);
        assert_eq!(json!(live.proj), json!(local.proj));
        assert!(!live.dirty);
        assert_eq!(steps(&live), (1, 0));
        bridge(&mut live, "undo", json!({}));
        assert_eq!(json!(live.proj), old);
        assert!(live.file.is_none());
        bridge(&mut live, "redo", json!({}));
        assert_eq!(json!(live.proj), json!(local.proj));
        assert_eq!(live.file.as_ref(), Some(&path));
        assert_eq!(live.level(), 0);
    }
}

#[test]
fn editor_open_preserves_cad_and_redo_on_invalid_or_same_file() {
    let dir = Dir::new("view-redo");
    let mut app = legacy_placements(None);
    let mut p = app.proj.clone();
    p.views.clear();
    let file = dir.file("current.pbom", &serde_json::to_vec(&p).unwrap());
    app.file = Some(file.clone());
    app.resolve_quantity(0, false);
    expect_walls(&app, None);
    app.undo();
    app.dirty = false; // saved original model, with the release still available
    expect_walls(&app, Some(26.0));
    let before = json!(app.proj);
    let seq = app.undo_seq;
    let link = app.proj.underlays[0].clone();
    let mut invalid = app.proj.clone();
    invalid.views[0].level = invalid.levels.len();
    let bad = dir.file("invalid.pbom", &serde_json::to_vec(&invalid).unwrap());
    for path in [&bad, &dir.file("broken.pbom", b"{"), &file] {
        app.load_from(path);
        let reply = ask(&mut app, "load_project", json!({"path": path}));
        assert_eq!(reply["result"]["isError"], path != &file, "{reply}");
        assert_eq!(json!(app.proj), before);
        assert_eq!(app.file.as_ref(), Some(&file));
        assert!(app.proj.underlays[0].same_link(&link));
        assert_eq!(steps(&app), (0, 1));
        assert_eq!(app.undo_seq, seq);
        assert!(!app.dirty);
    }
    bridge(&mut app, "redo", json!({}));
    expect_walls(&app, None);
    assert_eq!(steps(&app), (1, 0));
    app.undo();
    assert_eq!(json!(app.proj), before);
}

#[test]
fn editor_open_preserves_custom_views_and_rejects_invalid_inactive_views() {
    let dir = Dir::new("view-custom");
    let mut app = with_storeys(2);
    let mut p = app.proj.clone();
    p.views.truncate(2);
    p.views.reverse();
    p.views[0].name = "custom".into();
    p.views[0].scale = 77;
    let path = dir.file("valid.pbom", &serde_json::to_vec(&p).unwrap());
    bridge(&mut app, "load_project", json!({"path": path}));
    assert_eq!(app.level(), 1);
    assert_eq!(json!(app.proj), json!(p));
    let before = json!(app.proj);
    p.views[1].level = 9;
    let bad = dir.file("bad.pbom", &serde_json::to_vec(&p).unwrap());
    let r = ask(&mut app, "load_project", json!({"path": bad}));
    assert_eq!(r["result"]["isError"],true);
    assert_eq!(json!(app.proj), before);
    assert_eq!(app.file.as_ref(), Some(&path));
    assert_eq!(steps(&app), (1, 0));
}

#[test]
fn stage3_live_commands_and_open_contract() {
    let mut a=headless();
    open(&mut a,Project::blank());
    let save=|a:&App| serde_json::to_value(&a.proj).unwrap();
    let call=|a:&mut App,n:&str,q:Value,ok:bool|{
        let r=ask(a,n,q);assert_eq!(r["result"]["isError"],!ok,"{n}: {r}");
    };
    call(&mut a,"run_planscript",json!({"script":"WALL a=(0,0) b=(5200,0)"}),true);
    call(&mut a,"select_elements",json!({"ids":[1]}),true);
    assert!(a.sel.contains(&1));
    let initial=save(&a);
    let length=a.undo_stack.len();
    a.autobim.running=true;
    call(&mut a,"get_model_summary",json!({}),true);
    call(&mut a,"run_planscript",json!({"script":"CLEAR all"}),false);
    a.autobim.running=false;
    for args in [json!({"script":"CLEAR all;BAD"}),json!({"script":"CLEAR all","dry_run":"true"}),json!({"script":"__TEST_PANIC__"})]{
        call(&mut a,"run_planscript",args,false);
        assert_eq!(save(&a),initial);assert_eq!(a.undo_stack.len(),length);assert!(a.sel.contains(&1));
    }
    for (n,q) in [
        ("run_planscript",json!({"script":"MOVE id=1 dx=500"})),
        ("run_auto_bim_macro",json!({"macro":"zone_floor","level":1})),
        ("create_multi_story_shaft",json!({"levels":2,"shaft_x_mm":54000,"shaft_y_mm":48000})),
        ("run_autonomous_bim",json!({"base":"new","brief":{"preset":"office"}}))
    ]{
        call(&mut a,n,q,true);
        let after=save(&a);assert_ne!(after,initial);assert!(a.dirty);
        if n=="run_planscript"{assert!(matches!(a.proj.get(1).unwrap().kind,Kind::Wall{a,..} if a.x==500.));}
        if n=="run_autonomous_bim"{
            call(&mut a,"route_tie_in",json!({"kind":"duct","x_mm":5000,"y_mm":2800}),true);
            assert_ne!(save(&a),after);call(&mut a,"undo",json!({}),true);assert_eq!(save(&a),after);
        }
        call(&mut a,"undo",json!({}),true);assert_eq!(save(&a),initial);
        call(&mut a,"redo",json!({}),true);assert_eq!(save(&a),after);
        a.undo();assert_eq!(save(&a),initial);
    }
    let temp=std::env::temp_dir().join(format!("stage3-open-{}-{:?}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&temp).unwrap();
    let old=temp.join("a.pbom");let new=temp.join("b.pbom");
    a.file=Some(old.clone());a.dirty=true;
    std::fs::write(&old,b"unchanged").unwrap();std::fs::write(&new,serde_json::to_vec(&Project::blank()).unwrap()).unwrap();
    call(&mut a,"load_project",json!({"path":new}),false);assert_eq!(save(&a),initial);assert_eq!(a.file.as_ref(),Some(&old));
    call(&mut a,"load_project",json!({"path":new,"discard_changes":true}),true);assert_eq!(a.file.as_ref(),Some(&new));
    call(&mut a,"save_project",json!({}),true);assert_eq!(std::fs::read(old).unwrap(),b"unchanged");
    a.undo();assert_eq!(save(&a),initial);
    let mut p=initial.clone();p["run_table"]=json!({"rows":"bad"});
    let (p,lost)=crate::model::read_project_report(&serde_json::to_vec(&p).unwrap()).unwrap();assert!(lost);assert_eq!(p.elements.len(),1);
}

#[test]
fn stage3_rule_draft_is_local_and_repaired_model_is_one_step() {
    let mut a=headless();
    open(&mut a,Project::blank());
    script(&mut a,"DUCT a=(0,0) b=(4000,0) z=2800; DUCT a=(2000,-2000) b=(2000,2000) z=2900");
    a.settings.ai_enabled=true;
    a.settings.ai_mode=crate::aicli::AiMode::LocalCli;
    for c in &mut a.settings.cli {
        c.enabled=true;c.consent_version=crate::aicli::CONSENT_VERSION;
        c.path=std::env::temp_dir().join("unreachable-local-mock.exe").display().to_string();
    }
    a.bom_draft_make();
    assert!(a.proj.bom_draft.is_some());assert!(!a.aibom.running());
    let before=serde_json::to_value(&a.proj).unwrap();
    let next=crate::planscript::preview_script(&a.proj,0,"MOVE id=2 dx=5000").proj;
    a.apply_whole_project(next,false,None);
    let after=serde_json::to_value(&a.proj).unwrap();
    assert_ne!(before,after);
    a.undo();assert_eq!(serde_json::to_value(&a.proj).unwrap(),before);
    a.redo();assert_eq!(serde_json::to_value(&a.proj).unwrap(),after);
}

#[test]
fn panel_exports_use_actual_save_result() {
    let mut a=headless();
    let panels=include_str!("panels.rs");
    for (filename,target) in [
        ("korean_estimate.csv","self.kestimate.last_status"),
        ("korean_estimate_c3r.xml","self.kestimate.last_status"),
        ("revision_diff.csv","self.revdiff.status"),
    ] {
        // Drive the shared post-dialog handler with all outcomes. Check that each
        // actual panel copies that result instead of announcing success itself.
        let (_,site)=panels.split_once(filename).unwrap();
        assert_eq!(site.lines().nth(1).unwrap().trim(),format!("{target}.clone_from(&self.status);"));
        assert_eq!(a.file_saved(Ok(Some(filename.into()))).as_deref(),Some(filename));
        assert!(a.status.contains(filename));
        assert!(a.file_saved(Ok(None)).is_none());
        assert_eq!(a.status,t("저장하지 않음","Not saved"));
        assert!(a.file_saved(Err("test-io".into())).is_none());
        assert!(a.status.contains("test-io")&&!a.status.contains(filename));
    }
    assert!(!panels.contains("let _ = crate::platform::save"));
    assert!(!panels.contains("let _ = platform::save"));
}

#[test]
fn studio_allows_selection_reads_but_not_edits(){
    let mut a=headless();
    open(&mut a,Project::blank());
    script(&mut a,"WALL a=(0,0) b=(4500,0); WALL a=(0,500) b=(4500,500)");
    script(&mut a,"MOVE id=1 dx=160");
    a.undo();
    assert_eq!(ask(&mut a,"select_elements",json!({"ids":[2]}))["result"]["isError"],false);
    let name=std::env::temp_dir().join(format!("stage3-busy-{}.pbom",std::process::id()));
    assert!(!name.exists());a.file=Some(name.clone());
    let snapshot=|a:&App|(serde_json::to_vec(&a.proj).unwrap(),a.file.clone(),a.sel.clone(),
        a.dirty,a.undo_stack.len(),a.redo_stack.len(),a.rev,a.undo_seq);
    let initial=snapshot(&a);
    assert_eq!((a.undo_stack.len(),a.redo_stack.len()),(1,1));
    a.autobim.running=true;
    for (n,args) in [
        ("select_elements",json!({"ids":[1]})),("select_elements",json!({"ids":[]})),
        ("select_elements",json!({"ids":[2]})),
        ("run_planscript",json!({"script":"CLEAR all"})),
        ("run_auto_bim_macro",json!({"macro":"zone_floor","level":0})),
        ("create_multi_story_shaft",json!({"levels":2,"shaft_x_mm":54000,"shaft_y_mm":48000})),
        ("run_autonomous_bim",json!({"base":"new","brief":{"preset":"office"},"offline_mode":true})),
        ("route_tie_in",json!({"kind":"duct","x_mm":5000,"y_mm":2800})),
        ("undo",json!({})),("redo",json!({})),("load_project",json!({"path":name})),("save_project",json!({"path":name}))
    ]{
        let answer=ask(&mut a,n,args);
        assert_eq!(answer["result"]["isError"],true,"{n}");
        assert!(answer["result"]["content"][0]["text"].as_str().unwrap().contains("자동 설계"),"{n}");
        let get=ask(&mut a,"get_selection",json!({}));
        assert_eq!(get["result"]["isError"],false);
        let data:Value=serde_json::from_str(get["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(data["ids"],json!([2]));
        assert_eq!(snapshot(&a),initial);assert!(!name.exists());
    }
    a.autobim.running=false;
    assert_eq!(ask(&mut a,"select_elements",json!({"ids":[1]}))["result"]["isError"],false);
    assert!(a.sel.contains(&1));assert!(!a.sel.contains(&2));
    a.redo();assert!(matches!(a.proj.get(1).unwrap().kind,Kind::Wall{a,..} if a.x==160.));
    a.undo();assert_eq!(serde_json::to_vec(&a.proj).unwrap(),initial.0);
}
