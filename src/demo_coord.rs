//! Walkthroughs of the coordination tools (`--screenshot X.png --demo=NAME`): the interference
//! check ("coord-clash"), the duct airflow check ("coord-air") and the array copy
//! ("coord-array"). A name ending in "-en" runs in English.

use crate::airflow::State;
use crate::app::{App, Tab};
use crate::clash::{Group, Who};
use crate::demo::{Step, Target};
use crate::model::*;
use crate::nwlink::Kind as Nw;
use crate::ribbon::{Action, Cmd};
use eframe::egui;

pub fn script(name: &str) -> Option<Vec<Step>> {
    let mut v = if name.starts_with("coord-clash") {
        clash_script()
    } else if name.starts_with("coord-air") {
        air_script()
    } else if name.starts_with("coord-array") {
        array_script()
    } else {
        return None;
    };
    if name.contains("-en") {
        v.insert(0, Step::Do(|a| a.toggle_language()));
    }
    Some(v)
}

/// Move the pointer out of the way and let the picture settle.
fn settle(v: &mut Vec<Step>) {
    v.extend([Step::Hover(Target::S(4.0, 4.0)), Step::Wait(12)]);
}

fn cat_of(a: &App, w: Who) -> Option<Cat> {
    match w {
        Who::Own(id) => a.proj.get(id).map(|e| e.cat()),
        Who::Link(_) => None,
    }
}

/// The categories of each clash found.
fn pairs(a: &App) -> Vec<(Option<Cat>, Option<Cat>)> {
    a.clash.found.iter().map(|c| (cat_of(a, c.a), cat_of(a, c.b))).collect()
}

/// A small floor: a supply main from its air handler with a branch and a diffuser on it, a pipe
/// across the main at its height and one under it, a tray through the branch and a column the
/// main runs through.
fn clash_floor(a: &mut App) {
    a.new_project();
    let s = DuctSys::Supply;
    let p = &mut a.proj;
    p.add(0, Kind::Equip { p: p2(-1000.0, 0.0), w: 2000.0, d: 1200.0, h: 3500.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() });
    p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), w: 600.0, h: 400.0, z: 2800.0, sys: s });
    p.add(0, Kind::Duct { a: p2(5000.0, 0.0), b: p2(5000.0, 4000.0), w: 300.0, h: 250.0, z: 2800.0, sys: s });
    p.add(0, Kind::Terminal { p: p2(5000.0, 4000.0), size: 600.0, flow: 500.0, z: 2500.0, sys: s });
    p.add(0, Kind::Pipe { a: p2(2000.0, -2000.0), b: p2(2000.0, 2000.0), dia: 100.0, z: 2800.0, sys: PipeSys::ColdWater });
    p.add(0, Kind::Pipe { a: p2(3000.0, -2000.0), b: p2(3000.0, 2000.0), dia: 100.0, z: 2400.0, sys: PipeSys::ColdWater });
    p.add(0, Kind::Tray { a: p2(3000.0, 2000.0), b: p2(7000.0, 2000.0), w: 300.0, h: 100.0, z: 2850.0, sys: crate::model::TraySys::Power });
    p.add(0, Kind::Column { p: p2(8000.0, 0.0), w: 500.0, d: 500.0, h: 4000.0 });
    a.changed();
}

