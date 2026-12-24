//! Walkthroughs with the example drawings (`--screenshot X.png --demo=NAME`): the example
//! library, building a model from a drawing, counting symbols, setting a drawing's scale and
//! exporting a plan. A name ending in "-en" runs in English; one with "-view" stops halfway,
//! for a picture of that step.

use crate::app::{Pane, Tool};
use crate::cad;
use crate::demo::{Step, Target};
use crate::examples::{self, Totals};
use crate::model::*;
use crate::ribbon::{Action, Cmd};
use crate::schedule::{self, Sched};
use eframe::egui;

pub fn script(name: &str) -> Option<Vec<Step>> {
    let view = name.contains("-view");
    let mut v = if name.starts_with("examples-check") {
        check_script()
    } else if name.starts_with("examples") {
        library_script()
    } else if name.starts_with("dwg-model") {
        model_script(view)
    } else if name.starts_with("dwg-parking") {
        parking_script()
    } else if name.starts_with("dwg-published") {
        published_script()
    } else if name.starts_with("dwg-count-search") {
        search_script()
    } else if name.starts_with("dwg-count") {
        count_script(view)
    } else if name.starts_with("dwg-scale") {
        scale_script(view)
    } else if name.starts_with("dwg-export") {
        export_script()
    } else {
        return None;
    };
    if name.contains("-en") {
        v.insert(0, Step::Do(|a| {
            a.toggle_language();
            a.load_sample();
        }));
    }
    Some(v)
}

/// Move the pointer out of the way and let the picture settle.
fn settle(v: &mut Vec<Step>) {
    v.extend([Step::Hover(Target::S(4.0, 4.0)), Step::Wait(12)]);
}

/// From the start screen into the example library.
fn library_script() -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(|a| a.open_start()),
        Wait(8),
        Click(Target::Mark("start_library")),
        Wait(12),
        Check("the start screen leads to the example library", |a, _| a.examples.open && a.examples.tab == 0 && !a.start.open),
        Check("every example has a card on screen or in the list", |a, _| ["example_0", "example_1", "example_2", "example_3", "example_4", "example_5", "example_6"].iter().all(|m| a.marks.contains_key(m))),
    ];
    settle(&mut v);
    v
}

/// The results page: everything is measured again and matches.
fn check_script() -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(|a| a.run(Action::Cmd(Cmd::Examples))),
        Wait(8),
        Click(Target::Mark("examples_tab1")),
        Wait(8),
        Check("the results page measures the examples", |a, _| a.examples.groups.len() == 8),
        Check("every value matches", |a, _| a.examples.groups.iter().all(|g| g.good() == g.checks.len()) && a.examples.groups.iter().map(|g| g.checks.len()).sum::<usize>() >= 106),
        Click(Target::Mark("examples_again")),
        Wait(8),
        Check("measuring again gives the same", |a, _| a.examples.groups.iter().all(|g| g.good() == g.checks.len()) && !a.examples.msg.is_empty()),
        Check("the open project was not touched", |a, _| !a.dirty && a.proj.elements.len() > 100 && a.proj.parts.len() == 4),
    ];
    settle(&mut v);
    v
}

