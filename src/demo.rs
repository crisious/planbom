//! Scripted walkthrough for `--screenshot <file> --demo`.
//!
//! Feeds real mouse and keyboard events into the window (through eframe's raw
//! input hook), so drawing, selecting, moving, undo, deleting and schedules are
//! exercised exactly as a person would use them. Each check prints PASS/FAIL
//! and the results are written next to the picture as a .txt file.

use crate::app::{App, Tool};
use crate::model::*;
use crate::plan::SnapKind;
use crate::schedule::{self, Sched};
use eframe::egui::{self, pos2, Event, Key, Modifiers, PointerButton, Pos2, RawInput};
use std::collections::VecDeque;

#[derive(Clone, Copy)]
pub enum Target {
    /// World point in the floor plan (mm)
    W(f32, f32),
    /// World point plus a screen offset in pixels (a slightly missed click)
    WPx(f32, f32, f32, f32),
    /// Screen point (px)
    S(f32, f32),
    /// Model point (mm) in the part editor's 3D preview
    P3(f32, f32, f32),
    /// Centre of a named button drawn by the app (see `App::marks`)
    Mark(&'static str),
}

type CheckFn = fn(&App, &mut Vec<f64>) -> bool;

pub enum Step {
    Wait(u32),
    Key(Key),
    Ctrl(Key),
    Text(&'static str),
    Click(Target),
    /// Move the pointer without pressing
    Hover(Target),
    Drag(Target, Target),
    Check(&'static str, CheckFn),
    /// Wait for something that takes time, like reading a file (at most 40 s)
    Until(&'static str, CheckFn),
    Do(fn(&mut App)),
}

enum Low {
    Idle,
    Move(Target),
    MoveLerp(Target, Target, f32),
    Button(PointerButton, bool),
    Key(Key, Modifiers),
    Text(String),
    Check(&'static str, CheckFn),
    /// Wait for something that takes time, like reading a file (at most 40 s)
    Until(&'static str, CheckFn),
    Do(fn(&mut App)),
}

pub struct Demo {
    queue: VecDeque<Low>,
    last: Pos2,
    scratch: Vec<f64>,
    waiting: Option<f64>,
    pub results: Vec<(String, bool)>,
    pub finished: bool,
}

impl Demo {
    pub fn new(name: &str) -> Self {
        let mut queue = VecDeque::new();
        for s in script(name) {
            match s {
                Step::Wait(n) => {
                    for _ in 0..n {
                        queue.push_back(Low::Idle);
                    }
                }
                Step::Key(k) => queue.push_back(Low::Key(k, Modifiers::NONE)),
                Step::Ctrl(k) => queue.push_back(Low::Key(k, Modifiers::COMMAND)),
                Step::Text(s) => {
                    for ch in s.chars() {
                        queue.push_back(Low::Text(ch.to_string()));
                    }
                }
                Step::Click(t) => {
                    queue.push_back(Low::Move(t));
                    queue.push_back(Low::Idle);
                    queue.push_back(Low::Button(PointerButton::Primary, true));
                    queue.push_back(Low::Button(PointerButton::Primary, false));
                    queue.push_back(Low::Idle);
                }
                Step::Hover(t) => {
                    queue.push_back(Low::Move(t));
                    queue.push_back(Low::Idle);
                }
                Step::Drag(a, b) => {
                    queue.push_back(Low::Move(a));
                    queue.push_back(Low::Idle);
                    queue.push_back(Low::Button(PointerButton::Primary, true));
                    for i in 1..=6 {
                        queue.push_back(Low::MoveLerp(a, b, i as f32 / 6.0));
                    }
                    queue.push_back(Low::Idle);
                    queue.push_back(Low::Button(PointerButton::Primary, false));
                    queue.push_back(Low::Idle);
                }
                Step::Check(n, f) => queue.push_back(Low::Check(n, f)),
                Step::Until(n, f) => queue.push_back(Low::Until(n, f)),
                Step::Do(f) => queue.push_back(Low::Do(f)),
            }
        }
        Demo { queue, last: pos2(0.0, 0.0), scratch: vec![], waiting: None, results: vec![], finished: false }
    }

    fn resolve(app: &App, t: Target) -> Pos2 {
        match t {
            Target::W(x, y) => app.plan_cam.w2s(app.plan_rect, p2(x, y)),
            Target::WPx(x, y, dx, dy) => app.plan_cam.w2s(app.plan_rect, p2(x, y)) + egui::vec2(dx, dy),
            Target::S(x, y) => pos2(x, y),
            Target::P3(x, y, z) => match (app.parts_ui.cam, app.parts_ui.view) {
                (Some(c), Some(r)) => c.project(r, crate::view3d::v3(x, y, z)),
                _ => pos2(0.0, 0.0),
            },
            Target::Mark(name) => app.marks.get(name).map(|r| r.center()).unwrap_or(pos2(0.0, 0.0)),
        }
    }

    /// Called before every frame: replace real pointer input with the next scripted step.
    pub fn feed(&mut self, app: &mut App, raw: &mut RawInput) {
        raw.focused = true;
        raw.events.retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone | Event::MouseWheel { .. } | Event::Text(_) | Event::Key { .. }));
        let Some(step) = self.queue.pop_front() else {
            if !self.finished {
                self.finished = true;
                let pass = self.results.iter().filter(|r| r.1).count();
                eprintln!("demo finished: {}/{} checks passed", pass, self.results.len());
            }
            return;
        };
        match step {
            Low::Idle => {}
            Low::Move(t) => {
                self.last = Self::resolve(app, t);
                raw.events.push(Event::PointerMoved(self.last));
            }
            Low::MoveLerp(a, b, k) => {
                let (pa, pb) = (Self::resolve(app, a), Self::resolve(app, b));
                self.last = pa + (pb - pa) * k;
                raw.events.push(Event::PointerMoved(self.last));
            }
            Low::Button(button, pressed) => {
                raw.events.push(Event::PointerMoved(self.last));
                raw.events.push(Event::PointerButton { pos: self.last, button, pressed, modifiers: Modifiers::NONE });
            }
            Low::Key(key, modifiers) => {
                raw.modifiers = modifiers;
                raw.events.push(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
                raw.events.push(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
            }
            Low::Text(s) => raw.events.push(Event::Text(s)),
            Low::Check(name, f) => {
                let ok = f(app, &mut self.scratch);
                eprintln!("{} {}", if ok { "PASS" } else { "FAIL" }, name);
                self.results.push((name.to_string(), ok));
            }
            Low::Until(name, f) => {
                let now = crate::platform::millis();
                let since = *self.waiting.get_or_insert(now);
                let ok = f(app, &mut self.scratch);
                if !ok && now - since < 40_000.0 {
                    self.queue.push_front(Low::Until(name, f));
                    return;
                }
                self.waiting = None;
                eprintln!("{} {} ({:.1} s)", if ok { "PASS" } else { "FAIL" }, name, (now - since) / 1000.0);
                self.results.push((name.to_string(), ok));
            }
            Low::Do(f) => f(app),
        }
    }

    pub fn report(&self) -> String {
        let mut s = String::new();
        for (n, ok) in &self.results {
            s.push_str(if *ok { "PASS " } else { "FAIL " });
            s.push_str(n);
            s.push('\n');
        }
        let pass = self.results.iter().filter(|r| r.1).count();
        s.push_str(&format!("{}/{} passed\n", pass, self.results.len()));
        s
    }
}

fn last_ids(a: &App, n: usize) -> Vec<u64> {
    let len = a.proj.elements.len();
    a.proj.elements[len.saturating_sub(n)..].iter().map(|e| e.id).collect()
}

fn ends_of(a: &App, id: f64) -> Option<(P2, P2)> {
    a.proj.get(id as u64).and_then(|e| e.ends())
}

fn near(p: P2, x: f32, y: f32) -> bool {
    p.dist(p2(x, y)) < 30.0
}

fn script(name: &str) -> Vec<Step> {
    use Step::*;
    use Target::W;
    if let Some(v) = crate::demo_drawings::script(name).or_else(|| crate::demo_nwd::script(name)).or_else(|| crate::demo_coord::script(name)) {
        return v;
    }
    if name == "cad-dialog" {
        // stop at the link dialog (for a picture of it)
        return vec![
            Wait(30),
            Do(|a| {
                let p = std::env::temp_dir().join("planbom_demo_office.dxf");
                let _ = std::fs::write(&p, demo_dxf());
                a.import_cad_path(&p);
                a.cad_manage = false;
            }),
            Wait(15),
            Check("the CAD file opens in the link dialog", |a, _| a.cad_import.as_ref().map(|d| d.is_ok()).unwrap_or(false)),
        ];
    }
    if name == "cad-manage" {
        // linked drawing, Insert tab and the link manager (for a picture)
        return vec![
            Wait(30),
            Do(|a| {
                let p = std::env::temp_dir().join("planbom_demo_office.dxf");
                let _ = std::fs::write(&p, demo_dxf());
                a.new_project();
                a.import_cad_path(&p);
                a.confirm_cad_import();
                a.tab = crate::app::Tab::Insert;
                a.cad_manage = true;
                a.browser_open.insert("links".into(), true);
                a.browser_open.insert("cadlinks".into(), true);
            }),
            Wait(20),
            Check("the link manager lists the drawing", |a, _| a.cad_manage && a.proj.underlays.len() == 1),
        ];
    }
    if name.starts_with("cad") {
        let mut v = cad_script();
        if name.ends_with("en") {
            v.insert(0, Do(|a| a.toggle_language()));
        }
        return v;
    }
    if name == "parts-place" {
        return parts_place_script();
    }
    if name.starts_with("start-screen") {
        // stop with the start screen open (for a picture)
        let mut v = vec![Wait(20), Do(|a| a.open_start())];
        if name.ends_with("recent") {
            v.push(Do(|a| {
                a.settings.recent = vec![r"D:\Projects\Office Tower\office-tower-mep.pbom".into(), r"D:\Projects\School\school-extension.pbom".into(), r"C:\Work\plant-room.pbom".into()];
            }));
        }
        if name.contains("-en") {
            v.insert(0, Do(|a| a.toggle_language()));
        }
        v.extend([Hover(Target::S(4.0, 4.0)), Wait(12)]);
        return v;
    }
    if name.starts_with("start") {
        let mut v = start_script();
        if name.ends_with("en") {
            v.insert(0, Do(|a| a.toggle_language()));
        }
        return v;
    }
    if name == "bom-draft-ribbon" {
        // the Analyze tab and the BOM schedule with their BOM draft buttons (for a picture)
        return vec![
            Wait(20),
            Do(|a| {
                a.tab = crate::app::Tab::Analyze;
                a.schedule = Some(Sched::Bom);
            }),
            Hover(Target::S(4.0, 4.0)),
            Wait(12),
            Check("the BOM schedule is open on the Analyze tab", |a, _| a.schedule == Some(Sched::Bom) && a.tab == crate::app::Tab::Analyze),
        ];
    }
    if name.starts_with("bom-draft-view") {
        // the draft right after pressing 'BOM Draft' (for a picture)
        let mut v = vec![
            Wait(20),
            Do(|a| a.run(crate::ribbon::Action::Cmd(crate::ribbon::Cmd::BomDraft))),
            Hover(Target::S(4.0, 4.0)),
            Wait(12),
            Check("'BOM Draft' shows a draft from the model at once (no AI)", |a, _| a.aibom.open && a.proj.bom_draft.as_ref().is_some_and(|d| !d.ai && d.follows_model())),
        ];
        if name.ends_with("en") {
            v.insert(0, Do(|a| {
                a.toggle_language();
                a.load_sample();
            }));
        }
        return v;
    }
    if name.starts_with("options-ai") {
        // Options with the AI draft switched on and set up (for a picture; a
        // local stand-in answers the check)
        let mut v = vec![
            Wait(20),
            Do(|a| {
                a.run(crate::ribbon::Action::Cmd(crate::ribbon::Cmd::Options));
                a.settings.ai_enabled = true;
                a.aibom.key = "sk-ant-demo-0000".into();
                a.aibom.api_base = Some(crate::aibom::mock::serve(200, r#"{"type":"model","id":"claude-opus-5-5","display_name":"Claude Opus 5.5"}"#.into()));
            }),
            Wait(4),
            Click(Target::Mark("opt_ai_verify")),
            Wait(25),
            Hover(Target::S(4.0, 4.0)),
            Wait(8),
            Check("the AI part is set up", |a, _| a.options.open && a.ai_ready()),
        ];
        if name.ends_with("en") {
            v.insert(0, Do(|a| a.toggle_language()));
        }
        return v;
    }
    if name.starts_with("bom-draft") {
        let mut v = bom_draft_script();
        if name.ends_with("en") {
            v.insert(0, Do(|a| {
                a.toggle_language();
                a.load_sample();
            }));
        }
        return v;
    }
    if name.starts_with("parts") {
        let mut v = parts_script();
        if name.ends_with("en") {
            // the sample's part names follow the language it was made in
            v.insert(0, Do(|a| {
                a.toggle_language();
                a.load_sample();
            }));
        }
        return v;
    }
    let mut v = vec![
        Wait(40),
        // show the whole level so every scripted point is on screen
        Do(|a| {
            let r = a.plan_rect;
            a.zoom_fit_plan(r);
        }),
        Wait(3),
        Check("starts in the plan with the select tool", |a, s| {
            s.clear();
            s.push(a.proj.elements.len() as f64); // s[0]
            a.tool == Tool::Select && a.plan_rect.width() > 100.0
        }),
        // ---- the panel on the left ----
        Check("the left panel keeps its width while the window redraws", |a, _| a.marks.get("dock").is_some_and(|r| (r.width() - 277.0).abs() < 1.5)),
        Drag(Target::Mark("dock_edge"), Target::S(360.0, 500.0)),
        Wait(40),
        Check("dragged wider, it stays that wide", |a, _| a.marks.get("dock").is_some_and(|r| (r.width() - 355.0).abs() < 6.0)),
        Drag(Target::Mark("dock_edge"), Target::S(282.0, 500.0)),
        Wait(10),
        // ---- draw two connected ducts with the DT shortcut ----
        Text("DT"),
        Wait(2),
        Check("typing DT starts the duct tool", |a, _| a.tool == Tool::Duct),
        Click(W(1500.0, -4500.0)),
        Click(W(9500.0, -4500.0)),
        Click(W(9500.0, -7500.0)),
        Key(egui::Key::Escape),
        Wait(1),
        Key(egui::Key::Escape),
        Wait(3),
        Check("two duct pieces were drawn", |a, s| {
            let ok = a.proj.elements.len() as f64 == s[0] + 2.0;
            let ids = last_ids(a, 2);
            s.push(ids[0] as f64); // s[1] first duct
            s.push(ids[1] as f64); // s[2] second duct
            ok && ids.iter().all(|i| a.proj.get(*i).map(|e| e.cat() == Cat::Duct).unwrap_or(false))
        }),
        Check("the duct follows the clicked points", |a, s| match (ends_of(a, s[1]), ends_of(a, s[2])) {
            (Some((a1, b1)), Some((a2, b2))) => near(a1, 1500.0, -4500.0) && near(b1, 9500.0, -4500.0) && near(a2, 9500.0, -4500.0) && near(b2, 9500.0, -7500.0),
            _ => false,
        }),
        Check("ESC twice returns to the select tool", |a, _| a.tool == Tool::Select),
        Check("the corner is counted as an elbow fitting", |a, s| {
            a.joins.fittings.iter().any(|f| f.kind == FitKind::Elbow && f.ids.contains(&(s[1] as u64)) && f.ids.contains(&(s[2] as u64)))
        }),
        Check("the 3D view has the new duct", |a, s| a.build_faces().iter().any(|f| f.id == s[1] as u64)),
        // ---- select, move (connected duct stretches), undo ----
        Click(W(5500.0, -4500.0)),
        Wait(2),
        Check("clicking the duct selects it", |a, s| a.sel.len() == 1 && a.sel.contains(&(s[1] as u64))),
        Drag(W(5500.0, -4500.0), W(5500.0, -5500.0)),
        Wait(3),
        Check("dragging moves the duct 1000 mm", |a, s| matches!(ends_of(a, s[1]), Some((p, q)) if near(p, 1500.0, -5500.0) && near(q, 9500.0, -5500.0))),
        Check("the connected duct stretches along", |a, s| matches!(ends_of(a, s[2]), Some((p, q)) if near(p, 9500.0, -5500.0) && near(q, 9500.0, -7500.0))),
        Ctrl(egui::Key::Z),
        Wait(3),
        Check("Ctrl+Z undoes the move", |a, s| matches!(ends_of(a, s[1]), Some((p, _)) if near(p, 1500.0, -4500.0)) && matches!(ends_of(a, s[2]), Some((p, _)) if near(p, 9500.0, -4500.0))),
        // ---- delete ----
        Click(W(9500.0, -6500.0)),
        Wait(2),
        Check("clicking the second duct selects it", |a, s| a.sel.contains(&(s[2] as u64))),
        Key(egui::Key::Delete),
        Wait(3),
        Check("Delete removes it", |a, s| a.proj.get(s[2] as u64).is_none() && a.proj.elements.len() as f64 == s[0] + 1.0),
        Check("the remaining duct end is now open", |a, s| a.joins.open_ends.iter().any(|(id, p)| *id == s[1] as u64 && near(*p, 9500.0, -4500.0))),
        // ---- walls with a door ----
        Text("WA"),
        Wait(2),
        Click(W(12000.0, -4000.0)),
        Click(W(20000.0, -4000.0)),
        Click(W(20000.0, -7500.0)),
        Key(egui::Key::Escape),
        Wait(1),
        Key(egui::Key::Escape),
        Wait(3),
        Check("two walls were drawn", |a, s| {
            let ids = last_ids(a, 2);
            s.push(ids[0] as f64); // s[3] first wall
            ids.iter().all(|i| a.proj.get(*i).map(|e| e.cat() == Cat::Wall).unwrap_or(false))
        }),
        Check("wall corner is cleaned up (ends extended)", |a, s| a.joins.ext.get(&(s[3] as u64)).map(|e| e.1 > 1.0).unwrap_or(false)),
        Text("DR"),
        Wait(2),
        Click(W(16000.0, -4000.0)),
        Key(egui::Key::Escape),
        Wait(1),
        Key(egui::Key::Escape),
        Wait(3),
        Check("a door is placed in the wall", |a, s| {
            let ok = a.proj.elements.iter().any(|e| matches!(e.kind, Kind::Door { host, d, .. } if host == s[3] as u64 && (d - 4000.0).abs() <= 2.0 / a.plan_cam.scale + 50.0));
            if !ok {
                eprintln!("  walls: {:?}", last_ids(a, 3).iter().filter_map(|i| a.proj.get(*i)).map(|e| (e.id, e.ends(), e.cat())).collect::<Vec<_>>());
                eprintln!("  last: {:?} expected host {}", a.proj.elements.last().map(|e| &e.kind), s[3]);
                eprintln!("  tool {:?} status '{}'", a.tool.name(), a.status);
            }
            ok
        }),
        // ---- schedules ----
        Check("duct schedule lists the new duct", |a, s| {
            let t = schedule::build(Sched::Ducts, &a.proj, &a.joins, None);
            t.rows.iter().any(|r| r.ids.contains(&(s[1] as u64)))
        }),
        Check("bill of materials has rows", |a, _| schedule::build(Sched::Bom, &a.proj, &a.joins, None).rows.len() > 5),
        Check("CSV export has a header and one line per row", |a, _| {
            let t = schedule::build(Sched::Ducts, &a.proj, &a.joins, None);
            let csv = t.to_csv();
            let lines = csv.lines().count();
            csv.starts_with('\u{feff}') && lines >= t.rows.len() + 1
        }),
        Check("project file round trip keeps every element", |a, _| {
            let Ok(text) = serde_json::to_string(&a.proj) else { return false };
            let Ok(back) = serde_json::from_str::<Project>(&text) else { return false };
            back.elements.len() == a.proj.elements.len() && back.levels.len() == a.proj.levels.len() && back.views.len() == a.proj.views.len()
        }),
        // ---- unit prices and amounts ----
        Check("schedules have unit price and amount columns", |a, _| {
            let t = schedule::build(Sched::Ducts, &a.proj, &a.joins, None);
            let r = schedule::build(Sched::Rooms, &a.proj, &a.joins, None);
            t.price_col.is_some() && t.headers.len() == 8 && t.rows.iter().all(|r| r.cells.len() == 8) && r.price_col.is_none()
        }),
        Check("the sample comes with example prices and a total amount", |a, _| {
            let t = schedule::build(Sched::Bom, &a.proj, &a.joins, None);
            t.amount > 0.0 && t.rows.iter().filter(|r| r.price.is_some()).count() > 10
        }),
        Do(|a| {
            // type a unit price for the drawn duct's size (as in the schedule window)
            let key = a.proj.elements.iter().find(|e| matches!(e.ends(), Some((p, q)) if near(p, 1500.0, -4500.0) && near(q, 9500.0, -4500.0))).and_then(schedule::price_key);
            if let Some(k) = key {
                a.proj.prices.insert(k, 61_000.0);
            }
        }),
        Check("a typed unit price gives amount = unit price x quantity", |a, s| {
            let t = schedule::build(Sched::Ducts, &a.proj, &a.joins, None);
            let Some(pc) = t.price_col else { return false };
            let Some(r) = t.rows.iter().find(|r| r.ids.contains(&(s[1] as u64))) else { return false };
            let Some((_, q)) = &r.price else { return false };
            let ok = r.cells[pc] == "61,000" && r.cells[pc + 1] == schedule::won((61_000.0 * q).round());
            let sum: f64 = t.rows.iter().filter_map(|r| r.cells[pc + 1].replace(',', "").parse::<f64>().ok()).sum();
            if !ok {
                eprintln!("  row {:?} qty {}", r.cells, q);
            }
            ok && (sum - t.amount).abs() < 0.5 && t.totals.as_ref().map(|tt| tt[pc + 1] == schedule::won(t.amount)).unwrap_or(false)
        }),
        Check("CSV export includes unit price and amount", |a, _| {
            let csv = schedule::build(Sched::Bom, &a.proj, &a.joins, None).to_csv();
            let head = csv.lines().next().unwrap_or("");
            head.contains(crate::i18n::t("단가", "Unit price")) && head.contains(crate::i18n::t("금액", "Amount"))
        }),
        // ---- pick an existing supply main to show its properties ----
        Click(W(6000.0, 9300.0)),
        Wait(3),
        Check("clicking the corridor main selects a supply duct", |a, _| {
            let ok = a.sel.len() == 1 && a.sel.iter().all(|i| matches!(a.proj.get(*i).map(|e| &e.kind), Some(Kind::Duct { sys: DuctSys::Supply, .. })));
            if !ok {
                eprintln!("  selected: {:?}", a.sel.iter().filter_map(|i| a.proj.get(*i)).map(|e| e.describe()).collect::<Vec<_>>());
                eprintln!("  tool {:?} status '{}'", a.tool.name(), a.status);
            }
            ok
        }),
        Do(|a| a.schedule = Some(Sched::Ducts)),
        Wait(20),
    ];
    if name == "en" {
        v.insert(0, Do(|a| a.toggle_language()));
    }
    v
}

fn ring(a: f64, b: f64, h: f64) -> f64 {
    std::f64::consts::PI * (b * b - a * a) / 4.0 * h
}

fn set_param(a: &mut App, part: usize, name: &str, expr: &str) {
    if let Some(p) = a.proj.parts.get_mut(part).and_then(|p| p.params.iter_mut().find(|p| p.name == name)) {
        p.expr = expr.into();
    }
}

/// Walkthrough for `--demo=parts`: parametric part modelling, placing a part
/// in the building, and the part in schedules, prices and exports.
fn parts_script() -> Vec<Step> {
    use crate::parts::{self as pm, Fmt, NewKind};
    use Step::*;
    use Target::{P3, W};
    vec![
        Wait(30),
        Do(|a| {
            let r = a.plan_rect;
            a.zoom_fit_plan(r);
        }),
        Wait(3),
        Check("the sample project comes with a library of 4 parts", |a, s| {
            s.clear();
            s.push(a.proj.elements.len() as f64); // s[0]
            a.proj.parts.len() == 4 && pm::library().len() == 4
        }),
        // ---- the flange in the part editor ----
        Do(|a| {
            let id = a.proj.parts[0].id;
            a.open_part(id);
        }),
        Wait(12),
        Check("the part editor opens on the Part Modeling tab", |a, _| a.parts_ui.open == Some(a.proj.parts[0].id) && a.tab == crate::app::Tab::Parts && a.parts_ui.view.is_some()),
        Check("the flange is a closed solid with no feature errors", |a, _| {
            let m = pm::mesh_of(&a.proj.parts[0]);
            !m.empty && m.ferr.iter().all(|e| e.is_none()) && m.faces.iter().any(|f| !f.hard.is_empty())
        }),
        Check("flange volume = body minus 8 bolt holes (within 1%)", |a, _| {
            let v = pm::mesh_of(&a.proj.parts[0]).volume;
            let exact = ring(165.0, 280.0, 22.0) + ring(165.0, 190.0, 30.0) - 8.0 * ring(0.0, 23.0, 22.0);
            (v - exact).abs() / exact < 0.01
        }),
        // ---- click a face in the 3D preview ----
        Do(|a| a.parts_ui.sel = None),
        Click(P3(44.8, -108.1, 22.0)),
        Wait(2),
        Check("clicking a face in the preview selects the feature that made it", |a, _| a.parts_ui.sel == Some(1)),
        // ---- parameters drive the model ----
        Do(|a| {
            set_param(a, 0, "OD", "320");
            set_param(a, 0, "N", "12");
        }),
        Wait(3),
        Check("OD = 320 makes the flange 320 mm across", |a, _| {
            let (w, d, h) = pm::mesh_of(&a.proj.parts[0]).size();
            (w - 320.0).abs() < 1.0 && (d - 320.0).abs() < 2.0 && (h - 52.0).abs() < 0.1
        }),
        Check("N = 12 makes 12 bolt holes (volume within 1%)", |a, _| {
            let v = pm::mesh_of(&a.proj.parts[0]).volume;
            let exact = ring(165.0, 320.0, 22.0) + ring(165.0, 190.0, 30.0) - 12.0 * ring(0.0, 23.0, 22.0);
            (v - exact).abs() / exact < 0.01
        }),
        Do(|a| {
            set_param(a, 0, "OD", "280");
            set_param(a, 0, "N", "8");
        }),
        Wait(3),
        // ---- add a feature from the toolbar path, then undo it ----
        Do(|a| {
            a.parts_ui.sel = Some(3);
            a.part_add_feature(NewKind::Hole);
        }),
        Wait(3),
        Check("the Hole tool adds a feature after the selected one", |a, _| {
            let f = &a.proj.parts[0].feats;
            f.len() == 4 && a.parts_ui.sel == Some(f[3].id) && matches!(f[3].kind, pm::FeatKind::Hole { .. })
        }),
        Check("the new hole cuts the model with no errors", |a, _| {
            let m = pm::mesh_of(&a.proj.parts[0]);
            m.ferr.iter().all(|e| e.is_none()) && m.volume < ring(165.0, 280.0, 22.0) + ring(165.0, 190.0, 30.0) - 8.0 * ring(0.0, 23.0, 22.0) - 1.0
        }),
        Ctrl(egui::Key::Z),
        Wait(3),
        Check("Ctrl+Z in the editor removes it again", |a, _| a.proj.parts[0].feats.len() == 3),
        // ---- exports ----
        Check("STL, OBJ and glTF exports are well formed", |a, _| {
            let def = &a.proj.parts[0];
            let m = pm::mesh_of(def);
            let stl = pm::export_bytes(def, &m, Fmt::Stl);
            let n = u32::from_le_bytes([stl[80], stl[81], stl[82], stl[83]]) as usize;
            let obj = pm::export_bytes(def, &m, Fmt::Obj);
            let glb = pm::export_bytes(def, &m, Fmt::Glb);
            n > 100 && stl.len() == 84 + 50 * n && String::from_utf8_lossy(&obj).contains("\nf ") && &glb[0..4] == b"glTF" && u32::from_le_bytes([glb[8], glb[9], glb[10], glb[11]]) as usize == glb.len()
        }),
        // ---- place the base plate in the building ----
        Do(|a| {
            let id = a.proj.parts[1].id;
            a.open_part(id);
        }),
        Wait(5),
        Do(|a| a.part_place()),
        Wait(3),
        Check("Place Part closes the editor and starts placing the part", |a, _| {
            a.parts_ui.open.is_none() && a.tool == Tool::Equip && a.defaults.equip_type == EquipType::Custom(a.proj.parts[1].id)
        }),
        Click(W(6000.0, -5000.0)),
        Wait(3),
        Check("a click places the base plate at its model size (900 x 520)", |a, s| match a.proj.elements.last() {
            Some(Element { id, kind: Kind::Equip { et: EquipType::Custom(pid), w, d, p, .. }, .. }) if *pid == a.proj.parts[1].id => {
                s.push(*id as f64); // s[1]
                (w - 900.0).abs() < 1.0 && (d - 520.0).abs() < 1.0 && p.dist(p2(6000.0, -5000.0)) < 200.0
            }
            _ => false,
        }),
        Key(egui::Key::Escape),
        Key(egui::Key::Escape),
        Wait(3),
        Check("the 3D view shows the part's own faces", |a, s| a.build_faces().iter().filter(|f| f.id == s[1] as u64).count() > 20),
        Do(|a| {
            a.fill_example_prices();
        }),
        Wait(2),
        Check("the part gets an example unit price from its steel weight", |a, _| a.proj.prices.get(&format!("part:{}", a.proj.parts[1].id)).is_some_and(|v| *v > 30_000.0)),
        Check("the BOM lists the part by name with quantity 1 and a price", |a, _| {
            let tb = schedule::build(Sched::Bom, &a.proj, &a.joins, None);
            let name = a.proj.parts[1].name.clone();
            tb.rows.iter().any(|r| r.cells.iter().any(|c| *c == name) && r.price.as_ref().is_some_and(|(k, q)| k.starts_with("part:") && *q == 1.0))
        }),
        Check("the equipment schedule names the part", |a, _| {
            let tb = schedule::build(Sched::Equipment, &a.proj, &a.joins, None);
            let name = a.proj.parts[1].name.clone();
            tb.rows.iter().any(|r| r.cells.iter().any(|c| *c == name))
        }),
        // ---- the size follows the model ----
        Do(|a| set_param(a, 1, "L", "1000")),
        Wait(3),
        Check("changing the part's length resizes the placed part", |a, s| matches!(a.proj.get(s[1] as u64).map(|e| &e.kind), Some(Kind::Equip { w, .. }) if (w - 1000.0).abs() < 1.0)),
        Do(|a| set_param(a, 1, "L", "900")),
        Wait(3),
        // ---- files ----
        Check("the project file keeps the parts and the placed part", |a, _| {
            let s = serde_json::to_string(&a.proj).unwrap_or_default();
            match serde_json::from_str::<Project>(&s) {
                Ok(p) => p.parts == a.proj.parts && p.elements.len() == a.proj.elements.len(),
                Err(_) => false,
            }
        }),
        Do(|a| {
            let file = pm::PartFile { format: "planbom-parts".into(), version: 1, parts: a.proj.parts.clone() };
            let json = serde_json::to_vec(&file).unwrap_or_default();
            a.import_parts("parts.json", &json);
        }),
        Wait(3),
        Check("loading a part library file adds the parts with new ids", |a, _| {
            let mut ids: Vec<u64> = a.proj.parts.iter().map(|p| p.id).collect();
            ids.sort();
            ids.dedup();
            a.proj.parts.len() == 8 && ids.len() == 8
        }),
        // ---- final picture: the flange with its bolt pattern selected ----
        Do(|a| {
            a.proj.parts.truncate(4);
            let id = a.proj.parts[0].id;
            a.open_part(id);
            a.parts_ui.sel = Some(3);
            a.parts_ui.scroll_to_form = true;
        }),
        Hover(Target::S(4.0, 640.0)),
        Wait(12),
        Check("the editor shows the flange with its circular pattern selected", |a, _| a.parts_ui.open == Some(a.proj.parts[0].id) && a.parts_ui.sel == Some(3) && !a.parts_ui.scroll_to_form),
    ]
}

fn place_nth(a: &mut App, i: usize) {
    if let Some(id) = a.proj.parts.get(i).map(|p| p.id) {
        a.parts_ui.active = Some(id);
        a.part_place();
    }
}

/// `--demo=bom-draft`: the BOM draft - written at once from the model by
/// rules (no AI) and following model changes; kept when edited by hand; AI
/// only after it is switched on and set up in Options (a local stand-in
/// server answers, so no key or internet is needed); applying prices and
/// saving with the project.
fn bom_draft_script() -> Vec<Step> {
    use crate::aibom::{self, mock};
    use crate::i18n::t;
    use Step::*;
    use Target::Mark;
    fn takeoff(a: &App) -> aibom::Takeoff {
        aibom::takeoff(&a.proj, &a.joins, a.aibom.level, a.aibom.arch, a.aibom.prices)
    }
    fn measured_kept(a: &App) -> bool {
        let tk = takeoff(a);
        let Some(d) = &a.proj.bom_draft else { return false };
        !tk.measured.is_empty() && d.lines.len() > tk.measured.len() && d.lines.iter().zip(&tk.measured).all(|(l, m)| !l.estimated && l.key == m.key && (l.qty - m.qty).abs() < 1e-9)
    }
    fn hangers(a: &App) -> f64 {
        a.proj.bom_draft.as_ref().map(|d| d.lines.iter().filter(|l| l.estimated && l.item == t("덕트 행거", "Duct hanger")).map(|l| l.qty).sum()).unwrap_or(0.0)
    }
    fn add_duct(a: &mut App) {
        a.snapshot();
        a.proj.add(0, Kind::Duct { a: p2(2000.0, -3000.0), b: p2(14000.0, -3000.0), w: 400.0, h: 300.0, z: 3000.0, sys: DuctSys::Supply });
        a.changed();
    }
    vec![
        Wait(30),
        Check("AI is off until it is switched on in Options", |a, _| !a.settings.ai_enabled && !a.ai_ready()),
        Do(|a| a.run(crate::ribbon::Action::Cmd(crate::ribbon::Cmd::BomDraft))),
        Wait(4),
        Check("'BOM Draft' writes a draft at once from the current model, without AI", |a, _| {
            a.aibom.open && a.proj.bom_draft.as_ref().is_some_and(|d| !d.ai && d.follows_model()) && a.marks.contains_key("bomdraft_make") && !a.aibom.running()
        }),
        Check("every BOM schedule row is in it with the drawing's quantity", |a, _| {
            let tb = schedule::build(Sched::Bom, &a.proj, &a.joins, None);
            measured_kept(a) && takeoff(a).measured.len() == tb.rows.len()
        }),
        Check("it adds hangers, insulation, dampers, access doors, valves, supports and bases", |a, _| {
            let Some(d) = &a.proj.bom_draft else { return false };
            let has = |item: &str| d.lines.iter().any(|l| l.estimated && l.item == item && l.qty > 0.0 && l.unit_price > 0.0 && !l.basis.is_empty());
            has(t("덕트 행거", "Duct hanger"))
                && has(t("덕트 보온재", "Duct insulation"))
                && has(t("풍량조절 댐퍼 (VD)", "Volume damper (VD)"))
                && {
                    let fd=!crate::fabspool::damper_locations(&a.proj).0.is_empty();
                    has(t("방화댐퍼","Fire damper"))==fd && has(t("덕트 점검구","Duct access door"))==fd
                }
                && has(t("게이트밸브", "Gate valve"))
                && has(t("배관 지지 (행거)", "Pipe support (hanger)"))
                && has(t("콘크리트 기초 패드", "Concrete housekeeping pad"))
        }),
        Check("the window offers AI only as an optional setup", |a, _| a.marks.contains_key("aibom_setup") && !a.marks.contains_key("aibom_ai")),
        // ---- an untouched draft follows the model ----
        Check("(hangers before)", |a, s| {
            s.clear();
            s.push(hangers(a)); // s[0]
            s[0] > 0.0
        }),
        Do(add_duct),
        Wait(3),
        Check("drawing another duct updates the untouched draft by itself", |a, s| hangers(a) > s[0] && measured_kept(a) && !a.aibom.stale),
        // ---- changed by hand: kept ----
        Click(Mark("aibom_row0_on")),
        Wait(3),
        Check("unticking a line marks the draft as changed by hand", |a, _| a.proj.bom_draft.as_ref().is_some_and(|d| d.edited && !d.lines[0].on && !d.follows_model())),
        Do(|a| a.undo()),
        Wait(3),
        Check("a draft changed by hand is kept when the model changes, with a notice", |a, _| {
            a.aibom.stale && a.marks.contains_key("bomdraft_stale") && a.proj.bom_draft.as_ref().is_some_and(|d| d.edited && !d.lines[0].on)
        }),
        Click(Mark("bomdraft_stale")),
        Wait(4),
        Check("'Rewrite from the current model' makes a fresh draft that follows the model again", |a, s| {
            !a.aibom.stale && measured_kept(a) && (hangers(a) - s[0]).abs() < 1e-9 && a.proj.bom_draft.as_ref().is_some_and(|d| d.follows_model() && d.lines[0].on)
        }),
        // ---- scope ----
        Do(|a| a.aibom.level = Some(0)),
        Wait(3),
        Check("choosing a level rewrites the draft for that level", |a, _| measured_kept(a) && a.proj.bom_draft.as_ref().is_some_and(|d| d.level == Some(0) && d.scope == a.proj.levels[0].name)),
        Do(|a| a.aibom.level = None),
        Wait(3),
        Check("and back to all levels", |a, _| measured_kept(a) && a.proj.bom_draft.as_ref().is_some_and(|d| d.level.is_none())),
        // ---- AI: switched on and set up in Options ----
        Click(Mark("aibom_setup")),
        Wait(4),
        Check("'AI setup' opens Options at the AI part", |a, _| a.options.open && a.options.focus_ai && a.marks.contains_key("opt_ai_on")),
        Click(Mark("opt_ai_on")),
        Wait(3),
        Check("switching AI on alone does not make it usable", |a, _| a.settings.ai_enabled && !a.ai_ready() && a.marks.contains_key("opt_ai_key")),
        Click(Mark("opt_ai_key")),
        Text("test-key"),
        Wait(2),
        Check("the key is typed (shown hidden)", |a, _| a.aibom.key == "test-key"),
        Do(|a| a.aibom.api_base = Some(mock::serve(401, r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#.into()))),
        Click(Mark("opt_ai_verify")),
        Wait(25),
        Check("a wrong key fails 'Finish setup' with a clear message", |a, _| !a.ai_ready() && a.aibom.verify_msg.as_ref().is_some_and(|(ok, m)| !ok && m.contains("401") && m.contains("API"))),
        Do(|a| a.aibom.api_base = Some(mock::serve(200, r#"{"type":"model","id":"claude-opus-5-5","display_name":"Claude Opus 5.5"}"#.into()))),
        Click(Mark("opt_ai_verify")),
        Wait(25),
        Check("'Finish setup' checks the key and model with Anthropic, then AI is ready", |a, _| {
            let req = mock::LAST.lock().map(|r| r.to_lowercase()).unwrap_or_default();
            a.ai_ready() && a.aibom.verify_msg.as_ref().is_some_and(|(ok, _)| *ok) && req.starts_with("get /v1/models/claude-opus-5-5") && req.contains("x-api-key: test-key") && req.contains("anthropic-version: 2023-06-01")
        }),
        Check("the key is not kept on disk unless asked (and walkthroughs never write settings)", |a, _| a.settings.ai_key.is_empty() && !a.aibom.remember && !a.persist),
        Click(Mark("opt_close")),
        Wait(3),
        Check("the BOM draft window now has 'Write draft with AI'", |a, _| !a.options.open && a.marks.contains_key("aibom_ai")),
        // ---- Claude answers ----
        Do(|a| {
            let tk = takeoff(a);
            a.aibom.api_base = Some(mock::serve(200, aibom::fake_reply(&tk)));
        }),
        Click(Mark("aibom_ai")),
        Wait(25),
        Check("Claude's draft arrives", |a, _| a.aibom.error.is_none() && !a.aibom.running() && a.proj.bom_draft.as_ref().is_some_and(|d| d.ai && d.by.contains("Claude"))),
        Check("measured lines keep the drawing's quantities (changed and missing ones put back)", |a, _| {
            measured_kept(a) && a.proj.bom_draft.as_ref().is_some_and(|d| d.notes.len() >= 4 && d.lines.iter().any(|l| l.estimated && l.spec == "1000x500 L=900"))
        }),
        Check("the request carries the key, API version, model and the BOM tool, not the project name", |a, _| {
            let req = mock::LAST.lock().map(|r| r.clone()).unwrap_or_default();
            let low = req.to_lowercase();
            low.starts_with("post /v1/messages")
                && low.contains("x-api-key: test-key")
                && low.contains("anthropic-version: 2023-06-01")
                && req.contains("\"model\":\"claude-opus-5-5\"")
                && req.contains("\"tool_choice\"")
                && req.contains("submit_bom_draft")
                && !req.contains(&a.proj.name)
        }),
        Do(add_duct),
        Wait(3),
        Check("an AI draft is kept when the model changes, with a notice", |a, _| a.aibom.stale && a.proj.bom_draft.as_ref().is_some_and(|d| d.ai)),
        Do(|a| a.undo()),
        Wait(3),
        Check("the notice goes away when the model matches again", |a, _| !a.aibom.stale && a.proj.bom_draft.as_ref().is_some_and(|d| d.ai)),
        // ---- edit ----
        Check("(total before unticking)", |a, s| {
            s.clear();
            s.push(a.proj.bom_draft.as_ref().map(|d| d.total()).unwrap_or(0.0));
            s[0] > 0.0
        }),
        Click(Mark("aibom_row0_on")),
        Wait(3),
        Check("unticking a line takes it out of the total", |a, s| a.proj.bom_draft.as_ref().is_some_and(|d| !d.lines[0].on && d.total() < s[0] && (s[0] - d.total() - d.lines[0].amount()).abs() < 1.0)),
        Click(Mark("aibom_row0_on")),
        Wait(3),
        Check("ticking it again puts it back", |a, s| a.proj.bom_draft.as_ref().is_some_and(|d| d.lines[0].on && (d.total() - s[0]).abs() < 1.0)),
        Click(Mark("aibom_apply")),
        Wait(3),
        Check("'Apply prices' puts the draft's unit prices into the schedules", |a, _| {
            let Some(d) = &a.proj.bom_draft else { return false };
            let mut want = std::collections::BTreeMap::new();
            for l in d.lines.iter().filter(|l| l.on && !l.key.is_empty() && l.unit_price > 0.0) {
                want.insert(l.key.clone(), l.unit_price);
            }
            let tb = schedule::build(Sched::Bom, &a.proj, &a.joins, None);
            !want.is_empty() && want.iter().all(|(k, v)| a.proj.prices.get(k) == Some(v)) && tb.missing == 0 && tb.amount > 0.0
        }),
        Check("the draft is saved with the project and exports to CSV", |a, _| {
            let Some(d) = &a.proj.bom_draft else { return false };
            let back: Option<Project> = serde_json::to_string(&a.proj).ok().and_then(|s| serde_json::from_str(&s).ok());
            let csv = d.to_csv();
            back.is_some_and(|p| p.bom_draft.as_ref() == Some(d)) && csv.lines().count() == d.lines.iter().filter(|l| l.on).count() + 2 && a.dirty
        }),
        Do(|a| a.settings.ai_enabled = false),
        Wait(3),
        Check("switching AI off in Options takes it away again", |a, _| !a.ai_ready()),
        Hover(Target::S(4.0, 4.0)),
        Wait(12),
    ]
}

/// `--demo=start`: the start screen - new project from settings, templates,
/// window layout, language, recent files, sample, part modelling, closing.
fn start_script() -> Vec<Step> {
    use crate::app::{Pane, Tab};
    use crate::i18n::is_english;
    use crate::start::Template;
    use Step::*;
    use Target::Mark;
    vec![
        Wait(30),
        Check("screenshot runs neither show the start screen nor touch saved settings", |a, _| !a.persist && !a.start.open),
        Do(|a| a.run(crate::ribbon::Action::Cmd(crate::ribbon::Cmd::Start))),
        Wait(4),
        Check("File > Start Screen opens the start screen", |a, _| a.start.open && a.marks.contains_key("start_create")),
        Click(Mark("start_name")),
        Text("테스트 사옥"),
        Do(|a| {
            let f = &mut a.start.form;
            f.floors = 3;
            f.floor_h = 3600.0;
            f.roof = true;
            f.grid = true;
            f.walls = true;
            f.nx = 5;
            f.sx = 7200.0;
            f.ny = 2;
            f.sy = 8400.0;
        }),
        Wait(2),
        Check("the typed project name is in the form", |a, _| a.start.form.name == "테스트 사옥"),
        Click(Mark("start_create")),
        Wait(5),
        Check("'Create project' closes the screen and makes the project", |a, _| !a.start.open && a.proj.name == "테스트 사옥" && !a.dirty),
        Check("levels: 3 floors 3600 mm apart plus the roof", |a, _| {
            a.proj.levels.len() == 4 && (a.proj.levels[1].elev - 3600.0).abs() < 0.1 && (a.proj.levels[3].elev - 10800.0).abs() < 0.1
        }),
        Check("grid lines A-F and 1-3", |a, _| {
            let labels: Vec<String> = a.proj.elements.iter().filter_map(|e| match &e.kind { Kind::Grid { label, .. } => Some(label.clone()), _ => None }).collect();
            labels.join(",") == "A,B,C,D,E,F,1,2,3"
        }),
        Check("exterior walls on every floor and parapets on the roof", |a, _| {
            let walls = |lvl: usize, wt: WallType| a.proj.elements.iter().filter(|e| e.level == lvl && matches!(e.kind, Kind::Wall { wt: w, .. } if w == wt)).count();
            (0..3).all(|l| walls(l, WallType::Ext300) == 4) && walls(3, WallType::Parapet) == 4
        }),
        Check("opens on the Level 1 HVAC plan and the Systems tab", |a, _| {
            let v = &a.proj.views[a.cur_view];
            v.level == 0 && v.disc == Discipline::Mech && !v.ceiling && a.tab == Tab::Systems
        }),
        Wait(3),
        Check("the plan shows the whole new building", |a, _| {
            let r = a.plan_rect;
            r.contains(a.plan_cam.w2s(r, p2(0.0, 0.0))) && r.contains(a.plan_cam.w2s(r, p2(36000.0, 16800.0)))
        }),
        Check("the values are remembered for next time", |a, _| a.settings.new_proj.floors == 3 && a.settings.new_proj.name == "테스트 사옥"),
        // ---- again: architecture, plan-only layout ----
        Do(|a| a.open_start()),
        Wait(4),
        Check("it opens again with the last values", |a, _| a.start.open && a.start.form.floors == 3 && a.start.form.name == "테스트 사옥"),
        Click(Mark("start_tpl_3")),
        Wait(2),
        Check("clicking Architecture picks it", |a, _| a.start.form.template == Template::Arch),
        Click(Mark("start_layout_1")),
        Wait(2),
        Check("'Plan only' maximizes the plan at once", |a, _| a.maximized == Some(Pane::Plan)),
        Click(Mark("start_create")),
        Wait(5),
        Check("Architecture opens on the Level 1 architectural plan and the Architecture tab", |a, _| {
            let v = &a.proj.views[a.cur_view];
            !a.start.open && v.disc == Discipline::Arch && v.level == 0 && a.tab == Tab::Arch && a.maximized == Some(Pane::Plan)
        }),
        Do(|a| a.open_start()),
        Wait(3),
        Click(Mark("start_layout_0")),
        Wait(2),
        Check("'3D + plan' tiles the views again", |a, _| a.maximized.is_none()),
        // ---- language ----
        Click(Mark("start_lang_en")),
        Wait(3),
        Check("the English button switches the language", |a, _| is_english() && a.settings.english),
        Click(Mark("start_lang_ko")),
        Wait(3),
        Check("the 한국어 button switches back", |a, _| !is_english() && !a.settings.english),
        // ---- recent files ----
        Do(|a| {
            a.settings.recent.clear();
            for p in ["C:/p/a.pbom", "C:/p/b.pbom", "C:/p/a.pbom"] {
                a.note_recent(std::path::Path::new(p));
            }
        }),
        Check("recent files: newest first, no repeats", |a, _| a.settings.recent == vec!["C:/p/a.pbom".to_string(), "C:/p/b.pbom".to_string()]),
        Do(|a| a.settings.recent = vec![std::env::temp_dir().join("planbom_missing_project.pbom").display().to_string()]),
        Wait(3),
        Click(Mark("start_recent_0")),
        Wait(4),
        Check("a recent file that is gone is dropped from the list", |a, _| a.settings.recent.is_empty() && !a.start.open && a.proj.name == "테스트 사옥"),
        // ---- sample, part modelling, help ----
        Do(|a| a.open_start()),
        Wait(3),
        Click(Mark("start_sample")),
        Wait(5),
        Check("the sample card loads the sample school", |a, _| !a.start.open && a.proj.levels.len() == 3 && a.proj.parts.len() == 4),
        Do(|a| a.open_start()),
        Wait(3),
        Click(Mark("start_parts")),
        Wait(4),
        Check("'Part modeling' opens the part editor", |a, _| !a.start.open && a.parts_ui.open.is_some()),
        Do(|a| a.parts_ui.open = None),
        Do(|a| a.open_start()),
        Wait(3),
        Click(Mark("start_help")),
        Wait(3),
        Check("'Help' opens the help window", |a, _| !a.start.open && a.help_open),
        Do(|a| a.help_open = false),
        // ---- closing ----
        Do(|a| a.open_start()),
        Wait(3),
        Key(egui::Key::Escape),
        Wait(3),
        Check("ESC closes the start screen and keeps the project", |a, _| !a.start.open && a.proj.parts.len() == 4),
        Do(|a| a.open_start()),
        Wait(3),
        Click(Target::S(6.0, 450.0)),
        Wait(3),
        Check("clicking outside closes it", |a, _| !a.start.open),
        Do(|a| a.open_start()),
        Wait(3),
        Click(Mark("start_close")),
        Wait(3),
        Check("'Close' carries on with the open project", |a, _| !a.start.open && a.proj.levels.len() == 3 && a.proj.parts.len() == 4),
        Hover(Target::S(4.0, 640.0)),
        Wait(6),
    ]
}

/// `--demo=parts-place`: the four sample parts placed in the plan (for a picture).
fn parts_place_script() -> Vec<Step> {
    use Step::*;
    use Target::W;
    vec![
        Wait(30),
        Do(|a| {
            a.plan_cam.center = p2(6150.0, -4350.0);
            a.plan_cam.scale = 0.2;
            a.first_fit = [false, false];
        }),
        Wait(3),
        Do(|a| place_nth(a, 0)),
        Wait(2),
        Click(W(4700.0, -4300.0)),
        Do(|a| place_nth(a, 1)),
        Wait(2),
        Click(W(5700.0, -4300.0)),
        Do(|a| place_nth(a, 2)),
        Wait(2),
        Click(W(6800.0, -4300.0)),
        Do(|a| place_nth(a, 3)),
        Wait(2),
        Key(egui::Key::Space),
        Wait(1),
        Click(W(7600.0, -4300.0)),
        Key(egui::Key::Escape),
        Key(egui::Key::Escape),
        Wait(2),
        Check("four parts are placed in the plan", |a, _| {
            a.proj.elements.iter().filter(|e| matches!(e.kind, Kind::Equip { et: EquipType::Custom(_), .. })).count() == 4
        }),
        Check("SPACE turned the last part 90°", |a, _| {
            matches!(a.proj.elements.last().map(|e| &e.kind), Some(Kind::Equip { et: EquipType::Custom(_), rot, .. }) if (rot.to_degrees() - 90.0).abs() < 0.5)
        }),
        Do(|a| {
            a.cam3d.target = crate::view3d::v3(6000.0, -4300.0, 150.0);
            a.cam3d.yaw = -2.0;
            a.cam3d.pitch = 0.62;
            a.cam3d.scale = 0.16;
            a.cam3d_init = true;
        }),
        Wait(8),
    ]
}

/// Walkthrough for `--demo=cad`: link a CAD floor plan and trace a duct on it.
/// Uses the drawing named by PLANBOM_DEMO_CAD if set, else a generated office plan.
fn cad_script() -> Vec<Step> {
    use Step::*;
    use Target::WPx;
    let custom = std::env::var_os("PLANBOM_DEMO_CAD").is_some();
    let mut v = vec![
        Wait(30),
        Do(|a| a.new_project()),
        Wait(3),
        Check("a new empty project", |a, s| {
            s.clear();
            a.proj.elements.is_empty() && a.proj.underlays.is_empty()
        }),
        Do(|a| {
            let path = match std::env::var_os("PLANBOM_DEMO_CAD") {
                Some(p) => std::path::PathBuf::from(p),
                None => {
                    let p = std::env::temp_dir().join("planbom_demo_office.dxf");
                    let _ = std::fs::write(&p, demo_dxf());
                    p
                }
            };
            a.import_cad_path(&path);
        }),
        Wait(12),
        Check("the CAD file opens in the link dialog", |a, _| {
            let ok = a.cad_import.as_ref().map(|d| d.is_ok()).unwrap_or(false);
            if !ok {
                eprintln!("  status '{}'", a.status);
            }
            ok
        }),
        Do(|a| a.confirm_cad_import()),
        Wait(6),
        Check("the drawing is linked to the level and drawn under the plan", |a, _| {
            a.proj.underlays.len() == 1 && a.proj.underlays[0].level == a.level() && a.underlay_bounds(a.level()).is_some() && !a.cad.placed.is_empty()
        }),
        Check("the plan view zooms to the drawing", |a, _| match a.underlay_bounds(a.level()) {
            Some((lo, hi)) => {
                let c = a.plan_cam.center;
                c.x > lo.x && c.x < hi.x && c.y > lo.y && c.y < hi.y && (hi.x - lo.x) * a.plan_cam.scale > a.plan_rect.width() * 0.6
            }
            None => false,
        }),
        Check("snapping finds the drawing's line ends", |a, _| {
            // a point a few pixels away from some corner of the drawing
            let Some(c) = a.cad_corner_near_center() else { return false };
            let off = 4.0 / a.plan_cam.scale;
            let h = a.snap(p2(c.x + off, c.y - off), None, &Default::default());
            let ok = h.from == "CAD" && (h.p.dist(c) < 0.5 || matches!(h.kind, SnapKind::Mid | SnapKind::Intersection | SnapKind::Center));
            if !ok {
                eprintln!("  corner {:?} hit {:?}", c, h);
            }
            ok
        }),
    ];
    if !custom {
        v.extend([
            Check("drawing units come from the file (mm)", |a, _| a.proj.underlays.first().map(|u| u.unit_mm == 1.0).unwrap_or(false)),
            // trace a supply main along the corridor, clicking a little off the grid crossings
            Text("DT"),
            Wait(2),
            Click(WPx(6000.0, 7000.0, 5.0, -4.0)),
            Click(WPx(24000.0, 7000.0, -4.0, 5.0)),
            Key(egui::Key::Escape),
            Wait(1),
            Key(egui::Key::Escape),
            Wait(3),
            Check("the duct snaps exactly onto the drawing's grid crossings", |a, s| {
                let Some(e) = a.proj.elements.last() else { return false };
                s.push(e.id as f64); // s[0]
                let ok = matches!(e.ends(), Some((p, q)) if p.dist(p2(6000.0, 7000.0)) < 0.5 && q.dist(p2(24000.0, 7000.0)) < 0.5) && e.cat() == Cat::Duct;
                if !ok {
                    eprintln!("  last element {:?}", e.kind);
                }
                ok
            }),
            Check("without a unit price the amount shows as missing", |a, _| {
                let t = schedule::build(Sched::Ducts, &a.proj, &a.joins, None);
                t.missing == 1 && t.amount == 0.0
            }),
            Do(|a| {
                a.fill_example_prices();
            }),
            Check("example unit prices fill in the amount", |a, s| {
                let t = schedule::build(Sched::Ducts, &a.proj, &a.joins, None);
                let Some(r) = t.rows.iter().find(|r| r.ids.contains(&(s[0] as u64))) else { return false };
                let Some((k, q)) = &r.price else { return false };
                let up = a.proj.prices.get(k).copied().unwrap_or(0.0);
                t.missing == 0 && up > 0.0 && (t.amount - (up * q).round()).abs() < 0.5
            }),
        ]);
    }
    v.extend([
        Check("the link and prices are saved in the project file", |a, _| {
            let Ok(text) = serde_json::to_string(&a.proj) else { return false };
            let Ok(back) = serde_json::from_str::<Project>(&text) else { return false };
            back.underlays == a.proj.underlays && back.prices == a.proj.prices
        }),
        Do(|a| {
            a.sel.clear();
            a.maximized = Some(crate::app::Pane::Plan);
            a.plan_cam_init = false;
            a.first_fit[0] = false;
        }),
        Wait(20),
    ]);
    v
}

/// A small office floor plan as an ASCII DXF in millimetres: grid, walls,
/// columns, doors, windows and room names on their own layers.
pub fn demo_dxf() -> String {
    struct D(String);
    impl D {
        fn g(&mut self, code: i32, v: impl std::fmt::Display) {
            self.0 += &format!("{code}\n{v}\n");
        }
        fn line(&mut self, layer: &str, a: (f32, f32), b: (f32, f32)) {
            self.g(0, "LINE");
            self.g(8, layer);
            self.g(10, a.0);
            self.g(20, a.1);
            self.g(30, 0);
            self.g(11, b.0);
            self.g(21, b.1);
            self.g(31, 0);
        }
        fn poly(&mut self, layer: &str, pts: &[(f32, f32)]) {
            self.g(0, "LWPOLYLINE");
            self.g(8, layer);
            self.g(90, pts.len());
            self.g(70, 1);
            for p in pts {
                self.g(10, p.0);
                self.g(20, p.1);
            }
        }
        fn rect(&mut self, layer: &str, x0: f32, y0: f32, x1: f32, y1: f32) {
            self.poly(layer, &[(x0, y0), (x1, y0), (x1, y1), (x0, y1)]);
        }
        fn circle(&mut self, layer: &str, c: (f32, f32), r: f32) {
            self.g(0, "CIRCLE");
            self.g(8, layer);
            self.g(10, c.0);
            self.g(20, c.1);
            self.g(40, r);
        }
        fn arc(&mut self, layer: &str, c: (f32, f32), r: f32, a0: f32, a1: f32) {
            self.g(0, "ARC");
            self.g(8, layer);
            self.g(10, c.0);
            self.g(20, c.1);
            self.g(40, r);
            self.g(50, a0);
            self.g(51, a1);
        }
        fn text(&mut self, layer: &str, p: (f32, f32), h: f32, s: &str) {
            self.g(0, "TEXT");
            self.g(8, layer);
            self.g(10, p.0);
            self.g(20, p.1);
            self.g(40, h);
            self.g(1, s);
            self.g(72, 1);
            self.g(11, p.0);
            self.g(21, p.1);
            self.g(73, 2);
        }
    }
    let mut d = D(String::new());
    for (c, v) in [(0, "SECTION"), (2, "HEADER"), (9, "$ACADVER"), (1, "AC1027"), (9, "$INSUNITS"), (70, "4"), (0, "ENDSEC")] {
        d.g(c, v);
    }
    let layers = [("A-GRID", 1), ("A-WALL", 7), ("A-COLS", 8), ("A-DOOR", 3), ("A-GLAZ", 4), ("A-ANNO", 2)];
    for (c, v) in [(0, "SECTION"), (2, "TABLES"), (0, "TABLE"), (2, "LAYER")] {
        d.g(c, v);
    }
    d.g(70, layers.len());
    for (n, col) in layers {
        d.g(0, "LAYER");
        d.g(2, n);
        d.g(70, 0);
        d.g(62, col);
        d.g(6, "CONTINUOUS");
    }
    for (c, v) in [(0, "ENDTAB"), (0, "ENDSEC"), (0, "SECTION"), (2, "ENTITIES")] {
        d.g(c, v);
    }
    let xs = [0.0, 6000.0, 12000.0, 18000.0, 24000.0, 30000.0];
    let ys = [0.0, 7000.0, 14000.0];
    // grid with bubbles
    for (i, &x) in xs.iter().enumerate() {
        d.line("A-GRID", (x, -2400.0), (x, 16400.0));
        d.circle("A-GRID", (x, 17000.0), 600.0);
        d.text("A-GRID", (x, 17000.0), 500.0, &(i + 1).to_string());
    }
    for (i, &y) in ys.iter().enumerate() {
        d.line("A-GRID", (-2400.0, y), (32400.0, y));
        d.circle("A-GRID", (-3000.0, y), 600.0);
        d.text("A-GRID", (-3000.0, y), 500.0, ["A", "B", "C"][i]);
    }
    // exterior walls (300) and columns on the outer grid lines
    d.rect("A-WALL", -150.0, -150.0, 30150.0, 14150.0);
    d.rect("A-WALL", 150.0, 150.0, 29850.0, 13850.0);
    for &x in &xs {
        for y in [0.0, 14000.0] {
            d.rect("A-COLS", x - 300.0, y - 300.0, x + 300.0, y + 300.0);
        }
    }
    // corridor walls (200) with door openings at each room centre
    let centres = [3000.0, 9000.0, 15000.0, 21000.0, 27000.0];
    for wy in [6000.0, 8000.0] {
        let mut x0 = 150.0;
        for &c in centres.iter().chain([30350.0].iter()) {
            let x1 = if c > 30000.0 { 29850.0 } else { c - 500.0 };
            d.line("A-WALL", (x0, wy - 100.0), (x1, wy - 100.0));
            d.line("A-WALL", (x0, wy + 100.0), (x1, wy + 100.0));
            if c < 30000.0 {
                d.line("A-WALL", (x1, wy - 100.0), (x1, wy + 100.0));
                d.line("A-WALL", (c + 500.0, wy - 100.0), (c + 500.0, wy + 100.0));
            }
            x0 = c + 500.0;
        }
    }
    // partition walls (200)
    for x in [6000.0, 12000.0, 18000.0, 24000.0] {
        for (y0, y1) in [(150.0, 5900.0), (8100.0, 13850.0)] {
            d.line("A-WALL", (x - 100.0, y0), (x - 100.0, y1));
            d.line("A-WALL", (x + 100.0, y0), (x + 100.0, y1));
        }
    }
    // doors swing into the rooms; windows in the outer walls
    for &c in &centres {
        d.line("A-DOOR", (c - 500.0, 5900.0), (c - 500.0, 4900.0));
        d.arc("A-DOOR", (c - 500.0, 5900.0), 1000.0, 270.0, 0.0);
        d.line("A-DOOR", (c - 500.0, 8100.0), (c - 500.0, 9100.0));
        d.arc("A-DOOR", (c - 500.0, 8100.0), 1000.0, 0.0, 90.0);
        for wy in [0.0, 14000.0] {
            d.line("A-GLAZ", (c - 1500.0, wy - 40.0), (c + 1500.0, wy - 40.0));
            d.line("A-GLAZ", (c - 1500.0, wy + 40.0), (c + 1500.0, wy + 40.0));
        }
    }
    let south = ["사무실 101", "사무실 102", "사무실 103", "회의실 104", "기계실 105"];
    let north = ["사무실 201", "사무실 202", "탕비실 203", "자료실 204", "사무실 205"];
    for (i, &c) in centres.iter().enumerate() {
        d.text("A-ANNO", (c, 3000.0), 400.0, south[i]);
        d.text("A-ANNO", (c, 11000.0), 400.0, north[i]);
    }
    d.text("A-ANNO", (2800.0, 7000.0), 350.0, "복도");
    d.text("A-ANNO", (15000.0, -3600.0), 700.0, "1층 평면도 (예제 배경 도면)");
    d.g(0, "ENDSEC");
    d.g(0, "EOF");
    d.0
}

impl App {
    pub fn demo_feed(&mut self, raw: &mut egui::RawInput) {
        if let Some(mut d) = self.demo.take() {
            d.feed(self, raw);
            self.demo = Some(d);
        }
    }
}