fn clash_script() -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(clash_floor),
        Wait(10),
        Do(|a| a.tab = Tab::Analyze),
        Wait(4),
        Click(Target::Mark("rb_clash")),
        Wait(6),
        Check("the ribbon button opens the check and runs it", |a, _| a.clash.open && a.clash.stamp.is_some()),
        Check("it finds the pipe, the tray and the column the ducts run into, and nothing that is joined", |a, _| {
            let p = pairs(a);
            a.clash.total == 3 && [Cat::Pipe, Cat::Tray, Cat::Column].iter().all(|c| p.contains(&(Some(Cat::Duct), Some(*c))))
        }),
        Check("the deepest comes first: the main through the column", |a, _| pairs(a).first() == Some(&(Some(Cat::Duct), Some(Cat::Column)))),
        Click(Target::Mark("clash_row0")),
        Wait(6),
        Check("a row selects both elements and goes to where they clash", |a, _| {
            let Some(c) = a.clash.found.first() else { return false };
            let m = c.middle();
            let both = [c.a, c.b].iter().all(|w| matches!(w, Who::Own(id) if a.sel.contains(id)));
            a.clash.picked == Some(0) && a.sel.len() == 2 && both && a.plan_cam.center.dist(p2(m[0], m[1])) < 1.0
        }),
        // the pipe goes down under the duct
        Do(|a| {
            for e in a.proj.elements.iter_mut() {
                if let Kind::Pipe { a: pa, z, .. } = &mut e.kind {
                    if pa.x == 2000.0 {
                        *z = 2300.0;
                    }
                }
            }
            a.changed();
        }),
        Wait(4),
        Check("after a change the list says it is out of date", |a, _| a.clash.stamp.is_some_and(|s| s != a.clash_stamp())),
        Click(Target::Mark("clash_run")),
        Wait(6),
        Check("checking again leaves the tray and the column", |a, _| a.clash.total == 2 && !pairs(a).iter().any(|p| p.1 == Some(Cat::Pipe))),
        Do(|a| {
            a.clash.b.remove(&Group::Column);
        }),
        Wait(2),
        Click(Target::Mark("clash_run")),
        Wait(6),
        Check("without columns on the right only the tray is left", |a, _| a.clash.total == 1 && pairs(a)[0] == (Some(Cat::Duct), Some(Cat::Tray))),
        Do(|a| {
            a.clash.b.insert(Group::Column);
        }),
        // a linked model: the example office opens from the library
        Do(|a| a.run(Action::Cmd(Cmd::Examples))),
        Wait(10),
        Click(Target::Mark("example_6")),
        Until("the example model opens from the library", |a, _| a.nw.scene(0).is_some() && !a.examples.open),
        Wait(16),
        Check("a new project starts with nothing found", |a, _| a.clash.found.is_empty() && a.clash.stamp.is_none()),
        // a duct right through one of its columns
        Do(|a| {
            let Some(s) = a.nw.scene(0) else { return };
            let Some(i) = (0..s.boxes.len()).find(|i| s.file.info.items[*i].kind == Nw::Column && s.shows(*i)) else { return };
            let (lo, hi) = s.boxes[i];
            let mid = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
            let lvl = a.proj.levels.iter().rposition(|l| l.elev <= mid[2]).unwrap_or(0);
            let z = mid[2] - a.proj.levels[lvl].elev;
            a.proj.add(lvl, Kind::Duct { a: p2(mid[0] - 2500.0, mid[1]), b: p2(mid[0] + 2500.0, mid[1]), w: 400.0, h: 300.0, z, sys: DuctSys::Supply });
            a.changed();
        }),
        Wait(4),
        Do(|a| a.tab = Tab::Collab),
        Wait(4),
        Click(Target::Mark("rb_clash")),
        Wait(8),
        Check("the duct clashes with the column of the linked model", |a, _| {
            let Some(duct) = a.proj.elements.last().map(|e| e.id) else { return false };
            a.clash.found.iter().any(|c| {
                c.a == Who::Own(duct)
                    && matches!(c.b, Who::Link((k, i)) if a.nw.scene(k).is_some_and(|s| s.file.info.items[i as usize].kind == Nw::Column))
            })
        }),
        Check("only the project's elements are checked against the model, not the model with itself", |a, _| {
            a.clash.total > 0 && a.clash.found.iter().all(|c| matches!(c.a, Who::Own(_)) && matches!(c.b, Who::Link(_)))
        }),
        Click(Target::Mark("clash_row0")),
        Wait(8),
        Check("a row picks the element of the model as well", |a, _| a.sel.len() == 1 && a.nwv.sel.len() == 1),
        Do(|a| a.proj.nwlinks[0].visible = false),
        Wait(4),
        Click(Target::Mark("clash_run")),
        Wait(6),
        Check("a model that is switched off is left out", |a, _| a.clash.total == 0),
        Do(|a| a.proj.nwlinks[0].visible = true),
        Wait(4),
        Click(Target::Mark("clash_run")),
        Wait(6),
        Click(Target::Mark("clash_row0")),
        Wait(8),
    ];
    settle(&mut v);
    v
}

fn main_duct(a: &App) -> Option<&Element> {
    a.proj.elements.iter().find(|e| e.level == 0 && matches!(e.kind, Kind::Duct { a, b, .. } if a == p2(43000.0, 4000.0) && b == p2(43000.0, 9300.0)))
}