/// The office drawing becomes a model.
fn model_script(view: bool) -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(|a| a.run(Action::Cmd(Cmd::Examples))),
        Wait(8),
        Click(Target::Mark("example_2")),
        Wait(14),
        Check("clicking the card opens the drawing and what was found in it", |a, s| {
            s.clear();
            !a.examples.open && a.cadqty.open && a.cadqty.tab == 0 && a.proj.underlays.len() == 1 && a.proj.elements.is_empty()
        }),
        Check("walls, openings and rooms are found", |a, _| {
            let (f, r) = (&a.cadqty.found, &a.cadqty.rooms);
            f.walls.len() == 14 && f.holes.len() == 22 && r.len() == 11 && r.iter().all(|r| r.name.is_some())
        }),
        Check("the plan shows the whole drawing", |a, _| {
            let Some((lo, hi)) = a.underlay_bounds(a.level()) else { return false };
            let (p, q) = (a.plan_cam.w2s(a.plan_rect, lo), a.plan_cam.w2s(a.plan_rect, hi));
            a.plan_rect.contains(p) && a.plan_rect.contains(q)
        }),
    ];
    if view {
        settle(&mut v);
        return v;
    }
    v.extend([
        Click(Target::Mark("cadqty_build")),
        Wait(12),
        Check("'Build the model' makes what the drawing shows", |a, s| {
            let t = Totals::of(&a.proj, None);
            s.push(a.proj.elements.len() as f64);
            let ok = (t.doors, t.windows, t.columns, t.rooms, t.terminals, t.lights) == (11, 11, 12, 11, 9, 19) && (t.wall_m - 196.0).abs() < 0.5 && (t.duct_m2 - 78.93).abs() < 0.4;
            if !ok {
                eprintln!("  {t:?}");
            }
            ok
        }),
        Check("one of the doors has two leaves", |a, _| a.proj.elements.iter().filter(|e| matches!(e.kind, Kind::Door { w, .. } if door_leaves(w) == 2)).count() == 1),
        Check("the preview makes way for the finished model", |a, _| !a.cadqty.preview()),
        Check("room tags stand clear of the diffusers in the middle of the rooms", |a, _| {
            let heads: Vec<P2> = a.proj.elements.iter().filter(|e| e.cat() == Cat::Terminal).filter_map(|e| e.point()).collect();
            let near = a.proj.elements.iter().filter(|e| matches!(&e.kind, Kind::Room { a: p, b: q, .. } if heads.iter().any(|h| h.dist(a.room_tag_at(e.id, *p, *q)) < 700.0))).count();
            near == 0
        }),
        Check("the 3D view shows it", |a, _| a.build_faces().len() > 300),
        Check("the BOM lists it", |a, _| schedule::build(Sched::Bom, &a.proj, &a.joins, None).rows.len() > 10),
        Click(Target::Mark("cadqty_build")),
        Wait(8),
        Check("building again adds nothing twice", |a, s| a.proj.elements.len() as f64 == s[0]),
        Ctrl(egui::Key::Z),
        Wait(6),
        Check("one Ctrl+Z takes all of it back", |a, _| a.proj.elements.is_empty() && a.proj.underlays.len() == 1 && a.cadqty.preview()),
        Do(|a| a.redo()),
        Wait(6),
        Check("and redo brings it back", |a, s| a.proj.elements.len() as f64 == s[0]),
        Check("the project can be saved and opened with its drawing", |a, _| {
            let Ok(text) = serde_json::to_string(&a.proj) else { return false };
            let Ok(p) = serde_json::from_str::<Project>(&text) else { return false };
            p.elements.len() == a.proj.elements.len() && p.underlays == a.proj.underlays && examples::builtin(p.underlays[0].path.trim_start_matches(crate::underlay::BUILTIN)).is_some()
        }),
        Do(|a| {
            a.cadqty.open = false;
            a.sel.clear();
        }),
    ]);
    settle(&mut v);
    v
}

/// Sprinklers and pipes by size, straight from the garage drawing.
fn parking_script() -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(|a| a.load_example(3)),
        Wait(12),
        Check("135 heads are counted", |a, _| a.cadqty.scan.items.iter().any(|i| i.qty == 135.0)),
        Click(Target::Mark("cadqty_build")),
        Wait(12),
        Check("the garage is built: heads, pipes and columns", |a, _| {
            let t = Totals::of(&a.proj, None);
            let ok = t.sprinklers == 135 && t.columns == 24 && t.doors == 2 && (t.pipe_m - 403.0).abs() < 1.0;
            if !ok {
                eprintln!("  {t:?}");
            }
            ok
        }),
        Do(|a| {
            a.cadqty.open = false;
            a.schedule = Some(Sched::Pipes);
        }),
        Wait(10),
        Check("the pipe schedule lists nine sizes", |a, _| schedule::build(Sched::Pipes, &a.proj, &a.joins, None).rows.len() == 9),
    ];
    settle(&mut v);
    v
}