fn air_script() -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(|a| a.load_sample()),
        Wait(10),
        Do(|a| a.tab = Tab::Analyze),
        Wait(4),
        Click(Target::Mark("rb_airflow")),
        Wait(6),
        Check("the ribbon button opens the airflow check", |a, _| a.air.open && a.air.cache.is_some()),
        Check("level 1's supply carries the air of its 40 diffusers from AHU-1", |a, _| {
            let Some((_, r)) = &a.air.cache else { return false };
            r.systems.iter().any(|s| s.level == 0 && s.sys == DuctSys::Supply && s.terminals == 40 && (s.flow - 18_000.0).abs() < 1.0 && s.source.as_deref() == Some("AHU-1"))
        }),
        Check("the main from the air handler is too fast, and a size that will do is given", |a, s| {
            let (Some((_, r)), Some(e)) = (&a.air.cache, main_duct(a)) else { return false };
            let Some(d) = r.ducts.iter().find(|d| d.id == e.id) else { return false };
            let Some((w, h)) = d.suggest else { return false };
            s.clear();
            s.extend([w as f64, h as f64]);
            d.state == State::Fast && (d.flow - 18_000.0).abs() < 1.0
        }),
        Click(Target::Mark("air_apply_all")),
        Wait(6),
        Check("one click gives the ducts the suggested sizes", |a, s| {
            main_duct(a).is_some_and(|e| matches!(e.kind, Kind::Duct { w, h, .. } if w as f64 == s[0] && h as f64 == s[1])) && a.dirty
        }),
        Check("then no duct is too fast or loses too much", |a, _| {
            let Some((_, r)) = &a.air.cache else { return false };
            !r.ducts.is_empty() && r.ducts.iter().all(|d| !matches!(d.state, State::Fast | State::Lossy))
        }),
        Ctrl(egui::Key::Z),
        Wait(6),
        Check("Ctrl+Z gives the old sizes back", |a, _| main_duct(a).is_some_and(|e| matches!(e.kind, Kind::Duct { w, h, .. } if w == 800.0 && h == 400.0))),
        Click(Target::Mark("air_row0")),
        Wait(6),
        Check("a row selects its duct and goes to it", |a, _| a.sel.len() == 1 && a.air.picked.is_some_and(|id| a.sel.contains(&id))),
        // the connection check beside it lists the open ends of this level only
        Do(|a| a.run(Action::Cmd(Cmd::Check))),
        Wait(4),
        Check("the connection check lists the open ends of the level", |a, _| {
            let lvl = a.level();
            let want = a.joins.open_ends.iter().filter(|(id, _)| a.proj.get(*id).is_some_and(|e| e.level == lvl)).count();
            a.check_open && a.check_list.as_ref().is_some_and(|(r, l, v)| *r == a.rev && *l == lvl && v.len() == want)
        }),
        Do(|a| a.check_open = false),
        Do(|a| {
            let r = a.plan_rect;
            a.zoom_fit_plan(r);
        }),
        Wait(4),
    ];
    settle(&mut v);
    v
}

/// Where the diffusers are.
fn diffusers(a: &App) -> Vec<P2> {
    a.proj
        .elements
        .iter()
        .filter_map(|e| match e.kind {
            Kind::Terminal { p, .. } => Some(p),
            _ => None,
        })
        .collect()
}

fn array_script() -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(|a| {
            a.new_project();
            for (p, q) in [((0.0, 0.0), (15000.0, 0.0)), ((15000.0, 0.0), (15000.0, 9000.0)), ((15000.0, 9000.0), (0.0, 9000.0)), ((0.0, 9000.0), (0.0, 0.0))] {
                a.proj.add(0, Kind::Wall { a: p2(p.0, p.1), b: p2(q.0, q.1), t: 200.0, h: 3500.0, wt: WallType::ALL[0] });
            }
            a.proj.add(0, Kind::Terminal { p: p2(3000.0, 3000.0), size: 600.0, flow: 300.0, z: 2700.0, sys: DuctSys::Supply });
            a.changed();
        }),
        Wait(10),
        Click(Target::W(3000.0, 3000.0)),
        Wait(4),
        Check("a click selects the diffuser", |a, _| a.sel.len() == 1 && a.sel.iter().next().and_then(|id| a.proj.get(*id)).is_some_and(|e| e.cat() == Cat::Terminal)),
        Do(|a| a.tab = Tab::Modify),
        Wait(4),
        Click(Target::Mark("rb_array")),
        Wait(4),
        Check("the array window opens with the copies side by side", |a, _| a.array.open && a.array.dx == 1100.0 && a.array.dy == 1100.0),
        Do(|a| {
            a.array.nx = 4;
            a.array.ny = 3;
            a.array.dx = 3000.0;
            a.array.dy = 2400.0;
        }),
        Wait(6),
        Click(Target::Mark("array_make")),
        Wait(6),
        Check("it makes 11 copies in rows and columns 3 m and 2.4 m apart", |a, _| {
            let l = diffusers(a);
            l.len() == 12 && (0..4).all(|i| (0..3).all(|j| l.iter().any(|p| p.dist(p2(3000.0 + i as f32 * 3000.0, 3000.0 + j as f32 * 2400.0)) < 0.5)))
        }),
        Check("all of them are selected and the window closes", |a, _| a.sel.len() == 12 && !a.array.open && a.dirty),
        Ctrl(egui::Key::Z),
        Wait(6),
        Check("Ctrl+Z takes all the copies away at once", |a, _| diffusers(a).len() == 1),
        Hover(Target::S(4.0, 4.0)),
        Click(Target::W(3000.0, 3000.0)),
        Wait(4),
        Text("AR"),
        Wait(4),
        Check("typing AR opens it again", |a, _| a.array.open && a.sel.len() == 1),
        Do(|a| {
            a.array.nx = 4;
            a.array.ny = 3;
            a.array.dx = 3000.0;
            a.array.dy = 2400.0;
        }),
        Wait(4),
    ];
    settle(&mut v);
    v
}