/// The published single-line plan.
fn published_script() -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(|a| a.load_example(4)),
        Wait(12),
        Check("walls drawn as one line are found", |a, _| a.cadqty.found.single && a.cadqty.found.walls.len() == 7),
        Click(Target::Mark("cadqty_build")),
        Wait(12),
        Check("the rooms have the published areas", |a, _| {
            let t = Totals::of(&a.proj, None);
            let ok = t.rooms == 3 && (t.room_m2 - 30.64).abs() < 0.05 && t.windows == 3 && t.doors == 3;
            if !ok {
                eprintln!("  {t:?}");
            }
            ok
        }),
        Do(|a| a.cadqty.open = false),
    ];
    settle(&mut v);
    v
}

/// Counting symbols on the real sheet and listing them in the BOM.
fn count_script(view: bool) -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(|a| a.run(Action::Cmd(Cmd::Examples))),
        Wait(8),
        Do(|a| a.load_example(5)),
        Wait(14),
        Check("the real sheet opens on the counting page", |a, s| {
            s.clear();
            a.cadqty.open && a.cadqty.tab == 1 && a.cadqty.err.is_none() && a.cadqty.scan.items.len() > 40
        }),
        Click(Target::Mark("cadqty_first_name")),
        Wait(6),
        Check("clicking a name marks it in the plan", |a, _| a.cadqty.pick.is_some()),
        Click(Target::Mark("cadqty_first")),
        Wait(6),
        Check("ticking it puts the count into the project", |a, _| a.proj.cad_qty.len() == 1 && a.proj.cad_qty[0].qty >= 10.0 && a.proj.cad_qty[0].unit == "EA"),
        Check("the BOM lists it with its own unit price key", |a, _| {
            let q = &a.proj.cad_qty[0];
            schedule::build(Sched::Bom, &a.proj, &a.joins, None).rows.iter().any(|r| r.price.as_ref().is_some_and(|(k, n)| *k == q.price_key() && (*n as f64 - q.qty).abs() < 1e-6))
        }),
    ];
    if !view {
        v.extend([
            Click(Target::Mark("cadqty_item")),
            Ctrl(egui::Key::A),
            Text("DP arrow"),
            Wait(4),
            Check("a clearer name goes into the BOM", |a, _| a.proj.cad_qty.len() == 1 && a.proj.cad_qty[0].item == "DP arrow" && a.proj.cad_qty[0].qty == 24.0),
            Click(Target::Mark("cadqty_first")),
            Wait(6),
            Check("unticking takes it out again", |a, _| a.proj.cad_qty.is_empty()),
            Click(Target::Mark("cadqty_first")),
            Wait(4),
            Do(|a| {
                // a few more, as a person would tick them
                for key in ["symbol|OC_VORLAGE_REGLER_LINKS_GA_V1", "symbol|OC_VORLAGE_ANALOGE_LVB_GA_V1"] {
                    if let Some(i) = a.cadqty.scan.items.iter().position(|i| i.key == key) {
                        a.cad_qty_toggle(i, true);
                    }
                }
                a.cadqty.open = false;
                a.schedule = Some(Sched::Bom);
            }),
            Wait(10),
            Check("three counted symbols are in the BOM", |a, _| schedule::build(Sched::Bom, &a.proj, &a.joins, None).rows.len() == 3),
        ]);
    }
    settle(&mut v);
    v
}

/// Blocks without a name are told apart by their pictures; the search narrows the list.
fn search_script() -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(|a| a.load_example(5)),
        Wait(14),
        Click(Target::Mark("cadqty_search")),
        Do(|a| a.cadqty.search_for(crate::i18n::t("블록", "Unnamed"))),
        Wait(8),
        Check("every symbol in the list has a picture", |a, _| {
            let v: Vec<_> = a.cadqty.scan.items.iter().filter(|i| i.src == crate::cadqty::Src::Symbol && !i.noise).collect();
            v.len() > 30 && v.iter().all(|i| !i.pic.lines.is_empty())
        }),
        Check("look-alikes without a name are one item", |a, _| a.cadqty.scan.items.iter().any(|i| i.key == "symbol|*U18915" && i.qty == 2.0)),
    ];
    settle(&mut v);
    v
}

/// A drawing read in the wrong unit is set right with two clicks and a length.
fn scale_script(view: bool) -> Vec<Step> {
    use Step::*;
    use Target::WPx;
    let mut v = vec![
        Wait(20),
        Do(|a| {
            a.load_example(2);
            // as if the file said inches
            a.cadqty.open = false;
            a.proj.underlays[0].unit_mm = 25.4;
            a.cad_prepare();
            a.zoom_fit_underlay(0);
            a.maximized = Some(Pane::Plan);
        }),
        Wait(10),
        Do(|a| a.run(Action::Cmd(Cmd::CadScale))),
        Wait(6),
        Check("'Set scale' starts picking two points", |a, s| {
            s.clear();
            a.cad_scale.open && a.tool == Tool::Measure
        }),
        // a grid crossing, and then not the next one but the side of the column standing on it
        Click(WPx(0.0, 0.0, 0.0, 0.0)),
        Click(WPx(5700.0 * 25.4, -150.0 * 25.4, 0.0, 0.0)),
        Wait(4),
        Click(Target::Mark("cadscale_real")),
        Wait(2),
        Text("6000"),
        Wait(6),
        Check("a careless second click still leads to 'close to inches'", |a, _| {
            let ok = a.cad_scale_hint().is_some_and(|(v, _)| (v - 1.0 / 25.4).abs() < 1e-9);
            if !ok {
                eprintln!("  factor {:?} measured {:?}", a.cad_scale_factor(), a.measure);
            }
            ok
        }),
    ];
    if view {
        settle(&mut v);
        return v;
    }
    v.extend([
        Click(Target::Mark("cadscale_near")),
        Wait(8),
        Check("taking the suggestion gives the exact unit", |a, _| (a.proj.underlays[0].unit_mm - 1.0).abs() < 1e-9),
        Click(Target::Mark("cadscale_back")),
        Wait(8),
        Check("'Undo' gives the old size back", |a, _| (a.proj.underlays[0].unit_mm - 25.4).abs() < 1e-9),
        Do(|a| a.set_tool(Tool::Measure)),
        Wait(3),
        Click(WPx(0.0, 0.0, 0.0, 0.0)),
        Click(WPx(6000.0 * 25.4, 0.0, 0.0, 0.0)),
        Wait(4),
        Check("careful clicks snap to the grid of the drawing", |a, _| a.measure.is_some_and(|(p, q)| (p.dist(q) - 152_400.0).abs() < 20.0)),
        Check("and the factor is recognised as inches", |a, _| a.cad_scale_factor().is_some_and(|(k, n)| (k - 1.0 / 25.4).abs() < 1e-9 && n.is_some())),
        Click(Target::Mark("cadscale_apply")),
        Wait(8),
        Check("the drawing gets its real size", |a, _| (a.proj.underlays[0].unit_mm - 1.0).abs() < 1e-9 && a.measure.is_some_and(|(p, q)| (p.dist(q) - 6000.0).abs() < 1.0)),
        Click(Target::Mark("cadscale_back")),
        Wait(8),
        Check("'Undo' gives the old size back", |a, _| (a.proj.underlays[0].unit_mm - 25.4).abs() < 1e-9),
        Click(Target::Mark("cadscale_apply")),
        Wait(8),
        Check("setting it again works too", |a, _| (a.proj.underlays[0].unit_mm - 1.0).abs() < 1e-9),
    ]);
    settle(&mut v);
    v
}

/// The school's plan goes out as DXF.
fn export_script() -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(|a| a.run(Action::Cmd(Cmd::ExportDxf))),
        Wait(8),
        Check("the export window shows what goes into the file", |a, _| a.dxf.open && a.dxf.made.as_ref().is_some_and(|p| p.cats.len() >= 8 && p.layers.len() >= 8)),
        Check("the file opens again as a drawing in millimetres", |a, _| a.dxf.made.as_ref().and_then(|p| cad::load_bytes(p.text.as_bytes()).ok()).is_some_and(|d| d.unit.mm == 1.0 && d.prims.len() > 500)),
    ];
    settle(&mut v);
    v
}
